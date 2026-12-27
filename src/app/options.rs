//! The options: a short list, with a page behind most of its lines. Also what two of those
//! pages are about: the sleep timer, and the keys that work in every app.

use super::*;

use crate::glass::Strength;

const OPTION: i32 = 42;
/// A line that says what a key does.
const KEY_LINE: i32 = 22;

/// What the lines of the first page lead to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Group {
    Sleep,
    Sound,
    Look,
    /// The panel's own colour, behind Look.
    Color,
    Notch,
    General,
    /// What's seldom needed.
    More,
}

/// A line of the options.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Opt {
    /// Leads to another page.
    More(Group),
    /// One of the sleep timer's choices, by its place.
    Nap(usize),
    /// The panel's colours: some glass, or the cover's.
    Glass(Option<Strength>),
    /// The colours come from the cover. Then lines of others, and the bar.
    Cover,
    Swatches(usize),
    Hue,
    Even,
    Smooth,
    Edge,
    Style,
    Size,
    GlassNotch,
    Pin,
    Autostart,
    Suggest,
    Light,
    SaveLists,
    LoadLists,
    /// A newer version, or looking for one.
    Update,
    Keys,
}

/// What the sleep timer can wait for, and how many minutes that is.
pub(super) const NAPS: [(&str, u64); 5] = [("Off", 0), ("15 minutes", 15), ("30 minutes", 30), ("1 hour", 60), ("End of the song", 0)];
/// The last of them.
const SONG_END: usize = 4;
const MINUTE: u64 = 60;
/// How long the music takes to fade away before the time is up.
const FADE: Duration = Duration::from_secs(20);

/// The keys that work in every app: a number for each, the key pressed with Ctrl+Alt, whether it
/// repeats while it's held, and its name.
const KEYS: [(i32, VIRTUAL_KEY, bool, &str); 4] = [(SHORTCUT, VK_M, false, "M"), (LIKE, VK_L, false, "L"), (LOUDER, VK_UP, true, "↑"), (QUIETER, VK_DOWN, true, "↓")];
/// What they do.
const KEYS_SAY: [(&str, &str); 3] = [("M", "Search"), ("L", "Like the song"), ("↑ ↓", "Volume")];

impl App {
    pub(super) fn on_options(&self) -> bool {
        matches!(self.page, Page::Options(_))
    }

    /// The lines of this page.
    pub(super) fn options(&self) -> &'static [Opt] {
        use Opt::*;
        let Page::Options(group) = self.page else { return &[] };
        match group {
            // (On the first page only if there's something to do.)
            None if self.renewable() => &[Update, More(Group::Sleep), More(Group::Sound), More(Group::Look), More(Group::Notch), More(Group::General)],
            None => &[More(Group::Sleep), More(Group::Sound), More(Group::Look), More(Group::Notch), More(Group::General)],
            Some(Group::Sleep) => &[Nap(0), Nap(1), Nap(2), Nap(3), Nap(4)],
            Some(Group::Sound) => &[Even, Smooth],
            Some(Group::Look) => &[More(Group::Color), Glass(Some(Strength::Clear)), Glass(Some(Strength::Medium)), Glass(Some(Strength::Frosted)), Glass(None)],
            Some(Group::Color) => &[Cover, Swatches(0), Swatches(1), Hue],
            Some(Group::Notch) => &[Edge, Style, Size, GlassNotch],
            Some(Group::General) => &[Pin, Autostart, Suggest, Light, More(Group::More)],
            Some(Group::More) => &[Update, SaveLists, LoadLists, Keys],
        }
    }

    /// Where a line is, or nowhere if it's not on this page.
    pub(super) fn option(&self, o: Opt) -> Rc {
        self.options().iter().position(|p| *p == o).map_or(Rc::default(), |i| self.option_line(i))
    }

    fn option_line(&self, i: usize) -> Rc {
        self.rc(8, LIST + HEAD + 4 + i as i32 * OPTION, WIDTH - 16, OPTION)
    }

    /// The first, second or third button at the end of a line.
    pub(super) fn one_of_three(&self, o: Opt, n: i32) -> Rc {
        let (r, w, h) = (self.option(o), self.px(46), self.px(28));
        if r.w == 0 { r } else { Rc { x: r.x + r.w - self.px(10) - (3 - n) * w, y: r.y + (r.h - h) / 2, w, h } }
    }

    /// Line `i`, if a click anywhere on it counts.
    pub(super) fn whole_option(&self, i: usize) -> Rc {
        match self.options().get(i) {
            None | Some(Opt::Edge | Opt::Style | Opt::Size | Opt::Smooth | Opt::Swatches(_) | Opt::Hue) => Rc::default(),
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
            self.open(Page::Options(None));
            self.unmention();
        }
    }

    pub(super) fn choose(&mut self, i: usize) {
        let Some(&o) = self.options().get(i) else { return };
        match o {
            Opt::More(g) => return self.open(Page::Options(Some(g))),
            Opt::Nap(i) => return self.set_nap(i),
            Opt::Glass(how) => {
                self.strength = how.unwrap_or(self.strength);
                self.wants_glass = how.is_some();
                self.wear();
                self.look_beside();
            }
            Opt::Cover => self.set_theme(None),
            Opt::Even => _ = self.even.fetch_not(Relaxed),
            Opt::Light => self.set_light(!self.light),
            Opt::SaveLists => return self.ask_file(true),
            Opt::LoadLists => return self.ask_file(false),
            Opt::Update => return self.update(),
            Opt::GlassNotch => self.set_glass_notch(!self.glass_notch),
            Opt::Pin => return self.pin(),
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
            Opt::Edge | Opt::Style | Opt::Size | Opt::Smooth | Opt::Swatches(_) | Opt::Hue => {}
        }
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

    /// What's chosen on the page behind a line.
    fn chosen(&self, g: Group) -> String {
        match g {
            Group::Sleep => Some(self.nap_left()).filter(|s| !s.is_empty()).unwrap_or("Off".into()),
            Group::Sound => match self.smooth {
                0 => String::new(),
                s => format!("Crossfade {s} s"),
            },
            Group::Color => self.theme_name().into(),
            Group::Look if self.theme.is_some() => self.theme_name().into(),
            Group::Look => match self.wants_glass && !self.light {
                true => format!("{:?} glass", self.strength),
                false => "No glass".into(),
            },
            Group::Notch => format!("{:?}", self.edge),
            Group::General if self.light => "Lightweight".into(),
            Group::General | Group::More => String::new(),
        }
    }

    pub(super) fn paint_options(&self, c: &mut Canvas) {
        use crate::app::Style as Much;
        let (f, dim, renew) = (&self.fonts, self.look.dim, self.renew_label());
        for (i, &o) in self.options().iter().enumerate() {
            let r = self.option_line(i);
            if self.hover == Hit::Choice(i) {
                c.round(r, self.px(10) as f32, WHITE, 0.1);
            }
            let (icon, label) = match o {
                Opt::More(Group::Sleep) => ("\u{e708}", "Sleep timer"),
                Opt::More(Group::Look) => ("\u{e790}", "Look"),
                Opt::More(Group::Color) => ("\u{e771}", "Color"),
                Opt::More(Group::Notch) => ("\u{e7f4}", "Notch"),
                Opt::More(Group::General) => ("\u{e713}", "General"),
                Opt::More(Group::Sound) => ("\u{e767}", "Sound"),
                Opt::More(Group::More) => ("\u{e712}", "More options"),
                Opt::Even => ("\u{e9e9}", "Even volume"),
                Opt::Smooth => ("\u{e8d6}", "Crossfade"),
                Opt::Light => ("\u{ec0a}", "Lightweight mode"),
                Opt::SaveLists => ("\u{e74e}", "Save playlists to a file"),
                Opt::LoadLists => ("\u{e8e5}", "Add playlists from a file"),
                Opt::Update => ("\u{e896}", renew.as_str()),
                Opt::Nap(i) => ("", NAPS[i].0),
                Opt::Glass(Some(Strength::Clear)) => ("", "Clear glass"),
                Opt::Glass(Some(Strength::Medium)) => ("", "Medium glass"),
                Opt::Glass(Some(Strength::Frosted)) => ("", "Frosted glass"),
                Opt::Glass(None) => ("", "No glass"),
                Opt::Cover => ("\u{e8b9}", "From the album cover"),
                Opt::Swatches(_) | Opt::Hue => ("", ""),
                Opt::Edge => ("\u{e7c2}", "Place"),
                Opt::Style => ("\u{e7b3}", "Show"),
                Opt::Size => ("\u{e740}", "Size"),
                Opt::GlassNotch => ("\u{eb42}", "Glass"),
                Opt::Pin => ("\u{e718}", "Keep open"),
                Opt::Autostart => ("\u{e770}", side::AUTOSTART),
                Opt::Suggest => ("\u{e721}", "Suggest while I type"),
                Opt::Keys => ("\u{e765}", "Keyboard shortcuts"),
            };
            let x = if icon.is_empty() { 14 } else { 48 };
            c.text(icon, Rc { x: r.x + self.px(8), w: self.px(32), ..r }, f.icon, dim, Align::Center);
            c.text(label, Rc { x: r.x + self.px(x), w: r.w - self.px(x + 60), ..r }, f.text, TEXT, Align::Left);
            let end = Rc { x: r.x + r.w - self.px(34), w: self.px(24), ..r };
            match o {
                Opt::More(g) => {
                    c.text("\u{e76c}", end, f.icon_small, dim, Align::Center);
                    c.text(&self.chosen(g), Rc { x: r.x + self.px(130), w: r.w - self.px(130 + 38), ..r }, f.small, if g == Group::Sleep && self.nap > 0 { self.look.accent } else { dim }, Align::Right);
                }
                Opt::Nap(i) if i == self.nap => c.text("\u{e73e}", end, f.icon, self.look.accent, Align::Center),
                Opt::Glass(how) if how == self.wants_glass.then_some(self.strength) => c.text("\u{e73e}", end, f.icon, self.look.accent, Align::Center),
                Opt::Cover if self.theme.is_none() => c.text("\u{e73e}", end, f.icon, self.look.accent, Align::Center),
                Opt::Swatches(line) => self.paint_swatches(c, line),
                Opt::Hue => self.paint_hues(c),
                Opt::Cover | Opt::Nap(_) | Opt::Glass(_) | Opt::SaveLists | Opt::LoadLists => {}
                Opt::Update => self.paint_renew(c, r),
                Opt::Even => self.paint_switch(c, r, self.even.load(Relaxed)),
                Opt::Smooth => self.paint_three(c, [(0, "Off"), (1, "3 s"), (2, "6 s")].map(|(i, s)| (Hit::Smooth(i), s, self.smooth == sound::SMOOTH[i]))),
                Opt::Light => self.paint_switch(c, r, self.light),
                Opt::Edge => self.paint_three(c, [(Edge::Left, "Left"), (Edge::Top, "Top"), (Edge::Right, "Right")].map(|(e, s)| (Hit::Dock(e), s, self.edge == e))),
                Opt::Style => self.paint_three(c, [(Much::Full, "Full"), (Much::Little, "Little"), (Much::Off, "Off")].map(|(l, s)| (Hit::Style(l), s, self.style == l))),
                Opt::Size => self.paint_three(c, [(0, "S"), (1, "M"), (2, "L")].map(|(i, s)| (Hit::Size(i), s, self.size == notch::SIZES[i]))),
                Opt::GlassNotch => self.paint_switch(c, r, self.glass_notch),
                Opt::Pin => self.paint_switch(c, r, self.pinned),
                Opt::Autostart => self.paint_switch(c, r, self.autostart),
                Opt::Suggest => self.paint_switch(c, r, self.suggests),
                Opt::Keys => self.paint_switch(c, r, self.wants_keys),
            }
        }
        let below = |o| self.option(o).y + self.option(o).h + self.px(6);
        match self.page {
            Page::Options(Some(Group::Sound)) => self.paint_notes(c, below(Opt::Smooth), &["Even volume raises quiet songs.", "Crossfade starts the next song", "while this one fades out."]),
            Page::Options(Some(Group::Color)) => self.paint_notes(c, below(Opt::Hue), &["Slide for any other color."]),
            Page::Options(Some(Group::General)) if self.light => self.paint_notes(c, below(Opt::More(Group::More)), &["Lightweight: no glass, still bars,", "and less of each song in memory."]),
            _ => {}
        }
        // What the keys do, under their switch.
        let keys = self.option(Opt::Keys);
        if keys.w > 0 && self.wants_keys {
            for (i, (key, does)) in KEYS_SAY.into_iter().enumerate() {
                let r = Rc { y: keys.y + keys.h + i as i32 * self.px(KEY_LINE), h: self.px(KEY_LINE), ..keys };
                c.text(does, Rc { x: r.x + self.px(48), w: r.w / 2, ..r }, f.small, dim, Align::Left);
                c.text(&format!("{}{key}", side::KEYS_WITH), Rc { w: r.w - self.px(12), ..r }, f.small, dim, Align::Right);
            }
        }
    }

    /// Smaller lines below the last option of a page, on this y.
    fn paint_notes(&self, c: &mut Canvas, y: i32, notes: &[&str]) {
        for (i, note) in notes.iter().enumerate() {
            c.text(note, Rc { y: y + i as i32 * self.px(KEY_LINE), ..self.rc(56, 0, WIDTH - 72, KEY_LINE) }, self.fonts.small, self.look.dim, Align::Left);
        }
    }

    fn paint_switch(&self, c: &mut Canvas, r: Rc, on: bool) {
        c.switch(r, self.dpi as f32 / 96.0, self.look.accent, on);
    }
}
