//! The songs the user likes, and their playlists. There's no account: all of it is in one
//! file on this PC, `%APPDATA%\SideTune\library.json`.

use std::collections::HashSet;
use std::io::{Error, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::yt::{self, Card, Song};

const LONGEST_NAME: usize = 60;

/// What to tell the user when the file is there but can't be opened.
pub const LOCKED: &str = "Can't open your library\nChanges won't be saved this time";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    /// Its own number while the app runs. Places change when one is deleted; this doesn't.
    #[serde(skip)]
    pub no: u32,
    pub name: String,
    pub songs: Vec<Song>,
}

/// (Everything saved has a default, so that files from other versions can still be read.)
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// The newest first.
    pub liked: Vec<Song>,
    pub playlists: Vec<Playlist>,
    /// The artists the user likes, the newest first.
    pub artists: Vec<Card>,
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(skip)]
    last_no: u32,
    /// Goes up with every change.
    #[serde(skip)]
    version: u64,
    /// The version that's in the file.
    #[serde(skip)]
    saved: Arc<Mutex<u64>>,
}

/// Where the library is kept.
pub fn file() -> Option<PathBuf> {
    #[cfg(windows)]
    let all = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(windows))]
    let all = PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support");
    Some(all.join("SideTune").join("library.json"))
}

fn read(file: &Path) -> std::io::Result<Library> {
    let bytes = std::fs::read(file)?;
    // (Notepad may have added a mark at the start.)
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|e| Error::new(ErrorKind::InvalidData, e))
}

/// Tries again for a moment when something fails: a backup or virus scanner may have the
/// file open just now.
pub fn patiently<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..8 {
        match f() {
            Err(e) if ![ErrorKind::NotFound, ErrorKind::InvalidData].contains(&e.kind()) => std::thread::sleep(Duration::from_millis(60)),
            r => return r,
        }
    }
    f()
}

/// Never leaves half a file: the new one is complete before it takes the old one's place.
pub fn write(file: &Path, text: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = file.with_extension("new");
    let mut f = std::fs::File::create(&new)?;
    f.write_all(text)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(new, file)
}

/// Reads a file made by `Library::backup`. None if there's nothing of that kind in it.
pub fn from_backup(text: &[u8]) -> Option<Library> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut l: Library = serde_json::from_slice(text).ok()?;
    for songs in std::iter::once(&mut l.liked).chain(l.playlists.iter_mut().map(|p| &mut p.songs)) {
        songs.retain(|s| yt::is_id(&s.id));
        // The file may come from anyone, so it can't make the app open just any address.
        songs.iter_mut().filter(|s| !yt::is_cover(&s.thumb)).for_each(|s| s.thumb.clear());
    }
    l.artists.retain(|a| yt::is_artist(&a.id) && !a.name.is_empty());
    l.artists.iter_mut().filter(|a| !yt::is_cover(&a.thumb)).for_each(|a| a.thumb.clear());
    (!l.is_empty()).then_some(l)
}

/// Adds the songs that aren't there yet, and says how many.
fn add_missing(to: &mut Vec<Song>, songs: Vec<Song>) -> usize {
    let mut have: HashSet<String> = to.iter().map(|s| s.id.clone()).collect();
    let was = to.len();
    to.extend(songs.into_iter().filter(|s| have.insert(s.id.clone())));
    to.len() - was
}

/// How many songs, playlists and artists a backup has brought.
#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub songs: usize,
    pub lists: usize,
    pub artists: usize,
}

/// A smaller file beside the library. Nothing much is lost if it's deleted.
pub struct Side {
    name: &'static str,
    /// Goes up with every version, and which one is in the file.
    version: AtomicU64,
    saved: Mutex<u64>,
}

impl Side {
    pub const fn new(name: &'static str) -> Side {
        Side { name, version: AtomicU64::new(0), saved: Mutex::new(0) }
    }

    fn file(&self) -> Option<PathBuf> {
        Some(file()?.with_file_name(self.name))
    }

    pub fn read<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_slice(&std::fs::read(self.file()?).ok()?).ok()
    }

    /// Writes it in the background, or at once if the app closes.
    pub fn write(&'static self, what: &impl Serialize, at_once: bool) {
        let (Some(file), Ok(text)) = (self.file(), serde_json::to_vec(what)) else { return };
        let version = self.version.fetch_add(1, Ordering::Relaxed) + 1;
        let write = move || {
            let mut saved = self.saved.lock().unwrap();
            // A newer one may have been quicker.
            if version > *saved && patiently(|| write(&file, &text)).is_ok() {
                *saved = version;
            }
        };
        if at_once {
            write();
        } else {
            _ = std::thread::Builder::new().spawn(write);
        }
    }
}

/// Puts a song back where it was, unless it's in there again already.
pub fn put_back(songs: &mut Vec<Song>, place: usize, song: Song) {
    if !songs.iter().any(|s| s.id == song.id) {
        songs.insert(place.min(songs.len()), song);
    }
}

impl Library {
    /// Opens the library, and says what's wrong if something is.
    pub fn open(file: Option<PathBuf>) -> (Library, Option<&'static str>) {
        let Some(file) = file else { return (Library::default(), Some(LOCKED)) };
        let backup = file.with_extension("bak");
        let (mut library, trouble) = match patiently(|| read(&file)) {
            Ok(l) => {
                _ = std::fs::copy(&file, &backup);
                (l, None)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => (Library::default(), None),
            // Put aside rather than overwritten, as someone may still get something out of it.
            Err(e) if e.kind() == ErrorKind::InvalidData && std::fs::rename(&file, file.with_extension("damaged.json")).is_ok() => match read(&backup) {
                Ok(l) => (l, Some("Your library was damaged\nThis is an older copy of it")),
                Err(_) => (Library::default(), Some("Your library was damaged\nIt couldn't be read, so this is a new one")),
            },
            // Saving now would wipe what's there.
            Err(_) => return (Library::default(), Some(LOCKED)),
        };
        library.file = Some(file);
        for (i, p) in library.playlists.iter_mut().enumerate() {
            p.no = i as u32 + 1;
            p.songs.retain(|s| !s.id.is_empty());
        }
        library.liked.retain(|s| !s.id.is_empty());
        library.artists.retain(|a| !a.id.is_empty());
        library.last_no = library.playlists.len() as u32;
        (library, trouble)
    }

    /// Writes the library in the background, and tells `then` whether that worked.
    pub fn save(&mut self, then: impl FnOnce(bool) + Send + 'static) {
        self.version += 1;
        let (Some(file), Ok(text)) = (self.file.clone(), serde_json::to_vec(self)) else { return then(false) };
        let (version, saved) = (self.version, self.saved.clone());
        _ = std::thread::Builder::new().spawn(move || {
            let mut saved = saved.lock().unwrap();
            // A newer version may have been quicker.
            if version > *saved {
                let done = patiently(|| write(&file, &text)).is_ok();
                if done {
                    *saved = version;
                }
                drop(saved);
                then(done);
            }
        });
    }

    /// Makes sure the latest version is in the file, before the app closes.
    pub fn finish(&self) {
        let mut saved = self.saved.lock().unwrap();
        if self.version > *saved
            && let (Some(file), Ok(text)) = (&self.file, serde_json::to_vec(self))
            && patiently(|| write(file, &text)).is_ok()
        {
            *saved = self.version;
        }
    }

    /// All of it, for a file the user keeps somewhere.
    pub fn backup(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Adds what's in a backup, and says how much of it is new. Nothing that's
    /// here is taken away or moved.
    pub fn merge(&mut self, other: Library) -> Added {
        let (mut songs, mut lists) = (add_missing(&mut self.liked, other.liked), 0);
        for p in other.playlists {
            let same = self.playlists.iter().find(|o| o.name.to_lowercase() == p.name.to_lowercase()).map(|o| o.no);
            let no = same.unwrap_or_else(|| {
                lists += 1;
                self.create(&p.name)
            });
            songs += self.playlist_mut(no).map_or(0, |o| add_missing(&mut o.songs, p.songs));
        }
        let had = self.artists.len();
        for a in other.artists {
            if !self.loves(&a.id) {
                self.artists.push(a);
            }
        }
        Added { songs, lists, artists: self.artists.len() - had }
    }

    /// Nothing can be saved, because the file couldn't be opened.
    pub fn locked(&self) -> bool {
        self.file.is_none()
    }

    pub fn is_empty(&self) -> bool {
        self.liked.is_empty() && self.playlists.is_empty() && self.artists.is_empty()
    }

    /// It's known now who this song is by, one by one.
    pub fn learn(&mut self, song: &Song) -> bool {
        self.liked.iter_mut().chain(self.playlists.iter_mut().flat_map(|p| &mut p.songs)).fold(false, |news, s| s.learn(song) || news)
    }

    pub fn likes(&self, id: &str) -> bool {
        self.liked.iter().any(|s| s.id == id)
    }

    /// Likes a song, or stops liking it and says which place it had.
    pub fn like(&mut self, song: &Song) -> Option<usize> {
        let place = self.liked.iter().position(|s| s.id == song.id);
        match place {
            Some(i) => _ = self.liked.remove(i),
            None => self.liked.insert(0, song.clone()),
        }
        place
    }

    /// The user likes the artist with this page.
    pub fn loves(&self, id: &str) -> bool {
        self.artists.iter().any(|a| a.id == id)
    }

    /// Likes an artist, or stops liking them.
    pub fn love(&mut self, artist: &Card) {
        let had = self.artists.len();
        self.artists.retain(|a| a.id != artist.id);
        if self.artists.len() == had && !artist.id.is_empty() {
            self.artists.insert(0, artist.clone());
        }
    }

    pub fn playlist(&self, no: u32) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.no == no)
    }

    pub fn playlist_mut(&mut self, no: u32) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.no == no)
    }

    /// The name to use when the user wants `name` for playlist `no`: a number is added if
    /// another one has it.
    fn free_name(&self, name: &str, no: u32) -> String {
        let name: String = name.trim().chars().take(LONGEST_NAME).collect();
        let name = if name.is_empty() { "My playlist" } else { name.trim_end() };
        let taken = |n: &str| self.playlists.iter().any(|p| p.no != no && p.name.to_lowercase() == n.to_lowercase());
        if !taken(name) {
            return name.to_owned();
        }
        (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap_or_default()
    }

    pub fn create(&mut self, name: &str) -> u32 {
        self.last_no += 1;
        let name = self.free_name(name, self.last_no);
        self.playlists.push(Playlist { no: self.last_no, name, songs: vec![] });
        self.last_no
    }

    pub fn rename(&mut self, no: u32, name: &str) {
        let name = self.free_name(name, no);
        if let Some(p) = self.playlist_mut(no) {
            p.name = name;
        }
    }

    /// Adds a song at the end of a playlist. False if it's in there already.
    pub fn add(&mut self, no: u32, song: Song) -> bool {
        match self.playlist_mut(no) {
            Some(p) if !p.songs.iter().any(|s| s.id == song.id) => {
                p.songs.push(song);
                true
            }
            _ => false,
        }
    }

    /// Takes a playlist away, and says which place it had.
    pub fn delete(&mut self, no: u32) -> Option<(usize, Playlist)> {
        let i = self.playlists.iter().position(|p| p.no == no)?;
        Some((i, self.playlists.remove(i)))
    }

    /// Puts a deleted playlist back where it was.
    pub fn restore(&mut self, place: usize, mut playlist: Playlist) {
        playlist.name = self.free_name(&playlist.name, playlist.no);
        self.playlists.insert(place.min(self.playlists.len()), playlist);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn song(id: &str) -> Song {
        Song { id: id.into(), title: format!("Tíťle {id} \"★\""), artist: "Someone & Co".into(), secs: 200, thumb: format!("https://x/{id}=w60"), ..Song::default() }
    }

    fn artist(id: &str) -> Card {
        Card { id: id.into(), name: format!("Artist {id}"), about: "7M listeners a month".into(), thumb: "https://yt3.googleusercontent.com/a=w60".into() }
    }

    #[test]
    fn an_artist_is_liked_once() {
        let mut l = Library::default();
        assert!(l.is_empty() && !l.loves("a"));
        ["a", "b"].iter().for_each(|a| l.love(&artist(a)));
        assert!(!l.is_empty() && l.artists == ["b", "a"].map(artist));
        // Again takes it back. One without a page can't be found again, so it isn't kept.
        l.love(&artist("b"));
        l.love(&artist(""));
        assert!(l.loves("a") && !l.loves("b") && l.artists.len() == 1);
        // Another's file can't bring any address, and older ones have no artists.
        let odd = from_backup(br#"{"artists":[{"id":"UCa_-1","name":"A","thumb":"https://evil.example/x"},{"id":"../x","name":"B"},{"id":"UCb"}]}"#).unwrap();
        assert!(odd.artists.len() == 1 && odd.artists[0].thumb.is_empty() && odd.artists[0].name == "A");
        assert!(from_backup(br#"{"liked":[{"id":"song-000001"}],"playlists":[]}"#).unwrap().artists.is_empty());
    }

    #[test]
    fn a_backup_only_adds() {
        let s = |n: u32| Song { id: format!("song-{n:06}"), thumb: "https://lh3.googleusercontent.com/a=w60".into(), ..song("x") };
        let mut old = Library::default();
        (1..=3).for_each(|n| _ = old.like(&s(n)));
        let (a, b) = (old.create("Road"), old.create("Sleep"));
        assert!(old.add(a, s(1)) && old.add(a, s(4)) && old.add(b, s(5)));
        ["a", "b"].iter().for_each(|a| old.love(&artist(a)));
        let file = old.backup();

        // On another PC, with some of it there already.
        let mut new = Library::default();
        new.love(&artist("b"));
        new.like(&s(9));
        new.like(&s(2));
        let road = new.create("road");
        assert!(new.add(road, s(7)) && new.add(road, s(4)));
        assert_eq!(new.merge(from_backup(&file).unwrap()), Added { songs: 4, lists: 1, artists: 1 });
        assert_eq!(new.liked, [2, 9, 3, 1].map(s));
        assert_eq!(new.playlist(road).unwrap().songs, [7, 4, 1].map(s));
        assert_eq!((new.playlists.len(), new.playlists[1].name.as_str(), &new.playlists[1].songs), (2, "Sleep", &vec![s(5)]));
        assert_eq!(new.artists, ["b", "a"].map(artist));
        assert_eq!(new.merge(from_backup(&file).unwrap()), Added::default());

        for bad in ["", "hello", "[]", "{}", r#"{"liked":[]}"#, r#"{"liked":[{"id":"../x"}]}"#, r#"{"liked":7}"#] {
            assert!(from_backup(bad.as_bytes()).is_none(), "{bad}");
        }
        // A cover from somewhere else is left out, and the song stays.
        let odd = from_backup(br#"{"liked":[{"id":"song-000001","title":"T","thumb":"https://evil.example/a.googleusercontent.com"}]}"#).unwrap();
        assert_eq!((odd.liked[0].title.as_str(), odd.liked[0].thumb.as_str()), ("T", ""));
    }

    /// A folder of its own for each test.
    fn place(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("sidetune-test-{}-{name}", std::process::id()));
        _ = std::fs::remove_dir_all(&folder);
        folder.join("SideTune").join("library.json")
    }

    fn gone(file: &Path) {
        _ = std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap());
    }

    fn save(l: &mut Library) -> bool {
        let (tell, told) = channel();
        l.save(move |ok| _ = tell.send(ok));
        told.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn comes_back_as_it_was() {
        let file = place("back");
        let (mut l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.is_none() && l.is_empty() && !file.exists());
        l.like(&song("a"));
        l.like(&song("b"));
        let study = l.create("  Study ");
        assert!(l.add(study, song("a")) && l.add(study, song("c")) && !l.add(study, song("a")));
        l.create("Área 51 🎧");
        l.love(&artist("a"));
        assert!(save(&mut l));
        let (again, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.is_none() && again.likes("a") && again.likes("b") && !again.likes("c"));
        assert_eq!(again.liked, [song("b"), song("a")]);
        assert_eq!(again.playlists, l.playlists);
        assert_eq!(again.artists, [artist("a")]);
        assert_eq!(again.playlist(1).unwrap().songs, [song("a"), song("c")]);
        gone(&file);
    }

    #[test]
    fn the_latest_change_wins() {
        let file = place("latest");
        let (mut l, _) = Library::open(Some(file.clone()));
        for i in 0..40 {
            l.like(&song(&i.to_string()));
            l.save(|_| {});
        }
        l.finish();
        assert_eq!(Library::open(Some(file.clone())).0.liked.len(), 40);
        // The slower ones mustn't bring an old version back.
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(Library::open(Some(file.clone())).0.liked.len(), 40);
        assert!(!file.with_extension("new").exists());
        gone(&file);
    }

    #[test]
    fn a_damaged_file_is_kept_and_the_copy_used() {
        let file = place("damaged");
        let (mut l, _) = Library::open(Some(file.clone()));
        l.like(&song("a"));
        assert!(save(&mut l));
        // The next start makes the copy.
        let (mut l, _) = Library::open(Some(file.clone()));
        l.like(&song("b"));
        assert!(save(&mut l));
        std::fs::write(&file, "{\"liked\": [{\"id\": \"a").unwrap();
        let (mut l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.unwrap().contains("older copy"));
        assert_eq!(l.liked, [song("a")]);
        assert!(std::fs::read_to_string(file.with_extension("damaged.json")).unwrap().ends_with("\"a"));
        assert!(save(&mut l) && Library::open(Some(file.clone())).1.is_none());
        // Without a copy, there's nothing to go back to, but it still works.
        std::fs::write(&file, "\0\0\0\0").unwrap();
        std::fs::remove_file(file.with_extension("bak")).unwrap();
        let (mut l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.is_some() && l.is_empty() && save(&mut l));
        gone(&file);
    }

    #[test]
    fn what_cant_be_opened_isnt_overwritten() {
        // A folder in the file's place can't be read, like a file another program has locked.
        let file = place("locked");
        std::fs::create_dir_all(&file).unwrap();
        let (mut l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.unwrap().contains("won't be saved"));
        l.like(&song("a"));
        assert!(!save(&mut l) && file.is_dir());
        l.finish();
        assert!(file.is_dir());
        gone(&file);
        assert!(!save(&mut Library::open(None).0));
    }

    /// (Only Windows keeps others out of a file that's open.)
    #[cfg(windows)]
    #[test]
    fn waits_for_a_file_that_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let file = place("busy");
        let (mut l, _) = Library::open(Some(file.clone()));
        l.like(&song("a"));
        assert!(save(&mut l));
        // Nobody else may touch it for a moment, neither to read nor to replace it.
        let hold = |ms| {
            let f = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                drop(f);
            })
        };
        let busy = hold(200);
        let (mut l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.is_none() && l.likes("a"));
        busy.join().unwrap();
        let busy = hold(200);
        l.like(&song("b"));
        assert!(save(&mut l));
        busy.join().unwrap();
        assert_eq!(Library::open(Some(file.clone())).0.liked.len(), 2);
        gone(&file);
    }

    #[test]
    fn reads_files_of_other_versions() {
        let file = place("versions");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "\u{feff}{\"theme\": 3, \"playlists\": [{\"name\": \"Old\", \"songs\": [{\"id\": \"a\", \"year\": 1999}, {\"title\": \"no id\"}]}, {}]}").unwrap();
        let (l, trouble) = Library::open(Some(file.clone()));
        assert!(trouble.is_none() && l.liked.is_empty() && l.playlists.len() == 2);
        assert_eq!((l.playlists[0].name.as_str(), l.playlists[0].songs.len(), l.playlists[0].songs[0].id.as_str()), ("Old", 1, "a"));
        gone(&file);
    }

    #[test]
    fn names_numbers_and_likes() {
        let mut l = Library::default();
        let (a, b, c) = (l.create("Study"), l.create("study"), l.create("   "));
        let name = |l: &Library, no| l.playlist(no).unwrap().name.clone();
        assert_eq!([name(&l, a), name(&l, b), name(&l, c)], ["Study", "study 2", "My playlist"]);
        // Its own name isn't taken, whatever the capitals.
        l.rename(b, "STUDY 2");
        assert_eq!(name(&l, b), "STUDY 2");
        l.rename(b, &"é".repeat(200));
        assert_eq!(name(&l, b).chars().count(), LONGEST_NAME);
        let (place, list) = l.delete(a).unwrap();
        assert!(l.playlist(a).is_none() && name(&l, c) == "My playlist" && l.delete(a).is_none());
        l.restore(place, list);
        assert_eq!((name(&l, a).as_str(), l.playlists[0].no), ("Study", a));
        // Its name may have been given to another one meanwhile.
        let (place, list) = l.delete(a).unwrap();
        l.create("Study");
        l.restore(place, list);
        assert_eq!((name(&l, a).as_str(), l.playlists[0].no), ("Study 2", a));
        assert!(l.create("New") > c);

        assert_eq!(l.like(&song("x")), None);
        assert_eq!(l.like(&song("y")), None);
        assert_eq!(l.like(&song("x")), Some(1));
        assert!(!l.likes("x") && l.likes("y"));
        // Put back twice is still there once.
        put_back(&mut l.liked, 1, song("x"));
        put_back(&mut l.liked, 1, song("x"));
        assert_eq!(l.liked, [song("y"), song("x")]);
        put_back(&mut l.liked, 9, song("z"));
        assert_eq!(l.liked[2], song("z"));
    }
}
