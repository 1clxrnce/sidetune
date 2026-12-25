//! What was playing when the app closed, so that it can go on from there. It's beside the
//! library, in `%APPDATA%\SideTune\last.json`, and nothing is lost if it's deleted.

use serde::{Deserialize, Serialize};

use crate::library::Side;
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

static FILE: Side = Side::new("last.json");

pub fn open() -> Session {
    let mut s: Session = FILE.read().unwrap_or_default();
    s.queue.mend();
    s.secs = s.secs.clamp(0.0, 1e6);
    s
}

/// Writes it in the background, or at once if the app closes.
pub fn save(queue: &Queue, secs: f64, at_once: bool) {
    FILE.write(&Now { queue, secs }, at_once);
}
