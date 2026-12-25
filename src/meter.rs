//! Listens to the song on its way to the speakers, so that the notch can move with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use rodio::{ChannelCount, SampleRate, Source};

/// How many pitches it tells apart.
pub const BANDS: usize = 5;
/// These, from low to high, in hertz.
const PITCHES: [f32; BANDS] = [75.0, 230.0, 700.0, 2100.0, 6000.0];
/// How many moments of sound are measured together: about 5 ms.
const BLOCK: u32 = 256;
/// How much of a sound is left one block later, once it has stopped.
const FADE: f32 = 0.94;

/// How loud each pitch is right now, and whether anybody wants to know.
#[derive(Default)]
pub struct Levels([AtomicU32; BANDS], AtomicBool);

impl Levels {
    pub fn now(&self) -> [f32; BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.0[i].load(Relaxed)))
    }

    /// Measuring takes a bit of work, so it only happens while the bars can be seen.
    pub fn want(&self, on: bool) {
        self.1.store(on, Relaxed);
    }

    fn set(&self, i: usize, loud: f32) {
        self.0[i].store(loud.to_bits(), Relaxed);
    }
}

/// Lets one pitch through (a state variable filter), and measures it.
#[derive(Clone, Copy, Default)]
struct Band {
    tune: [f32; 3],
    held: [f32; 2],
    sum: f32,
    loud: f32,
}

impl Band {
    /// How wide it is. Lower is wider.
    const NARROW: f32 = 1.1;

    fn tune(&mut self, pitch: f32, rate: f32) {
        let g = (std::f32::consts::PI * (pitch / rate).min(0.45)).tan();
        let a = 1.0 / (1.0 + g * (g + 1.0 / Self::NARROW));
        self.tune = [a, g * a, g * g * a];
    }

    fn hear(&mut self, x: f32) {
        let ([a, b, c], [low, high]) = (self.tune, self.held);
        let v = x - high;
        let band = a * low + b * v;
        let rest = high + b * low + c * v;
        self.held = [2.0 * band - low, 2.0 * rest - high];
        self.sum += band * band;
    }

    /// The end of a block: how loud it is by now.
    fn measure(&mut self) -> f32 {
        self.loud = ((self.sum / BLOCK as f32).sqrt() / Self::NARROW).max(self.loud * FADE);
        self.sum = 0.0;
        // Silence would leave numbers so small that they slow the processor down.
        self.held = self.held.map(|h| if h.abs() < 1e-12 { 0.0 } else { h });
        self.loud
    }
}

/// A song that is measured while it plays.
pub struct Meter<S> {
    song: S,
    levels: Arc<Levels>,
    bands: [Band; BANDS],
    channels: u16,
    rate: u32,
    /// The channels of this moment added up, and how many there were.
    sum: f32,
    heard: u16,
    /// Moments in this block.
    count: u32,
    /// Somebody is looking. Asked once in each block.
    on: bool,
}

impl<S: Source> Meter<S> {
    pub fn new(song: S, levels: Arc<Levels>) -> Meter<S> {
        let mut m = Meter { song, levels, bands: Default::default(), channels: 1, rate: 0, sum: 0.0, heard: 0, count: 0, on: true };
        m.tune();
        m
    }

    fn tune(&mut self) {
        self.channels = self.song.channels().get();
        let rate = self.song.sample_rate().get();
        if std::mem::replace(&mut self.rate, rate) != rate {
            self.bands.iter_mut().zip(PITCHES).for_each(|(b, p)| b.tune(p, rate as f32));
        }
    }

    fn hear(&mut self, sample: f32) {
        self.sum += sample;
        self.heard += 1;
        if self.heard < self.channels {
            return;
        }
        let x = self.sum / f32::from(self.heard);
        (self.sum, self.heard) = (0.0, 0);
        if self.on {
            self.bands.iter_mut().for_each(|b| b.hear(x));
        }
        self.count += 1;
        if self.count == BLOCK {
            self.count = 0;
            if self.on {
                for (i, b) in self.bands.iter_mut().enumerate() {
                    self.levels.set(i, b.measure());
                }
            }
            self.on = self.levels.1.load(Relaxed);
            self.tune();
        }
    }
}

impl<S: Source> Iterator for Meter<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.song.next();
        match sample {
            Some(s) => self.hear(s),
            None => (0..BANDS).for_each(|i| self.levels.set(i, 0.0)),
        }
        sample
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.song.size_hint()
    }
}

impl<S: Source> Source for Meter<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.song.current_span_len()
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

    /// What it makes of a sound of one second.
    fn listen(sound: impl Fn(f32) -> f32) -> ([f32; BANDS], bool) {
        let rate = 44100;
        let samples: Vec<f32> = (0..rate).flat_map(|i| [sound(i as f32 / rate as f32); 2]).collect();
        let levels = Arc::new(Levels::default());
        levels.want(true);
        let mut m = Meter::new(SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(rate).unwrap(), samples.clone()), levels.clone());
        let same = samples.iter().all(|&s| m.next() == Some(s));
        let loud = levels.now();
        assert!(m.next().is_none() && levels.now() == [0.0; BANDS]);
        (loud, same)
    }

    #[test]
    fn tells_pitches_apart_and_leaves_the_sound_alone() {
        for (i, pitch) in PITCHES.into_iter().enumerate() {
            let (loud, same) = listen(|t| 0.5 * (std::f32::consts::TAU * pitch * t).sin());
            assert!(same);
            // (Half as high as a sound can be is 0.35 on average.)
            assert!((0.3..0.4).contains(&loud[i]), "{pitch} Hz: {loud:?}");
            for (k, other) in loud.into_iter().enumerate().filter(|(k, _)| *k != i) {
                assert!(other < loud[i] * 0.45, "{pitch} Hz is also in band {k}: {loud:?}");
            }
        }
        assert_eq!(listen(|_| 0.0), ([0.0; BANDS], true));
    }

    #[test]
    fn a_beat_fades() {
        // A knock in the first tenth of a second.
        let (loud, _) = listen(|t| if t < 0.1 { (std::f32::consts::TAU * 80.0 * t).sin() } else { 0.0 });
        assert!(loud[0] > 0.0 && loud[0] < 0.01, "{loud:?}");
    }
}
