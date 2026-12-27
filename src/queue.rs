//! What plays, in order: what the user added comes first, then the rest of the playlist
//! they started, then similar songs. (An album counts as a playlist here, and so do the songs
//! of an artist.)

use std::hash::{BuildHasher, RandomState};

use serde::{Deserialize, Serialize};

use crate::yt::Song;

/// How a song got into the queue.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Why {
    /// The user added it.
    Added,
    /// It follows in the playlist they started.
    Playlist,
    /// It's like the songs before it. (Or it was picked to play at once.)
    Similar,
}

/// What to play again.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    /// The playlist, whenever it's over.
    All,
    /// The song.
    One,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// Its own number. Places change whenever a song ends; this doesn't.
    pub no: u64,
    pub song: Song,
    pub why: Why,
    /// Which round of a playlist it belongs to. Every playlist that's started and every time one
    /// starts over is a round of its own.
    round: u32,
}

/// How many played songs Previous can go back to.
const PAST: usize = 100;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    /// Played songs, then the current one, then what comes next.
    all: Vec<Entry>,
    /// The place of the current one.
    at: usize,
    last_no: u64,
    last_round: u32,
    /// The name of the playlist the user started.
    pub from: String,
    /// All of that playlist, until similar songs play after it.
    list: Vec<Song>,
    pub shuffle: bool,
    pub repeat: Repeat,
}

/// Any number below `n`.
pub fn any(n: usize) -> usize {
    (RandomState::new().hash_one(n) % n.max(1) as u64) as usize
}

/// Changes the order by chance.
fn mix<T>(all: &mut [T]) {
    // (Every one of these begins with its own random numbers.)
    let chance = RandomState::new();
    for i in (1..all.len()).rev() {
        all.swap(i, (chance.hash_one(i) % (i as u64 + 1)) as usize);
    }
}

impl Queue {
    pub fn now(&self) -> Option<&Song> {
        self.all.get(self.at).map(|e| &e.song)
    }

    pub fn next(&self) -> &[Entry] {
        self.all.get(self.at + 1..).unwrap_or_default()
    }

    pub fn last(&self) -> Option<&Song> {
        self.all.last().map(|e| &e.song)
    }

    /// There's nothing to go back to.
    pub fn first(&self) -> bool {
        self.at == 0
    }

    fn entry(&mut self, song: Song, why: Why) -> Entry {
        self.last_no += 1;
        Entry { no: self.last_no, song, why, round: 0 }
    }

    /// The place of an entry that hasn't played yet.
    fn find(&self, no: u64) -> Option<usize> {
        self.all.iter().position(|e| e.no == no).filter(|&i| i > self.at)
    }

    /// Takes off everything that comes next.
    fn split(&mut self) -> Vec<Entry> {
        self.all.split_off((self.at + 1).min(self.all.len()))
    }

    /// Tidies up after another song has become the current one.
    fn forget(&mut self) {
        if self.at > PAST {
            self.all.drain(..self.at - PAST);
            self.at = PAST;
        }
        if self.all.get(self.at).is_some_and(|e| e.why == Why::Similar) {
            // The playlist is over.
            self.list.clear();
        }
    }

    /// Makes `song` the current one. What the user added stays.
    pub fn play(&mut self, song: Song) {
        self.begin(song, Why::Similar);
        self.from.clear();
        self.forget();
    }

    /// Plays the playlist `from`, beginning with song `i`.
    pub fn play_list(&mut self, list: Vec<Song>, i: usize, from: &str) {
        let Some(song) = list.get(i).cloned() else { return };
        self.begin(song, Why::Playlist);
        (self.list, self.from) = (list, from.to_owned());
        self.rebuild();
        self.forget();
    }

    fn begin(&mut self, song: Song, why: Why) {
        let mut next = self.split();
        next.retain(|e| e.why == Why::Added);
        if self.now().is_none_or(|now| now.id != song.id) {
            let e = self.entry(song, why);
            self.all.push(e);
            self.at = self.all.len() - 1;
        }
        self.last_round += 1;
        (self.all[self.at].why, self.all[self.at].round) = (why, self.last_round);
        self.all.append(&mut next);
    }

    // ---- shuffle and repeat ----

    /// The playlist starts over at its end.
    pub fn loops(&self) -> bool {
        self.repeat == Repeat::All && !self.list.is_empty()
    }

    /// The playlist's song that played last, or plays now.
    fn reached(&self) -> Option<&Entry> {
        self.all.iter().take(self.at + 1).rev().find(|e| e.why == Why::Playlist)
    }

    /// Lines up the rest of the playlist again: what comes after the song it has reached, or
    /// everything that hasn't played yet in any order.
    fn rebuild(&mut self) {
        let Some((id, round)) = self.reached().map(|e| (e.song.id.clone(), e.round)).filter(|_| !self.list.is_empty()) else { return };
        let mut next = self.split();
        next.retain(|e| e.why != Why::Playlist);
        let rest = if self.shuffle {
            let played = |s: &Song| self.all.iter().any(|e| e.why == Why::Playlist && e.round == round && e.song.id == s.id);
            let mut rest: Vec<Song> = self.list.iter().filter(|s| !played(s)).cloned().collect();
            mix(&mut rest);
            rest
        } else {
            let after = self.list.iter().position(|s| s.id == id).map_or(0, |i| i + 1);
            self.list[after..].to_vec()
        };
        let similar = next.iter().position(|e| e.why == Why::Similar).unwrap_or(next.len());
        let mut similar = next.split_off(similar);
        self.all.append(&mut next);
        self.line_up(rest, round);
        if !self.loops() {
            self.all.append(&mut similar);
        }
    }

    fn line_up(&mut self, songs: Vec<Song>, round: u32) {
        for s in songs {
            let e = Entry { round, ..self.entry(s, Why::Playlist) };
            self.all.push(e);
        }
    }

    /// Lines up the whole playlist again when it's nearly over. False if it doesn't start over.
    pub fn come_round(&mut self) -> bool {
        while self.loops() && self.next().len() < 3 {
            self.last_round += 1;
            let mut list = self.list.clone();
            if self.shuffle {
                mix(&mut list);
                // Not the same song twice in a row.
                if self.last().is_some_and(|l| l.id == list[0].id) {
                    list.rotate_left(1);
                }
            }
            self.line_up(list, self.last_round);
        }
        self.loops()
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.shuffle = on;
        self.rebuild();
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
        let (at, loops, round) = (self.at, self.loops(), self.reached().map_or(0, |e| e.round));
        let mut i = 0;
        self.all.retain(|e| {
            i += 1;
            // Similar songs would never have their turn, and the next rounds don't come any more.
            i - 1 <= at || if loops { e.why != Why::Similar } else { e.why != Why::Playlist || e.round <= round }
        });
    }

    /// The playlist that plays has turned out to have more songs.
    pub fn widen(&mut self, known: &[Song], all: &[Song]) {
        if !self.list.is_empty() && self.list.iter().map(|s| &s.id).eq(known.iter().map(|s| &s.id)) {
            self.list = all.to_vec();
            self.rebuild();
        }
    }

    /// The current song's length is known now.
    pub fn lasts(&mut self, secs: u32) {
        if let Some(e) = self.all.get_mut(self.at).filter(|e| e.song.secs == 0) {
            e.song.secs = secs;
        }
    }

    /// It's known now who this song is by, one by one.
    pub fn learn(&mut self, song: &Song) {
        self.all.iter_mut().map(|e| &mut e.song).chain(&mut self.list).for_each(|s| _ = s.learn(song));
    }

    /// Makes sure that a queue read from a file makes sense.
    pub fn mend(&mut self) {
        let (at, mut i, mut gone) = (self.at, 0, 0);
        self.all.retain(|e| {
            i += 1;
            let good = !e.song.id.is_empty();
            gone += (!good && i <= at) as usize;
            good
        });
        self.at = (at - gone).min(self.all.len().saturating_sub(1));
        self.list.retain(|s| !s.id.is_empty());
        self.last_no = self.all.iter().map(|e| e.no).max().unwrap_or(0).max(self.last_no);
    }

    /// Makes a later entry the current one. Of those before it, only what the user added
    /// still comes.
    pub fn jump(&mut self, no: u64) -> bool {
        let Some(i) = self.find(no) else { return false };
        let mut before = i - self.at - 1;
        let mut next = self.split();
        let e = next.remove(before);
        next.retain(|x| {
            let skipped = before > 0;
            before = before.saturating_sub(1);
            !skipped || x.why == Why::Added
        });
        self.all.push(e);
        self.at += 1;
        self.all.append(&mut next);
        self.forget();
        true
    }

    /// One on (1) or back (-1), if there is one.
    pub fn step(&mut self, by: isize) -> bool {
        let to = self.at.wrapping_add_signed(by);
        if to >= self.all.len() {
            return false;
        }
        self.at = to;
        self.forget();
        true
    }

    /// Adds a song for the user: right after the current one, or after the others they added.
    pub fn add(&mut self, song: Song, first: bool) {
        // If it was coming anyway, it only moves up.
        let (at, mut i) = (self.at, 0);
        self.all.retain(|e| {
            i += 1;
            i - 1 <= at || e.why == Why::Added || e.song.id != song.id
        });
        let others = self.all.iter().rposition(|e| e.why == Why::Added).filter(|&i| i > at && !first);
        let to = (others.unwrap_or(at) + 1).min(self.all.len());
        let e = self.entry(song, Why::Added);
        self.all.insert(to, e);
    }

    /// Adds similar songs at the end, without those that are in the queue already.
    pub fn extend(&mut self, songs: Vec<Song>) {
        if self.loops() {
            return;
        }
        for s in songs {
            if !self.all.iter().any(|e| e.song.id == s.id || (e.song.title == s.title && e.song.artist == s.artist)) {
                let e = self.entry(s, Why::Similar);
                self.all.push(e);
            }
        }
    }

    /// Takes out an entry that hasn't played yet. For `restore`, with the place it had.
    pub fn remove(&mut self, no: u64) -> Option<(usize, Entry)> {
        let i = self.find(no)?;
        Some((i - self.at - 1, self.all.remove(i)))
    }

    /// Takes out everything the user added.
    pub fn clear(&mut self) -> Vec<(usize, Entry)> {
        let (gone, stay) = self.split().into_iter().enumerate().partition::<Vec<_>, _>(|(_, e)| e.why == Why::Added);
        self.all.extend(stay.into_iter().map(|(_, e)| e));
        gone
    }

    /// Puts back what was taken out.
    pub fn restore(&mut self, gone: Vec<(usize, Entry)>) {
        for (i, e) in gone {
            let to = (self.at + 1 + i).min(self.all.len());
            self.all.insert(to, e);
        }
    }

    /// Moves a song the user added to place `to` of what comes next, no further than their
    /// other songs reach.
    pub fn shift(&mut self, no: u64, to: usize) {
        let Some(i) = self.find(no) else { return };
        let added = |i: usize| self.all.get(i).is_some_and(|e| e.why == Why::Added);
        let (mut low, mut high) = (i, i);
        while low > self.at + 1 && added(low - 1) {
            low -= 1;
        }
        while added(high + 1) {
            high += 1;
        }
        let to = (self.at + 1 + to).clamp(low, high);
        let e = self.all.remove(i);
        self.all.insert(to, e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Song {
        Song { id: id.into(), title: format!("Song {id}"), artist: "Someone".into(), ..Song::default() }
    }

    fn songs(ids: &str) -> Vec<Song> {
        ids.split_whitespace().map(song).collect()
    }

    /// The whole queue in one line: played songs | the current one | what comes next, with
    /// + for added and ~ for similar.
    fn show(q: &Queue) -> String {
        let mark = |e: &Entry| format!("{}{}", match e.why { Why::Added => "+", Why::Playlist => "", Why::Similar => "~" }, e.song.id);
        let line = |l: &[Entry]| l.iter().map(mark).collect::<Vec<_>>().join(" ");
        format!("{} | {} | {}", line(&q.all[..q.at]), q.now().map_or("", |s| &s.id), line(q.next()))
    }

    fn no(q: &Queue, id: &str) -> u64 {
        q.next().iter().find(|e| e.song.id == id).unwrap().no
    }

    #[test]
    fn a_click_keeps_what_the_user_added() {
        let mut q = Queue::default();
        q.play(song("a"));
        q.extend(songs("a s1 s2 s3"));
        assert_eq!(show(&q), " | a | ~s1 ~s2 ~s3");
        q.add(song("x"), false);
        q.add(song("y"), false);
        q.add(song("z"), true);
        assert_eq!(show(&q), " | a | +z +x +y ~s1 ~s2 ~s3");
        q.play(song("b"));
        q.extend(songs("b t1"));
        assert_eq!(show(&q), "~a | b | +z +x +y ~t1");
        q.play_list(songs("p1 p2 p3"), 0, "Study");
        assert_eq!((show(&q).as_str(), q.from.as_str()), ("~a ~b | p1 | +z +x +y p2 p3", "Study"));
        q.extend(songs("p1 p3 u1"));
        assert_eq!(show(&q), "~a ~b | p1 | +z +x +y p2 p3 ~u1");
        // The current song again: from the start, but not twice in the history.
        q.play_list(songs("p1 p2 p3"), 0, "Study");
        assert_eq!(show(&q), "~a ~b | p1 | +z +x +y p2 p3");
    }

    #[test]
    fn next_and_previous_follow_the_queue() {
        let mut q = Queue::default();
        assert!(!q.step(1) && !q.step(-1) && q.now().is_none() && q.next().is_empty());
        q.play_list(songs("a b c"), 0, "Study");
        q.add(song("x"), false);
        assert!(q.step(1) && q.step(1));
        assert_eq!(show(&q), "a +x | b | c");
        assert!(q.step(-1));
        assert_eq!(show(&q), "a | x | b c");
        assert!(q.step(1) && q.step(1) && !q.step(1));
        assert_eq!(show(&q), "a +x b | c | ");
        // Added after going back: still next.
        q.step(-1);
        q.add(song("y"), false);
        assert_eq!(show(&q), "a +x | b | +y c");
    }

    #[test]
    fn jumping_ahead_skips_only_what_was_automatic() {
        let mut q = Queue::default();
        q.play_list(songs("a b c d e"), 0, "Study");
        q.add(song("x"), false);
        q.add(song("y"), false);
        assert!(q.jump(no(&q, "d")));
        assert_eq!(show(&q), "a | d | +x +y e");
        assert!(q.jump(no(&q, "y")));
        assert_eq!(show(&q), "a d | y | +x e");
        assert!(!q.jump(9999));
    }

    #[test]
    fn a_song_that_was_coming_anyway_moves_up() {
        let mut q = Queue::default();
        q.play(song("a"));
        q.extend(songs("s1 s2 s3"));
        q.add(song("s2"), false);
        assert_eq!(show(&q), " | a | +s2 ~s1 ~s3");
        // Twice on purpose is fine, and so is the song that's playing.
        q.add(song("s2"), false);
        q.add(song("a"), true);
        assert_eq!(show(&q), " | a | +a +s2 +s2 ~s1 ~s3");
    }

    #[test]
    fn added_songs_can_be_moved_removed_and_put_back() {
        let mut q = Queue::default();
        q.add(song("a"), false);
        assert_eq!(show(&q), " | a | ");
        q.extend(songs("s1 s2"));
        for id in ["w", "x", "y", "z"] {
            q.add(song(id), false);
        }
        assert_eq!(show(&q), " | a | +w +x +y +z ~s1 ~s2");
        q.shift(no(&q, "w"), 2);
        assert_eq!(show(&q), " | a | +x +y +w +z ~s1 ~s2");
        q.shift(no(&q, "z"), 0);
        assert_eq!(show(&q), " | a | +z +x +y +w ~s1 ~s2");
        // Not into the similar songs, and those don't move.
        q.shift(no(&q, "z"), 5);
        q.shift(no(&q, "s2"), 0);
        assert_eq!(show(&q), " | a | +x +y +w +z ~s1 ~s2");

        let one = q.remove(no(&q, "y")).unwrap();
        assert_eq!(show(&q), " | a | +x +w +z ~s1 ~s2");
        q.restore(vec![one]);
        assert_eq!(show(&q), " | a | +x +y +w +z ~s1 ~s2");
        let all = q.clear();
        assert_eq!((show(&q).as_str(), all.len()), (" | a | ~s1 ~s2", 4));
        q.restore(all);
        assert_eq!(show(&q), " | a | +x +y +w +z ~s1 ~s2");
        // What's playing or has played can't be taken out.
        let w = no(&q, "w");
        assert!(q.jump(w) && q.remove(w).is_none());
        // Undo after the songs moved on.
        let all = q.clear();
        q.step(1);
        q.restore(all);
        assert_eq!(show(&q), "+a +w | s1 | +x +y +z ~s2");
    }

    #[test]
    fn the_history_stays_short() {
        let mut q = Queue::default();
        for i in 0..400 {
            q.play(song(&format!("n{i}")));
        }
        assert_eq!((q.all.len(), q.now().unwrap().id.as_str()), (PAST + 1, "n399"));
        q.play_list((0..300).map(|i| song(&format!("p{i}"))).collect(), 0, "Long");
        while q.step(1) {}
        assert_eq!((q.at, q.now().unwrap().id.as_str()), (PAST, "p299"));
    }

    /// The ids that come next, in the order of the alphabet.
    fn sorted(q: &Queue) -> String {
        let mut ids: Vec<&str> = q.next().iter().map(|e| e.song.id.as_str()).collect();
        ids.sort_unstable();
        ids.join(" ")
    }

    #[test]
    fn shuffle_plays_every_song_once() {
        let mut q = Queue { shuffle: true, ..Queue::default() };
        q.play_list(songs("a b c d e f g h"), 2, "Mix");
        q.add(song("x"), false);
        assert_eq!((q.now().unwrap().id.as_str(), q.next()[0].song.id.as_str(), sorted(&q).as_str()), ("c", "x", "a b d e f g h x"));
        q.step(1);
        q.step(1);
        let played = q.now().unwrap().id.clone();
        // In order again, it goes on after the song that plays.
        q.extend(songs("s1"));
        q.set_shuffle(false);
        let rest: String = "a b c d e f g h ~s1".split_whitespace().skip_while(|s| **s != played).skip(1).collect::<Vec<_>>().join(" ");
        assert_eq!(show(&q), format!("c +x | {played} | {rest}"));
        // And shuffled again, only what hasn't played yet comes.
        q.set_shuffle(true);
        assert!(!sorted(&q).contains('c') && !sorted(&q).contains(&played) && q.next().len() == 7);
        assert_eq!(q.last().unwrap().id, "s1");
        // It's not always the same order.
        let order = || {
            let mut q = Queue { shuffle: true, ..Queue::default() };
            q.play_list((0..30).map(|i| song(&i.to_string())).collect(), 0, "Long");
            show(&q)
        };
        assert!(order() != order());
        // Once more from the start: what played before that doesn't count.
        let mut q = Queue { shuffle: true, ..Queue::default() };
        q.play_list(songs("a b c"), 0, "Mix");
        while q.step(1) {}
        q.play_list(songs("a b c"), 1, "Mix");
        assert_eq!(sorted(&q), "a c");
        // A song on its own isn't touched.
        q.play(song("z"));
        q.extend(songs("s1 s2"));
        q.set_shuffle(false);
        q.set_shuffle(true);
        assert_eq!(q.next().iter().map(|e| e.song.id.as_str()).collect::<Vec<_>>(), ["s1", "s2"]);
    }

    #[test]
    fn a_repeated_playlist_starts_over() {
        let mut q = Queue::default();
        q.play_list(songs("a b c d"), 1, "Mix");
        q.extend(songs("s1 s2"));
        assert!(!q.come_round());
        q.set_repeat(Repeat::All);
        assert_eq!(show(&q), " | b | c d");
        assert!(q.come_round());
        assert_eq!(show(&q), " | b | c d a b c d");
        // Similar songs that arrive late aren't wanted any more.
        q.extend(songs("s3"));
        q.add(song("x"), false);
        for _ in 0..5 {
            q.step(1);
            q.come_round();
        }
        assert_eq!(show(&q), "b +x c d a | b | c d a b c d");
        // Only this round is left without it.
        q.set_repeat(Repeat::One);
        assert_eq!(show(&q), "b +x c d a | b | c d");
        q.set_repeat(Repeat::Off);
        q.extend(songs("s1"));
        q.set_repeat(Repeat::All);
        assert_eq!(show(&q), "b +x c d a | b | c d");
        // Shuffled, each round has all of them, and no song comes twice in a row.
        for _ in 0..30 {
            let mut q = Queue { shuffle: true, repeat: Repeat::All, ..Queue::default() };
            q.play_list(songs("a b c"), 0, "Mix");
            for _ in 0..12 {
                q.come_round();
                q.step(1);
            }
            let ids: Vec<&str> = q.all.iter().map(|e| e.song.id.as_str()).collect();
            assert!(ids.windows(2).all(|w| w[0] != w[1]), "{ids:?}");
            assert!(ids.chunks_exact(3).all(|c| c.contains(&"a") && c.contains(&"b") && c.contains(&"c")), "{ids:?}");
        }
        // One song alone, and a song without a playlist.
        q.play_list(songs("a"), 0, "Mix");
        assert!(q.come_round());
        assert_eq!(show(&q).split(" | ").last(), Some("a a a"));
        q.play(song("z"));
        q.extend(songs("s1"));
        assert!(!q.come_round() && !q.loops());
        assert_eq!(show(&q).split(" | ").last(), Some("~s1"));
    }

    #[test]
    fn after_the_playlist_come_similar_songs() {
        let mut q = Queue::default();
        q.play_list(songs("a b"), 0, "Mix");
        q.extend(songs("s1 s2"));
        q.step(1);
        q.step(1);
        // It's over, so there's nothing to repeat or to shuffle.
        q.set_repeat(Repeat::All);
        q.set_shuffle(true);
        assert!(!q.come_round());
        assert_eq!(show(&q), "a b | ~s1 | ~s2".replace("~s1", "s1"));
    }

    #[test]
    fn more_songs_of_the_same_artist() {
        let mut q = Queue::default();
        let (known, all) = (songs("a b c"), songs("a b c d e"));
        q.play_list(known.clone(), 1, "Someone");
        q.extend(songs("s1"));
        q.widen(&known, &all);
        assert_eq!(show(&q), " | b | c d e ~s1");
        q.play_list(songs("x y"), 0, "Other");
        q.widen(&known, &all);
        assert_eq!(show(&q), "b | x | y");
    }

    #[test]
    fn comes_back_from_a_file() {
        let mut q = Queue { shuffle: true, repeat: Repeat::One, ..Queue::default() };
        q.play_list(songs("a b c d"), 0, "Mix");
        q.add(song("x"), false);
        q.step(1);
        let text = serde_json::to_string(&q).unwrap();
        let mut r: Queue = serde_json::from_str(&text).unwrap();
        r.mend();
        assert_eq!((show(&r), r.from.as_str(), r.shuffle, r.repeat), (show(&q), "Mix", true, Repeat::One));
        r.add(song("y"), true);
        assert!(r.next()[1..].iter().all(|e| e.no != r.next()[0].no));
        // A file somebody has changed, or an empty one.
        r.all[0].song.id.clear();
        r.mend();
        assert_eq!(r.now().unwrap().id, "x");
        r.at = 99;
        r.mend();
        assert!(r.now().is_some());
        let mut e: Queue = serde_json::from_str("{}").unwrap();
        e.mend();
        assert!(e.now().is_none());
    }
}
