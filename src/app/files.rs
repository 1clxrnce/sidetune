//! Keeping the playlists in a file of the user's choice, and getting them back from one.

use std::path::Path;

use super::*;

/// Nobody has this many playlists.
const LARGEST: u64 = 64 << 20;

fn bring(file: &Path) -> Option<Library> {
    if std::fs::metadata(file).ok()?.len() > LARGEST {
        return None;
    }
    library::from_backup(&std::fs::read(file).ok()?)
}

impl App {
    /// Asks where to, and answers with `Event::Kept`; or where from, with `Event::Brought`.
    pub(super) fn ask_file(&mut self, save: bool) {
        if save && self.library.is_empty() {
            return self.tell("There's nothing to save yet".into(), None);
        }
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        let text = if save { self.library.backup() } else { vec![] };
        side::choose_file(save, move |file| {
            post(hwnd, if save { Event::Kept(file.map(|f| library::write(&f, &text).is_ok())) } else { Event::Brought(file.map(|f| bring(&f))) });
        });
    }

    /// Shows how it went. The panel has left while the mouse was at the other window.
    fn come_back(&mut self, text: &str) {
        self.asking = false;
        self.hold(WELCOME);
        self.reveal();
        self.tell(text.into(), None);
    }

    pub(super) fn kept_file(&mut self, done: Option<bool>) {
        match done {
            Some(true) => self.come_back("Your playlists are saved"),
            Some(false) => self.come_back("Couldn't write the file\nTry another folder"),
            None => self.asking = false,
        }
    }

    pub(super) fn brought(&mut self, what: Option<Option<Library>>) {
        match what {
            Some(Some(new)) => {
                let (songs, lists) = self.library.merge(new);
                let lists = match lists {
                    0 => String::new(),
                    1 => " and 1 playlist".into(),
                    n => format!(" and {n} playlists"),
                };
                if songs == 0 && lists.is_empty() {
                    return self.come_back("You have all of these already");
                }
                self.keep();
                self.come_back(&format!("Added {}{lists}", count(songs)));
            }
            Some(None) => self.come_back("There are no playlists in this file\nChoose one that SideTune has saved"),
            None => self.asking = false,
        }
    }
}
