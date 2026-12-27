//! The words of the song playing, in the place of its cover. If YouTube says when each line is
//! sung, they follow the song, and a click on a line goes there. The notch can show the line that's
//! sung too. They're only fetched while they're shown, and only the current song's are kept.

use super::*;

/// How long they stay where the user scrolled to.
const BROWSED: Duration = Duration::from_secs(4);
/// A line, and what's between two verses.
const TALL: i32 = 22;
const GAP: i32 = 9;
/// How far the words are from the panel's sides, and how much of them fades above and below.
const SIDE: i32 = 24;
const SOFT: i32 = 22;

/// How long the notch goes on after the last thing sung before a long break, and how short a break
/// has to be for it not to shrink meanwhile, in seconds.
const LINGER: f32 = 3.0;
const BREATH: f32 = 2.5;

/// What's known about the words of a song.
#[derive(Default)]
pub(super) struct Words {
    /// The song's id.
    of: String,
    state: State,
    verses: Vec<Verse>,
    /// How tall all of it is.
    tall: i32,
    timed: bool,
    /// The user has scrolled.
    browsed: Option<Instant>,
    /// The same for the notch, how wide it gets with them, and the edge and size that's for.
    cues: Vec<Cue>,
    wide: i32,
    cues_for: Option<(Edge, f32)>,
}

/// What the notch shows from some time on: nothing, or a line. (At the sides there's room for two.)
#[derive(Debug, PartialEq)]
struct Cue {
    at: f32,
    lines: Vec<String>,
}

/// The verses in parts that fit on the notch, with `rows` lines each. The longer a part is, the more
/// of the verse's time it gets.
fn cues<'a>(verses: impl Iterator<Item = (f32, &'a str)>, rows: usize, broken: impl Fn(&str) -> Vec<String>) -> Vec<Cue> {
    let verses: Vec<_> = verses.collect();
    let mut cues: Vec<Cue> = vec![];
    for (i, &(at, text)) in verses.iter().enumerate() {
        let left = verses.get(i + 1).map_or(f32::MAX, |v| v.0) - at;
        let long = |s: &str| s.chars().count() as f32;
        if !text.chars().any(char::is_alphanumeric) {
            // (Nobody sings.)
            if left > BREATH {
                cues.push(Cue { at, lines: vec![] });
            }
            continue;
        }
        let lines = broken(text);
        let all: f32 = lines.iter().map(|l| long(l)).sum();
        // Nobody needs longer for it, even if the next verse is far away.
        let lasts = left.min(1.0 + all * 0.11);
        let mut before = 0.0;
        for part in lines.chunks(rows) {
            cues.push(Cue { at: at + lasts * before / all.max(1.0), lines: part.to_vec() });
            before += part.iter().map(|l| long(l)).sum::<f32>();
        }
        if left > lasts + LINGER + BREATH {
            cues.push(Cue { at: at + lasts + LINGER, lines: vec![] });
        }
    }
    cues
}

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Coming,
    Here,
    /// There are none, or they didn't come.
    None,
    Failed,
}

/// What's sung in one go, broken into lines, and its place.
struct Verse {
    at: f32,
    text: String,
    lines: Vec<String>,
    y: i32,
    h: i32,
}

/// Breaks a text into lines that aren't wider than `room`.
fn broken(text: &str, room: i32, wide: impl Fn(&str) -> i32) -> Vec<String> {
    let (mut lines, mut line) = (vec![], String::new());
    for word in text.split_whitespace() {
        let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if wide(&longer) <= room {
            line = longer;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        // (Not every language has spaces.)
        for c in word.chars() {
            line.push(c);
            if wide(&line) > room && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::replace(&mut line, c.into()));
            }
        }
    }
    lines.push(line);
    lines
}

/// The same, but with lines that are about equally long, so that no word is left over alone.
fn evenly(text: &str, room: i32, wide: impl Fn(&str) -> i32) -> Vec<String> {
    let mut lines = broken(text, room, &wide);
    let (many, mut least, mut most) = (lines.len(), room / 2, room);
    while many > 1 && most - least > room / 32 + 1 {
        let middle = (least + most) / 2;
        let even = broken(text, middle, &wide);
        if even.len() > many {
            least = middle;
        } else {
            (lines, most) = (even, middle);
        }
    }
    lines
}

impl App {
    /// The words are where the cover would be.
    pub(super) fn on_words(&self) -> bool {
        self.wants_words && self.on_song()
    }

    pub(super) fn words_area(&self) -> Rc {
        self.rc(0, 58, WIDTH, 206)
    }

    /// The button on the player.
    pub(super) fn toggle_words(&mut self) {
        self.wants_words = !self.wants_words;
        if self.wants_words && self.words.state == State::Failed {
            self.words = Words::default();
        }
        self.roll(0.0, true);
        self.follow_words(true);
        self.save();
    }

    /// How far the user can scroll.
    pub(super) fn words_end(&self) -> f32 {
        // (The last verse can be in the middle too.)
        (self.words.tall - self.words_area().h).max(0) as f32
    }

    pub(super) fn words_scrolled(&mut self) {
        self.words.browsed = Some(Instant::now());
    }

    /// The notch shows what's sung.
    fn on_notch(&self) -> bool {
        self.sings && self.awake && !self.open && !self.hidden && !self.paused && self.style == Style::Full && self.song().is_some()
    }

    pub(super) fn set_sings(&mut self, on: bool) {
        self.sings = on;
        if on && self.words.state == State::Failed {
            self.words = Words::default();
        }
        self.follow_words(false);
    }

    /// Gets the words if they're missing, and shows what's sung now: in the middle of the panel, or
    /// on the notch.
    pub(super) fn follow_words(&mut self, now: bool) {
        unsafe { _ = KillTimer(Some(self.hwnd), WORDS) };
        let (panel, notch) = (self.on_words() && self.open, self.on_notch());
        if !panel && !notch {
            // (If it's only paused, the notch goes on with the same line.)
            if !self.paused {
                self.singing = None;
            }
            return;
        }
        let id = self.song().map_or(String::new(), |s| s.id.clone());
        if self.words.of != id {
            self.words = Words { of: id.clone(), ..Words::default() };
            self.singing = None;
            if self.on_words() {
                self.roll(0.0, true);
            }
            let hwnd = self.hwnd.0 as isize;
            spawn(move || {
                let words = yt::lyrics(&id);
                post(hwnd, Event::Words(id, words));
            });
        }
        let at = self.now_at();
        if notch {
            self.sing(at);
        }
        if !self.words.timed {
            return;
        }
        if panel && self.words.browsed.is_none_or(|t| t.elapsed() > BROWSED) {
            self.words.browsed = None;
            let to = self.sung(at).map_or(0.0, |i| {
                let v = &self.words.verses[i];
                (v.y + v.h / 2 - self.words_area().h * 45 / 100) as f32
            });
            if to.clamp(0.0, self.scroll_end()).round() != self.scroll_to || now {
                self.roll(to, now);
            }
        }
        // When the next one begins. (The ticks in between keep this right.)
        let next = if panel { self.words.verses.iter().map(|v| v.at).find(|&v| v > at) } else { self.words.cues.iter().map(|c| c.at).find(|&c| c > at) };
        if let Some(next) = next.filter(|_| !self.paused && !self.loading) {
            unsafe { SetTimer(Some(self.hwnd), WORDS, ((next - at) * 1000.0).clamp(15.0, 5000.0) as u32, None) };
        }
    }

    /// Has the notch show what's sung at this time, or shrink if that's nothing.
    fn sing(&mut self, at: f32) {
        // The name of a new song goes first, and what a key has done.
        if self.telling || self.fresh {
            self.singing = None;
            return;
        }
        self.lay_cues();
        let now = self.words.cues.iter().rposition(|c| c.at <= at + 0.02).filter(|&i| !self.words.cues[i].lines.is_empty());
        if now == self.singing {
            return;
        }
        if let Some(label) = now.and_then(|i| self.sung_label(&self.words.cues[i].lines, self.words.wide)) {
            self.notch.name = Some(label);
            // The new line appears softly, unless there should be little to draw.
            if !self.light {
                self.notch.at.see[crate::notch::NAME] = 40.0;
            }
        }
        self.singing = now;
        self.nudge();
    }

    /// Breaks the verses for the notch, which stays as wide as the longest line needs.
    fn lay_cues(&mut self) {
        let what = (self.edge, self.scale());
        if !self.words.timed || self.words.cues_for == Some(what) {
            return;
        }
        let Ok(c) = Canvas::on_screen(4, 4) else { return };
        let (room, font) = (crate::notch::words_room(what.0, what.1), self.notch_fonts.bold);
        let wide = |t: &str| c.width(t, font) + 1;
        let verses = self.words.verses.iter().map(|v| (v.at, v.text.as_str()));
        let cues = cues(verses, if self.edge == Edge::Top { 1 } else { 2 }, |t| evenly(t, room, wide));
        self.words.wide = cues.iter().flat_map(|c| &c.lines).map(|l| wide(l)).max().unwrap_or(0).min(room);
        (self.words.cues, self.words.cues_for) = (cues, Some(what));
        self.singing = None;
    }

    /// Where the song is at this moment, in seconds.
    fn now_at(&self) -> f32 {
        let live = self.player.as_ref().map(|p| p.get_pos()).filter(|p| !p.is_zero() && !self.loading);
        live.map_or(self.pos, |p| self.base + p).as_secs_f32()
    }

    /// The verse that's sung at this time.
    fn sung(&self, at: f32) -> Option<usize> {
        self.words.verses.iter().rposition(|v| v.at <= at + 0.02).filter(|_| self.words.timed)
    }

    pub(super) fn words_came(&mut self, id: String, words: Result<Option<yt::Lyrics>>) {
        if self.words.of != id {
            return;
        }
        self.words.state = match words {
            Ok(Some(l)) => {
                self.words.timed = l.timed;
                self.words.verses = l.lines.into_iter().map(|(at, text)| Verse { at, text, lines: vec![], y: 0, h: 0 }).collect();
                State::Here
            }
            Ok(None) => State::None,
            Err(_) => State::Failed,
        };
        self.lay_words();
        self.follow_words(true);
        self.redraw();
    }

    /// Breaks the verses into lines, for the size of the panel's text.
    pub(super) fn lay_words(&mut self) {
        let Ok(c) = Canvas::on_screen(4, 4) else { return };
        let (room, tall, gap) = (self.px(WIDTH - 2 * SIDE), self.px(TALL), self.px(GAP));
        let mut y = self.px(SOFT);
        for v in &mut self.words.verses {
            v.lines = broken(&v.text, room, |t| c.width(t, self.fonts.title));
            (v.y, v.h) = (y, v.lines.len() as i32 * tall);
            y += v.h + gap;
        }
        self.words.tall = y + self.px(SOFT);
    }

    /// The verses on screen, with their places.
    fn verses(&self) -> impl Iterator<Item = (usize, &Verse, Rc)> {
        let area = self.words_area();
        let top = area.y - self.scroll.round() as i32;
        let place = move |v: &Verse| Rc { x: self.px(SIDE), y: top + v.y, w: self.px(WIDTH - 2 * SIDE), h: v.h };
        self.words.verses.iter().enumerate().map(move |(i, v)| (i, v, place(v))).filter(move |(_, _, r)| r.y + r.h > area.y && r.y < area.y + area.h)
    }

    /// The verse at this place, if it can be gone to.
    pub(super) fn verse_at(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.on_words() || !self.words.timed || !self.words_area().has(x, y) {
            return None;
        }
        self.verses().find(|(_, _, r)| r.has(x, y)).map(|(i, ..)| Hit::Verse(i))
    }

    pub(super) fn go_to_verse(&mut self, i: usize) {
        let Some(at) = self.words.verses.get(i).map(|v| v.at) else { return };
        self.words.browsed = None;
        self.seek(at);
        self.follow_words(false);
    }

    pub(super) fn paint_words(&self, c: &mut Canvas) {
        let area = self.words_area();
        let (title, more) = match self.words.state {
            State::Coming => {
                for (i, w) in [150, 190, 120, 170, 140].into_iter().enumerate() {
                    c.round(self.rc((WIDTH - w) / 2, 88 + i as i32 * 31, w, 12), self.px(6) as f32, WHITE, 0.09);
                }
                return;
            }
            State::None => ("No lyrics for this song", "YouTube Music doesn't have them"),
            State::Failed => ("The lyrics didn't come", "Click the microphone twice to try again"),
            State::Here => ("", ""),
        };
        if !title.is_empty() {
            c.text("\u{e720}", self.rc(0, 104, WIDTH, 40), self.fonts.icon_big, self.look.dim, Align::Center);
            c.text(title, self.rc(16, 158, WIDTH - 32, 24), self.fonts.title, TEXT, Align::Center);
            c.text(more, self.rc(16, 184, WIDTH - 32, 18), self.fonts.small, self.look.dim, Align::Center);
            return;
        }
        let now = self.sung(self.now_at());
        c.clip(Some(area));
        for (i, v, r) in self.verses() {
            let bright = !self.words.timed || now == Some(i) || self.hover == Hit::Verse(i);
            let color = if now == Some(i) { TEXT } else if bright { draw::mix(self.look.dim, TEXT, 0.7) } else { self.look.quiet() };
            for (n, line) in v.lines.iter().enumerate() {
                c.text(line, Rc { y: r.y + n as i32 * self.px(TALL), h: self.px(TALL), ..r }, self.fonts.title, color, Align::Center);
            }
        }
        // They come and go softly.
        let (h, soft) = (area.h, self.px(SOFT) as f32);
        c.veil(area, &self.look.back, |y| 1.0 - (y.min(h - 1 - y) as f32 / soft).clamp(0.0, 1.0));
        c.clip(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_word_is_left_over() {
        let wide = |t: &str| t.chars().count() as i32;
        assert_eq!(broken("one two six ten end", 16, wide), ["one two six ten", "end"]);
        assert_eq!(evenly("one two six ten end", 16, wide), ["one two six", "ten end"]);
        assert_eq!(evenly("one two", 16, wide), ["one two"]);
        assert_eq!(evenly("", 16, wide), broken("", 16, wide));
    }

    #[test]
    fn the_notch_gets_parts_that_fit() {
        let of = |verses: &[(f32, &'static str)], rows| cues(verses.iter().copied(), rows, |t| broken(t, 7, |t| t.chars().count() as i32));
        let cue = |at: f32, lines: &[&str]| Cue { at, lines: lines.iter().map(|l| l.to_string()).collect() };
        // Each part has its share of the time.
        assert_eq!(of(&[(10.0, "one two six ten"), (11.0, "end"), (12.0, "\u{266a}")], 1), [cue(10.0, &["one two"]), cue(10.5, &["six ten"]), cue(11.0, &["end"]), cue(12.0, &[])]);
        assert_eq!(of(&[(10.0, "one two six ten"), (11.0, "end"), (12.0, "end")], 2)[..2], [cue(10.0, &["one two", "six ten"]), cue(11.0, &["end"])]);
        // It doesn't shrink for a short break, but for a long one, also if nothing tells of that.
        assert_eq!(of(&[(1.0, "one"), (2.0, "\u{266a}"), (3.0, "two"), (30.0, "six")], 1).iter().map(|c| (c.at.round(), c.lines.len())).collect::<Vec<_>>(), [(1.0, 1), (3.0, 1), (7.0, 0), (30.0, 1), (34.0, 0)]);
        assert!(of(&[], 1).is_empty());
    }

    #[test]
    fn long_verses_are_broken() {
        let lines = |text: &str, room| broken(text, room, |t| t.chars().count() as i32);
        assert_eq!(lines("one two three", 20), ["one two three"]);
        assert_eq!(lines("one two three", 7), ["one two", "three"]);
        assert_eq!(lines("one extraordinary day", 6), ["one", "extrao", "rdinar", "y day"]);
        assert_eq!(lines("あいうえおかき", 3), ["あいう", "えおか", "き"]);
        assert_eq!(lines("", 5), [""]);
        // (It never gets stuck, however narrow.)
        assert_eq!(lines("ab", 0), ["a", "b"]);
    }
}
