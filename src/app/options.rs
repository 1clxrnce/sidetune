//! The options: four pages side by side, so that everything is two clicks away. Also what two of
//! their lines are about: the sleep timer, and the keys that work in every app.

use super::*;

use crate::glass::Strength;

/// A line, one with only a heading, one with colours, and one of the smaller ones that explain something.
const OPTION: i32 = 38;
/// The same where there are many.
const CLOSER: i32 = 36;
const ABOVE: i32 = 24;
const DOTS: i32 = 35;
const NOTE: i32 = 18;

/// The pages.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Group {
    Look,
    Sound,
    Notch,
    /// What's about the app as a whole.
    App,
}

impl Group {
    pub(super) const ALL: [Group; 4] = [Group::Look, Group::Sound, Group::Notch, Group::App];
}

/// A line of the options.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Opt {
    /// What the lines below are about.
    Head(&'static str),
    /// How large the cover is on the player.
    Design,
    Glass,
    /// No colour of the panel's own. Then lines of colours, and the bar.
    Cover,
    Swatches(usize),
    Hue,
    Nap,
    Even,
    Smooth,
    Edge,
    Style,
    Size,
    GlassNotch,
    /// What's sung, on the notch.
    Sings,
    Pin,
    /// It stays in front of full screens.
    OverFull,
    /// A newer version, or looking for one.
    Update,
    Autostart,
    Suggest,
    Light,
    Keys,
    /// The playlists, to a file or from one.
    File,
}

const GLASS: &str = "Background";
/// What it can be: only colour, some glass, or all black.
pub(super) const BACKS: [&str; 5] = ["Solid", "Clear", "Medium", "Frosted", "Black"];
const BLACK: usize = 4;
const SLEEP_TIMER: &str = "Sleep timer";

/// What the sleep timer can wait for, and how many minutes that is.
pub(super) const NAPS: [(&str, u64); 5] = [("Off", 0), ("15 minutes", 15), ("30 minutes", 30), ("1 hour", 60), ("End of the song", 0)];
/// The same in the options, where there's less room.
const NAPS_SHORT: [&str; 5] = ["Off", "15 min", "30 min", "1 hour", "1 song"];
/// The last of them.
const SONG_END: usize = 4;
const MINUTE: u64 = 60;
/// How long the music takes to fade away before the time is up.
const FADE: Duration = Duration::from_secs(20);

/// The keys that work in every app: a number for each, the key pressed with Ctrl+Alt, whether it
/// repeats while it's held, and its name.
const KEYS: [(i32, VIRTUAL_KEY, bool, &str); 4] = [(SHORTCUT, VK_M, false, "M"), (LIKE, VK_L, false, "L"), (LOUDER, VK_UP, true, "↑"), (QUIETER, VK_DOWN, true, "↓")];
impl App {
    pub(super) fn on_options(&self) -> bool {
        matches!(self.page, Page::Options(_))
    }

    /// The lines of this page.
    pub(super) fn options(&self) -> &'static [Opt] {
        use Opt::*;
        let Page::Options(group) = self.page else { return &[] };
        match group {
            Group::Look => &[Design, Head(GLASS), Glass, Cover, Swatches(0), Swatches(1), Hue],
            Group::Sound => &[Head(SLEEP_TIMER), Nap, Even, Smooth],
            Group::Notch => &[Edge, Style, Size, GlassNotch, Sings, OverFull, Pin],
            Group::App => &[Update, Autostart, Suggest, Light, Keys, File],
        }
    }

    /// Where a line is, or nowhere if it's not on this page.
    pub(super) fn option(&self, o: Opt) -> Rc {
        self.options().iter().position(|p| *p == o).map_or(Rc::default(), |i| self.option_line(i))
    }

    fn option_line(&self, i: usize) -> Rc {
        let lines = self.options();
        let tall = |o: &Opt| match o {
            Opt::Head(_) => ABOVE,
            Opt::Swatches(_) => DOTS,
            // (So that there's room below for what they do, above the song that's playing.)
            _ if self.page == Page::Options(Group::Notch) => CLOSER,
            _ => OPTION,
        };
        self.rc(8, LIST + HEAD + 4 + lines[..i].iter().map(tall).sum::<i32>(), WIDTH - 16, lines.get(i).map_or(0, tall))
    }

    /// The name of a page, above the lines.
    pub(super) fn option_tab(&self, g: Group) -> Rc {
        if self.on_options() { self.rc(44 + g as i32 * 62, 52, 60, 42) } else { Rc::default() }
    }

    /// The buttons of a line: how many there are, and how wide each is. If they fill the line,
    /// its name is above it.
    fn many(o: Opt) -> Option<(usize, i32)> {
        match o {
            Opt::Glass | Opt::Nap => Some((5, 53)),
            Opt::Edge | Opt::Style | Opt::Size | Opt::Smooth => Some((3, 46)),
            Opt::File | Opt::Design => Some((2, 52)),
            _ => None,
        }
    }

    /// One of the buttons at the end of a line.
    pub(super) fn one_of(&self, o: Opt, i: usize) -> Rc {
        let (r, h) = (self.option(o), self.px(28));
        match Self::many(o) {
            Some((n, w)) if r.w > 0 && i < n => Rc { x: r.x + r.w - self.px(10) - (n - i) as i32 * self.px(w), y: r.y + (r.h - h) / 2, w: self.px(w), h },
            _ => Rc::default(),
        }
    }

    /// Line `i`, if a click anywhere on it counts.
    pub(super) fn whole_option(&self, i: usize) -> Rc {
        match self.options().get(i) {
            None | Some(Opt::Head(_) | Opt::Swatches(_) | Opt::Hue) => Rc::default(),
            Some(&o) if Self::many(o).is_some() => Rc::default(),
            Some(_) => self.option_line(i),
        }
    }

    pub(super) fn show_options(&mut self, on: bool) {
        if !on {
            while self.on_options() {
                self.back();
            }
        } else if !self.on_options() {
            self.autostart = starts_with_windows();
            // (The dot on the button leads to the update.)
            self.open(Page::Options(if self.renewable() { Group::App } else { self.group }));
            self.unmention();
        }
    }

    /// Goes to another of the pages. The way back stays the same.
    pub(super) fn turn_options(&mut self, group: Group) {
        self.group = group;
        self.page = Page::Options(group);
        self.redraw();
    }

    pub(super) fn choose(&mut self, i: usize) {
        let Some(&o) = self.options().get(i) else { return };
        match o {
            Opt::Cover => self.set_theme(None),
            Opt::Even => _ = self.even.fetch_not(Relaxed),
            Opt::Light => self.set_light(!self.light),
            Opt::Update => return self.update(),
            Opt::GlassNotch => self.set_glass_notch(!self.glass_notch),
            Opt::Sings => self.turn_lyrics(),
            Opt::Pin => return self.pin(),
            Opt::OverFull => {
                self.over_full = !self.over_full;
                self.check_fullscreen();
            }
            Opt::Autostart => {
                set_starts_with_windows(!self.autostart);
                self.autostart = starts_with_windows();
            }
            Opt::Suggest => {
                self.suggests = !self.suggests;
                self.no_hints();
            }
            Opt::Keys => {
                self.wants_keys = !self.wants_keys;
                self.drop_keys();
                if self.wants_keys
                    && let Some(taken) = self.take_keys()
                {
                    self.tell(format!("Another app uses {}{taken}", side::KEYS_WITH), None);
                }
            }
            Opt::Head(_) | Opt::Design | Opt::Glass | Opt::Swatches(_) | Opt::Hue | Opt::Nap | Opt::Smooth | Opt::Edge | Opt::Style | Opt::Size | Opt::File => {}
        }
        self.save();
        self.redraw();
    }

    /// The cover fills the top of the player, or it's a smaller one.
    pub(super) fn choose_design(&mut self, large: bool) {
        self.large_art = large;
        self.fetch_art();
        self.save();
        self.redraw();
    }

    /// One of `BACKS`. Glass is seen through again, so a colour of the panel's own goes away.
    pub(super) fn choose_glass(&mut self, i: usize) {
        let how = i.checked_sub(1).and_then(|i| Strength::ALL.get(i).copied());
        self.black = i == BLACK;
        self.strength = how.unwrap_or(self.strength);
        self.wants_glass = how.is_some();
        if how.is_some() {
            self.set_theme(None);
        }
        self.wear();
        self.look_beside();
        self.nudge();
        self.save();
        self.redraw();
    }

    // ---- lightweight mode ----

    fn set_light(&mut self, on: bool) {
        self.light = on;
        self.wear();
        self.look_beside();
        self.nudge();
    }

    /// The panel has left a moment ago. Gives Windows back the memory that only it needs.
    pub(super) fn slim(&mut self) {
        unsafe {
            _ = KillTimer(Some(self.hwnd), SLIM);
            if self.light && !self.open {
                self.covers.want(vec![], true);
                side::give_back();
            }
        }
    }

    // ---- the sleep timer ----

    /// Starts it with one of the choices, or stops it.
    pub(super) fn set_nap(&mut self, i: usize) {
        let minutes = NAPS[i].1;
        self.nap = i;
        self.nap_end = (minutes > 0).then(|| Instant::now() + Duration::from_secs(minutes * MINUTE));
        self.fade = 1.0;
        self.apply_volume();
        self.count_down();
    }

    /// Looks how much time is left: near the end the music gets quieter, and then it stops.
    pub(super) fn count_down(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), SLEEP) };
        let Some(end) = self.nap_end else { return };
        let left = end.saturating_duration_since(Instant::now());
        let next = if left.is_zero() {
            return self.fall_asleep();
        } else if left <= FADE {
            self.fade = (left.as_secs_f32() / FADE.as_secs_f32()).powi(2);
            self.pass_volume();
            50
        } else {
            // When the number of minutes changes.
            let minute = left.as_millis() % (MINUTE as u128 * 1000);
            minute.min((left - FADE).as_millis()) as u32 + 15
        };
        unsafe { SetTimer(Some(self.hwnd), SLEEP, next, None) };
        if self.on_options() {
            self.redraw();
        }
    }

    fn fall_asleep(&mut self) {
        (self.nap, self.nap_end) = (0, None);
        if !self.paused {
            self.toggle();
        }
        // (Only now that it's silent.)
        self.fade = 1.0;
        self.apply_volume();
        self.remember(false);
    }

    /// The music will stop when this song ends.
    pub(super) fn sleeps_after(&self) -> bool {
        self.nap == SONG_END
    }

    /// The song has ended. True if the music should end with it: the next one waits for Play.
    pub(super) fn sleeps_now(&mut self) -> bool {
        if !self.sleeps_after() {
            return false;
        }
        self.nap = 0;
        self.silence();
        (self.paused, self.loading, self.waiting) = (true, false, false);
        (self.pos, self.base) = (Duration::ZERO, Duration::ZERO);
        if self.queue.repeat != Repeat::One {
            if self.queue.step(1) {
                self.asked_ahead.clear();
                self.name_windows();
                self.fetch_art();
                self.refill();
            } else {
                self.over = true;
            }
        }
        unsafe { SetTimer(Some(self.hwnd), REST, 30_000, None) };
        self.remember(false);
        self.nudge();
        self.roll(self.scroll_to, false);
        true
    }

    /// What the timer waits for, in a few words. Empty when it's off.
    pub(super) fn nap_left(&self) -> String {
        match self.nap_end {
            Some(end) => format!("{} min", (end.saturating_duration_since(Instant::now()).as_secs_f32() / MINUTE as f32).ceil().max(1.0)),
            None if self.nap == SONG_END => "End of the song".into(),
            None => String::new(),
        }
    }

    // ---- keys that work in every app ----

    /// Asks Windows for them. Says which one another app has already.
    pub(super) fn take_keys(&mut self) -> Option<&'static str> {
        let mut taken = None;
        for (no, key, repeats, name) in KEYS {
            let how = MOD_CONTROL | MOD_ALT | if repeats { HOT_KEY_MODIFIERS(0) } else { MOD_NOREPEAT };
            if unsafe { RegisterHotKey(Some(self.hwnd), no, how, key.0.into()) }.is_err() {
                taken = taken.or(Some(name));
            }
        }
        taken
    }

    /// Gives them back.
    fn drop_keys(&self) {
        KEYS.iter().for_each(|k| _ = unsafe { UnregisterHotKey(Some(self.hwnd), k.0) });
    }

    /// Any of them but the first, which needs `focus_search`.
    pub(super) fn far_key(&mut self, no: i32) {
        match no {
            LIKE => {
                let Some(song) = self.song().cloned() else { return };
                let title = song.title.clone();
                let liked = !self.library.likes(&song.id);
                self.like(song);
                let what = if liked { "Liked" } else { "No longer liked" };
                if !self.open {
                    self.say_on_notch(self.label(what, &title));
                } else if !self.on_song() && self.page != Page::Songs(Place::Liked) {
                    self.tell(what.into(), None);
                }
            }
            LOUDER | QUIETER => {
                // (Quieter than silent isn't a reason to be heard again.)
                if no == LOUDER || !self.muted {
                    self.set_volume(self.volume + if no == LOUDER { 0.05 } else { -0.05 });
                }
                self.say_on_notch(self.volume_label());
            }
            _ => {}
        }
    }

    // ---- what it looks like ----

    /// What a line does, for the one the mouse is on.
    fn explained(&self) -> [String; 2] {
        let o = match self.hover {
            Hit::Choice(i) => self.options().get(i).copied(),
            Hit::Design(_) => Some(Opt::Design),
            Hit::Glass(_) => Some(Opt::Glass),
            Hit::Nap(_) => Some(Opt::Nap),
            Hit::Smooth(_) => Some(Opt::Smooth),
            Hit::Dock(_) => Some(Opt::Edge),
            Hit::Style(_) => Some(Opt::Style),
            Hit::Size(_) => Some(Opt::Size),
            Hit::File(_) => Some(Opt::File),
            Hit::Swatch(_) | Hit::Hue => Some(Opt::Hue),
            _ => None,
        };
        let keys = side::KEYS_WITH;
        match o {
            Some(Opt::Design) => ["How large the picture is on the player.".into(), String::new()],
            Some(Opt::Glass) if self.hover == Hit::Glass(BLACK) => ["All black, except the bars on the notch.".into(), String::new()],
            Some(Opt::Glass) if self.hover == Hit::Glass(0) => ["Only its colors, no glass.".into(), String::new()],
            Some(Opt::Glass) if self.theme.is_some() => ["Back to glass, without your color.".into(), String::new()],
            Some(Opt::Glass) => ["How much of what's behind it you see.".into(), String::new()],
            Some(Opt::Cover) if self.black => ["The bars take the album cover's color.".into(), String::new()],
            Some(Opt::Hue) if self.black => ["The color of the bars on the notch.".into(), String::new()],
            Some(Opt::Cover) => ["It takes the album cover's colors.".into(), String::new()],
            Some(Opt::Hue) => ["Slide for any other color.".into(), String::new()],
            Some(Opt::Nap) => ["The music fades out and stops then.".into(), String::new()],
            Some(Opt::Even) => ["Quiet songs get louder.".into(), String::new()],
            Some(Opt::Smooth) => ["The next song starts while this one".into(), "fades out.".into()],
            Some(Opt::Edge) => ["The edge of the screen it lives at.".into(), String::new()],
            Some(Opt::Style) => ["How much of the notch you see.".into(), String::new()],
            Some(Opt::Size) => ["How large the notch is.".into(), String::new()],
            Some(Opt::GlassNotch) if self.black => ["Not while everything is black.".into(), String::new()],
            Some(Opt::GlassNotch) if self.light => ["Not in lightweight mode.".into(), String::new()],
            Some(Opt::GlassNotch) => ["The notch is glass too, not black.".into(), String::new()],
            Some(Opt::Sings) => ["Shows the line being sung, if it's known.".into(), String::new()],
            Some(Opt::OverFull) => ["It stays on top of games and videos.".into(), String::new()],
            Some(Opt::Pin) => ["It stays when the mouse leaves.".into(), String::new()],
            Some(Opt::Suggest) => ["Shows songs while you're still typing.".into(), String::new()],
            Some(Opt::Light) => ["No glass, still bars, and less of each".into(), "song in memory.".into()],
            Some(Opt::Keys) => [format!("{keys}M  Search     {keys}L  Like"), format!("{keys}↑ ↓  Volume")],
            Some(Opt::File) => ["Saves your playlists and liked songs to".into(), "a file, or adds them from one.".into()],
            _ => Default::default(),
        }
    }

    /// What's beside a heading.
    fn at_heading(&self, head: &str) -> (String, u32) {
        let (dim, accent) = (self.look.dim, self.look.accent);
        match head {
            GLASS if self.light && self.wants_glass => ("Not in lightweight mode".into(), dim),
            SLEEP_TIMER if self.sleeps_after() => ("Stops after this song".into(), accent),
            SLEEP_TIMER if self.nap_end.is_some() => (format!("Stops in {}", self.nap_left()), accent),
            _ => (String::new(), dim),
        }
    }

    pub(super) fn paint_options(&self, c: &mut Canvas) {
        use crate::app::Style as Much;
        let (f, dim, renew) = (&self.fonts, self.look.dim, self.renew_label());
        for g in Group::ALL {
            let (icon, name) = match g {
                Group::Look => ("\u{e790}", "Look"),
                Group::Sound => ("\u{e767}", "Sound"),
                Group::Notch => ("\u{e7f4}", "Notch"),
                Group::App => ("\u{e713}", "App"),
            };
            let (r, on) = (self.option_tab(g), self.page == Page::Options(g));
            if on || self.hover == Hit::Tab(g) {
                c.round(r, self.px(10) as f32, WHITE, if on { 0.16 } else { 0.08 });
            }
            c.text(icon, Rc { y: r.y + self.px(3), h: self.px(20), ..r }, f.icon, if on { self.look.accent } else { dim }, Align::Center);
            c.text(name, Rc { y: r.y + self.px(22), h: self.px(18), ..r }, f.small, if on { TEXT } else { dim }, Align::Center);
            if g == Group::App && self.renewable() && !on {
                let d = self.px(7);
                c.round(Rc { x: r.x + r.w / 2 + self.px(9), y: r.y + self.px(4), w: d, h: d }, d as f32 / 2.0, self.look.accent, 1.0);
            }
        }
        for (i, &o) in self.options().iter().enumerate() {
            let r = self.option_line(i);
            if self.hover == Hit::Choice(i) {
                c.round(r, self.px(10) as f32, WHITE, 0.1);
            }
            let (icon, label) = match o {
                Opt::Head(name) => {
                    let line = Rc { x: r.x + self.px(12), w: r.w - self.px(24), y: r.y + self.px(3), h: r.h - self.px(3) };
                    let (more, color) = self.at_heading(name);
                    c.text(name, line, f.text, TEXT, Align::Left);
                    c.text(&more, line, f.small, color, Align::Right);
                    continue;
                }
                Opt::Glass | Opt::Swatches(_) | Opt::Hue | Opt::Nap => ("", ""),
                Opt::Design => ("\u{e8b9}", "Album cover"),
                Opt::Cover => ("\u{e790}", "No color"),
                Opt::Even => ("\u{e9e9}", "Even volume"),
                Opt::Smooth => ("\u{e8d6}", "Crossfade"),
                Opt::Edge => ("\u{e7c2}", "Place"),
                Opt::Style => ("\u{e7b3}", "Show"),
                Opt::Size => ("\u{e740}", "Size"),
                Opt::GlassNotch => ("\u{eb42}", "Glass"),
                Opt::Sings => ("\u{e720}", "Lyrics"),
                Opt::Pin => ("\u{e718}", "Keep player open"),
                Opt::OverFull => ("\u{e7fc}", "Show in fullscreen"),
                Opt::Update => ("\u{e896}", renew.as_str()),
                Opt::Autostart => ("\u{e770}", side::AUTOSTART),
                Opt::Suggest => ("\u{e721}", "Suggest while I type"),
                Opt::Light => ("\u{ec0a}", "Lightweight mode"),
                Opt::Keys => ("\u{e765}", "Keyboard shortcuts"),
                Opt::File => ("\u{e74e}", "Playlists file"),
            };
            c.text(icon, Rc { x: r.x + self.px(8), w: self.px(32), ..r }, f.icon, dim, Align::Center);
            c.text(label, Rc { x: r.x + self.px(48), w: r.w - self.px(48 + 60), ..r }, f.text, TEXT, Align::Left);
            match o {
                Opt::Head(_) => {}
                Opt::Glass => {
                    let now = if self.black { BLACK } else if self.wants_glass { 1 + self.strength as usize } else { 0 };
                    self.paint_choice(c, &BACKS.iter().enumerate().map(|(i, s)| (Hit::Glass(i), *s, i == now)).collect::<Vec<_>>());
                }
                Opt::Cover if self.theme.is_none() => c.text("\u{e73e}", Rc { x: r.x + r.w - self.px(34), w: self.px(24), ..r }, f.icon, self.look.accent, Align::Center),
                Opt::Cover => c.text(self.theme_name(), Rc { w: r.w - self.px(12), ..r }, f.small, self.look.accent, Align::Right),
                Opt::Design => self.paint_choice(c, &[(false, "Small"), (true, "Big")].map(|(large, s)| (Hit::Design(large), s, self.large_art == large))),
                Opt::Swatches(line) => self.paint_swatches(c, line),
                Opt::Hue => self.paint_hues(c),
                Opt::Nap => self.paint_choice(c, &NAPS_SHORT.iter().enumerate().map(|(i, s)| (Hit::Nap(i), *s, i == self.nap)).collect::<Vec<_>>()),
                Opt::Update => self.paint_renew(c, r),
                Opt::Even => self.paint_switch(c, r, self.even.load(Relaxed)),
                Opt::Smooth => self.paint_choice(c, &[(0, "Off"), (1, "3 s"), (2, "6 s")].map(|(i, s)| (Hit::Smooth(i), s, self.smooth == sound::SMOOTH[i]))),
                Opt::Light => self.paint_switch(c, r, self.light),
                Opt::Edge => self.paint_choice(c, &[(Edge::Left, "Left"), (Edge::Top, "Top"), (Edge::Right, "Right")].map(|(e, s)| (Hit::Dock(e), s, self.edge == e))),
                Opt::Style => self.paint_choice(c, &[(Much::Full, "Full"), (Much::Little, "Little"), (Much::Off, "Off")].map(|(l, s)| (Hit::Style(l), s, self.style == l))),
                Opt::Size => self.paint_choice(c, &[(0, "S"), (1, "M"), (2, "L")].map(|(i, s)| (Hit::Size(i), s, self.size == notch::SIZES[i]))),
                Opt::GlassNotch => self.paint_switch(c, r, self.glass_notch),
                Opt::Sings => self.paint_switch(c, r, self.has_lyrics()),
                Opt::Pin => self.paint_switch(c, r, self.pinned),
                Opt::OverFull => self.paint_switch(c, r, self.over_full),
                Opt::Autostart => self.paint_switch(c, r, self.autostart),
                Opt::Suggest => self.paint_switch(c, r, self.suggests),
                Opt::Keys => self.paint_switch(c, r, self.wants_keys),
                Opt::File => self.paint_choice(c, &[(true, "Save"), (false, "Add")].map(|(save, s)| (Hit::File(save), s, false))),
            }
        }
        // Below them, what the one under the mouse does.
        let last = self.option_line(self.options().len() - 1);
        for (i, note) in self.explained().iter().enumerate() {
            let y = last.y + last.h + self.px(3) + i as i32 * self.px(NOTE);
            c.text(note, Rc { y, ..self.rc(20, 0, WIDTH - 32, NOTE) }, f.small, dim, Align::Left);
        }
    }

    fn paint_switch(&self, c: &mut Canvas, r: Rc, on: bool) {
        c.switch(r, self.dpi as f32 / 96.0, self.look.accent, on);
    }
}
