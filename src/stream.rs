//! A song in memory while it downloads (about 4 MB), and decoders that read from it.
//!
//! The song comes in pieces of about 7 seconds. Playback starts after the first, and a
//! seek starts a new decoder at the piece that holds the wanted moment, so neither waits
//! for the whole song.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rodio::{Decoder, Source};

use crate::yt;

/// Pieces fetched ahead of the one playing: about 5 minutes, so most songs whole, and
/// hour-long mixes a bit at a time.
const AHEAD: usize = 43;
/// Pieces already played that are kept, for skipping back.
const BEHIND: usize = 43;
/// The same in lightweight mode: a bit less than a minute and a few seconds.
const LESS: (usize, usize) = (8, 1);
/// How long to keep trying for a piece a decoder is waiting for.
const PATIENCE: Duration = Duration::from_secs(12);

/// Keeps less of each song in memory.
pub static LIGHT: AtomicBool = AtomicBool::new(false);

/// How many pieces to have ahead and behind.
fn reach() -> (usize, usize) {
    if LIGHT.load(Relaxed) { LESS } else { (AHEAD, BEHIND) }
}

pub struct Buf {
    state: Mutex<State>,
    changed: Condvar,
    /// When each piece starts, in seconds.
    starts: Vec<f64>,
    /// How long the song is.
    pub secs: f64,
    /// How much louder than usual it is, in decibels.
    pub loud_db: f32,
}

struct State {
    pieces: Vec<Option<Arc<[u8]>>>,
    /// The piece a decoder is at: fetched first, then those after it.
    want: usize,
    /// The newest decoder's number. Older ones end, so they can't pull `want` back to
    /// where they were or wait for a piece nobody fetches any more.
    reader: u64,
    failed: bool,
    cancelled: bool,
}

impl State {
    fn next(&self) -> Option<usize> {
        (self.want..self.pieces.len().min(self.want + reach().0)).find(|&i| self.pieces[i].is_none())
    }
}

impl Buf {
    /// Starts downloading a song. Goes on until it's all here, or `cancel`.
    pub fn open(id: &str) -> Result<Arc<Buf>> {
        let audio = yt::resolve(id)?;
        let (starts, links): (Vec<f64>, Vec<String>) = audio.pieces.into_iter().unzip();
        let buf = Arc::new(Buf {
            state: Mutex::new(State { pieces: vec![None; starts.len()], want: 0, reader: 0, failed: false, cancelled: false }),
            changed: Condvar::new(),
            starts,
            secs: audio.secs,
            loud_db: audio.loud_db,
        });
        let (b, id) = (buf.clone(), id.to_owned());
        std::thread::Builder::new().name("download".into()).stack_size(1024 * 1024).spawn(move || b.download(&id, links))?;
        Ok(buf)
    }

    fn download(&self, id: &str, mut links: Vec<String>) {
        let (mut fails, mut since) = (0u32, Instant::now());
        loop {
            let i = {
                let s = self.changed.wait_while(self.state.lock().unwrap(), |s| !s.cancelled && s.next().is_none() && s.pieces.contains(&None)).unwrap();
                match s.next() {
                    Some(i) if !s.cancelled => i,
                    _ => return,
                }
            };
            match yt::fetch(&links[i]) {
                Ok(bytes) => {
                    fails = 0;
                    let mut s = self.state.lock().unwrap();
                    s.pieces[i] = Some(without_id3(&bytes).into());
                    let old = s.want.saturating_sub(reach().1);
                    s.pieces[..old].fill(None);
                    self.changed.notify_all();
                }
                Err(e) => {
                    if fails == 0 {
                        since = Instant::now();
                    }
                    fails += 1;
                    let mut s = self.state.lock().unwrap();
                    // Only once a decoder needs this very piece: until then there's time.
                    if since.elapsed() >= PATIENCE && s.want == i {
                        s.failed = true;
                        self.changed.notify_all();
                        return;
                    }
                    // Wait a little, but stop at once if the song was skipped.
                    let wait = Duration::from_millis(300 * u64::from((fails * fails).min(12)));
                    drop(self.changed.wait_timeout_while(s, wait, |s| !s.cancelled).unwrap());
                    // Refused rather than unreachable: the links expired, so get fresh ones.
                    if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(_)))
                        && let Ok(fresh) = yt::resolve(id)
                        && fresh.pieces.len() == links.len()
                    {
                        links = fresh.pieces.into_iter().map(|p| p.1).collect();
                    }
                }
            }
        }
    }

    /// Stops the download and frees any decoder waiting on it.
    pub fn cancel(&self) {
        self.state.lock().unwrap().cancelled = true;
        self.changed.notify_all();
    }

    /// Whether the download gave up (the connection dropped for good).
    pub fn failed(&self) -> bool {
        self.state.lock().unwrap().failed
    }

    /// A piece, once it's here. None after the last one, or when the song was skipped or
    /// another decoder took over.
    fn piece(&self, i: usize, reader: u64) -> io::Result<Option<Arc<[u8]>>> {
        if i >= self.starts.len() {
            return Ok(None);
        }
        let mut s = self.state.lock().unwrap();
        if s.reader == reader {
            s.want = i;
            self.changed.notify_all();
        }
        s = self.changed.wait_while(s, |s| s.pieces[i].is_none() && !s.failed && !s.cancelled && s.reader == reader).unwrap();
        match &s.pieces[i] {
            _ if s.cancelled || s.reader != reader => Ok(None),
            Some(p) => Ok(Some(p.clone())),
            None => Err(io::Error::other("the download failed")),
        }
    }

    /// A decoder starting at `at`.
    pub fn source(self: &Arc<Buf>, at: Duration) -> Result<Box<dyn Source + Send>> {
        let first = self.starts.iter().rposition(|&s| s <= at.as_secs_f64()).unwrap_or(0);
        let skip = at.saturating_sub(Duration::from_secs_f64(self.starts[first]));
        let id = {
            let mut s = self.state.lock().unwrap();
            s.reader += 1;
            self.changed.notify_all();
            s.reader
        };
        let Some(piece) = self.piece(first, id)? else { bail!("skipped") };
        let reader = Reader { buf: self.clone(), id, i: first, piece, at: 0, read: 0 };
        let dec = Decoder::builder().with_data(reader).with_mime_type("audio/aac").with_hint("aac").with_seekable(false).build()?;
        Ok(if skip.is_zero() { Box::new(dec) } else { Box::new(dec.skip_duration(skip)) })
    }
}

/// Each piece begins with a timestamp tag (ID3) that isn't audio.
fn without_id3(b: &[u8]) -> &[u8] {
    match b {
        [b'I', b'D', b'3', _, _, _, a, c, d, e, ..] => {
            let long = [a, c, d, e].iter().fold(0usize, |n, &&x| n << 7 | usize::from(x & 0x7f));
            b.get(10 + long..).unwrap_or_default()
        }
        _ => b,
    }
}

/// Reads the pieces one after another, as if they were one file.
struct Reader {
    buf: Arc<Buf>,
    id: u64,
    i: usize,
    piece: Arc<[u8]>,
    at: usize,
    read: u64,
}

impl Read for Reader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at >= self.piece.len() {
            let Some(next) = self.buf.piece(self.i + 1, self.id)? else { return Ok(0) };
            self.i += 1;
            self.piece = next;
            self.at = 0;
        }
        let n = out.len().min(self.piece.len() - self.at);
        out[..n].copy_from_slice(&self.piece[self.at..self.at + n]);
        self.at += n;
        self.read += n as u64;
        Ok(n)
    }
}

/// The decoder asks for this, but only ever to learn where it is.
impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match to {
            SeekFrom::Current(0) => Ok(self.read),
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn rms(s: &[f32]) -> f32 {
        (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
    }

    /// A whole song decodes to its full length and isn't silent, and starts quickly.
    #[test]
    fn plays_a_whole_song() {
        let t = Instant::now();
        let buf = Buf::open("GnUW4AF1LZo").unwrap();
        let mut src = buf.source(Duration::ZERO).unwrap();
        let (rate, ch) = (src.sample_rate().get(), src.channels().get());
        let first = src.next().unwrap();
        let started = t.elapsed();
        let all: Vec<f32> = std::iter::once(first).chain(src).collect();
        let secs = all.len() as f32 / f32::from(ch) / rate as f32;
        println!("first sound after {started:?}; {secs:.1}s at {rate} Hz x{ch}; all of it after {:?}; loudness {:.3}", t.elapsed(), rms(&all));
        assert!((secs - 221.0).abs() < 3.0, "{secs}");
        assert!(rms(&all) > 0.01);
    }

    /// Jumping lands on the same audio that playing up to there would reach,
    /// and doesn't wait for the rest of the song.
    #[test]
    fn seeks_to_the_right_place() {
        let buf = Buf::open("dWEvz2tzRuk").unwrap();
        let t = Instant::now();
        let at = Duration::from_secs(187);
        let mut jumped = buf.source(at).unwrap();
        let per_sec = jumped.sample_rate().get() as usize * jumped.channels().get() as usize;
        let jumped: Vec<f32> = jumped.by_ref().take(per_sec).collect();
        let jump_time = t.elapsed();
        let straight: Vec<f32> = buf.source(Duration::ZERO).unwrap().skip(per_sec * 187 - per_sec / 5).take(per_sec * 7 / 5).collect();
        // Find the best alignment within 0.2 s either way.
        let probe = &jumped[per_sec / 4..per_sec / 4 + 8192];
        let (off, err) = (0..per_sec * 2 / 5)
            .step_by(2)
            .map(|o| (o, probe.iter().zip(&straight[per_sec / 4 + o..]).map(|(a, b)| (a - b).abs()).sum::<f32>() / 8192.0))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let ms = (off as f32 - per_sec as f32 / 5.0) / per_sec as f32 * 1000.0;
        println!("jump took {jump_time:?}; lands {ms:.1} ms off; difference {err:.5}; loudness {:.3}", rms(&jumped));
        assert!(rms(&jumped) > 0.005);
        assert!(err < 0.002, "not the same audio: {err}");
        assert!(ms.abs() < 100.0);
    }

    #[test]
    fn drops_the_tag_only() {
        assert_eq!(without_id3(b"ID3\x03\0\0\0\0\0\x02xxAUDIO"), b"AUDIO");
        assert_eq!(without_id3(b"\xff\xf1AUDIO"), b"\xff\xf1AUDIO");
        assert_eq!(without_id3(b"ID3\x03\0\0\x7f\0\0\x02x"), b"");
    }

    #[test]
    fn a_jump_retires_the_old_decoder() {
        let buf = Buf::open("dWEvz2tzRuk").unwrap();
        let mut old = buf.source(Duration::ZERO).unwrap();
        old.next();
        let new = buf.source(Duration::from_secs(150)).unwrap();
        let per_sec = 44100 * 2;
        let (old, new) = (old.count() / per_sec, new.take(per_sec * 20).count() / per_sec);
        println!("the old one ended after {old}s; the new one played {new}s");
        assert!(old < 15);
        assert_eq!(new, 20);
    }

    #[test]
    fn skipping_frees_a_waiting_decoder() {
        let buf = Buf::open("JCcUifiu3UU").unwrap();
        let mut src = buf.source(Duration::ZERO).unwrap();
        src.next();
        buf.cancel();
        let t = Instant::now();
        let left = src.count();
        println!("stopped in {:?} after {left} more samples", t.elapsed());
        assert!(t.elapsed() < Duration::from_secs(2));
    }
}
