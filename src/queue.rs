//! What plays, in order: what the user added comes first, then the rest of the playlist
//! they started, then similar songs.

use crate::yt::Song;

/// How a song got into the queue.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    /// The user added it.
    Added,
    /// It follows in the playlist they started.
    Playlist,
    /// It's like the songs before it. (Or it was picked to play at once.)
    Similar,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// Its own number. Places change whenever a song ends; this doesn't.
    pub no: u64,
    pub song: Song,
    pub why: Why,
}

/// How many played songs Previous can go back to.
const PAST: usize = 100;

#[derive(Default)]
pub struct Queue {
    /// Played songs, then the current one, then what comes next.
    all: Vec<Entry>,
    /// The place of the current one.
    at: usize,
    last_no: u64,
    /// The name of the playlist the user started.
    pub from: String,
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
        Entry { no: self.last_no, song, why }
    }

    /// The place of an entry that hasn't played yet.
    fn find(&self, no: u64) -> Option<usize> {
        self.all.iter().position(|e| e.no == no).filter(|&i| i > self.at)
    }

    /// Takes off everything that comes next.
    fn split(&mut self) -> Vec<Entry> {
        self.all.split_off((self.at + 1).min(self.all.len()))
    }

    fn forget(&mut self) {
        if self.at > PAST {
            self.all.drain(..self.at - PAST);
            self.at = PAST;
        }
    }

    /// Makes `song` the current one, and `then` from the playlist `from` what follows. What
    /// the user added stays, before that.
    pub fn play(&mut self, song: Song, then: &[Song], from: &str) {
        let mut next = self.split();
        next.retain(|e| e.why == Why::Added);
        if self.now().is_none_or(|now| now.id != song.id) {
            let e = self.entry(song, Why::Similar);
            self.all.push(e);
            self.at = self.all.len() - 1;
        }
        self.all.append(&mut next);
        for s in then {
            let e = self.entry(s.clone(), Why::Playlist);
            self.all.push(e);
        }
        self.from = from.to_owned();
        self.forget();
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
        q.play(song("a"), &[], "");
        q.extend(songs("a s1 s2 s3"));
        assert_eq!(show(&q), " | a | ~s1 ~s2 ~s3");
        q.add(song("x"), false);
        q.add(song("y"), false);
        q.add(song("z"), true);
        assert_eq!(show(&q), " | a | +z +x +y ~s1 ~s2 ~s3");
        q.play(song("b"), &[], "");
        q.extend(songs("b t1"));
        assert_eq!(show(&q), "~a | b | +z +x +y ~t1");
        q.play(song("p1"), &songs("p2 p3"), "Study");
        assert_eq!((show(&q).as_str(), q.from.as_str()), ("~a ~b | p1 | +z +x +y p2 p3", "Study"));
        q.extend(songs("p1 p3 u1"));
        assert_eq!(show(&q), "~a ~b | p1 | +z +x +y p2 p3 ~u1");
        // The current song again: from the start, but not twice in the history.
        q.play(song("p1"), &songs("p2 p3"), "Study");
        assert_eq!(show(&q), "~a ~b | p1 | +z +x +y p2 p3");
    }

    #[test]
    fn next_and_previous_follow_the_queue() {
        let mut q = Queue::default();
        assert!(!q.step(1) && !q.step(-1) && q.now().is_none() && q.next().is_empty());
        q.play(song("a"), &songs("b c"), "Study");
        q.add(song("x"), false);
        assert!(q.step(1) && q.step(1));
        assert_eq!(show(&q), "~a +x | b | c");
        assert!(q.step(-1));
        assert_eq!(show(&q), "~a | x | b c");
        assert!(q.step(1) && q.step(1) && !q.step(1));
        assert_eq!(show(&q), "~a +x b | c | ");
        // Added after going back: still next.
        q.step(-1);
        q.add(song("y"), false);
        assert_eq!(show(&q), "~a +x | b | +y c");
    }

    #[test]
    fn jumping_ahead_skips_only_what_was_automatic() {
        let mut q = Queue::default();
        q.play(song("a"), &songs("b c d e"), "Study");
        q.add(song("x"), false);
        q.add(song("y"), false);
        assert!(q.jump(no(&q, "d")));
        assert_eq!(show(&q), "~a | d | +x +y e");
        assert!(q.jump(no(&q, "y")));
        assert_eq!(show(&q), "~a d | y | +x e");
        assert!(!q.jump(9999));
    }

    #[test]
    fn a_song_that_was_coming_anyway_moves_up() {
        let mut q = Queue::default();
        q.play(song("a"), &[], "");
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
            q.play(song(&format!("n{i}")), &[], "");
        }
        assert_eq!((q.all.len(), q.now().unwrap().id.as_str()), (PAST + 1, "n399"));
        q.play(song("a"), &(0..300).map(|i| song(&format!("p{i}"))).collect::<Vec<_>>(), "Long");
        while q.step(1) {}
        assert_eq!((q.at, q.now().unwrap().id.as_str()), (PAST, "p299"));
    }
}
