//! The update button: looks now and then whether there's a newer version, offers it, and shows
//! how it's coming along.

use super::*;

use crate::update;

/// How long after the start it looks for the first time, then how often, and when it tries
/// again if there was no answer. In ms.
pub(super) const SOON: u32 = 15_000;
const DAILY: u32 = 24 * 60 * 60 * 1000;
const RETRY: u32 = 60 * 60 * 1000;

/// What's known about newer versions.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Renew {
    /// Nothing, or that there's none.
    Unknown,
    Asking,
    There(String),
    /// It's being downloaded: how much is there, in percent.
    Coming(String, u32),
}

impl App {
    /// There's something to update to.
    pub(super) fn renewable(&self) -> bool {
        matches!(self.renew, Renew::There(_) | Renew::Coming(..))
    }

    /// Looks for a newer version. If the user wants to know, there's always an answer.
    pub(super) fn ask_newer(&mut self, wanted: bool) {
        match self.renew {
            Renew::Asking | Renew::Coming(..) => return,
            Renew::Unknown => self.renew = Renew::Asking,
            Renew::There(_) => {}
        }
        let hwnd = self.hwnd.0 as isize;
        spawn(move || post(hwnd, Event::Newer(wanted, update::look())));
        self.redraw();
    }

    pub(super) fn newer_came(&mut self, wanted: bool, found: Result<Option<String>>) {
        unsafe { SetTimer(Some(self.hwnd), RENEW, if found.is_ok() { DAILY } else { RETRY }, None) };
        if matches!(self.renew, Renew::Coming(..)) {
            return;
        }
        match found {
            Ok(Some(version)) => {
                let new = Renew::There(version);
                if self.renew != new {
                    self.renew = new;
                    self.mentioned = false;
                }
                self.mention();
            }
            Ok(None) => {
                self.renew = Renew::Unknown;
                if wanted {
                    self.tell("You have the newest version".into(), None);
                }
            }
            Err(_) => {
                if self.renew == Renew::Asking {
                    self.renew = Renew::Unknown;
                }
                if wanted {
                    self.tell("Couldn't look for updates".into(), None);
                }
            }
        }
        self.redraw();
    }

    /// Says once that there's a newer version, when the panel is open and has nothing else to say.
    pub(super) fn mention(&mut self) {
        if let Renew::There(version) = &self.renew
            && self.open
            && !self.mentioned
            && self.toast.is_none()
            // (There the button is in sight.)
            && !self.on_options()
        {
            let text = format!("SideTune {version} is here");
            self.mentioned = true;
            self.tell(text, Some(Offer::Update));
        }
    }

    /// The button: gets the newer version, or looks if there's one.
    pub(super) fn update(&mut self) {
        let Renew::There(version) = self.renew.clone() else { return self.ask_newer(true) };
        self.mentioned = true;
        self.renew = Renew::Coming(version.clone(), 0);
        let hwnd = self.hwnd.0 as isize;
        spawn(move || {
            let done = update::get(&version, |much| post(hwnd, Event::Coming(much)));
            post(hwnd, Event::Renewed(done));
        });
        self.coming(0);
    }

    pub(super) fn coming(&mut self, much: u32) {
        if let Renew::Coming(_, now) = &mut self.renew {
            *now = much;
            if self.on_options() {
                self.redraw();
            } else if self.open {
                self.tell(format!("Updating… {much}%"), None);
            }
        }
    }

    /// The new version is in its place, or not. The app closes, and opens again as the new one.
    pub(super) fn renewed(&mut self, done: Result<()>) {
        if done.is_ok() {
            update::open_again(self.song().is_some() && !self.paused);
            return side::quit(self.hwnd);
        }
        if let Renew::Coming(version, _) = &self.renew {
            self.renew = Renew::There(version.clone());
        }
        match update::stuck() {
            Some(why) => self.tell(format!("Couldn't update\n{why}"), None),
            None => self.tell("Couldn't update\nYou can download it instead".into(), Some(Offer::Download)),
        }
    }

    /// The options are open, where the button is: the message about it isn't needed.
    pub(super) fn unmention(&mut self) {
        if self.renewable() && self.toast.as_ref().is_some_and(|t| matches!(t.offer, Some(Offer::Update)) || matches!(self.renew, Renew::Coming(..))) {
            self.toast = None;
        }
    }

    /// Its line in the options.
    pub(super) fn paint_renew(&self, c: &mut Canvas, r: Rc) {
        let (f, dim) = (&self.fonts, self.look.dim);
        let end = Rc { x: r.x + self.px(130), w: r.w - self.px(130 + 12), ..r };
        match &self.renew {
            Renew::There(_) => {
                let b = Rc { x: r.x + r.w - self.px(10 + 70), w: self.px(70), ..r.middle(self.px(28)) };
                c.round(b, b.h as f32 / 2.0, self.look.accent, 1.0);
                if matches!(self.hover, Hit::Choice(i) if self.options().get(i) == Some(&Opt::Update)) {
                    c.round(b, b.h as f32 / 2.0, WHITE, 0.14);
                }
                c.text("Update", b, f.bold, draw::INK, Align::Center);
            }
            Renew::Coming(_, much) => c.text(&format!("{much}%"), end, f.small, self.look.accent, Align::Right),
            Renew::Asking => c.text("Looking…", end, f.small, dim, Align::Right),
            Renew::Unknown => c.text(update::VERSION, end, f.small, dim, Align::Right),
        }
    }

    pub(super) fn renew_label(&self) -> String {
        match &self.renew {
            Renew::There(version) => format!("Version {version}"),
            Renew::Coming(..) => "Updating…".into(),
            _ => "Check for updates".into(),
        }
    }
}
