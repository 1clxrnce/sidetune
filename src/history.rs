//! The songs played last, and who they're by. They're beside the library, in
//! `%APPDATA%\SideTune\history.json`, and never leave this PC.

use serde::{Deserialize, Serialize};

use crate::library::Side;
use crate::yt::{Card, Song};

/// How many songs are kept.
const KEEP: usize = 50;

static FILE: Side = Side::new("history.json");

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// The latest first, each only once.
    pub songs: Vec<Song>,
    /// What's known about their artists.
    artists: Vec<Card>,
    #[serde(skip)]
    changed: bool,
}

impl History {
    pub fn open() -> History {
        let mut h: History = FILE.read().unwrap_or_default();
        h.songs.retain(|s| !s.id.is_empty());
        h
    }

    /// Saves it in the background.
    pub fn save(&mut self) {
        self.changed = true;
        FILE.write(self, false);
    }

    /// Makes sure it's saved, before the app closes.
    pub fn finish(&self) {
        if self.changed {
            FILE.write(self, true);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    /// This song has been played. False if it's the latest one already.
    pub fn add(&mut self, song: &Song) -> bool {
        if self.songs.first().is_some_and(|s| s.id == song.id) {
            return false;
        }
        self.songs.retain(|s| s.id != song.id);
        self.songs.insert(0, song.clone());
        self.songs.truncate(KEEP);
        true
    }

    pub fn remove(&mut self, id: &str) {
        self.songs.retain(|s| s.id != id);
    }

    /// It's known now who this song is by, one by one.
    pub fn learn(&mut self, song: &Song) -> bool {
        self.songs.iter_mut().fold(false, |news, s| s.learn(song) || news)
    }

    fn artist_of(&self, song: &Song) -> Option<&Card> {
        self.artists.iter().find(|a| if song.by.is_empty() { a.name == song.artist } else { a.id == song.by })
    }

    /// Who this song is by isn't known well enough to show them.
    pub fn wonders(&self, song: &Song) -> bool {
        !song.artist.is_empty() && self.artist_of(song).is_none()
    }

    /// The page of this song's artist has been found.
    pub fn meet(&mut self, song: &Song, artist: Card) {
        for s in self.songs.iter_mut().filter(|s| s.by.is_empty() && s.artist == song.artist) {
            s.by = artist.id.clone();
        }
        self.artists.retain(|a| a.id != artist.id);
        self.artists.push(artist);
        let (songs, mut artists) = (&self.songs, std::mem::take(&mut self.artists));
        artists.retain(|a| songs.iter().any(|s| s.by == a.id));
        self.artists = artists;
    }

    /// The artist of a face that was clicked, without the cover that stands in for a picture.
    pub fn who(&self, face: Card) -> Card {
        let thumb = self.artists.iter().find(|a| a.id == face.id).map_or(String::new(), |a| a.thumb.clone());
        Card { thumb, ..face }
    }

    /// The latest artists, each once. With a song's cover until there's a picture of them.
    pub fn faces(&self, most: usize) -> Vec<Card> {
        let mut faces: Vec<Card> = vec![];
        for s in self.songs.iter().filter(|s| !s.artist.is_empty()) {
            let card = self.artist_of(s).cloned().unwrap_or_else(|| Card { id: s.by.clone(), name: s.lead().name, thumb: s.thumb.clone(), ..Card::default() });
            if !faces.iter().any(|f| if f.id.is_empty() || card.id.is_empty() { f.name == card.name } else { f.id == card.id }) {
                faces.push(card);
                if faces.len() == most {
                    break;
                }
            }
        }
        faces
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, artist: &str, by: &str) -> Song {
        Song { id: id.into(), title: id.into(), artist: artist.into(), by: by.into(), thumb: format!("cover of {id}"), ..Song::default() }
    }

    #[test]
    fn keeps_the_latest_songs_once() {
        let mut h = History::default();
        for i in 0..60 {
            assert!(h.add(&song(&i.to_string(), "A", "UCa")));
        }
        assert_eq!((h.songs.len(), h.songs[0].id.as_str(), h.songs[49].id.as_str()), (50, "59", "10"));
        assert!(!h.add(&song("59", "A", "UCa")));
        assert!(h.add(&song("30", "A", "UCa")));
        assert_eq!((h.songs.len(), h.songs[0].id.as_str(), h.songs[1].id.as_str()), (50, "30", "59"));
        h.remove("30");
        assert_eq!((h.songs.len(), h.songs[0].id.as_str()), (49, "59"));
    }

    #[test]
    fn shows_each_artist_once_and_learns_who_they_are() {
        let mut h = History::default();
        for s in [song("1", "Old", "UCo"), song("2", "Ben&Ben", ""), song("3", "Ben&Ben, Moira", "UCb"), song("4", "", ""), song("5", "Old", "UCo")] {
            h.add(&s);
        }
        let names = |h: &History| h.faces(5).iter().map(|f| format!("{} {}", f.name, f.thumb)).collect::<Vec<_>>();
        assert_eq!(names(&h), ["Old cover of 5", "Ben&Ben, Moira cover of 3", "Ben&Ben cover of 2"]);
        let two = h.songs[3].clone();
        assert!(two.id == "2" && h.wonders(&two));
        h.meet(&two, Card { id: "UCb".into(), name: "Ben&Ben".into(), thumb: "face".into(), ..Card::default() });
        assert!(!h.wonders(&two));
        assert_eq!(names(&h), ["Old cover of 5", "Ben&Ben face"]);
        assert_eq!(h.faces(5).into_iter().map(|f| h.who(f).thumb).collect::<Vec<_>>(), ["", "face"]);
        assert_eq!(h.faces(1).len(), 1);
        // Artists nobody listens to any more are forgotten.
        h.remove("2");
        h.remove("3");
        h.meet(&song("5", "Old", "UCo"), Card { id: "UCo".into(), name: "Old".into(), ..Card::default() });
        assert_eq!(h.artists.len(), 1);
        let again: History = serde_json::from_slice(&serde_json::to_vec(&h).unwrap()).unwrap();
        assert_eq!(again, h);
    }
}
