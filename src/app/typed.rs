//! What the panel shows while something is typed: suggestions, or what was played lately. And
//! what happens with links that are pasted.

use super::*;

use crate::yt::{Hints, Link};

impl App {
    // ---- suggestions ----

    /// The text in the search box has changed.
    pub(super) fn typing(&mut self) {
        if self.page != Page::Name {
            self.no_hints();
            if self.query().is_empty() {
                self.show_lately();
            } else if self.suggests {
                unsafe { SetTimer(Some(self.hwnd), SUGGEST, PAUSE, None) };
            }
        }
        self.redraw();
    }

    /// What was asked for isn't wanted any more.
    pub(super) fn no_hints(&mut self) {
        self.hints_no += 1;
        unsafe { _ = KillTimer(Some(self.hwnd), SUGGEST) };
    }

    /// Nothing was typed for a moment: ask for suggestions. A link is opened right away.
    pub(super) fn suggest(&mut self) {
        self.no_hints();
        let typed = self.query();
        match yt::link(&typed) {
            Some(link) => self.follow(link, false),
            None if typed.is_empty() || self.page == Page::Name => {}
            None => {
                let (hwnd, no) = (self.hwnd.0 as isize, self.hints_no);
                spawn(move || post(hwnd, Event::Hints(no, yt::hints(&typed))));
            }
        }
    }

    pub(super) fn hints_came(&mut self, hints: Result<Hints>) {
        // They don't change under the keyboard's choice.
        if self.selected.is_some() {
            return;
        }
        // Without an answer, what was typed can still be searched.
        let hints = hints.unwrap_or_else(|_| Hints { words: vec![self.query()], ..Hints::default() });
        if self.page != Page::Typing && hints.words.len() < 2 && hints.songs.is_empty() && hints.artists.is_empty() {
            return;
        }
        self.hints = Some(hints);
        self.open(Page::Typing);
        self.roll(0.0, true);
    }

    pub(super) fn hint_lines(&self) -> Vec<Line> {
        let Some(h) = &self.hints else { return vec![] };
        let (words, artists, songs, albums) = (h.words.len(), h.artists.len(), h.songs.len(), h.albums.len());
        (0..words).map(Line::Hint).chain((0..artists).map(Line::Artist)).chain((0..songs).map(Line::Song)).chain((0..albums).map(Line::Album)).collect()
    }

    // ---- links ----

    /// Opens what a link leads to. A song plays if `play`, and is only shown otherwise.
    pub(super) fn follow(&mut self, link: Link, play: bool) {
        self.hints = None;
        let card = |id: String, name: &str| Card { id, name: name.into(), ..Card::default() };
        match link {
            Link::Playlist(id) => return self.show_shelf(Kind::List, card(id, "Playlist")),
            Link::Album(id) => return self.show_shelf(Kind::Album, card(id, "Album")),
            Link::Artist(id) => return self.show_shelf(Kind::Artist, card(id, "Artist")),
            Link::Song(_) | Link::Other => {}
        }
        self.search_no += 1;
        self.results.clear();
        self.artists.clear();
        self.note = None;
        self.visit(Page::Results);
        self.searching = false;
        if let Link::Song(id) = link {
            self.searching = true;
            let (hwnd, no) = (self.hwnd.0 as isize, self.search_no);
            spawn(move || post(hwnd, Event::Linked(no, play, yt::song(&id))));
        } else {
            self.note = Some(("\u{e71b}", "This link can't be opened".into(), "Links from YouTube Music work here"));
        }
    }

    pub(super) fn link_came(&mut self, play: bool, song: Result<Song>) {
        self.searching = false;
        self.touch();
        match song {
            Ok(song) => {
                self.link_done();
                self.first_artist = false;
                self.results = vec![song];
                if play && self.page == Page::Results {
                    return self.pick(0);
                }
                // Enter plays it.
                self.selected = (self.page == Page::Results).then_some(0);
            }
            Err(e) => self.note = Some(("\u{e7ba}", say(&e), "Press Enter to try again")),
        }
        self.redraw();
    }

    /// A link that has been opened doesn't stay in the search box.
    pub(super) fn link_done(&mut self) {
        if self.page != Page::Name && yt::link(&self.query()).is_some() {
            self.write("");
        }
    }

    // ---- what was played lately ----

    /// This page shows what was played lately.
    pub(super) fn lately(&self) -> bool {
        match self.page {
            Page::Home => self.song().is_none(),
            Page::Typing => self.hints.is_none(),
            _ => false,
        }
    }

    /// Opens the first page: what was played lately, even while a song plays.
    pub(super) fn go_home(&mut self) {
        self.visit(if self.song().is_none() { Page::Home } else { Page::Typing });
        self.write("");
        self.hints = None;
        self.roll(0.0, true);
    }

    /// The search box is empty.
    pub(super) fn show_lately(&mut self) {
        self.hints = None;
        if self.page == Page::Typing {
            self.roll(0.0, true);
        } else if !self.history.is_empty() && !self.lately() {
            self.open(Page::Typing);
        }
    }

    pub(super) fn lately_lines(&self) -> Vec<Line> {
        if self.history.is_empty() {
            return vec![];
        }
        let faces = (!self.history.faces(1).is_empty()).then_some(Line::Faces(0));
        [Line::Lately].into_iter().chain(faces).chain((0..self.history.songs.len()).map(Line::Song)).collect()
    }

    /// The artists whose pictures are on this page: the latest, or those the user likes.
    pub(super) fn faces(&self) -> Vec<Card> {
        if self.page == Page::Library { self.library.artists.clone() } else { self.history.faces(MANY_FACES) }
    }

    /// Those on one of the lines with pictures, by their place on the page.
    pub(super) fn faces_on(&self, line: usize) -> Vec<(usize, Card)> {
        self.faces().into_iter().enumerate().skip(line * MANY_FACES).take(MANY_FACES).collect()
    }

    /// Where artist `i` is on their line, which is at `r`.
    pub(super) fn face(&self, i: usize, r: Rc) -> Rc {
        let (i, n) = ((i % MANY_FACES) as i32, MANY_FACES as i32);
        Rc { x: r.x + r.w * i / n, w: r.w / n, ..r }
    }

    /// The song playing has been heard for long enough to be remembered.
    pub(super) fn note(&mut self) {
        self.noted = self.play_no;
        let Some(song) = self.song().cloned() else { return };
        if self.history.add(&song) {
            self.history.save();
            self.roll(self.scroll_to, true);
        }
        if self.history.wonders(&song) {
            let hwnd = self.hwnd.0 as isize;
            spawn(move || {
                let card = if song.by.is_empty() {
                    yt::artist_named(&song.lead().name).ok()
                } else {
                    yt::artist(&song.by).ok().map(|page| Card { id: song.by.clone(), ..page.card })
                };
                if let Some(card) = card {
                    post(hwnd, Event::Face(song, card));
                }
            });
        }
    }

    /// Forgets that a song was played, or all of them.
    pub(super) fn forget(&mut self, id: Option<&str>) {
        let was = self.history.clone();
        match id {
            Some(id) => self.history.remove(id),
            None => self.history = History::default(),
        }
        self.history.save();
        self.roll(self.scroll_to, true);
        self.tell(if id.is_some() { "Song removed".into() } else { "Recently played is cleared".into() }, Some(Offer::Undo(Undo::Forget(was))));
    }
}
