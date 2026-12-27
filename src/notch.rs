//! The notch: what stays at the edge of the screen while the panel is away.
//!
//! Whatever can move about it is a number in a `Pose`. Every state has its pose, and springs
//! pull the numbers there from wherever they are, so nothing jumps, even when the state changes
//! halfway. The open panel is one more pose: the notch grows into it.

use std::time::Instant;

use crate::sys::HWND;

use crate::draw::{Canvas, Edge, Picture, Rc, WHITE, blend, in_rows, mix, pack, rgb};
use crate::glass::Shades;
use crate::meter::BANDS;

const BLACK: u32 = 0x0a0a0d;

/// How large it can be: small, medium and large.
pub const SIZES: [f32; 3] = [1.0, 1.25, 1.5];

/// What it shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shown {
    /// No song.
    Idle,
    /// A song that isn't playing.
    Still,
    Playing,
    /// The name of a song that just began, or what a key has done, and how wide that is.
    Name(i32),
    /// Only the words that are sung, as small as they can be: how wide and how high they are.
    Words(i32, i32),
    /// Only a thin line, whatever plays.
    Little,
    /// Nothing: it's beyond the edge of the screen.
    Gone,
}

/// The parts that can come and go, as places in `Pose::see`.
pub const COVER: usize = 0;
pub const BARS: usize = 1;
pub const LINE: usize = 2;
pub const NAME: usize = 3;
pub const PANEL: usize = 4;

/// Which of the first four the user wants to have on it.
pub type Parts = [bool; 4];
/// What the settings call them.
pub const PARTS: [&str; 4] = ["cover", "bars", "time", "title"];

/// The notch at one moment. Places are in pixels, from its middle on the edge of the screen.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Pose {
    /// Left, top, right and bottom. It runs on past the edge of the screen.
    pub body: [f32; 4],
    /// How round its corners are, and the curves beside it where it leaves the edge.
    pub round: f32,
    pub ear: f32,
    /// Left, top, size, and how round.
    pub cover: [f32; 4],
    /// The middle of the sound bars.
    pub bars: [f32; 2],
    /// The two ends of the line that shows how much has played.
    pub line: [f32; 4],
    /// The top left corner of the name.
    pub name: [f32; 2],
    /// How bright the line is where the song hasn't been yet, in percent.
    pub rest: f32,
    /// How much there is to see of each part, in percent.
    pub see: [f32; 5],
}

impl Pose {
    const NUMBERS: usize = 24;

    fn numbers(&mut self) -> impl Iterator<Item = &mut f32> {
        let Pose { body, round, ear, cover, bars, line, name, rest, see } = self;
        body.iter_mut().chain([round, ear]).chain(cover).chain(bars).chain(line).chain(name).chain([rest]).chain(see)
    }

    fn list(mut self) -> [f32; Self::NUMBERS] {
        let mut n = self.numbers();
        std::array::from_fn(|_| *n.next().unwrap())
    }

    /// The same, further to the right.
    pub fn moved(mut self, by: f32) -> Pose {
        let ([left, _, right, _], [cover, ..], [bars, _], [from, _, to, _], [name, _]) = (&mut self.body, &mut self.cover, &mut self.bars, &mut self.line, &mut self.name);
        for x in [left, right, cover, bars, from, to, name] {
            *x += by;
        }
        self
    }

    /// The same at the top of the screen, but it goes on further down, with everything that's in it.
    pub fn lowered(mut self, by: f32) -> Pose {
        let ([.., low], [_, cover, ..], [_, bars], [_, from, _, to], [_, name]) = (&mut self.body, &mut self.cover, &mut self.bars, &mut self.line, &mut self.name);
        for y in [low, cover, bars, from, to, name] {
            *y += by;
        }
        self
    }

    /// The whole of it on the screen, with room for what's around it. `shadow` says how large
    /// that is, if it has one.
    fn space(&self, edge: Edge, shadow: Option<f32>) -> Rc {
        let [l, t, r, b] = self.body;
        let room = shadow.map_or(0.0, |s| SHADOW * s).max(self.ear);
        let below = shadow.map_or(0.0, |s| room + DROP * s);
        let (l, t, r, b) = match edge {
            Edge::Top => (l - room, 0.0, r + room, b + below),
            Edge::Left => (0.0, t - room, r + below, b + room.max(below)),
            Edge::Right => (l - below, t - room, 0.0, b + room.max(below)),
        };
        let (x, y) = (l.floor() as i32, t.floor() as i32);
        Rc { x, y, w: (r.ceil() as i32 - x).max(1), h: (b.ceil() as i32 - y).max(1) }
    }
}

/// The pitch that each sound bar shows. The low ones are in the middle.
const BARS_SHOW: [usize; BANDS] = [3, 1, 0, 2, 4];
/// For each pitch, from low to high: how tall its bar is while it's as loud as usual, how tall at
/// most, and how fast it falls. Beside each other they make a small hill.
const HILL: [(f32, f32, f32); BANDS] = [(0.5, 1.0, 11.0), (0.42, 0.92, 13.0), (0.4, 0.9, 14.0), (0.32, 0.82, 17.0), (0.28, 0.74, 20.0)];

/// How wide a sound bar is, and the room between two.
fn bar(scale: f32) -> (f32, f32) {
    ((2.2 * scale).round().max(2.0), (1.8 * scale).round().max(2.0))
}

fn bars_wide(scale: f32) -> f32 {
    let (bar, gap) = bar(scale);
    BANDS as f32 * (bar + gap) - gap
}

/// The size of the cover, at rest and beside a name at the sides.
pub fn cover_sizes(scale: f32) -> [i32; 2] {
    [18.0, 32.0].map(|v| (v * scale).round() as i32)
}

/// How much room a name may take, and how high it is.
pub fn name_room(edge: Edge, scale: f32) -> (i32, i32) {
    let (w, h) = if edge == Edge::Top { (220.0, 18.0) } else { (170.0, 36.0) };
    ((w * scale).round() as i32, (h * scale).round() as i32)
}

/// How large a song's words are, compared with everything else on it.
pub const WORDS: f32 = 0.88;

/// How wide a line of them may be, and how high it is.
pub fn words_room(edge: Edge, scale: f32) -> (i32, i32) {
    let w = if edge == Edge::Top { 220.0 } else { 140.0 };
    ((w * scale).round() as i32, (16.0 * WORDS * scale).round() as i32)
}

/// Where everything is while the panel is away. With `swell` the mouse is on it.
pub fn pose(edge: Edge, scale: f32, shown: Shown, parts: Parts, swell: bool) -> Pose {
    let [has_cover, has_bars, has_line, _] = parts;
    // Without anything on it, only a small piece of it stays, to find it by.
    let bare = match shown {
        Shown::Idle | Shown::Still => !has_line,
        Shown::Playing => !(has_cover || has_bars || has_line),
        _ => false,
    };
    let shown = if bare { Shown::Little } else { shown };
    let px = |v: f32| (v * scale).round();
    let (bars, pad, gap) = (bars_wide(scale), px(7.0), px(9.0));
    let [small, large] = cover_sizes(scale).map(|v| v as f32);
    // (At the top it's a little smaller, because there it lies over what other programs have there.)
    let (thin, thick, still, full) = match edge {
        Edge::Top => (px(12.0), small + 2.0 * px(3.0), px(52.0), px(62.0)),
        _ => (px(14.0), small + 2.0 * px(5.0), px(60.0), px(76.0)),
    };
    let card = matches!(shown, Shown::Name(_)) && edge != Edge::Top;
    // What's before and after the line, or the name.
    let (before, after) = match shown {
        Shown::Name(_) if card => (if has_cover { px(10.0) + large + px(10.0) } else { px(14.0) }, if has_bars { px(14.0) + bars + px(12.0) } else { px(14.0) }),
        Shown::Name(_) => (if has_cover { pad + small + gap } else { px(14.0) }, if has_bars { px(12.0) + bars + gap } else { px(14.0) }),
        _ => (if has_cover { pad + small + gap } else { px(15.0) }, if has_bars { gap + bars.max(small) + gap } else { px(15.0) }),
    };
    // Half its length along the edge, and how far it comes out.
    let (mut half, mut deep) = match shown {
        Shown::Idle => (px(44.0), thin),
        Shown::Still => (still, thin),
        Shown::Little => (px(40.0), px(9.0)),
        Shown::Gone => (px(40.0), 0.0),
        Shown::Playing => {
            let slot = if edge == Edge::Top { bars } else { small };
            let long = match (has_cover, has_bars) {
                // (The line stays as long as it is with everything.)
                _ if has_line => 2.0 * full - (pad + small + gap + gap + bars.max(small) + gap) + before + after,
                (true, true) => pad + small + px(8.0) + slot + if edge == Edge::Top { gap } else { pad },
                (true, false) => pad + small + pad,
                _ => px(11.0) + slot + px(11.0),
            };
            ((long / 2.0).ceil(), if has_cover || has_bars { thick } else { thin })
        }
        Shown::Name(w) if card => (large / 2.0 + px(8.0), before + w as f32 + after),
        Shown::Name(w) => (((before + w as f32 + after) / 2.0).ceil(), thick),
        Shown::Words(w, h) if edge == Edge::Top => ((w as f32 / 2.0).ceil() + px(12.0), px(3.0) + h as f32 + px(4.0)),
        Shown::Words(w, h) => ((h as f32 / 2.0).ceil() + px(5.0), px(10.0) + w as f32 + px(11.0)),
    };
    if swell && shown != Shown::Gone {
        half += px(4.0);
        deep += px(2.0);
    }
    // From a place along the edge and one away from it to a place on the screen.
    let at = |along: f32, away: f32| match edge {
        Edge::Top => [along, away],
        Edge::Left => [away, along],
        Edge::Right => [-away, along],
    };
    let past = px(20.0);
    let body = match edge {
        Edge::Top => [-half, -past, half, deep],
        Edge::Left => [-past, -half, deep, half],
        Edge::Right => [-deep, -half, past, half],
    };
    let square = |size: f32, [x, y]: [f32; 2], round: f32| [(x - size / 2.0).round(), (y - size / 2.0).round(), size, round];
    let height = name_room(edge, scale).1 as f32;
    let mid = deep / 2.0;
    // Where the bars are if there are none, so that they don't cover the name.
    let beyond = |end: f32| end + px(12.0) + bars / 2.0;
    let (cover, bars_at, line, name) = match shown {
        Shown::Idle | Shown::Still | Shown::Little | Shown::Gone => {
            let end = match shown {
                Shown::Idle => px(16.0),
                Shown::Still => half - px(15.0),
                _ => half - px(9.0),
            };
            let cover = square(px(6.0), at(px(12.0) - half, mid), px(2.0));
            (cover, at(half - px(12.0), mid), [at(-end, mid), at(end, mid)], [cover[0], ((deep - height) / 2.0).round()])
        }
        Shown::Name(w) if card => {
            // The same from left to right at both sides of the screen.
            let left = if edge == Edge::Left { px(11.0) } else { px(9.0) - deep };
            let cover = [left, -(large / 2.0).round(), large, px(8.0)];
            let from = if has_cover { left + large + px(10.0) } else { left + px(4.0) };
            let end = if edge == Edge::Left { deep - px(12.0) } else { -px(12.0) };
            let bars_at = if has_bars { end - bars / 2.0 } else { beyond(from + w as f32) };
            (cover, [bars_at, 0.0], [at(-half / 2.0, mid), at(half / 2.0, mid)], [from, -(height / 2.0).round()])
        }
        Shown::Words(w, h) => {
            let (w, h) = (w as f32, h as f32);
            // They begin or end near the edge, which doesn't move when a line is longer.
            let name = match edge {
                Edge::Top => [-(w / 2.0).floor(), ((deep - h) / 2.0).round()],
                Edge::Left => [px(10.0), -(h / 2.0).round()],
                Edge::Right => [-px(10.0) - w, -(h / 2.0).round()],
            };
            (square(small, at(pad - half + small / 2.0, mid), px(5.0)), [beyond(name[0] + w), name[1] + h / 2.0], [at(-half / 2.0, mid), at(half / 2.0, mid)], name)
        }
        _ => {
            let cover = square(small, at(pad - half + small / 2.0, mid), px(5.0));
            let bars_at = match (edge, shown) {
                (Edge::Top, Shown::Name(w)) if !has_bars => [beyond(before - half + w as f32), mid],
                _ if !has_cover && !has_line && shown == Shown::Playing => at(0.0, mid),
                (Edge::Top, _) => at(half - gap - bars / 2.0, mid),
                _ => at(half - pad - small / 2.0, mid),
            };
            let line = [at(before - half, mid), at(half - after, mid)];
            let name = if edge == Edge::Top { [before - half, ((deep - height) / 2.0).round()] } else { [cover[0], cover[1]] };
            (cover, bars_at, line, name)
        }
    };
    let (round, ear) = match shown {
        Shown::Idle | Shown::Still => (px(8.0), px(6.0)),
        Shown::Little => (px(5.0), px(4.0)),
        Shown::Gone => (0.0, 0.0),
        _ if card => (px(15.0), px(8.0)),
        Shown::Words(..) => (px(10.0), px(6.0)),
        _ if deep < thick => (px(8.0), px(6.0)),
        _ => (px(13.0), px(7.0)),
    };
    let see = match shown {
        Shown::Gone => [false; 5],
        _ if bare => [false; 5],
        Shown::Idle | Shown::Still | Shown::Little => [false, false, true, false, false],
        Shown::Playing => [has_cover, has_bars, has_line, false, false],
        Shown::Name(_) => [has_cover, has_bars, false, true, false],
        Shown::Words(..) => [false, false, false, true, false],
    };
    let see = see.map(|v| if v { 100.0 } else { 0.0 });
    let rest = match shown {
        Shown::Idle => 36.0,
        Shown::Little => 27.0,
        _ => 19.0,
    };
    Pose { body, round, ear, cover, bars: bars_at, line: [line[0][0], line[0][1], line[1][0], line[1][1]], name, rest, see }
}

/// How something moves: how fast it goes, and how little it swings past the end (1 is not at
/// all).
#[derive(Clone, Copy)]
pub struct Spring(pub f32, pub f32);

/// For growing into the panel, shrinking back, and changing in between.
pub const GROW: Spring = Spring(21.0, 0.86);
pub const SHRINK: Spring = Spring(24.0, 0.999);
pub const CHANGE: Spring = Spring(17.0, 0.76);
/// From one line of the words to the next, which shouldn't catch the eye.
pub const CALM: Spring = Spring(13.0, 0.999);

impl Spring {
    /// What the distance and the speed become after `dt` seconds: how much of each of them goes
    /// into each. (This is exact, so it doesn't matter how often the screen redraws.)
    fn after(self, dt: f32) -> [[f32; 2]; 2] {
        let Spring(fast, damp) = self;
        let swing = fast * (1.0 - damp * damp).sqrt();
        let (sin, cos) = (swing * dt).sin_cos();
        let (left, sin) = ((-damp * fast * dt).exp(), sin / swing);
        [[left * (cos + damp * fast * sin), left * sin], [-left * fast * fast * sin, left * (cos - damp * fast * sin)]]
    }
}

/// A picture of text on black.
pub struct Label {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u32>,
}

/// The open panel, for while the notch grows into it: where it is, and how it looks (without
/// the cover, if that flies there from the notch).
pub struct Shot {
    pub at: (i32, i32),
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u32>,
    /// Its border.
    pub rim: u32,
    /// The display scaling, if Windows gives it a shadow. (That can be turned off.)
    pub shadow: Option<f32>,
    /// The cover flies between the notch and the panel.
    pub flies: bool,
}

/// What the notch looks like, apart from where things are.
pub struct Scene<'a> {
    pub edge: Edge,
    pub scale: f32,
    pub accent: u32,
    /// Its colours, if it's glass. Otherwise it's black.
    pub shades: Option<Shades>,
    /// How much of the song has played, if there is one.
    pub done: Option<f32>,
    /// The same cover in several sizes, the smallest first.
    pub covers: Vec<&'a Picture>,
}

pub struct Notch {
    window: HWND,
    pub at: Pose,
    speed: [f32; Pose::NUMBERS],
    /// When the last frame was, while something moves.
    time: Option<Instant>,
    /// How tall the sound bars are (up to 1), and when they last moved.
    tall: [f32; BANDS],
    heard: Option<Instant>,
    /// How loud each pitch usually is lately and how much that varies, both in decibels, and for
    /// how many seconds this has been known.
    usual: [f32; BANDS],
    varies: [f32; BANDS],
    known: f32,
    pub name: Option<Label>,
    pub panel: Option<Shot>,
    /// It's drawn here. Kept between frames.
    canvas: Option<Canvas>,
    /// Where its window is, from the middle of the notch.
    space: Rc,
}

impl Notch {
    pub fn new(window: HWND) -> Notch {
        Notch { window, at: Pose::default(), speed: [0.0; Pose::NUMBERS], time: None, tall: [0.0; BANDS], heard: None, usual: [0.0; BANDS], varies: [0.0; BANDS], known: 0.0, name: None, panel: None, canvas: None, space: Rc::default() }
    }

    /// Something is on its way.
    pub fn moving(&self) -> bool {
        self.time.is_some()
    }

    /// Goes there from now on.
    pub fn wake(&mut self) {
        self.time.get_or_insert_with(Instant::now);
    }

    /// Is there, without moving.
    pub fn jump(&mut self, to: Pose) {
        (self.at, self.speed, self.time) = (to, [0.0; Pose::NUMBERS], None);
    }

    /// The name is another one. It doesn't go there from the last one's place.
    pub fn rename(&mut self, name: Label, to: Pose) {
        (self.name, self.at.name, self.at.bars) = (Some(name), to.name, to.bars);
        // (These are the two in the list of numbers.)
        for i in [10, 11, 16, 17] {
            self.speed[i] = 0.0;
        }
    }

    /// The next frame on the way to a pose. True when it's there.
    pub fn go(&mut self, to: Pose, spring: Spring) -> bool {
        let now = Instant::now();
        // (At least a bit, so that the first frame isn't for nothing.)
        let dt = self.time.replace(now).map_or(0.0, |t| (now - t).as_secs_f32()).max(0.004);
        let [[a, b], [c, d]] = spring.after(dt);
        let mut there = true;
        for ((x, v), to) in self.at.numbers().zip(&mut self.speed).zip(to.list()) {
            let (far, fast) = (*x - to, *v);
            let left = a * far + b * fast;
            (*x, *v) = (to + left, c * far + d * fast);
            there &= left.abs() < 0.4 && v.abs() < 12.0;
        }
        if there {
            self.jump(to);
        }
        there
    }

    /// The sound bars follow the music. True when that can be seen.
    pub fn hear(&mut self, loud: [f32; BANDS]) -> bool {
        let dt = self.since();
        self.follow(loud, dt)
    }

    fn follow(&mut self, loud: [f32; BANDS], dt: f32) -> bool {
        let loud = loud.map(|v| v.max(3e-4).log10() * 20.0);
        // Down to nothing at -68 dB, where silence begins.
        let there = loud.map(|v| ((v + 68.0) / 10.0).clamp(0.0, 1.0));
        let silent = there == [0.0; BANDS];
        if silent {
            // What was usual doesn't count for long: the next song may be a quieter one.
            self.known = (self.known - 3.0 * dt).max(0.0);
        } else {
            if self.known == 0.0 {
                // As if this were a bit louder than usual, so that the bars jump up at first.
                (self.usual, self.varies) = (loud.map(|v| v - 3.0), [3.0; BANDS]);
            }
            self.known = (self.known + dt).min(3.0);
        }
        let mut moved = false;
        for (i, tall) in self.tall.iter_mut().enumerate() {
            let (loud, usual, varies, (rest, most, fall)) = (loud[i], &mut self.usual[i], &mut self.varies[i], HILL[i]);
            if !silent {
                let lately = if loud > *usual { 0.4f32 } else { 1.0 }.min(0.06 + self.known * 0.5);
                *usual += (loud - *usual) * (1.0 - (-dt / lately).exp());
                *varies += ((loud - *usual).abs() - *varies) * (1.0 - (-dt / (0.3 + self.known).min(2.5)).exp());
            }
            // Compared with what's usual, so that a beat shows in quiet songs and in loud ones.
            let more = ((loud - *usual) / (varies.max(1.2) * 1.4)).clamp(-1.0, 1.0);
            let to = (rest + more * if more > 0.0 { most - rest } else { rest * 0.9 }) * there[i];
            moved |= Self::near(tall, to, if to > *tall { 36.0 } else { fall } * dt);
        }
        moved
    }

    /// Without music: a small wave while the song loads.
    pub fn ripple(&mut self, time: f32) -> bool {
        let dt = self.since();
        self.known = 0.0;
        let mut moved = false;
        for (i, band) in BARS_SHOW.into_iter().enumerate() {
            let wave = (time * 7.0 - i as f32 * 0.9).sin().max(0.0);
            moved |= Self::near(&mut self.tall[band], wave * wave * 0.32, 14.0 * dt);
        }
        moved
    }

    /// The bars are down, without music.
    pub fn still(&mut self) {
        self.tall = [0.0; BANDS];
    }

    /// The bars stand still, as if in the middle of a song. For lightweight mode.
    pub fn pose_bars(&mut self) {
        self.tall = [0.62, 0.4, 0.78, 0.5, 0.3];
    }

    /// The time since the bars last moved. After a break they don't know the song any more.
    fn since(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self.heard.replace(now).map_or(9.0, |t| (now - t).as_secs_f32());
        if dt > 1.0 {
            self.known = 0.0;
        }
        dt.min(0.1)
    }

    fn near(tall: &mut f32, to: f32, by: f32) -> bool {
        let was = std::mem::replace(tall, *tall + (to - *tall) * (1.0 - (-by).exp()));
        (was - *tall).abs() > 0.004
    }

    /// Draws it, and hands it to its window. `middle` is its place on the screen. With `bars`
    /// only the sound bars have changed.
    pub fn draw(&mut self, middle: (i32, i32), scene: &Scene, bars: bool) {
        let space = self.at.space(scene.edge, self.shadow());
        let only = (bars && space == self.space).then(|| {
            let ([x, y], half) = (self.at.bars, bars_wide(scene.scale) / 2.0 + 1.0);
            let (x, y, size) = ((x - half).floor() as i32 - space.x, (y - half).floor() as i32 - space.y, (2.0 * half).ceil() as i32 + 1);
            Rc { x, y, w: size, h: size }.within(space.w, space.h)
        });
        if self.canvas.as_ref().is_none_or(|c| c.w < space.w || c.h < space.h || self.panel.is_none() && c.w * c.h > 4 * space.w * space.h) {
            // While it grows, with some room for the next frames.
            let more = if self.panel.is_some() { 5 } else { 4 };
            self.canvas = Canvas::on_screen(space.w * more / 4, space.h * more / 4).ok();
        }
        self.space = space;
        let Some(mut canvas) = self.canvas.take() else { return };
        self.paint(&mut canvas, only.unwrap_or(Rc { x: 0, y: 0, ..space }), scene);
        canvas.layer(self.window, Rc { x: middle.0 + space.x, y: middle.1 + space.y, ..space }, only);
        self.canvas = Some(canvas);
    }

    /// How large the shadow is that the panel brings with it.
    fn shadow(&self) -> Option<f32> {
        self.panel.as_ref().filter(|_| self.at.see[PANEL] > 0.0)?.shadow
    }

    fn paint(&self, canvas: &mut Canvas, area: Rc, scene: &Scene) {
        let (wide, from) = (canvas.w, (self.space.x, self.space.y));
        let view = View { at: self.at, tall: self.tall, name: self.name.as_ref(), panel: self.panel.as_ref() };
        let rows = &mut canvas.pixels()[(area.y * wide) as usize..((area.y + area.h) * wide) as usize];
        in_rows(rows, wide as usize, |first, pixels| {
            let (y, h) = (area.y + first as i32, (pixels.len() / wide as usize) as i32);
            view.paint(Pen { wide, from, area: Rc { y, h, ..area }, pixels }, scene);
        });
    }
}

/// What the notch shows right now.
struct View<'a> {
    at: Pose,
    tall: [f32; BANDS],
    name: Option<&'a Label>,
    panel: Option<&'a Shot>,
}

impl View<'_> {
    fn paint(&self, mut pen: Pen, scene: &Scene) {
        let (pose, scale) = (&self.at, scene.scale);
        // What leaves is gone early, and what comes appears late, so the two don't mix.
        let see = |part: usize| smooth(35.0, 100.0, pose.see[part]);
        let panel = self.panel.map(|p| (p, smooth(6.0, 72.0, pose.see[PANEL])));
        pen.body(pose, scene.edge, scale, scene.shades.as_ref(), panel);

        let line = see(LINE);
        if line > 0.0 {
            let ([x0, y0, x1, y1], thick) = (pose.line, (3.0 * scale).round());
            // On whole pixels, so that it isn't a blur.
            let snap = |v: f32, w: f32| if w.abs() < 0.5 { (v - thick / 2.0).round() + thick / 2.0 } else { v };
            let (x0, x1, y0, y1) = (snap(x0, x1 - x0), snap(x1, x1 - x0), snap(y0, y1 - y0), snap(y1, y1 - y0));
            pen.stroke([x0, y0, x1, y1], thick, WHITE, line * (pose.rest / 100.0 + if scene.shades.is_some() { 0.12 } else { 0.0 }));
            if let Some(done) = scene.done {
                pen.stroke([x0, y0, x0 + (x1 - x0) * done, y0 + (y1 - y0) * done], thick, scene.accent, line);
            }
        }
        let bars = see(BARS);
        if bars > 0.0 {
            let ((bar, gap), tallest) = (bar(scale), (15.0 * scale).round());
            let left = (pose.bars[0] - bars_wide(scale) / 2.0).round();
            for (i, band) in BARS_SHOW.into_iter().enumerate() {
                let (x, half) = (left + i as f32 * (bar + gap) + bar / 2.0, self.tall[band] * (tallest - bar) / 2.0);
                pen.stroke([x, pose.bars[1] - half, x, pose.bars[1] + half], bar, scene.accent, bars);
            }
        }
        if let Some(name) = self.name {
            // The bars uncover it on their way, so the two never mix.
            let end = pose.bars[0] - bars_wide(scale) / 2.0 - 3.0 * scale;
            pen.label(pose.name, name, see(NAME), |x| ((end - x) / (8.0 * scale)).clamp(0.0, 1.0));
        }
        let cover = see(COVER);
        if cover > 0.0 {
            let shade = panel.map_or(0.0, |p| p.1);
            pen.cover(pose.cover, &scene.covers, cover, shade);
        }
    }
}

/// How far the panel's shadow reaches, how far down it falls, and how dark it is: about as
/// Windows draws it.
const SHADOW: f32 = 34.0;
const DROP: f32 = 9.0;
const SHADE: f32 = 0.18;

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn cube(v: f32) -> f32 {
    v * v * v
}

/// The outline, seen from the edge of the screen.
struct Shape {
    middle: f32,
    half: f32,
    near: f32,
    far: f32,
    round: f32,
    near_round: f32,
    ear: f32,
}

impl Shape {
    fn new(pose: &Pose, edge: Edge) -> Shape {
        let [l, t, r, b] = pose.body;
        let (from, to, near, far) = match edge {
            Edge::Top => (l, r, t, b),
            Edge::Left => (t, b, l, r),
            Edge::Right => (t, b, -r, -l),
        };
        let half = (to - from) / 2.0;
        let round = pose.round.min(half).min((far - near) / 2.0).max(0.0);
        // While it's still at the edge nothing is round there. It gets round as it leaves, and
        // the curves beside it go before that.
        Shape { middle: (from + to) / 2.0, half, near, far, round, near_round: round.min(near.abs()), ear: pose.ear.min(-near * 0.6).max(0.0) }
    }

    /// How far a place is outside (negative inside): `along` the edge, and `away` from it.
    fn outside(&self, along: f32, away: f32) -> f32 {
        let side = (along - self.middle).abs() - self.half;
        let deep = (self.near - away).max(away - self.far);
        let round = if away - self.near < self.far - away { self.near_round } else { self.round };
        let (a, b) = (side + round, deep + round);
        let body = (if a > 0.0 && b > 0.0 { length(a, b) } else { a.max(b).max(0.0) }) + a.max(b).min(0.0) - round;
        if side > -2.0 && side < self.ear && away < self.ear { body.min(self.ear - length(side - self.ear, away - self.ear)) } else { body }
    }

    /// The part of a line of pixels (whose middle is at `y`) that's `deep_inside`, from the first
    /// to the one after the last.
    fn deep(&self, edge: Edge, y: f32) -> (i32, i32) {
        let (mut from, mut to) = (f32::MAX, f32::MIN);
        // Two rectangles: how far they go along the edge, and away from it.
        for (long, near, far) in [(self.half - self.round.max(0.0) - 2.0, self.near + 2.0, self.far - 2.0), (self.half - 2.0, self.near + self.near_round + 2.0, self.far - self.round - 2.0)] {
            let along = (self.middle - long, self.middle + long);
            let (x, down) = match edge {
                Edge::Top => (along, (near, far)),
                Edge::Left => ((near, far), along),
                Edge::Right => ((-far, -near), along),
            };
            if y > down.0 && y < down.1 && x.0 < x.1 {
                (from, to) = (from.min(x.0), to.max(x.1));
            }
        }
        if from < to { ((from - 0.5).floor() as i32 + 1, (to - 0.5).ceil() as i32) } else { (0, 0) }
    }

    /// Surely inside, and not at the rim.
    #[cfg(test)]
    fn deep_inside(&self, along: f32, away: f32) -> bool {
        let side = self.half - (along - self.middle).abs();
        side > self.round + 2.0 && away > self.near + 2.0 && away < self.far - 2.0 || side > 2.0 && away > self.near + self.near_round + 2.0 && away < self.far - self.round - 2.0
    }
}

/// Draws on some rows of the canvas. Its pixels know how solid they are, and are already darker by
/// that much, as Windows wants it.
struct Pen<'a> {
    /// They begin with the first row of the area.
    pixels: &'a mut [u32],
    wide: i32,
    /// The place of the first pixel, from the middle of the notch.
    from: (i32, i32),
    area: Rc,
}

impl Pen<'_> {
    /// Visits the pixels in the area that are near `r` (left, top, right, bottom), with their
    /// places.
    fn each(&mut self, r: [f32; 4], mut paint: impl FnMut(&mut u32, f32, f32)) {
        let (a, (x0, y0)) = (self.area, self.from);
        let across = (r[0].floor() as i32 - x0).max(a.x)..(r[2].ceil() as i32 - x0).min(a.x + a.w);
        for y in (r[1].floor() as i32 - y0).max(a.y)..(r[3].ceil() as i32 - y0).min(a.y + a.h) {
            let line = &mut self.pixels[((y - a.y) * self.wide) as usize..];
            for x in across.clone() {
                paint(&mut line[x as usize], (x + x0) as f32 + 0.5, (y + y0) as f32 + 0.5);
            }
        }
    }

    /// The same, for something of one colour that lies on the notch. `solid` says how much of
    /// it there is at a place.
    fn over(&mut self, r: [f32; 4], color: u32, solid: impl Fn(f32, f32) -> f32) {
        self.each(r, |p, x, y| lay(p, color, solid(x, y)));
    }

    /// The notch itself, with the panel in it (`seen` that much) and its shadow.
    fn body(&mut self, pose: &Pose, edge: Edge, scale: f32, shades: Option<&Shades>, panel: Option<(&Shot, f32)>) {
        let shape = Shape::new(pose, edge);
        let seen = panel.map_or(0.0, |p| p.1);
        let (reach, drop, shade) = panel.and_then(|p| p.0.shadow).map_or((1.0, 0.0, 0.0), |s| (SHADOW * s, DROP * s, SHADE * seen));
        // The panel comes up a little as it appears.
        let rise = ((1.0 - seen) * 14.0 * scale) as i32;
        let turn = |x: f32, y: f32| match edge {
            Edge::Top => (x, y),
            Edge::Left => (y, x),
            Edge::Right => (y, -x),
        };
        // Glass has its colours along the edge, one for each pixel.
        let (first, long) = (shape.middle - shape.half - shape.ear, 2.0 * shape.half);
        let glass: Vec<u32> = shades.map_or(vec![], |s| {
            let color = |i: usize| {
                let at = ((i as f32 + 0.5 - shape.ear) / long * s.len() as f32 - 0.5).clamp(0.0, s.len() as f32 - 1.0);
                let (a, b, t) = (s[at as usize], s[(at as usize + 1).min(s.len() - 1)], at.fract());
                pack(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
            };
            (0..(long + 2.0 * shape.ear).ceil() as usize + 1).map(color).collect()
        });
        let base = |x: f32, y: f32| if glass.is_empty() { BLACK } else { glass[((turn(x, y).0 - first).max(0.0) as usize).min(glass.len() - 1)] };
        // The panel's own border is left out: the outline draws it, and past the panel it would be
        // stretched to a bright strip.
        let line_wide = scale.ceil() as i32 + 1;
        let fill = |x: f32, y: f32| match panel {
            Some((shot, seen)) if seen > 0.0 => {
                let px = (x.floor() as i32 - shot.at.0).clamp(line_wide, shot.w - 1 - line_wide);
                let py = (y.floor() as i32 - shot.at.1 + rise).clamp(line_wide, shot.h - 1 - line_wide);
                blend(if seen < 1.0 { base(x, y) } else { BLACK }, shot.pixels[(py * shot.w + px) as usize], (seen * 256.0) as u32)
            }
            _ => base(x, y),
        };
        let rim = |p: &mut u32, x: f32, y: f32| {
            let (along, away) = turn(x, y);
            let out = shape.outside(along, away);
            let solid = (0.5 - out).clamp(0.0, 1.0);
            let shadow = if solid < 1.0 && shade > 0.0 {
                let (along, away) = turn(x, y - drop);
                shade * cube((1.0 - shape.outside(along, away).max(0.0) / reach).max(0.0))
            } else {
                0.0
            };
            if solid == 0.0 {
                *p = ((shadow * 255.0) as u32) << 24;
                return;
            }
            // A rim of light keeps it visible on dark windows. It fades towards the edge of the
            // screen, and becomes the panel's border.
            let rim = solid - (-0.5 - out).clamp(0.0, 1.0);
            let light = if shades.is_some() { 0.36 } else { 0.17 } * (away / shape.far).clamp(0.0, 1.0) * (1.0 - seen);
            let mut c = mix(fill(x, y), WHITE, rim * light);
            if let Some((shot, seen)) = panel {
                c = mix(c, shot.rim, rim * seen);
            }
            let all = solid + shadow * (1.0 - solid);
            *p = pack(rgb(c).map(|v| v * solid)) | ((all * 255.0).round() as u32) << 24;
        };
        // Most of it is far from the rim, where it's only copied.
        let (a, (x0, y0)) = (self.area, self.from);
        for (row, line) in self.pixels.chunks_mut(self.wide as usize).enumerate() {
            let y = (y0 + a.y + row as i32) as f32 + 0.5;
            let line = &mut line[a.x as usize..(a.x + a.w) as usize];
            let left = x0 + a.x;
            let (from, to) = shape.deep(edge, y);
            let (from, to) = ((from - left).clamp(0, a.w), (to - left).clamp(0, a.w));
            let middle = |i: i32| (left + i) as f32 + 0.5;
            for i in (0..from).chain(to.max(from)..a.w) {
                rim(&mut line[i as usize], middle(i), y);
            }
            let inside = line[from as usize..to.max(from) as usize].iter_mut().zip(from..);
            match panel {
                Some((shot, seen)) if seen > 0.0 => {
                    let at = (y.floor() as i32 - shot.at.1 + rise).clamp(line_wide, shot.h - 1 - line_wide);
                    let (shown, t) = (&shot.pixels[(at * shot.w) as usize..][..shot.w as usize], (seen * 256.0) as u32);
                    // (Glass changes only along the edge.)
                    let same = (edge != Edge::Top || glass.is_empty()).then(|| base(middle(from), y));
                    for (p, i) in inside {
                        let color = shown[(left + i - shot.at.0).clamp(line_wide, shot.w - 1 - line_wide) as usize];
                        *p = if t >= 256 { color } else { blend(same.unwrap_or_else(|| base(middle(i), y)), color, t) } | 0xff00_0000;
                    }
                }
                _ => inside.for_each(|(p, i)| *p = base(middle(i), y) | 0xff00_0000),
            }
        }
    }

    /// A line with round ends.
    fn stroke(&mut self, [x0, y0, x1, y1]: [f32; 4], thick: f32, color: u32, a: f32) {
        let (dx, dy, half) = (x1 - x0, y1 - y0, thick / 2.0);
        let long = (dx * dx + dy * dy).max(1e-6);
        self.over([x0.min(x1) - half - 1.0, y0.min(y1) - half - 1.0, x0.max(x1) + half + 1.0, y0.max(y1) + half + 1.0], color, |x, y| {
            let t = (((x - x0) * dx + (y - y0) * dy) / long).clamp(0.0, 1.0);
            a * (0.5 + half - length(x - x0 - dx * t, y - y0 - dy * t)).clamp(0.0, 1.0)
        });
    }

    /// Text is drawn on black, so its light only has to be added. `clear` says how much of it
    /// there is at a place.
    fn label(&mut self, at: [f32; 2], label: &Label, a: f32, clear: impl Fn(f32) -> f32) {
        if a <= 0.0 {
            return;
        }
        let (left, top) = (at[0].round(), at[1].round());
        self.each([left, top, left + label.w as f32, top + label.h as f32], |p, x, y| {
            let light = label.pixels[((y - top) as i32 * label.w + (x - left) as i32) as usize];
            if light & 0xff_ffff != 0 {
                let solid = (*p >> 24) as f32 / 255.0 * a * clear(x);
                let (under, light) = (rgb(*p), rgb(light));
                *p = pack(std::array::from_fn(|i| under[i] + light[i] * solid)) | *p & 0xff00_0000;
            }
        });
    }

    /// The album art, with the shadow it has on the panel (`shade` of it).
    fn cover(&mut self, [left, top, size, round]: [f32; 4], covers: &[&Picture], a: f32, shade: f32) {
        let half = size / 2.0;
        let round = round.min(half);
        let outside = |x: f32, y: f32| {
            let (dx, dy) = ((x - left - half).abs() - half + round, (y - top - half).abs() - half + round);
            // (Only its corners need a root.)
            (if dx > 0.0 && dy > 0.0 { length(dx, dy) } else { dx.max(dy).max(0.0) }) + dx.max(dy).min(0.0) - round
        };
        if shade > 0.0 {
            let (reach, drop) = (size * 0.135, size * 0.03);
            self.over([left - reach, top - reach, left + size + reach, top + size + reach + drop], 0, |x, y| {
                // (Not where the cover itself will be.)
                if a >= 1.0 && outside(x, y) < -1.0 {
                    return 0.0;
                }
                let d = outside(x, y - drop) / reach;
                if d < 1.0 { 0.45 * a * shade * cube(1.0 - d.max(0.0)) } else { 0.0 }
            });
        }
        // The smallest that's large enough.
        let Some(pic) = covers.iter().find(|p| p.size as f32 >= size - 0.5).or(covers.last()) else { return };
        let step = pic.size as f32 / size;
        self.each([left, top, left + size, top + size], |p, x, y| {
            let out = outside(x, y);
            let solid = a * (0.5 - out).clamp(0.0, 1.0);
            if solid > 0.0 {
                // A hint of an outline, for covers that are black themselves.
                let rim = (1.0 + out).clamp(0.0, 1.0) * 0.1 * (1.0 - shade);
                let color = pic.between((x - left) * step - 0.5, (y - top) * step - 0.5);
                lay(p, if rim > 0.0 { mix(color, WHITE, rim) } else { color }, solid);
            }
        });
    }
}

/// Lays a colour over a pixel, which stays as solid as it was.
fn lay(p: &mut u32, color: u32, a: f32) {
    if a > 0.0 {
        let solid = *p >> 24;
        let color = if solid == 255 { color } else { pack(rgb(color).map(|v| v * solid as f32 / 255.0)) };
        *p = blend(*p, color, (a * 256.0) as u32) | solid << 24;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [Edge; 3] = Edge::ALL;

    /// Every size at every display scaling.
    fn scales() -> Vec<f32> {
        [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0].into_iter().flat_map(|dpi| SIZES.map(|size| dpi * size)).collect()
    }

    /// Everything on it.
    const ALL: Parts = [true; 4];

    /// Everything it can show, with a short name and the longest, and the same for the words.
    fn all(edge: Edge, scale: f32) -> [Shown; 7] {
        let (w, h) = words_room(edge, scale);
        [Shown::Idle, Shown::Still, Shown::Playing, Shown::Name((30.0 * scale) as i32), Shown::Name(name_room(edge, scale).0), Shown::Words((21.0 * scale) as i32, h), Shown::Words(w, if edge == Edge::Top { h } else { 2 * h })]
    }

    /// Everything that can be on it or not.
    fn choices() -> impl Iterator<Item = Parts> {
        (0..16).map(|n| std::array::from_fn(|i| n >> i & 1 == 1))
    }

    /// The open panel: 300 by 430 pixels, 10 from the edge.
    fn open(edge: Edge, scale: f32) -> (Pose, Shot) {
        let (w, h, gap) = ((300.0 * scale) as i32, (430.0 * scale) as i32, (10.0 * scale) as i32);
        let (x, y) = match edge {
            Edge::Top => (-w / 2, gap),
            Edge::Left => (gap, -h / 2),
            Edge::Right => (-gap - w, -h / 2),
        };
        let (at, art) = (|v: i32| v as f32, (192.0 * scale).round());
        let mut pose = pose(edge, scale, Shown::Playing, ALL, false);
        pose.body = [at(x), at(y), at(x + w), at(y + h)];
        (pose.round, pose.ear) = ((8.0 * scale).round(), 0.0);
        pose.cover = [at(x) + (54.0 * scale).round(), at(y) + (64.0 * scale).round(), art, (14.0 * scale).round()];
        pose.see = [100.0, 0.0, 0.0, 0.0, 100.0];
        let pixels = (0..w * h).map(|i| pack([(i % w % 256) as f32, (i / w % 256) as f32, 90.0])).collect();
        (pose, Shot { at: (x, y), w, h, pixels, rim: 0x505060, shadow: (edge != Edge::Left).then_some(scale), flies: true })
    }

    #[test]
    fn everything_has_its_place() {
        for (edge, scale) in EDGES.into_iter().flat_map(|e| scales().into_iter().map(move |s| (e, s))) {
            for (parts, shown, swell) in choices().flat_map(|c| all(edge, scale).into_iter().flat_map(move |s| [(c, s, false), (c, s, true)])) {
                let p = pose(edge, scale, shown, parts, swell);
                let ([cx, cy, size, _], [bx, by], [x0, y0, x1, y1], [nx, ny]) = (p.cover, p.bars, p.line, p.name);
                let (wide, high, thick) = (bars_wide(scale) / 2.0, (15.0 * scale).round() / 2.0, (3.0 * scale).round() / 2.0);
                let name = match shown {
                    Shown::Name(w) => (w as f32, name_room(edge, scale).1 as f32),
                    Shown::Words(w, h) => (w as f32, h as f32),
                    _ => (0.0, 0.0),
                };
                let what = format!("{shown:?} at {edge:?}, {scale}, with {parts:?}, swollen: {swell}");
                // What isn't wanted isn't there, and with less on it, it's never larger.
                assert!((COVER..NAME).all(|i| parts[i] || p.see[i] == 0.0), "{what}");
                assert!((0..5).all(|i| p.see[i] == 0.0 || i == NAME || pose(edge, scale, shown, ALL, swell).see[i] > 0.0), "{what}");
                let large = |p: &Pose| [p.body[2] - p.body[0], p.body[3] - p.body[1]];
                let (now, full) = (large(&p), large(&pose(edge, scale, shown, ALL, swell)));
                assert!(now[0] <= full[0] + 1.0 && now[1] <= full[1] + 1.0, "{now:?} {full:?}: {what}");
                let empty = parts[..3] == [false; 3] || !parts[LINE] && matches!(shown, Shown::Idle | Shown::Still);
                let parts = [
                    (COVER, [cx, cy, cx + size, cy + size]),
                    (BARS, [bx - wide, by - high, bx + wide, by + high]),
                    (LINE, [x0 - thick, y0 - thick, x1 + thick, y1 + thick]),
                    (NAME, [nx, ny, nx + name.0, ny + name.1]),
                ];
                let parts: Vec<_> = parts.into_iter().filter(|(part, _)| p.see[*part] > 0.0).collect();
                assert!(!parts.is_empty() || empty, "{what}");
                // Inside, with some room around it, and not past the edge of the screen.
                let [mut l, mut t, mut r, b] = p.body;
                match edge {
                    Edge::Top => t = 0.0,
                    Edge::Left => l = 0.0,
                    Edge::Right => r = 0.0,
                }
                for (i, a) in &parts {
                    let room = (a[0] - l).min(a[1] - t).min(r - a[2]).min(b - a[3]);
                    assert!(room >= 3.0 * scale - 1.0, "part {i} has {room} pixels around it: {what}");
                    for (k, b) in parts.iter().filter(|(k, _)| k > i) {
                        assert!(a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1], "parts {i} and {k} touch: {what}");
                    }
                }
                if let Shown::Name(_) | Shown::Words(..) = shown {
                    let end = bx - wide - 3.0 * scale;
                    assert!(end - (nx + name.0) >= 8.0 * scale - 1.0, "the end of the name is dim: {what}");
                }
                // On whole pixels, or it would be a blur.
                assert!(p.body.iter().chain(&p.cover).chain(&p.name).all(|v| v.fract() == 0.0), "{what}: {p:?}");
            }
        }
    }

    #[test]
    fn another_name_begins_in_its_own_place() {
        let words = |w| pose(Edge::Right, 1.25, Shown::Words(w, 40), ALL, false);
        let mut n = Notch::new(HWND::default());
        n.jump(words(60));
        n.wake();
        // Halfway to a longer line, the next one is where it will be, and stays there.
        (0..3).for_each(|_| _ = n.go(words(150), CALM));
        n.rename(Label { w: 90, h: 40, pixels: vec![] }, words(90));
        for _ in 0..300 {
            assert_eq!((n.at.name, n.at.bars), (words(90).name, words(90).bars));
            n.go(words(90), CALM);
        }
        assert_eq!(n.at, words(90));
    }

    #[test]
    fn stays_whole_below_a_camera() {
        for (shown, scale) in all(Edge::Top, 1.25).map(|s| (s, 1.25)) {
            let (p, low) = (pose(Edge::Top, scale, shown, ALL, false), pose(Edge::Top, scale, shown, ALL, false).lowered(40.0));
            // It still begins at the edge, and everything in it is as far from its end as before.
            assert_eq!((low.body[1], low.body[3]), (p.body[1], p.body[3] + 40.0));
            assert!([low.cover[1] - p.cover[1], low.bars[1] - p.bars[1], low.line[1] - p.line[1], low.line[3] - p.line[3], low.name[1] - p.name[1]] == [40.0; 5]);
            assert!((low.body[0], low.body[2], low.see) == (p.body[0], p.body[2], p.see));
        }
    }

    #[test]
    fn springs_dont_mind_how_often_the_screen_redraws() {
        for spring in [GROW, SHRINK, CHANGE] {
            let go = |dt: f32, times: usize| (0..times).fold((1.0, 0.0), |(x, v): (f32, f32), _| {
                let [[a, b], [c, d]] = spring.after(dt);
                (a * x + b * v, c * x + d * v)
            });
            let (often, seldom) = (go(0.004, 25), go(0.05, 2));
            assert!((often.0 - seldom.0).abs() < 1e-3 && (often.1 - seldom.1).abs() < 1e-2, "{often:?} {seldom:?}");
            // It hardly swings past the end, and is there soon.
            assert!((1..200).all(|i| go(0.004, i).0 > -0.03) && go(0.4, 1).0.abs() < 0.01);
        }
    }

    #[test]
    fn gets_from_every_state_to_every_other() {
        for edge in EDGES {
            let states: Vec<Pose> = all(edge, 1.25).map(|s| pose(edge, 1.25, s, ALL, false)).into_iter().chain([open(edge, 1.25).0]).collect();
            for (from, to) in states.iter().flat_map(|a| states.iter().map(move |b| (a, b))) {
                let mut n = Notch::new(HWND::default());
                n.jump(*from);
                n.wake();
                assert!((0..300).any(|_| n.go(*to, CHANGE)) && n.at == *to && !n.moving());
            }
        }
    }

    #[test]
    fn bars_show_a_beat_in_quiet_songs_too() {
        for loud in [0.3, 0.01] {
            let mut n = Notch::new(HWND::default());
            let mut heights = |loud: f32, times: usize| {
                (0..times).for_each(|_| _ = n.follow([loud; BANDS], 0.03));
                n.tall[0]
            };
            // They jump up when the song begins, and don't stay there.
            assert!(heights(loud, 3) > 0.6);
            let calm = heights(loud, 40);
            assert!((0.4..0.6).contains(&calm), "{calm}");
            assert!(heights(loud * 4.0, 4) > 0.9);
            assert!(heights(loud, 12) < 0.4);
            assert!(heights(0.0, 40) < 0.01);
            // The next song may be a lot quieter, or louder.
            for next in [loud / 5.0, loud, loud * 3.0] {
                assert!(heights(next, 3) > 0.55);
                assert!((0.4..0.6).contains(&heights(next, 40)));
                heights(0.0, 40);
            }
        }
    }

    #[test]
    fn its_picture_is_what_windows_wants() {
        let cover = Picture { size: 40, pixels: vec![0xfff0e0; 1600] };
        for (edge, scale) in [(Edge::Left, 1.0), (Edge::Top, 1.25), (Edge::Right, 1.5)] {
            let shades = (edge != Edge::Top).then_some([[90.0, 40.0, 60.0]; 6]);
            let scene = Scene { edge, scale, accent: 0xffd040, shades, done: Some(0.4), covers: vec![&cover] };
            let mut n = Notch::new(HWND::default());
            let picture = |n: &mut Notch| {
                n.space = n.at.space(edge, n.shadow());
                let mut c = Canvas::on_screen(n.space.w, n.space.h).unwrap();
                n.paint(&mut c, Rc { x: 0, y: 0, ..n.space }, &scene);
                (n.space, c.pixels().to_vec())
            };
            n.tall = [1.0; BANDS];
            n.name = Some(Label { w: 60, h: name_room(edge, scale).1, pixels: vec![WHITE; 60 * name_room(edge, scale).1 as usize] });
            n.jump(pose(edge, scale, Shown::Name(60), ALL, false));
            let (to, shot) = open(edge, scale);
            let (at, wide, seen) = (shot.at, shot.w, shot.pixels.clone());
            n.panel = Some(shot);
            n.wake();
            let mut last = false;
            while !last {
                last = n.go(to, GROW);
                let (r, pixels) = picture(&mut n);
                // No colour is brighter than the pixel is solid, and nothing is past the edge.
                assert!(pixels.iter().all(|p| rgb(*p).iter().all(|v| *v <= (p >> 24) as f32 + 1.0)));
                assert!(match edge { Edge::Top => r.y >= 0, Edge::Left => r.x >= 0, Edge::Right => r.x + r.w <= 0 });
                // The middle of it is solid, also where a quicker way finds that out.
                let shape = Shape::new(&n.at, edge);
                for (i, p) in pixels.iter().enumerate() {
                    let (x, y) = ((r.x + i as i32 % r.w) as f32 + 0.5, (r.y + i as i32 / r.w) as f32 + 0.5);
                    let (along, away) = match edge { Edge::Top => (x, y), Edge::Left => (y, x), Edge::Right => (y, -x) };
                    let out = shape.outside(along, away);
                    assert!(!shape.deep_inside(along, away) || out < -1.4, "{along} {away} {out}");
                    let ((x, y), (from, to)) = match edge {
                        Edge::Top => ((along, away), shape.deep(edge, away)),
                        Edge::Left => ((away, along), shape.deep(edge, along)),
                        Edge::Right => ((-away, along), shape.deep(edge, along)),
                    };
                    assert_eq!(shape.deep_inside(along, away), (from..to).contains(&(x.floor() as i32)), "{x} {y} {from} {to}");
                    assert!(out > -0.6 || p >> 24 == 255);
                    assert!(out < 0.6 || edge != Edge::Left || *p == 0);
                }
            }
            // In the end it is the panel, up to the border.
            let (r, pixels) = picture(&mut n);
            for (x, y) in [(20, 20), (wide / 2, 30), (wide - 20, 400), (30, 410)] {
                let (px, py) = (at.0 + x - r.x, at.1 + y - r.y);
                assert_eq!(pixels[(py * r.w + px) as usize], seen[(y * wide + x) as usize] | 0xff00_0000);
            }
        }
    }
}
