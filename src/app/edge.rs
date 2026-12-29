//! The notch at the edge of the screen: what it shows, and how it grows into the panel.

use super::*;

use crate::notch::{self, CALM, CHANGE, GROW, Label, Pose, SHRINK, Scene, Shot, Shown};

/// How long the name of a new song stays.
const TELLING: u32 = 4200;
/// And what a key has done.
const SAYING: u32 = 1600;
/// How long the panel is away before it forgets which page was open.
const SAME: Duration = Duration::from_secs(10);
/// Between two movements of the sound bars. (Windows' timers come about every 16 ms.)
const BEAT: u32 = 30;
/// How round Windows makes the corners of a window.
pub(super) const CORNER: i32 = if cfg!(target_os = "macos") { 12 } else { 8 };

/// For what's written on the notch, and for the words that are sung.
pub(super) fn fonts(scale: f32) -> (Fonts, Fonts) {
    (Fonts::plain(scale), Fonts::plain(scale * notch::WORDS))
}

impl App {
    /// How large everything about the notch is.
    pub(super) fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0 * self.size
    }

    fn shown(&self) -> Shown {
        match self.style {
            Style::Full => {}
            Style::Little => return Shown::Little,
            Style::Off => return Shown::Gone,
        }
        let plays = self.song().is_some() && !self.paused;
        match &self.notch.name {
            Some(name) if self.telling && (self.saying || plays) => Shown::Name(name.w),
            Some(words) if self.singing.is_some() && plays => Shown::Words(words.w, words.h),
            _ if self.song().is_none() => Shown::Idle,
            _ if self.paused => Shown::Still,
            _ => Shown::Playing,
        }
    }

    /// Where everything about the notch belongs right now.
    pub(super) fn pose(&mut self) -> Pose {
        if self.open { self.panel_pose() } else { self.pose_of(self.shown(), self.hovering) }
    }

    /// The notch at rest. Near a corner of the screen, what's too long for it goes to the other
    /// side.
    fn pose_of(&mut self, shown: Shown, swell: bool) -> Pose {
        let pose = self.below_camera(notch::pose(self.edge, self.scale(), shown, swell));
        if self.edge != Edge::Top {
            return pose;
        }
        let (screen, x) = (self.work(), self.spots().middle.0);
        let [left, _, right, _] = pose.body;
        let past = ((screen.left - x) as f32 - left + pose.ear).max(0.0) - (right + pose.ear - (screen.right - x) as f32).max(0.0);
        pose.moved(past)
    }

    /// If there's a camera in the edge of the screen, the notch goes around it, and shows what it
    /// has to show below.
    fn below_camera(&mut self, pose: Pose) -> Pose {
        if self.edge != Edge::Top || pose.body[3] <= 0.0 {
            return pose;
        }
        let work = self.work();
        let Some(camera) = side::crown(self.monitor, work).1 else { return pose };
        // (As if it were as wide as it ever gets, so that it doesn't go up and down.)
        let (x, half) = (self.spots().middle.0, notch::words_room(self.edge, self.scale()).0 * 2 / 3);
        if x + half > camera.x && x - half < camera.x + camera.w { pose.lowered(camera.h as f32) } else { pose }
    }

    /// The notch as the panel. The cover flies between them if the panel shows it too.
    fn panel_pose(&mut self) -> Pose {
        let s = self.spots();
        let (x, y) = (self.xy.0 - s.middle.0, self.xy.1 - s.middle.1);
        let mut pose = notch::pose(self.edge, self.scale(), self.shown(), false);
        pose = self.below_camera(pose);
        pose.body = [x, y, x + s.size.0, y + s.size.1].map(|v| v as f32);
        (pose.round, pose.ear) = (if self.rounded { self.px(CORNER) as f32 } else { 0.0 }, 0.0);
        pose.see = [0.0, 0.0, 0.0, 0.0, 100.0];
        if self.notch.panel.as_ref().map_or_else(|| self.flies(), |p| p.flies) {
            let r = self.art_place();
            pose.cover = [x + r.x, y + r.y, r.w, self.px(14)].map(|v| v as f32);
            pose.see[notch::COVER] = 100.0;
        }
        pose
    }

    fn flies(&self) -> bool {
        // (Not a cover that fills the panel, nor behind the words.)
        self.on_song() && self.art().is_some() && !self.large_art && !self.wants_words
    }

    /// Where the mouse calls the panel. That's not on a name, which may have come out under a
    /// mouse that was already there, nor on the words, nor on the shadow it has on its way to the panel.
    pub(super) fn notch_zone(&mut self) -> Rc {
        let shown = if let Shown::Name(_) | Shown::Words(..) = self.shown() { Shown::Playing } else { self.shown() };
        let pose = if self.lingers() { self.notch.at } else { self.pose_of(shown, true) };
        let [l, t, r, b] = pose.body.map(|v| v as i32);
        let (l, t, r, b) = match self.edge {
            Edge::Top => (l, 0, r, b),
            Edge::Left => (0, t, r, b),
            Edge::Right => (l, t, 0, b),
        };
        let (x, y) = self.spots().middle;
        Rc { x: x + l, y: y + t, w: r - l, h: b - t }
    }

    /// There's still something to see of the panel while the notch shrinks.
    pub(super) fn lingers(&self) -> bool {
        self.notch.at.see[notch::PANEL] > 20.0
    }

    // ---- growing and shrinking ----

    /// Begins to grow into the panel, or to shrink back, from wherever it is now.
    pub(super) fn grow(&mut self) {
        if self.notch.panel.is_none() {
            if !self.open {
                let from = self.panel_pose();
                self.notch.jump(from);
            }
            self.notch.panel = self.shoot();
        }
        if self.hidden || self.notch.panel.is_none() {
            return self.arrive();
        }
        self.notch.wake();
        self.draw_notch(false);
        // Clicking the panel may have put it above the notch.
        unsafe { _ = SetWindowPos(self.tab, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) };
        self.sync();
        self.keep_time();
    }

    /// The panel is open now, or gone.
    pub(super) fn arrive(&mut self) {
        self.notch.panel = None;
        if self.open {
            // It has waited there unseen. It has to be on the screen before the notch goes.
            unsafe {
                _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), 255, LWA_ALPHA);
                if self.panel_on && self.tab_on {
                    _ = DwmFlush();
                }
            }
        } else {
            self.menu = None;
            self.gone = Some(Instant::now());
            if self.light {
                unsafe { SetTimer(Some(self.hwnd), SLIM, 1500, None) };
            }
        }
        let to = self.pose();
        self.notch.jump(to);
        self.sync();
        self.nudge();
        self.look_beside();
    }

    /// The panel is about to come. If it was away for a while, it starts from the song playing.
    /// Otherwise it's as it was, in case the mouse only slipped off.
    pub(super) fn freshen(&mut self) {
        // (A name that's half typed stays too.)
        if self.gone.take().is_some_and(|g| g.elapsed() > SAME) && !(self.page == Page::Name && self.has_text()) {
            if self.song().is_some() {
                self.visit(Page::Home);
            } else if self.page == Page::Name {
                self.back();
            }
        }
    }

    /// A picture of the panel, for the notch to grow into.
    fn shoot(&mut self) -> Option<Shot> {
        let (s, flies) = (self.spots(), self.flies());
        let mut c = Canvas::on_screen(s.size.0, s.size.1).ok()?;
        self.paint_on(&mut c, flies);
        self.paint_typed(&c);
        Some(Shot { at: (self.xy.0 - s.middle.0, self.xy.1 - s.middle.1), w: s.size.0, h: s.size.1, pixels: c.pixels().to_vec(), rim: self.look.edge, shadow: side::shadows().then(|| self.dpi as f32 / 96.0), flies })
    }

    /// The notch's next frame.
    pub(super) fn frame(&mut self) {
        let to = self.pose();
        let spring = match &self.notch.panel {
            None if matches!(self.shown(), Shown::Words(..)) => CALM,
            None => CHANGE,
            Some(_) if self.open => GROW,
            Some(_) => SHRINK,
        };
        let there = self.notch.go(to, spring);
        if self.dancing {
            self.listen();
        }
        self.draw_notch(false);
        if there && self.notch.panel.is_some() {
            self.arrive();
        }
    }

    // ---- at rest ----

    /// Something about the song or the mouse has changed: show it.
    pub(super) fn nudge(&mut self) {
        self.keep_time();
        // (While it grows or shrinks, every frame looks where things belong.)
        if !self.tab_on || self.notch.panel.is_some() {
            return;
        }
        let to = self.pose();
        if self.notch.at != to {
            self.notch.wake();
        } else {
            self.draw_notch(false);
        }
    }

    fn draw_notch(&mut self, bars: bool) {
        let (middle, scale) = (self.spots().middle, self.scale());
        let done = self.song().is_some().then(|| self.progress());
        // A new song's cover takes a moment. Until then it's still the last one's.
        let art = self.art.as_deref().filter(|a| self.pos < Duration::from_millis(1500) || self.song().is_some_and(|s| s.thumb == a.url));
        let covers = art.map_or_else(|| vec![&self.blank], |a| vec![&a.notch[0], &a.notch[1], &a.small, &a.notch[2], &a.big]);
        let accent = if self.paused { draw::mix(0x5b5c66, self.bars(), 0.55) } else { self.bars() };
        let shades = self.clear_notch().then_some(self.shades);
        let accent = shades.iter().flatten().fold(accent, |a, s| draw::over(a, draw::pack(*s)));
        side::notch_glass(shades.map(|s| draw::pack(s[2])));
        self.notch.draw(middle, &Scene { edge: self.edge, scale, accent, shades, done, covers }, bars);
    }

    /// The sound bars only move while someone can see them.
    fn keep_time(&mut self) {
        self.tell_windows();
        let on = self.tab_on && self.awake && self.style == Style::Full && self.song().is_some() && !self.paused && !self.light;
        self.levels.want(on);
        if self.light {
            self.notch.pose_bars();
        }
        if std::mem::replace(&mut self.dancing, on) != on {
            unsafe {
                if on {
                    SetTimer(Some(self.hwnd), DANCE, BEAT, None);
                } else {
                    _ = KillTimer(Some(self.hwnd), DANCE);
                }
            }
        }
    }

    /// The sound bars' next movement.
    pub(super) fn dance(&mut self) {
        // While the notch moves, they're part of its frames.
        if self.dancing && !self.notch.moving() && self.listen() {
            self.draw_notch(true);
        }
    }

    fn listen(&mut self) -> bool {
        if self.loading { self.notch.ripple(self.started.elapsed().as_secs_f32()) } else { self.notch.hear(self.levels.now()) }
    }

    // ---- the name of a new song ----

    /// Shows the name of the song that just began by itself, for a moment.
    pub(super) fn tell_name(&mut self) {
        self.fresh = false;
        if self.tab_on && !self.open && !self.paused && self.style == Style::Full {
            self.notch.name = self.song().and_then(|s| self.label(&s.title, &s.artist));
            (self.telling, self.saying, self.singing) = (true, false, None);
            unsafe { SetTimer(Some(self.hwnd), TELL, TELLING, None) };
            self.nudge();
        }
    }

    pub(super) fn told(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), TELL) };
        (self.telling, self.saying) = (false, false);
        self.follow_words(false);
        self.nudge();
    }

    /// Shows what a key has done, for a moment. Only the full notch has room for that.
    pub(super) fn say_on_notch(&mut self, what: Option<Label>) {
        if !self.tab_on || self.open || self.style != Style::Full || what.is_none() {
            return;
        }
        if self.paused || self.song().is_none() {
            self.notch.still();
        }
        self.notch.name = what;
        (self.telling, self.saying, self.singing) = (true, true, None);
        unsafe { SetTimer(Some(self.hwnd), TELL, SAYING, None) };
        self.nudge();
    }

    /// The volume, as a small bar.
    pub(super) fn volume_label(&self) -> Option<Label> {
        let (f, scale, flat) = (&self.notch_fonts, self.scale(), self.edge == Edge::Top);
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h, line, thick) = (px(if flat { 156.0 } else { 120.0 }), notch::name_room(self.edge, scale).1, px(19.0), px(4.0));
        let mut c = Canvas::on_screen(w, h).ok()?;
        let volume = if self.muted { 0.0 } else { self.volume };
        c.text("Volume", Rc { x: 0, y: 0, w, h: if flat { h } else { line } }, f.bold, TEXT, Align::Left);
        let bar = if flat { Rc { x: px(56.0), y: (h - thick) / 2, w: w - px(56.0), h: thick } } else { Rc { x: 0, y: line + px(7.0), w, h: thick } };
        if !flat {
            c.text(&format!("{:.0}%", volume * 100.0), Rc { x: 0, y: 0, w, h: line }, f.small, FAINT, Align::Right);
        }
        c.round(bar, thick as f32 / 2.0, WHITE, 0.22);
        c.round(Rc { w: (bar.w as f32 * volume).round() as i32, ..bar }, thick as f32 / 2.0, self.look.accent, 1.0);
        Some(Label { w, h, pixels: c.pixels().to_vec() })
    }

    /// A song's name and who it's by, or two other texts: beside each other at the top, where
    /// it's flat, and below each other at the sides.
    pub(super) fn label(&self, name: &str, more: &str) -> Option<Label> {
        let (f, scale) = (&self.notch_fonts, self.scale());
        let px = |v: f32| (v * scale).round() as i32;
        let (room, h) = notch::name_room(self.edge, scale);
        let mut c = Canvas::on_screen(room, h).ok()?;
        // (One more, or the last letter may count as too much.)
        let long = |text: &str, font| if text.is_empty() { 0 } else { c.width(text, font) + 1 };
        let (flat, artist) = (self.edge == Edge::Top, long(more, f.small));
        let gap = if flat && artist > 0 { px(8.0) } else { 0 };
        let fits = long(name, f.bold) <= room - gap - if flat { artist } else { 0 };
        let text = if fits { name } else { short(name) };
        let title = long(text, f.bold);
        let w = if flat {
            let title = title.min(room - gap - artist.min(px(56.0)));
            let artist = artist.min(room - gap - title);
            c.text(text, Rc { x: 0, y: 0, w: title, h }, f.bold, TEXT, Align::Left);
            c.text(more, Rc { x: title + gap, y: 0, w: artist, h }, f.small, FAINT, Align::Left);
            title + gap + artist
        } else {
            let (w, line) = (title.max(artist).min(room), px(19.0));
            c.text(text, Rc { x: 0, y: 0, w, h: line }, f.bold, TEXT, Align::Left);
            c.text(more, Rc { x: 0, y: line, w, h: h - line }, f.small, FAINT, Align::Left);
            w
        };
        let pixels = c.pixels().chunks_exact(room as usize).flat_map(|line| line[..w as usize].to_vec()).collect();
        Some(Label { w, h, pixels })
    }

    /// What's sung now, no larger than it has to be.
    pub(super) fn sung_label(&self, lines: &[String]) -> Option<Label> {
        let ((room, line), font) = (notch::words_room(self.edge, self.scale()), self.words_fonts.small);
        let w = {
            let c = Canvas::on_screen(4, 4).ok()?;
            lines.iter().map(|l| c.width(l, font) + 1).max()?.min(room)
        };
        // At the sides there's room for two rows. One alone is in the middle, so that nothing moves.
        let h = if self.edge == Edge::Top { line } else { 2 * line };
        let top = (h - line * lines.len() as i32) / 2;
        let mut c = Canvas::on_screen(w, h).ok()?;
        for (text, i) in lines.iter().zip(0..) {
            c.text(text, Rc { x: 0, y: top + i * line, w, h: line }, font, draw::mix(FAINT, TEXT, 0.6), Align::Left);
        }
        Some(Label { w, h, pixels: c.pixels().to_vec() })
    }

    // ---- glass ----

    /// The notch is glass now. (Not in lightweight mode, nor where everything is black.)
    pub(super) fn clear_notch(&self) -> bool {
        self.glass_notch && !self.light && !self.black
    }

    pub(super) fn set_glass_notch(&mut self, on: bool) {
        self.glass_notch = on;
        self.look_beside();
        self.nudge();
    }

    /// Asks for the colours next to the notch, while it's at rest.
    pub(super) fn look_beside(&mut self) {
        if !self.clear_notch() || self.looking || !self.tab_on || !self.awake || self.open || self.notch.moving() || self.notch.panel.is_some() {
            return;
        }
        self.looking = true;
        let (pose, (x, y), scale) = (self.pose(), self.spots().middle, self.scale());
        let [l, t, r, b] = pose.body.map(|v| v as i32);
        // (A bit away from it, because of its rim.)
        let (gap, deep) = ((5.0 * scale) as i32, (22.0 * scale) as i32);
        let area = match self.edge {
            Edge::Top => Rc { x: x + l, y: y + b + gap, w: r - l, h: deep },
            Edge::Left => Rc { x: x + r + gap, y: y + t, w: deep, h: b - t },
            Edge::Right => Rc { x: x + l - gap - deep, y: y + t, w: deep, h: b - t },
        };
        let (hwnd, along, how) = (self.hwnd.0 as isize, self.edge == Edge::Top, self.strength);
        spawn(move || post(hwnd, Event::Beside(glass::shades(area, along, how))));
    }

    /// An answer to that. The notch changes to it slowly.
    pub(super) fn beside(&mut self, new: Option<Shades>) {
        self.looking = false;
        if let Some(new) = new
            && glass::differ(&new, &self.shades_to, 4.0)
        {
            self.shades_to = new;
            unsafe { SetTimer(Some(self.hwnd), SHADE, 30, None) };
        }
    }

    pub(super) fn shade(&mut self) {
        if glass::fade(&mut self.shades, &self.shades_to) {
            unsafe { _ = KillTimer(Some(self.hwnd), SHADE) };
        }
        // (While it moves, it's drawn anyway.)
        if self.clear_notch() && self.tab_on && !self.notch.moving() {
            self.draw_notch(false);
        }
    }

    // ---- its size, and what's on it ----

    /// Shows what's sung on it, or doesn't.
    pub(super) fn turn_lyrics(&mut self) {
        // Whoever wants to see them wants the full notch, because there's no room on the others.
        self.set_sings(!self.has_lyrics());
        if self.sings && self.style != Style::Full {
            return self.set_style(Style::Full);
        }
        self.nudge();
        self.save();
        self.redraw();
    }

    pub(super) fn has_lyrics(&self) -> bool {
        self.sings && self.style == Style::Full
    }

    /// How much of it there is.
    pub(super) fn set_style(&mut self, style: Style) {
        self.style = style;
        if style == Style::Off && self.open {
            self.tell(side::ICON_IS.into(), None);
        }
        // (No name on it, and no bars.)
        self.told();
        self.sync();
        self.nudge();
        self.save();
        self.redraw();
    }

    /// Makes the notch larger or smaller.
    pub(super) fn resize(&mut self, size: f32) {
        self.size = size;
        (self.notch_fonts, self.words_fonts) = fonts(self.scale());
        self.make_blank();
        let [rest, card] = notch::cover_sizes(self.scale());
        if let Some(a) = &mut self.art {
            (a.notch[0], a.notch[1]) = (a.big.small(rest), a.big.small(card));
        }
        // (A name on it has the old size.)
        self.told();
        self.save();
        self.redraw();
    }

    /// What stands for a cover until there is one.
    pub(super) fn make_blank(&mut self) {
        let size = notch::cover_sizes(self.scale())[1];
        if let Ok(mut c) = Canvas::on_screen(size, size) {
            let all = Rc { x: 0, y: 0, w: size, h: size };
            c.round(all, 0.0, 0x2a2a31, 1.0);
            c.text("\u{ec4f}", all, self.notch_fonts.icon, self.look.accent, Align::Center);
            self.blank = Picture { size, pixels: c.pixels().to_vec() };
        }
    }
}

/// A title without what's added to it, such as "(feat. Bruno Mars)".
fn short(title: &str) -> &str {
    let end = [" (", " [", " - "].iter().filter_map(|s| title.find(s)).filter(|i| *i > 0).min();
    &title[..end.unwrap_or(title.len())]
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_titles_lose_what_was_added() {
        for (all, main) in [
            ("Uptown Funk (feat. Bruno Mars)", "Uptown Funk"),
            ("Bohemian Rhapsody - Remastered 2011 [Live]", "Bohemian Rhapsody"),
            ("(I Can't Get No) Satisfaction", "(I Can't Get No) Satisfaction"),
            ("Señorita [Remix]", "Señorita"),
            ("Anti-Hero", "Anti-Hero"),
            (" (untitled)", " (untitled)"),
        ] {
            assert_eq!(super::short(all), main);
        }
    }
}
