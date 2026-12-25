//! Keeping the playlists in a file of the user's choice, and getting them back from one.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog, IFileDialog, SIGDN_FILESYSPATH};

use super::*;

/// Nobody has this many playlists.
const LARGEST: u64 = 64 << 20;

/// Lets the user choose a file. None if they'd rather not.
fn choose(save: bool) -> Option<PathBuf> {
    unsafe {
        let d: IFileDialog = CoCreateInstance(if save { &FileSaveDialog } else { &FileOpenDialog }, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("SideTune playlists"), pszSpec: w!("*.json") }]).ok()?;
        d.SetDefaultExtension(w!("json")).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_FORCEFILESYSTEM).ok()?;
        d.SetTitle(if save { w!("Save your playlists and liked songs") } else { w!("Add playlists from a file") }).ok()?;
        if save {
            d.SetFileName(w!("SideTune playlists.json")).ok()?;
        }
        d.Show(None).ok()?;
        let name = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0.cast()));
        path
    }
}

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
        // On a thread of its own, so that the music and the panel go on.
        spawn(move || {
            let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let file = choose(save);
            if ready {
                unsafe { CoUninitialize() };
            }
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
