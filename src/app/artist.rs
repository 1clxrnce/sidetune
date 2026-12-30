//! The pages of artists, albums and other people's playlists, and which artists a search shows.

use super::*;

use crate::yt::{Card, Who};

/// How many of an artist's songs their page shows. The rest is one click away.
const POPULAR: usize = 5;
/// How many pages are kept, to go back to.
const KEEP: usize = 12;

/// What a page is about.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Artist,
    Album,
    /// Someone's playlist, by its link.
    List,
}

/// An artist, an album or a playlist that was opened.
pub(super) struct Shelf {
    no: u32,
    kind: Kind,
    page: yt::Shelf,
    /// The page is on its way, and so are the rest of the songs.
    loading: bool,
    pub more: bool,
    /// Why there's nothing to see.
    pub trouble: Option<String>,
}

/// What a search found: songs, the artist that was meant, and other artists.
pub(super) type Found = (Vec<Song>, Option<Card>, Vec<Card>);

/// Looks for songs and artists at the same time.
pub(super) fn search(query: &str) -> Result<Found> {
    let (tell, told) = std::sync::mpsc::channel();
    let q = query.to_owned();
    spawn(move || _ = tell.send(yt::artists(&q)));
    let songs = yt::search(query)?;
    // The songs don't wait long for the artists.
    let artists = told.recv_timeout(Duration::from_millis(1200)).ok().and_then(Result::ok).unwrap_or_default();
    let (first, others) = yt::worthy(query, artists);
    Ok((songs, first, others))
}

impl App {
    pub(super) fn shelf(&self, no: u32) -> Option<&Shelf> {
        self.shelves.iter().find(|s| s.no == no)
    }

    fn shelf_mut(&mut self, no: u32) -> Option<&mut Shelf> {
        self.shelves.iter_mut().find(|s| s.no == no)
    }

    /// What this page is about.
    pub(super) fn open_shelf(&self) -> Option<&Shelf> {
        match self.page {
            Page::Songs(Place::Shelf(no) | Place::Every(no)) => self.shelf(no),
            _ => None,
        }
    }

    /// Opens the page of an artist, an album or a playlist. Without its link, an artist is looked
    /// up by the name.
    pub(super) fn show_shelf(&mut self, kind: Kind, card: Card) {
        let known = |s: &&Shelf| s.kind == kind && s.trouble.is_none() && if card.id.is_empty() { s.page.card.name == card.name } else { s.page.card.id == card.id };
        if let Some(no) = self.shelves.iter().find(known).map(|s| s.no) {
            self.open(Page::Songs(Place::Shelf(no)));
            return self.link_done();
        }
        self.last_shelf += 1;
        let (hwnd, no, find) = (self.hwnd.0 as isize, self.last_shelf, card.clone());
        self.shelves.push(Shelf { no, kind, page: yt::Shelf { card, ..Default::default() }, loading: true, more: false, trouble: None });
        self.open(Page::Songs(Place::Shelf(no)));
        if self.shelves.len() > KEEP {
            let behind = |s: &Shelf| self.trail.iter().any(|(p, _)| matches!(p, Page::Songs(Place::Shelf(n) | Place::Every(n)) if *n == s.no));
            if let Some(i) = self.shelves.iter().position(|s| s.no != no && !behind(s)) {
                self.shelves.remove(i);
            }
        }
        spawn(move || {
            let load = || -> Result<yt::Shelf> {
                match kind {
                    Kind::Artist => {}
                    Kind::Album => return yt::album(&find.id),
                    Kind::List => return yt::playlist(&find.id),
                }
                let mut card = find;
                if card.id.is_empty() {
                    card = yt::artist_named(&card.name)?;
                }
                let mut page = yt::artist(&card.id)?;
                page.card.id = card.id;
                Ok(page)
            };
            post(hwnd, Event::Shelf(no, load()));
        });
    }

    /// Opens the page of one of the song's artists.
    pub(super) fn go_to_artist(&mut self, song: &Song, i: usize) {
        if let Some(Who { name, id }) = song.people().into_iter().nth(i) {
            self.show_shelf(Kind::Artist, Card { id, name, ..Card::default() });
        }
    }

    /// The song's artists, by their place, without the one whose page this is.
    pub(super) fn other_artists(&self, song: &Song) -> Vec<Do> {
        let here = self.open_shelf().filter(|s| s.kind == Kind::Artist && self.page != Page::Home).map(|s| &s.page.card);
        let is_here = |w: &Who| here.is_some_and(|c| c.id == w.id || c.name == w.name);
        song.people().iter().enumerate().filter(|(_, w)| !w.name.is_empty() && !is_here(w)).map(|(i, _)| Do::Who(i)).take(MOST_ARTISTS).collect()
    }

    /// Asks which of the song's artists to go to.
    pub(super) fn ask_artist(&mut self, song: Song, line: Option<usize>, by: Rc) {
        let items = self.other_artists(&song);
        self.show_menu(Topic::Song(song), items, line, by, false);
    }

    /// Finds out who a song is by, one by one, if that isn't known.
    pub(super) fn look_up_artists(&self, song: Option<&Song>) {
        let Some(id) = song.filter(|s| s.crowded()).map(|s| s.id.clone()) else { return };
        let hwnd = self.hwnd.0 as isize;
        spawn(move || {
            if let Ok(song) = yt::song(&id) {
                post(hwnd, Event::Artists(song));
            }
        });
    }

    /// It's known now who this song is by, wherever it is.
    pub(super) fn artists_came(&mut self, song: &Song) {
        self.queue.learn(song);
        if let Some(Menu { about: Topic::Song(s), .. }) = &mut self.menu {
            s.learn(song);
        }
        if self.history.learn(song) {
            self.history.save();
        }
        if self.library.learn(song) {
            self.keep();
        }
        self.redraw();
    }

    /// The names under the song's title: what's shown of them, and what can be clicked, with its
    /// place in the text. Names that don't fit are behind "+2 more".
    pub(super) fn names(song: &Song, room: i32, wide: impl Fn(&str) -> i32) -> (String, Vec<(Hit, i32, i32)>) {
        let text = &song.artist;
        let (mut ends, mut from) = (vec![], 0);
        for w in &song.who {
            let Some(at) = text[from..].find(&w.name).map(|at| from + at) else { break };
            from = at + w.name.len();
            ends.push((at, from));
        }
        let (all, whole) = (ends.len(), wide(text));
        if all < 2 || all < song.who.len() {
            return (text.clone(), vec![(Hit::By(0), 0, whole.min(room))]);
        }
        let (mut shown, mut fit) = (text.clone(), all);
        while wide(&shown) > room {
            fit -= 1;
            if fit == 0 {
                // Not even one fits.
                return (text.clone(), vec![(Hit::Artists, 0, room)]);
            }
            shown = format!("{} +{} more", &text[..ends[fit - 1].1], all - fit);
        }
        let spot = |hit, from: usize, to: usize| (hit, wide(&shown[..from]), wide(&shown[..to]) - wide(&shown[..from]));
        let mut spots: Vec<_> = ends[..fit].iter().enumerate().map(|(i, e)| spot(Hit::By(i), e.0, e.1)).collect();
        if fit < all {
            spots.push(spot(Hit::Artists, ends[fit - 1].1 + 1, shown.len()));
        }
        (shown, spots)
    }

    /// The page has come.
    pub(super) fn shelf_came(&mut self, no: u32, page: Result<yt::Shelf>) {
        let hwnd = self.hwnd.0 as isize;
        let Some(s) = self.shelf_mut(no) else { return };
        s.loading = false;
        match page {
            Ok(mut page) => {
                // What the list said that was clicked counts, if the page doesn't say it.
                let old = std::mem::take(&mut s.page.card);
                if page.card.id.is_empty() {
                    page.card.id = old.id;
                }
                if page.card.about.is_empty() {
                    page.card.about = old.about;
                }
                if !old.thumb.is_empty() {
                    page.card.thumb = old.thumb;
                }
                if let Some(list) = page.all.clone() {
                    s.more = true;
                    let times = if s.kind == Kind::List { 20 } else { 5 };
                    spawn(move || post(hwnd, Event::Every(no, yt::songs(&list, times).unwrap_or_default())));
                }
                s.page = page;
                self.link_done();
            }
            Err(e) => s.trouble = Some(say(&e)),
        }
        self.roll(self.scroll_to, true);
    }

    /// The rest of the songs have come. For an artist, only these say how long the first ones are.
    pub(super) fn every_came(&mut self, no: u32, all: Vec<Song>) {
        let Some(s) = self.shelf_mut(no) else { return };
        s.more = false;
        let known = std::mem::take(&mut s.page.songs);
        let first = known.iter().map(|k| all.iter().find(|a| a.id == k.id).unwrap_or(k).clone());
        let rest = all.iter().filter(|a| !known.iter().any(|k| k.id == a.id)).cloned();
        let mut songs: Vec<Song> = first.chain(rest).collect();
        yt::only_once(&mut songs);
        s.page.songs = songs.clone();
        self.queue.widen(&known, &songs);
        self.roll(self.scroll_to, true);
    }

    // ---- lines ----

    pub(super) fn found_lines(&self) -> Vec<Line> {
        let first = self.first_artist as usize;
        let others = first..self.artists.len();
        let head = if first > 0 { "More artists" } else { "Artists" };
        let head = (!others.is_empty()).then_some(Line::Label(head));
        (0..first).map(Line::Artist).chain((0..self.results.len()).map(Line::Song)).chain(head).chain(others.map(Line::Artist)).collect()
    }

    pub(super) fn shelf_lines(&self, no: u32) -> Vec<Line> {
        let Some(s) = self.shelf(no) else { return vec![] };
        let (songs, albums, singles) = (s.page.songs.len(), s.page.albums.len(), s.page.singles.len());
        if s.kind != Kind::Artist {
            return (0..songs).map(Line::Song).collect();
        }
        let mut lines: Vec<Line> = (0..songs.min(POPULAR)).map(Line::Song).collect();
        if s.more || songs > POPULAR {
            lines.push(Line::Every);
        }
        for (name, cards) in [("Albums", 0..albums), ("Singles & EPs", albums..albums + singles)] {
            if !cards.is_empty() {
                lines.push(Line::Label(name));
                lines.extend(cards.map(Line::Album));
            }
        }
        lines
    }

    /// This page is a playlist that can be kept, now that all of it is here.
    pub(super) fn savable(&self) -> bool {
        matches!(self.page, Page::Songs(Place::Shelf(_))) && self.open_shelf().is_some_and(|s| s.kind == Kind::List && !s.loading && !s.more && !s.page.songs.is_empty())
    }

    /// The library has a playlist with exactly these songs.
    pub(super) fn has_saved(&self) -> bool {
        let ids = || self.songs().iter().map(|s| &s.id);
        self.library.playlists.iter().any(|p| p.songs.iter().map(|s| &s.id).eq(ids()))
    }

    /// Keeps the playlist on this page in the library.
    pub(super) fn save_shelf(&mut self) {
        if self.has_saved() {
            return self.tell("It's in your library already".into(), None);
        }
        let Some((name, songs)) = self.open_shelf().map(|s| (s.page.card.name.clone(), s.page.songs.clone())) else { return };
        let no = self.library.create(&name);
        if let Some(p) = self.library.playlist_mut(no) {
            p.songs = songs;
        }
        self.keep();
        self.tell("Saved to your library".into(), None);
    }

    /// The artist whose page this is, now that it's here.
    pub(super) fn artist_here(&self) -> Option<&Card> {
        let s = self.open_shelf().filter(|s| s.kind == Kind::Artist && !s.loading && s.trouble.is_none())?;
        Some(&s.page.card).filter(|c| !c.id.is_empty())
    }

    /// Likes an artist, or stops liking them.
    pub(super) fn love(&mut self, artist: Card) {
        self.library.love(&artist);
        self.keep();
        self.redraw();
    }

    /// The artist or album on a line.
    pub(super) fn card_on(&self, line: Line) -> Option<&Card> {
        match line {
            Line::Artist(i) if self.page == Page::Typing => self.hints.as_ref()?.artists.get(i),
            Line::Album(i) if self.page == Page::Typing => self.hints.as_ref()?.albums.get(i),
            Line::Artist(i) => self.artists.get(i),
            Line::Album(i) => {
                let p = &self.open_shelf()?.page;
                p.albums.iter().chain(&p.singles).nth(i)
            }
            _ => None,
        }
    }
}

impl Shelf {
    pub(super) fn songs(&self) -> &[Song] {
        &self.page.songs
    }

    pub(super) fn card(&self) -> &Card {
        &self.page.card
    }

    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    /// The smaller line under its name.
    pub(super) fn about(&self) -> String {
        match self.kind {
            Kind::List if self.loading || self.trouble.is_some() => String::new(),
            Kind::List if self.more => format!("{} songs, and more…", self.page.songs.len()),
            Kind::List => count(self.page.songs.len()),
            _ => self.page.card.about.clone(),
        }
    }

    pub(super) fn loading(&self) -> bool {
        self.loading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_a_link() {
        let song = |artist: &str, who: &[(&str, &str)]| Song { artist: artist.into(), by: "UCa".into(), who: who.iter().map(|w| Who { name: w.0.into(), id: w.1.into() }).collect(), ..Song::default() };
        // (Every letter is 1 wide.)
        let names = |s: &Song, room| App::names(s, room, |t| t.chars().count() as i32);
        let four = song("Snoop, Tori, Satoshi & Ado", &[("Snoop", "UCa"), ("Tori", "UCb"), ("Satoshi", ""), ("Ado", "UCd")]);
        assert_eq!(names(&four, 26), (four.artist.clone(), vec![(Hit::By(0), 0, 5), (Hit::By(1), 7, 4), (Hit::By(2), 13, 7), (Hit::By(3), 23, 3)]));
        assert_eq!(names(&four, 25), ("Snoop, Tori +2 more".into(), vec![(Hit::By(0), 0, 5), (Hit::By(1), 7, 4), (Hit::Artists, 12, 7)]));
        assert_eq!(names(&four, 13), ("Snoop +3 more".into(), vec![(Hit::By(0), 0, 5), (Hit::Artists, 6, 7)]));
        assert_eq!(names(&four, 12), (four.artist.clone(), vec![(Hit::Artists, 0, 12)]));
        // One name inside another, and one artist whose name looks like several.
        let two = song("Ado & Adora", &[("Ado", "UCa"), ("Adora", "UCb")]);
        assert_eq!(names(&two, 99).1, [(Hit::By(0), 0, 3), (Hit::By(1), 6, 5)]);
        let one = song("Earth, Wind & Fire", &[("Earth, Wind & Fire", "UCa")]);
        assert_eq!(names(&one, 99).1, [(Hit::By(0), 0, 18)]);
        // Not looked up yet, and too long.
        assert_eq!(names(&song("A & B", &[]), 4), ("A & B".into(), vec![(Hit::By(0), 0, 4)]));
    }
}
