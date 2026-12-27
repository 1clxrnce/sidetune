//! The words of the song playing, in the place of its cover. If YouTube says when each line is
//! sung, they follow the song, and a click on a line goes there. They're only fetched while
//! they're shown, and only the current song's are kept.

use super::*;

/// How long they stay where the user scrolled to.
const BROWSED: Duration = Duration::from_secs(4);
/// A line, and what's between two verses.
const TALL: i32 = 22;
const GAP: i32 = 9;
/// How far the words are from the panel's sides, and how much of them fades above and below.
const SIDE: i32 = 24;
const SOFT: i32 = 22;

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

    /// Gets the words if they're missing, and has the verse that's sung now in the middle.
    pub(super) fn follow_words(&mut self, now: bool) {
        unsafe { _ = KillTimer(Some(self.hwnd), WORDS) };
        if !self.on_words() || !self.open {
            return;
        }
        let id = self.song().map_or(String::new(), |s| s.id.clone());
        if self.words.of != id {
            self.words = Words { of: id.clone(), ..Words::default() };
            self.roll(0.0, true);
            let hwnd = self.hwnd.0 as isize;
            spawn(move || {
                let words = yt::lyrics(&id);
                post(hwnd, Event::Words(id, words));
            });
        }
        if !self.words.timed {
            return;
        }
        let at = self.now_at();
        if self.words.browsed.is_none_or(|t| t.elapsed() > BROWSED) {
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
        if let Some(next) = self.words.verses.iter().map(|v| v.at).find(|&v| v > at).filter(|_| !self.paused && !self.loading) {
            unsafe { SetTimer(Some(self.hwnd), WORDS, ((next - at) * 1000.0).clamp(15.0, 5000.0) as u32, None) };
        }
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
