//! What was playing when the app closed, so that it can go on from there. It's beside the
//! library, in `%APPDATA%\SideTune\last.json`, and nothing is lost if it's deleted.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::library;
use crate::queue::Queue;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Session {
    pub queue: Queue,
    /// How far the song had played.
    pub secs: f64,
}

#[derive(Serialize)]
struct Now<'a> {
    queue: &'a Queue,
    secs: f64,
}

/// Goes up with every version, and which one is in the file.
static VERSION: AtomicU64 = AtomicU64::new(0);
static SAVED: Mutex<u64> = Mutex::new(0);

fn file() -> Option<PathBuf> {
    Some(library::file()?.with_file_name("last.json"))
}

pub fn open() -> Session {
    let read = || serde_json::from_slice(&std::fs::read(file()?).ok()?).ok();
    let mut s: Session = read().unwrap_or_default();
    s.queue.mend();
    s.secs = s.secs.clamp(0.0, 1e6);
    s
}

/// Writes it in the background, or at once if the app closes.
pub fn save(queue: &Queue, secs: f64, at_once: bool) {
    let (Some(file), Ok(text)) = (file(), serde_json::to_vec(&Now { queue, secs })) else { return };
    let version = VERSION.fetch_add(1, Ordering::Relaxed) + 1;
    let write = move || {
        let mut saved = SAVED.lock().unwrap();
        // A newer one may have been quicker.
        if version > *saved && library::patiently(|| library::write(&file, &text)).is_ok() {
            *saved = version;
        }
    };
    if at_once {
        write();
    } else {
        _ = std::thread::Builder::new().spawn(write);
    }
}
