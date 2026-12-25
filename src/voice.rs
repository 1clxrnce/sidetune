//! A song on its way to the speakers: as loud as the others, and fading in and out when songs
//! overlap.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use rodio::{ChannelCount, SampleRate, Source};

/// The most a quiet song is raised, in decibels.
const MOST: f32 = 8.0;
/// How loud a sample may get. Above this, speakers would crackle.
const CEILING: f32 = 0.97;
/// How far it looks ahead for loud moments, so that it can turn down smoothly before them.
const AHEAD_MS: u32 = 5;
/// How often it looks whether something should change, in moments of sound.
const BLOCK: u32 = 64;

/// How much louder or quieter a song should be played. `loud` says how much louder than usual
/// it is, in decibels. Loud ones are always turned down, as YouTube does.
fn gain(loud: f32, even: bool) -> f32 {
    let change = if even { (-loud).min(MOST) } else { (-loud).min(0.0) };
    10f32.powf(change / 20.0)
}

pub struct Voice<S> {
    song: S,
    loud: f32,
    /// The user wants quiet songs raised.
    even: Arc<AtomicBool>,
    /// Fade away in this many ms. 0 is not yet.
    leave: Arc<AtomicU32>,
    gain: f32,

    /// What was read ahead, as a ring.
    held: Vec<f32>,
    at: usize,
    /// Samples in the ring that are still to come once the song has ended.
    left: Option<usize>,
    /// Loud moments: how much is left of the sound now, where that's going and how fast, and for
    /// how long it stays there.
    cut: f32,
    aim: f32,
    step: f32,
    stay: usize,
    /// How much of the cut goes away with each sample.
    ease: f32,

    /// Samples until the next look.
    count: u32,
    /// How far it has faded in or out, from 0 to 1, and how much further with each sample.
    faded: f32,
    fade: f32,
    leaving: bool,
}

impl<S: Source> Voice<S> {
    /// It fades in for as long as `come` says.
    pub fn new(song: S, loud: f32, even: Arc<AtomicBool>, leave: Arc<AtomicU32>, come: Duration) -> Voice<S> {
        let channels = usize::from(song.channels().get());
        let each = (song.sample_rate().get() * u32::from(song.channels().get())) as f32;
        let long = ((song.sample_rate().get() * AHEAD_MS / 1000) as usize).max(1) * channels;
        let fade = if come.is_zero() { 0.0 } else { 1.0 / (come.as_secs_f32() * each) };
        Voice {
            gain: gain(loud, even.load(Relaxed)),
            song,
            loud,
            even,
            leave,
            held: vec![0.0; long],
            at: 0,
            left: None,
            cut: 1.0,
            aim: 1.0,
            step: 0.0,
            stay: 0,
            ease: 1.0 / (0.15 * each),
            count: 0,
            faded: if fade > 0.0 { 0.0 } else { 1.0 },
            fade,
            leaving: false,
        }
    }

    fn look(&mut self) {
        self.count = BLOCK * u32::from(self.song.channels().get());
        let to = gain(self.loud, self.even.load(Relaxed));
        // (Slowly, if it was changed in the middle of the song.)
        self.gain += (to - self.gain) * 0.02;
        let ms = self.leave.load(Relaxed);
        if ms > 0 && !self.leaving {
            self.leaving = true;
            self.fade = -1000.0 / (ms as f32 * (self.song.sample_rate().get() * u32::from(self.song.channels().get())) as f32);
        }
    }

    /// Takes in a sample, and gives back the one from `AHEAD_MS` ago, turned down if it has to be.
    fn hold(&mut self, new: f32) -> f32 {
        let long = self.held.len();
        if new.abs() > CEILING {
            let need = CEILING / new.abs();
            if need < self.aim {
                self.aim = need;
                self.step = self.step.max((self.cut - need) / (long - 1).max(1) as f32);
            }
            self.stay = long + 1;
        }
        if self.stay > 0 {
            self.stay -= 1;
            self.cut = if self.cut > self.aim { (self.cut - self.step).max(self.aim) } else { self.cut };
        } else {
            (self.aim, self.step) = (1.0, 0.0);
            self.cut += (1.0 - self.cut) * self.ease;
        }
        let old = std::mem::replace(&mut self.held[self.at], new);
        self.at = (self.at + 1) % long;
        old * self.cut
    }
}

impl<S: Source> Iterator for Voice<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.count == 0 {
            self.look();
        }
        self.count -= 1;
        let new = match self.left {
            None => self.song.next().map(|s| s * self.gain),
            Some(_) => None,
        };
        if new.is_none() {
            // The song is over, except for what's in the ring.
            let left = self.left.unwrap_or(self.held.len());
            self.left = Some(left.checked_sub(1)?);
        }
        let sample = self.hold(new.unwrap_or(0.0));
        if self.fade == 0.0 {
            return Some(sample);
        }
        self.faded += self.fade;
        if self.faded >= 1.0 {
            (self.faded, self.fade) = (1.0, 0.0);
        } else if self.faded <= 0.0 {
            self.left = Some(0);
            return None;
        }
        // Two songs that change places are together about as loud as one.
        Some(sample * self.faded * (2.0 - self.faded))
    }
}

impl<S: Source> Source for Voice<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.song.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.song.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.song.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    const RATE: usize = 44100;

    fn song(secs: f32, sound: impl Fn(f32) -> f32) -> SamplesBuffer {
        let samples: Vec<f32> = (0..(RATE as f32 * secs) as usize).flat_map(|i| [sound(i as f32 / RATE as f32); 2]).collect();
        SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(RATE as u32).unwrap(), samples)
    }

    fn play(s: SamplesBuffer, loud: f32, even: bool, come: f32) -> Vec<f32> {
        Voice::new(s, loud, Arc::new(even.into()), Arc::default(), Duration::from_secs_f32(come)).collect()
    }

    fn tone(t: f32) -> f32 {
        (std::f32::consts::TAU * 440.0 * t).sin()
    }

    fn peak(s: &[f32]) -> f32 {
        s.iter().fold(0.0, |a, b| a.max(b.abs()))
    }

    #[test]
    fn leaves_usual_songs_alone() {
        let s = song(0.5, |t| 0.5 * tone(t));
        let (was, now) = (s.clone().collect::<Vec<f32>>(), play(s, 0.0, true, 0.0));
        let late = now.len() - was.len();
        assert_eq!(late, RATE * AHEAD_MS as usize / 1000 * 2);
        assert!(now[late..] == was[..], "every sample, down to the last one");
    }

    #[test]
    fn evens_out() {
        let quiet = |even| peak(&play(song(0.3, |t| 0.2 * tone(t)), -6.0, even, 0.0));
        assert!((quiet(true) - 0.399).abs() < 0.002 && (quiet(false) - 0.2).abs() < 0.001, "{} {}", quiet(true), quiet(false));
        for even in [true, false] {
            let loud = peak(&play(song(0.3, |t| 0.8 * tone(t)), 6.0, even, 0.0));
            assert!((loud - 0.401).abs() < 0.002, "{loud}");
        }
        assert!((gain(-30.0, true) - gain(-MOST, true)).abs() < 1e-6);
    }

    /// A quiet song with knocks as loud as they can be, some of them close to each other.
    #[test]
    fn never_crackles() {
        let sound = |t: f32| {
            let knock = [0.2, 0.2031, 0.2049, 0.31, 0.5, 0.504, 0.75].iter().any(|k| (0.0..0.002).contains(&(t - k)));
            if knock { (std::f32::consts::TAU * 1800.0 * t).sin() * if t > 0.5 { 1.0 } else { 0.6 } } else { 0.1 * tone(t) }
        };
        let all = play(song(1.2, sound), -8.0, true, 0.0);
        assert!(peak(&all) <= CEILING + 1e-4, "{}", peak(&all));
        assert!(peak(&all) > 0.9);
        // Half a second later the song is as loud as it was before.
        let (before, after) = (peak(&all[RATE / 10..RATE / 4]), peak(&all[RATE * 2 + RATE * 3 / 10..]));
        assert!((after / before - 1.0).abs() < 0.08, "{before} {after}");
    }

    #[test]
    fn changes_places() {
        let come = play(song(2.0, |_| 0.5), 0.0, true, 1.0);
        let at = |s: &[f32], t: f32| s.get((t * RATE as f32) as usize * 2).copied();
        assert!(at(&come, 0.02).unwrap() < 0.03 && (at(&come, 0.5).unwrap() - 0.375).abs() < 0.01 && at(&come, 1.1) == Some(0.5));

        let leave = Arc::new(AtomicU32::new(0));
        let mut v = Voice::new(song(5.0, |_| 0.5), 0.0, Arc::default(), leave.clone(), Duration::ZERO);
        let first: Vec<f32> = v.by_ref().take(RATE * 2).collect();
        assert_eq!(at(&first, 0.9), Some(0.5));
        leave.store(1000, Relaxed);
        let rest: Vec<f32> = v.by_ref().collect();
        assert!((rest.len() as f32 / RATE as f32 / 2.0 - 1.0).abs() < 0.01 && v.next().is_none());
        assert!((at(&rest, 0.5).unwrap() - 0.375).abs() < 0.01 && *rest.last().unwrap() < 0.001);
        // (No step in it that could be heard.)
        assert!(rest.windows(4).all(|w| (w[0] - w[2]).abs() < 0.001));
    }
}
