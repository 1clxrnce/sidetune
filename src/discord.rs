//! Shows the song on the user's Discord profile, if they want that. Discord's app on this PC
//! listens at a pipe for it; nothing goes over the internet from here.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::yt::{self, Song};

/// The number Discord knows SideTune by. It's made once at discord.com/developers, and isn't
/// secret. While it's empty, the option isn't there.
pub const APP: &str = "";

/// Discord takes only five changes in twenty seconds.
const REST: Duration = Duration::from_secs(4);
/// How long until it looks again whether Discord is open.
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Debug)]
struct Playing {
    title: String,
    artist: String,
    cover: String,
    /// When the song began and will end, in ms since 1970.
    from: u64,
    to: u64,
}

pub struct Discord {
    tell: Sender<Option<Playing>>,
    told: Option<Playing>,
}

impl Discord {
    pub fn new(app: String) -> Discord {
        let (tell, hear) = channel();
        // It ends, and with it what Discord shows, when `tell` is dropped.
        _ = std::thread::Builder::new().name("discord".into()).stack_size(256 * 1024).spawn(move || talk(&app, &hear));
        Discord { tell, told: None }
    }

    /// Says what plays now, if that's something new. None is nothing.
    pub fn show(&mut self, song: Option<(&Song, Duration, f32)>) {
        let now = song.map(|(s, at, secs)| {
            let from = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().saturating_sub(at)).as_millis() as u64;
            Playing { title: fit(&s.title), artist: fit(&s.artist), cover: Some(&s.thumb).filter(|t| yt::is_cover(t)).cloned().unwrap_or_default(), from, to: from + (secs * 1000.0) as u64 }
        });
        let same = match (&now, &self.told) {
            // (The clock of the song isn't exact.)
            (Some(a), Some(b)) => (&a.title, &a.artist, &a.cover) == (&b.title, &b.artist, &b.cover) && a.from.abs_diff(b.from) < 2500 && a.to.abs_diff(b.to) < 4000,
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            self.told.clone_from(&now);
            _ = self.tell.send(now);
        }
    }
}

/// Discord wants from 2 to 128 letters.
fn fit(text: &str) -> String {
    let mut s: String = text.chars().take(128).collect();
    while s.chars().count() < 2 {
        s.push('\u{2800}');
    }
    s
}

fn talk(app: &str, hear: &Receiver<Option<Playing>>) {
    let (mut pipe, mut again): (Option<File>, bool) = (None, false);
    let mut now = None;
    loop {
        now = match if again { hear.recv_timeout(AGAIN) } else { hear.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
            Ok(new) => new,
            Err(RecvTimeoutError::Timeout) => now,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // Several at once: only the last one counts.
        while let Ok(newer) = hear.try_recv() {
            now = newer;
        }
        if pipe.is_none() && now.is_none() {
            again = false;
            continue;
        }
        let done = pipe.take().map_or_else(|| open(app), Ok).and_then(|mut p| {
            say(&mut p, 1, &activity(now.as_ref()))?;
            Ok(p)
        });
        again = done.is_err();
        pipe = done.ok();
        std::thread::sleep(REST);
    }
}

/// Finds Discord and says hello.
fn open(app: &str) -> Result<File> {
    let mut last = Error::from(ErrorKind::NotFound);
    for i in 0..10 {
        match OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")) {
            Ok(mut p) => {
                say(&mut p, 0, &json!({ "v": 1, "client_id": app }))?;
                return Ok(p);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn activity(now: Option<&Playing>) -> Value {
    let what = now.map(|p| {
        let mut a = json!({
            // Listening to
            "type": 2,
            "details": p.title,
            "state": p.artist,
            "timestamps": { "start": p.from, "end": p.to },
        });
        if !p.cover.is_empty() {
            a["assets"] = json!({ "large_image": p.cover, "large_text": p.title });
        }
        a
    });
    json!({ "cmd": "SET_ACTIVITY", "nonce": "1", "args": { "pid": std::process::id(), "activity": what } })
}

/// Sends a message, and waits for the answer: what kind it is, how long, and then some JSON.
fn say(pipe: &mut File, kind: u32, what: &Value) -> Result<()> {
    let text = what.to_string();
    let mut all = [kind.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat();
    all.extend(text.as_bytes());
    pipe.write_all(&all)?;
    loop {
        let mut head = [0; 8];
        pipe.read_exact(&mut head)?;
        let [kind, long] = [0, 4].map(|i| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]));
        if long > 1 << 20 {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut text = vec![0; long as usize];
        pipe.read_exact(&mut text)?;
        match kind {
            1 => return Ok(()),
            // It asks whether anybody is there.
            3 => pipe.write_all(&[&4u32.to_le_bytes()[..], &long.to_le_bytes(), &text].concat())?,
            // It hangs up, perhaps because it doesn't know the app.
            2 => return Err(ErrorKind::ConnectionRefused.into()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_only_what_is_new() {
        let (tell, hear) = channel();
        let mut d = Discord { tell, told: None };
        let song = Song { title: "A".into(), artist: "Someone".into(), thumb: "https://lh3.googleusercontent.com/x=w60".into(), ..Song::default() };
        let at = Duration::from_secs;
        d.show(None);
        assert!(hear.try_recv().is_err());
        d.show(Some((&song, at(10), 200.0)));
        let first = hear.try_recv().unwrap().unwrap();
        assert_eq!((first.to - first.from, first.title.chars().count()), (200_000, 2));
        d.show(Some((&song, at(11), 200.0)));
        assert!(hear.try_recv().is_err());
        // Jumping to another place counts, and pausing.
        d.show(Some((&song, at(100), 200.0)));
        assert!(hear.try_recv().unwrap().is_some());
        d.show(None);
        assert!(hear.try_recv().unwrap().is_none());
        let a = activity(Some(&first));
        assert_eq!((&a["args"]["activity"]["type"], &a["args"]["activity"]["state"]), (&json!(2), &json!("Someone")));
        assert!(activity(None)["args"]["activity"].is_null());
    }
}
