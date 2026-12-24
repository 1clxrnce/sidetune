//! The pages of artists and albums, and which artists a search shows.

use super::*;

use crate::yt::Card;

/// How many of an artist's songs their page shows. The rest is one click away.
const POPULAR: usize = 5;
/// How many pages are kept, to go back to.
const KEEP: usize = 12;

/// An artist or an album that was opened.
pub(super) struct Shelf {
    no: u32,
    /// Whose page it is. An album otherwise.
    artist: bool,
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

    /// The artist or album on this page.
    pub(super) fn open_shelf(&self) -> Option<&Shelf> {
        match self.page {
            Page::Songs(Place::Shelf(no) | Place::Every(no)) => self.shelf(no),
            _ => None,
        }
    }

    /// Opens the page of an artist or an album. Without its link, it's looked up by the name.
    pub(super) fn show_shelf(&mut self, artist: bool, card: Card) {
        let known = |s: &&Shelf| s.artist == artist && s.trouble.is_none() && if card.id.is_empty() { s.page.card.name == card.name } else { s.page.card.id == card.id };
        if let Some(no) = self.shelves.iter().find(known).map(|s| s.no) {
            return self.open(Page::Songs(Place::Shelf(no)));
        }
        self.last_shelf += 1;
        let (hwnd, no, find) = (self.hwnd.0 as isize, self.last_shelf, card.clone());
        self.shelves.push(Shelf { no, artist, page: yt::Shelf { card, ..Default::default() }, loading: true, more: false, trouble: None });
        self.open(Page::Songs(Place::Shelf(no)));
        if self.shelves.len() > KEEP {
            let behind = |s: &Shelf| self.trail.iter().any(|(p, _)| matches!(p, Page::Songs(Place::Shelf(n) | Place::Every(n)) if *n == s.no));
            if let Some(i) = self.shelves.iter().position(|s| s.no != no && !behind(s)) {
                self.shelves.remove(i);
            }
        }
        spawn(move || {
            let load = || -> Result<yt::Shelf> {
                if !artist {
                    return yt::album(&find.id);
                }
                let mut card = find;
                if card.id.is_empty() {
                    card = yt::artists(&card.name)?.into_iter().next().ok_or_else(|| anyhow::anyhow!("Nothing found for this artist"))?;
                }
                let mut page = yt::artist(&card.id)?;
                page.card.id = card.id;
                Ok(page)
            };
            post(hwnd, Event::Shelf(no, load()));
        });
    }

    pub(super) fn go_to_artist(&mut self, song: Song) {
        self.show_shelf(true, Card { id: song.by, name: song.artist, ..Card::default() });
    }

    /// The song's artist is the one on this page.
    pub(super) fn at_artist(&self, song: &Song) -> bool {
        self.open_shelf().is_some_and(|s| s.artist && (s.page.card.id == song.by || s.page.card.name == song.artist))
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
                    spawn(move || post(hwnd, Event::Every(no, yt::songs(&list).unwrap_or_default())));
                }
                s.page = page;
            }
            Err(e) => s.trouble = Some(say(&e)),
        }
        self.roll(self.scroll_to, true);
    }

    /// The rest of an artist's songs have come. Only these say how long the first ones are.
    pub(super) fn every_came(&mut self, no: u32, all: Vec<Song>) {
        let Some(s) = self.shelf_mut(no) else { return };
        s.more = false;
        let known = std::mem::take(&mut s.page.songs);
        let first = known.iter().map(|k| all.iter().find(|a| a.id == k.id).unwrap_or(k).clone());
        let rest = all.iter().filter(|a| !known.iter().any(|k| k.id == a.id)).cloned();
        let songs: Vec<Song> = first.chain(rest).collect();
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
        if !s.artist {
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

    /// The artist or album on a line.
    pub(super) fn card_on(&self, line: Line) -> Option<&Card> {
        match line {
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

    pub(super) fn is_artist(&self) -> bool {
        self.artist
    }

    pub(super) fn loading(&self) -> bool {
        self.loading
    }
}
