//! The notch at the edge of the screen: what it shows, and how it grows into the panel.

use super::*;

use crate::notch::{self, CHANGE, GROW, Label, Pose, SHRINK, Scene, Shot, Shown};

/// How long the name of a new song stays.
const TELLING: u32 = 4200;
/// How long the panel is away before it forgets which page was open.
const SAME: Duration = Duration::from_secs(10);
/// Between two movements of the sound bars. (Windows' timers come about every 16 ms.)
const BEAT: u32 = 30;
/// How round Windows makes the corners of a window.
const CORNER: i32 = 8;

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
        match &self.notch.name {
            _ if self.song().is_none() => Shown::Idle,
            _ if self.paused => Shown::Still,
            Some(name) if self.telling => Shown::Name(name.w),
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
        let pose = notch::pose(self.edge, self.scale(), shown, swell);
        if self.edge != Edge::Top {
            return pose;
        }
        let (screen, x) = (self.work(), self.spots().middle.0);
        let [left, _, right, _] = pose.body;
        let past = ((screen.left - x) as f32 - left + pose.ear).max(0.0) - (right + pose.ear - (screen.right - x) as f32).max(0.0);
        pose.moved(past)
    }

    /// The notch as the panel. The cover flies between them if the panel shows it too.
    fn panel_pose(&mut self) -> Pose {
        let s = self.spots();
        let (x, y) = (self.xy.0 - s.middle.0, self.xy.1 - s.middle.1);
        let mut pose = notch::pose(self.edge, self.scale(), self.shown(), false);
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
        self.on_song() && self.art().is_some()
    }

    /// Where the mouse calls the panel. That's not on a name, which may have come out under a
    /// mouse that was already there, nor on the shadow it has on its way to the panel.
    pub(super) fn notch_zone(&mut self) -> Rc {
        let shown = if let Shown::Name(_) = self.shown() { Shown::Playing } else { self.shown() };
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
        }
        let to = self.pose();
        self.notch.jump(to);
        self.sync();
        self.nudge();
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
        Some(Shot { at: (self.xy.0 - s.middle.0, self.xy.1 - s.middle.1), w: s.size.0, h: s.size.1, pixels: c.pixels().to_vec(), rim: self.look.edge, shadow: shadows().then(|| self.dpi as f32 / 96.0), flies })
    }

    /// The notch's next frame.
    pub(super) fn frame(&mut self) {
        let to = self.pose();
        let spring = match &self.notch.panel {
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
        let accent = if self.paused { draw::mix(0x5b5c66, self.look.accent, 0.55) } else { self.look.accent };
        self.notch.draw(middle, &Scene { edge: self.edge, scale, accent, done, covers }, bars);
    }

    /// The sound bars only move while someone can see them.
    fn keep_time(&mut self) {
        self.tell_windows();
        let on = self.tab_on && self.awake && self.style == Style::Full && self.song().is_some() && !self.paused;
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
            self.notch.name = self.name_label();
            self.telling = true;
            unsafe { SetTimer(Some(self.hwnd), TELL, TELLING, None) };
            self.nudge();
        }
    }

    pub(super) fn told(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), TELL) };
        self.telling = false;
        self.nudge();
    }

    /// The song's name and who it's by: beside each other at the top, where it's flat, and
    /// below each other at the sides.
    fn name_label(&self) -> Option<Label> {
        let (song, f, scale) = (self.song()?, &self.notch_fonts, self.scale());
        let px = |v: f32| (v * scale).round() as i32;
        let (room, h) = notch::name_room(self.edge, scale);
        let mut c = Canvas::on_screen(room, h).ok()?;
        // (One more, or the last letter may count as too much.)
        let long = |text: &str, font| if text.is_empty() { 0 } else { c.width(text, font) + 1 };
        let (flat, artist) = (self.edge == Edge::Top, long(&song.artist, f.small));
        let gap = if flat && artist > 0 { px(8.0) } else { 0 };
        let fits = long(&song.title, f.bold) <= room - gap - if flat { artist } else { 0 };
        let text = if fits { &song.title } else { short(&song.title) };
        let title = long(text, f.bold);
        let w = if flat {
            let title = title.min(room - gap - artist.min(px(56.0)));
            let artist = artist.min(room - gap - title);
            c.text(text, Rc { x: 0, y: 0, w: title, h }, f.bold, TEXT, Align::Left);
            c.text(&song.artist, Rc { x: title + gap, y: 0, w: artist, h }, f.small, FAINT, Align::Left);
            title + gap + artist
        } else {
            let (w, line) = (title.max(artist).min(room), px(19.0));
            c.text(text, Rc { x: 0, y: 0, w, h: line }, f.bold, TEXT, Align::Left);
            c.text(&song.artist, Rc { x: 0, y: line, w, h: h - line }, f.small, FAINT, Align::Left);
            w
        };
        let pixels = c.pixels().chunks_exact(room as usize).flat_map(|line| line[..w as usize].to_vec()).collect();
        Some(Label { w, h, pixels })
    }

    // ---- its size ----

    /// How much of it there is.
    pub(super) fn set_style(&mut self, style: Style) {
        self.style = style;
        if style == Style::Off && self.open {
            self.tell("Open it with the icon by the clock".into(), None);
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
        self.notch_fonts = Fonts::new(self.scale());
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

/// Windows draws shadows under windows.
fn shadows() -> bool {
    let mut on = BOOL(1);
    unsafe { _ = SystemParametersInfoW(SPI_GETDROPSHADOW, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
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
