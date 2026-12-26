//! The glass look: the panel takes its colours from whatever is behind it.
//!
//! A thread copies that part of the screen, blurs it and darkens it a little, and the panel
//! paints on top of the result like on any other background. So it's the same on every page,
//! and also while the notch grows. The pictures stay in memory, and only until the next one.
//!
//! The panel itself has to stay out of the copy. Windows can do that, but it then leaves it
//! out of screenshots too, so it's only asked to for the moment of copying. To do that rarely,
//! the thread looks at the screen around the panel, and copies again when something changed.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{BitBlt, GetDC, ReleaseDC, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};

use crate::draw::{Canvas, Look, Rc, WHITE, Wash, field, luma, mix, pack, rgb, rounded, seen, smooth, stronger};

/// How much of the screen around the panel is looked at, in pixels at 100% scaling.
const AROUND: f32 = 48.0;
/// The copy gets this much smaller.
const CELL: f32 = 4.0;
/// White text has to stay readable, so it never gets brighter than this.
const BRIGHTEST: f32 = 88.0;
/// How much of the glass's colour comes from the album while a song is on.
const STAIN: f32 = 0.78;

/// How much of what's behind it the glass lets through.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Strength {
    /// Shapes can be seen.
    Clear,
    /// Only soft colours.
    Medium,
    /// Hardly more than a tint, and milky.
    Frosted,
}

impl Strength {
    pub const ALL: [Strength; 3] = [Strength::Clear, Strength::Medium, Strength::Frosted];
    /// What they're called in the settings.
    pub const NAMES: [&str; 3] = ["clear", "medium", "frosted"];

    /// How far the copy is blurred, in cells; three times.
    fn blur(self) -> i32 {
        [1, 3, 6][self as usize]
    }
}

/// Why the panel asks.
#[derive(Clone, Copy, PartialEq)]
pub enum Why {
    /// It's about to open, or just got its glass.
    Fresh,
    /// It's open. Something behind it may have changed.
    Watch,
    /// It's on the move.
    Follow,
}

struct Ask {
    no: u64,
    why: Why,
    /// Where the panel is, or will be, and the screen it's on.
    spot: Rc,
    screen: Rc,
    scale: f32,
    how: Strength,
    /// The colours of the album that's playing.
    wash: Option<Wash>,
}

/// The album's colours in the glass, and how much of them there is.
struct Stain {
    wash: Wash,
    much: f32,
}

impl Stain {
    /// Goes a part of the way to other colours, or to none. True when it's there.
    fn toward(&mut self, to: Option<&Wash>, part: f32) -> bool {
        let much = to.map_or(0.0, |_| 1.0);
        // (Out of nothing, only the amount changes.)
        let far = to.map_or(0.0, |to| self.wash.toward(to, if self.much == 0.0 { 1.0 } else { part }));
        let far = if self.much == 0.0 { 0.0 } else { far };
        let there = far < 3.0 && (much - self.much).abs() < 0.02;
        self.much = if there { much } else { self.much + (much - self.much) * part };
        there
    }

    /// What's behind the panel, `c`, with them on it: a light place stays lighter than a dark one.
    fn on(&self, c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        let (wash, light) = (self.wash.at(x, y), 0.65 + 0.6 * luma(c) / 255.0);
        std::array::from_fn(|k| c[k] + (wash[k] * light - c[k]) * STAIN * self.much)
    }
}

/// What the panel looks like in front of what's behind it. The accent isn't filled in.
pub struct Sheet {
    pub spot: Rc,
    pub at: Instant,
    pub look: Look,
    /// Its brightest colour.
    pub bright: u32,
}

#[derive(Default)]
struct Done {
    no: u64,
    sheet: Option<Sheet>,
}

pub struct Glass {
    asks: Sender<Ask>,
    no: u64,
    done: Arc<(Mutex<Done>, Condvar)>,
}

impl Glass {
    /// `windows` stay out of the picture. `tell` hears about every answer, and whether things
    /// are changing.
    pub fn new(windows: [HWND; 2], tell: impl Fn(bool) + Send + 'static) -> Glass {
        let (asks, get) = channel();
        let done = Arc::<(Mutex<Done>, Condvar)>::default();
        let (windows, answer) = (windows.map(|w| w.0 as isize), done.clone());
        _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            Watcher { windows, out: false, ring: None, spot: Rc::default(), now: None, aim: None, fading: false, looks: 0, stain: Stain { wash: Wash::NONE, much: 0.0 } }.work(get, |no, sheet, lively| {
                let mut d = answer.0.lock().unwrap();
                d.no = no;
                if sheet.is_some() {
                    d.sheet = sheet;
                }
                drop(d);
                answer.1.notify_all();
                tell(lively);
            })
        });
        Glass { asks, no: 0, done }
    }

    pub fn ask(&mut self, why: Why, spot: Rc, screen: Rc, scale: f32, how: Strength, wash: Option<Wash>) {
        self.no += 1;
        _ = self.asks.send(Ask { no: self.no, why, spot, screen, scale, how, wash });
    }

    /// The newest answer, if nobody has taken it yet.
    pub fn take(&self) -> Option<Sheet> {
        self.done.0.lock().unwrap().sheet.take()
    }

    /// Waits until everything asked so far is answered.
    pub fn wait(&self, long: Duration) {
        let d = self.done.0.lock().unwrap();
        _ = self.done.1.wait_timeout_while(d, long, |d| d.no < self.no);
    }
}

/// A part of the screen, made smaller. Its first cell begins at `x`, `y`, seen from the panel.
#[derive(Clone)]
struct Map {
    x: i32,
    y: i32,
    cell: i32,
    cols: i32,
    rows: i32,
    cells: Vec<[f32; 3]>,
}

struct Watcher {
    windows: [isize; 2],
    /// The windows are left out of pictures of the screen right now.
    out: bool,
    /// What was around the panel, with the panel there.
    ring: Option<Vec<[f32; 3]>>,
    /// The place these are from: what the glass looks like, and what's behind it by now.
    spot: Rc,
    now: Option<Map>,
    aim: Option<Map>,
    /// Still on the way from one to the other.
    fading: bool,
    looks: u32,
    stain: Stain,
}

impl Watcher {
    fn work(mut self, asks: Receiver<Ask>, answer: impl Fn(u64, Option<Sheet>, bool)) {
        loop {
            let ask = if self.out {
                match asks.recv_timeout(Duration::from_millis(400)) {
                    Err(RecvTimeoutError::Timeout) => {
                        self.leave_out(false);
                        continue;
                    }
                    ask => ask.ok(),
                }
            } else {
                asks.recv().ok()
            };
            // Only the newest counts.
            let Some(ask) = ask.map(|a| asks.try_iter().last().unwrap_or(a)) else { break };
            let sheet = self.look(&ask);
            if ask.why != Why::Follow {
                self.leave_out(false);
            }
            answer(ask.no, sheet, self.fading);
        }
        self.leave_out(false);
    }

    /// Takes the windows out of pictures of the screen, or lets them back in. False if this
    /// Windows can't.
    fn leave_out(&mut self, out: bool) -> bool {
        if self.out != out {
            let how = if out { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
            let done = self.windows.iter().filter(|&&w| unsafe { SetWindowDisplayAffinity(HWND(w as _), how) }.is_ok()).count() == 2;
            self.out = out && done;
            if out && !done {
                self.windows.iter().for_each(|&w| _ = unsafe { SetWindowDisplayAffinity(HWND(w as _), WDA_NONE) });
                return false;
            }
            if out {
                // From the next frame on.
                unsafe { _ = DwmFlush() };
            }
        }
        true
    }

    /// A new background, if it should change.
    fn look(&mut self, ask: &Ask) -> Option<Sheet> {
        let area = ask.spot.grown((AROUND * ask.scale) as i32).overlap(ask.screen);
        let still = ask.why == Why::Watch && self.spot == ask.spot;
        if still && let (Some(now), Some(aim)) = (&mut self.now, &self.aim) {
            self.looks += 1;
            // Step by step, so that it doesn't jump.
            let stained = self.stain.toward(ask.wash.as_ref(), 0.3);
            if self.fading || !stained {
                self.fading = apart(&now.cells, &aim.cells) > 2.0;
                let part = if self.fading { 0.4 } else { 1.0 };
                for (c, aim) in now.cells.iter_mut().zip(&aim.cells) {
                    *c = std::array::from_fn(|i| c[i] + (aim[i] - c[i]) * part);
                }
            }
            self.fading |= !stained;
            let faded = self.now.as_ref().filter(|_| self.fading).map(|now| now.sheet(ask, &self.stain));
            if self.fading && !self.looks.is_multiple_of(4) {
                return faded;
            }
            let ring = around(&copy(area, ask.spot, ask.scale)?, ask.spot);
            let same = self.ring.as_ref().is_none_or(|old| apart(old, &ring) < 9.0);
            self.ring = Some(ring);
            // (Now and then it looks behind the panel anyway.)
            if same && (self.fading || !self.looks.is_multiple_of(8)) {
                return faded;
            }
            if self.leave_out(true) && let Some(mut map) = copy(area, ask.spot, ask.scale) {
                map.blur(ask.how.blur());
                self.fading |= self.now.as_ref().is_some_and(|now| apart(&now.cells, &map.cells) > 2.0);
                self.aim = Some(map);
            }
            return faded;
        }
        // It's somewhere else, or was away.
        if !self.leave_out(true) && ask.why != Why::Fresh {
            return None;
        }
        let mut map = copy(area, ask.spot, ask.scale)?;
        map.blur(ask.how.blur());
        self.stain.toward(ask.wash.as_ref(), 1.0);
        let sheet = map.sheet(ask, &self.stain);
        (self.spot, self.ring, self.fading) = (ask.spot, None, false);
        (self.now, self.aim) = (Some(map.clone()), Some(map));
        Some(sheet)
    }
}

/// The largest difference between two pictures.
fn apart(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter().zip(b).flat_map(|(a, b)| (0..3).map(|i| (a[i] - b[i]).abs())).fold(0.0, f32::max)
}

/// Copies a part of the screen.
fn screen(area: Rc) -> Option<Canvas> {
    let c = Canvas::on_screen(area.w, area.h).ok()?;
    unsafe {
        let from = GetDC(None);
        let done = BitBlt(c.dc, 0, 0, area.w, area.h, Some(from), area.x, area.y, SRCCOPY);
        ReleaseDC(None, from);
        done.ok()?;
    }
    Some(c)
}

fn copy(area: Rc, spot: Rc, scale: f32) -> Option<Map> {
    let cell = (CELL * scale).round().max(2.0) as i32;
    if area.w < cell || area.h < cell {
        return None;
    }
    let mut c = screen(area)?;
    Some(Map::new(c.pixels(), area, spot, cell))
}

/// The average colours around the panel, in large squares.
fn around(map: &Map, spot: Rc) -> Vec<[f32; 3]> {
    const SIDE: i32 = 8;
    let size = SIDE * map.cell;
    // (Its border is outside of it.)
    let panel = Rc { x: 0, y: 0, ..spot }.grown(4);
    let mut out = vec![];
    for row in 0..map.rows / SIDE {
        for col in 0..map.cols / SIDE {
            let r = Rc { x: map.x + col * size, y: map.y + row * size, w: size, h: size };
            if r.x < panel.x + panel.w && r.x + size > panel.x && r.y < panel.y + panel.h && r.y + size > panel.y {
                continue;
            }
            let mut sum = [0.0; 3];
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let c = map.at(col * SIDE + x, row * SIDE + y);
                    (0..3).for_each(|i| sum[i] += c[i]);
                }
            }
            out.push(sum.map(|s| s / (SIDE * SIDE) as f32));
        }
    }
    out
}

impl Map {
    fn new(pixels: &[u32], area: Rc, spot: Rc, cell: i32) -> Map {
        let (cols, rows) = (area.w / cell, area.h / cell);
        let mut cells = Vec::with_capacity((cols * rows) as usize);
        for row in 0..rows {
            for col in 0..cols {
                let mut sum = [0u32; 3];
                for y in 0..cell {
                    let from = ((row * cell + y) * area.w + col * cell) as usize;
                    for p in &pixels[from..from + cell as usize] {
                        (0..3).for_each(|i| sum[i] += p >> (16 - 8 * i) & 0xff);
                    }
                }
                cells.push(sum.map(|s| s as f32 / (cell * cell) as f32));
            }
        }
        Map { x: area.x - spot.x, y: area.y - spot.y, cell, cols, rows, cells }
    }

    fn at(&self, col: i32, row: i32) -> [f32; 3] {
        self.cells[(row.clamp(0, self.rows - 1) * self.cols + col.clamp(0, self.cols - 1)) as usize]
    }

    fn blur(&mut self, far: i32) {
        for _ in 0..3 {
            for (dx, dy) in [(1, 0), (0, 1)] {
                let mut out = Vec::with_capacity(self.cells.len());
                for row in 0..self.rows {
                    for col in 0..self.cols {
                        let mut sum = [0.0; 3];
                        for d in -far..=far {
                            let c = self.at(col + d * dx, row + d * dy);
                            (0..3).for_each(|i| sum[i] += c[i]);
                        }
                        out.push(sum.map(|s| s / (2 * far + 1) as f32));
                    }
                }
                self.cells = out;
            }
        }
    }

    fn sheet(&self, ask: &Ask, stain: &Stain) -> Sheet {
        let (look, bright) = self.look(ask.spot, ask.scale, ask.how, stain);
        Sheet { spot: ask.spot, at: Instant::now(), look, bright }
    }

    /// The panel's colours in front of this, and the brightest one behind its text.
    fn look(&self, spot: Rc, scale: f32, how: Strength, stain: &Stain) -> (Look, u32) {
        let (w, h) = (spot.w, spot.h);
        let part = |i: i32, from: i32, of: i32| (from as f32 + (i as f32 + 0.5) * self.cell as f32) / of as f32;
        let tinted: Vec<[f32; 3]> = self.cells.iter().zip(0..).map(|(&c, i)| tint(stain.on(c, part(i % self.cols, self.x, w), part(i / self.cols, self.y, h)), how)).collect();
        let at = |col: i32, row: i32| tinted[(row.clamp(0, self.rows - 1) * self.cols + col.clamp(0, self.cols - 1)) as usize];
        let place = |v: i32, from: i32| ((v - from) as f32 + 0.5) / self.cell as f32 - 0.5;
        let mut back = smooth(at, w, h, |x| place(x, self.x), |y| place(y, self.y));

        // Light falls on it from the top left, and catches its edge.
        let (rim, near) = (rounded(Rc { x: 0, y: 0, w, h }, 8.0 * scale), (9.0 * scale) as i32);
        for (i, p) in back.iter_mut().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let down = y as f32 / h as f32;
            let mut a = 0.07 * (1.0 - 0.8 * x as f32 / w as f32 - 1.1 * down).max(0.0);
            if x < near || y < near || x >= w - near || y >= h - near {
                a += (0.2 - 0.14 * down) * (1.0 + (rim(x, y) + 0.5) / scale).clamp(0.0, 1.0);
            }
            if a > 0.004 {
                *p = mix(*p, WHITE, a);
            }
        }

        let part = |r: Rc| {
            let (mut sum, mut n) = ([0.0; 3], 0.0);
            for y in (r.y..r.y + r.h).step_by(5) {
                for x in (r.x..r.x + r.w).step_by(5) {
                    let c = rgb(back[(y * w + x) as usize]);
                    (0..3).for_each(|i| sum[i] += c[i]);
                    n += 1.0;
                }
            }
            pack(sum.map(|s| s / n))
        };
        let all = part(Rc { x: 0, y: 0, w, h }.grown(-near));
        let bright = tinted.iter().copied().max_by(|a, b| seen(*a).total_cmp(&seen(*b))).map_or(0, pack);
        // (With the light on it.)
        let bright = mix(bright, WHITE, 0.06);
        let field = field(part(Rc { x: w / 25, y: h / 40, w: w * 2 / 3, h: h / 13 }));
        let card = mix(mix(all, 0x15151b, 0.35), WHITE, 0.1);
        (Look { accent: 0, field, card, dim: mix(mix(all, bright, 0.5), WHITE, 0.8), edge: mix(all, WHITE, 0.3), back }, bright)
    }
}

/// A colour seen through the glass: a bit stronger, and never too bright for white text.
fn tint(c: [f32; 3], how: Strength) -> [f32; 3] {
    let c = stronger(c, 1.35);
    let bright = seen(c).max(1.0);
    let scale = BRIGHTEST * (1.0 - (-bright / BRIGHTEST).exp()) / bright;
    let c: [f32; 3] = std::array::from_fn(|i| [6.0, 6.0, 8.0][i] + c[i] * scale);
    if how == Strength::Frosted { std::array::from_fn(|i| c[i] + ([48.0, 49.0, 56.0][i] - c[i]) * 0.4) } else { c }
}

// ---- the notch ----

/// The colours of a glass notch, from its left (or top) end to the other.
pub type Shades = [[f32; 3]; 6];

/// Before anything is known.
pub const DARK: Shades = [[10.0, 10.0, 13.0]; 6];

/// Takes them from the screen beside the notch. The notch is always there, so what's behind it
/// can't be seen without hiding it from screenshots; what's next to it looks much the same.
/// `along` says that the colours follow each other from left to right.
pub fn shades(area: Rc, along: bool, how: Strength) -> Option<Shades> {
    let mut c = screen(area)?;
    let pixels = c.pixels();
    let long = if along { area.w } else { area.h };
    let mut sums = [[0.0; 3]; 6];
    let mut n = [0.0f32; 6];
    for (i, p) in pixels.iter().enumerate() {
        let i = i as i32;
        let part = (if along { i % area.w } else { i / area.w } * 6 / long) as usize;
        let c = rgb(*p);
        (0..3).for_each(|k| sums[part][k] += c[k]);
        n[part] += 1.0;
    }
    let flat: Shades = std::array::from_fn(|i| sums[i].map(|s| s / n[i].max(1.0)));
    // Each with a bit of its neighbours, so that it stays calm.
    Some(std::array::from_fn(|i| {
        let (a, b) = (flat[i.saturating_sub(1)], flat[(i + 1).min(5)]);
        tint(std::array::from_fn(|k| (a[k] + 2.0 * flat[i][k] + b[k]) / 4.0), how)
    }))
}

/// Part of the way from one to the other. True when it's there.
pub fn fade(now: &mut Shades, to: &Shades) -> bool {
    let there = !differ(now, to, 1.5);
    for (c, to) in now.iter_mut().zip(to) {
        *c = if there { *to } else { std::array::from_fn(|i| c[i] + (to[i] - c[i]) * 0.3) };
    }
    there
}

/// They're further apart than that.
pub fn differ(a: &Shades, b: &Shades, far: f32) -> bool {
    apart(a, b) > far
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{Picture, contrast, hint, over};

    const PLAIN: Stain = Stain { wash: Wash::NONE, much: 0.0 };

    fn album(color: u32) -> Stain {
        Stain { wash: Wash::new(&Picture { size: 40, pixels: vec![color; 1600] }, 0.7), much: 1.0 }
    }

    const SPOT: Rc = Rc { x: 10, y: 100, w: 300, h: 430 };

    fn map(color: impl Fn(i32, i32) -> u32) -> Map {
        let area = SPOT.grown(48).overlap(Rc { x: 0, y: 0, w: 1920, h: 1080 });
        let pixels: Vec<u32> = (0..area.w * area.h).map(|i| color(area.x + i % area.w, area.y + i / area.w)).collect();
        Map::new(&pixels, area, SPOT, 4)
    }

    #[test]
    fn text_stays_readable_on_any_glass() {
        let screens: [&dyn Fn(i32, i32) -> u32; 9] = [&|_, _| 0xffffff, &|_, _| 0, &|_, _| 0xffff00, &|_, _| 0x00ff00, &|_, _| 0xff0000, &|_, _| 0x0000ff, &|_, _| 0x00ffff, &|x, _| if x < 160 { 0xffffff } else { 0 }, &|_, y| if y < 300 { 0x101010 } else { 0xffe0a0 }];
        let albums = [PLAIN, album(0xffffff), album(0xffff00), album(0xff0000), album(0x0000ff)];
        for (i, (screen, how)) in screens.iter().flat_map(|s| Strength::ALL.map(|h| (s, h))).enumerate() {
            let mut m = map(screen);
            m.blur(how.blur());
            for stain in &albums {
                let (look, bright) = m.look(SPOT, 1.0, how, stain);
                assert_eq!(look.back.len(), 300 * 430);
                // (Not the rim: there's no text on it.)
                for b in (0..40).flat_map(|x| (0..60).map(move |y| (12 + x * 7, 12 + y * 7))).map(|(x, y)| look.back[y * 300 + x]) {
                    assert!(contrast(b, WHITE) > 5.5, "white on {b:06x}, screen {i}");
                    assert!(contrast(b, look.dim) > 4.0, "dim {:06x} on {b:06x}, screen {i}", look.dim);
                    for accent in [0xff8a5c, 0xf7e7c9, 0xf1f1f5, 0x9cb8ff] {
                        assert!(contrast(b, over(accent, bright)) > 3.0, "accent {accent:06x} on {b:06x}, screen {i}");
                    }
                }
                assert!(contrast(look.field, hint(look.field)) > 4.5, "hint on {:06x}, screen {i}", look.field);
                assert!(contrast(look.card, hint(look.card)) > 4.5, "hint on the card {:06x}, screen {i}", look.card);
            }
        }
    }

    #[test]
    fn shows_what_is_behind_it() {
        // Blue at the left of the panel's middle, orange at the right.
        let mut m = map(|x, _| if x < 160 { 0x2040c0 } else { 0xd08030 });
        m.blur(3);
        let back = m.look(SPOT, 1.0, Strength::Medium, &PLAIN).0.back;
        let (left, right) = (rgb(back[200 * 300 + 40]), rgb(back[200 * 300 + 260]));
        assert!(left[2] > left[0] + 40.0 && right[0] > right[2] + 40.0, "{left:?} {right:?}");
    }

    #[test]
    fn takes_the_colours_of_the_album() {
        // On white, on black and on blue: a red album makes it red.
        for screen in [0xffffff, 0, 0x2040c0] {
            for how in Strength::ALL {
                let [r, g, b] = rgb(map(|_, _| screen).look(SPOT, 1.0, how, &album(0xc02818)).0.back[200 * 300 + 150]);
                assert!(r > g + 40.0 && r > b + 40.0, "{r} {g} {b} on {screen:06x}, {how:?}");
            }
        }
        // It gets there step by step, from one album to another and to none.
        let mut stain = PLAIN;
        for to in [Some(album(0xc02818).wash), Some(album(0x2030d0).wash), None] {
            let steps = (1..100).find(|_| stain.toward(to.as_ref(), 0.3)).unwrap();
            assert!((4..25).contains(&steps), "{steps}");
        }
        assert_eq!(stain.much, 0.0);
    }

    #[test]
    fn notices_changes_around_it_but_not_itself() {
        let ring = |c: &dyn Fn(i32, i32) -> u32| around(&map(c), SPOT);
        let calm = ring(&|_, _| 0x203040);
        assert!(calm.len() > 10);
        let itself = ring(&|x, y| if SPOT.grown(1).has(x, y) { 0xffffff } else { 0x203040 });
        assert_eq!(apart(&calm, &itself), 0.0);
        assert!(apart(&calm, &ring(&|_, y| if y < 90 { 0x808080 } else { 0x203040 })) > 9.0);
    }

    #[test]
    fn the_notch_stays_readable_and_calms_down() {
        for how in Strength::ALL {
            for c in [[255.0; 3], [255.0, 255.0, 0.0], [0.0, 255.0, 0.0], [0.0; 3], [255.0, 0.0, 200.0]] {
                let c = pack(tint(c, how));
                assert!(contrast(c, WHITE) > 5.5 && contrast(c, over(0xff8a5c, c)) > 3.0, "{c:06x} {how:?}");
            }
        }
        let (mut now, to) = (DARK, [[90.0, 60.0, 30.0]; 6]);
        let steps = (1..100).find(|_| fade(&mut now, &to)).unwrap();
        assert!(now == to && (5..25).contains(&steps), "{steps}");
        assert!(!differ(&now, &to, 0.0));
    }
}
