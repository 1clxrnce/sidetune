//! What the panel looks like.

use super::*;
use crate::draw::INK;

const SHUFFLE: &str = "\u{e8b1}";
/// A cover that fills the top of the player is a bit wider than that.
const BIG_ART: i32 = 346;

/// From 0 to 1 between two places, without corners.
fn soft(at: f32, from: f32, to: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl App {
    #[cfg(windows)]
    pub(super) fn paint(&self, dc: HDC) {
        if let Ok(mut c) = Canvas::new(dc, self.px(WIDTH), self.px(HEIGHT)) {
            self.paint_on(&mut c, false);
            c.show(dc);
        }
    }

    /// Paints everything but the text in the search box, which is a window of its own. With
    /// `bare` the song's cover is missing.
    pub(super) fn paint_on(&self, c: &mut Canvas, bare: bool) {
        c.fill(&self.look.back);
        if self.fills_top() {
            self.paint_large_cover(c);
        }
        self.paint_top(c);
        match self.page {
            _ if self.lately() && self.history.is_empty() => self.paint_welcome(c),
            Page::Home if self.on_song() => self.paint_song(c, bare),
            Page::Results => self.paint_results(c),
            Page::Queue => self.paint_queue(c),
            Page::Home | Page::Typing | Page::Library | Page::Choose => self.paint_rows(c),
            Page::Songs(place) => self.paint_songs(c, place),
            Page::Name => self.paint_name(c),
            Page::Options(_) => self.paint_options(c),
        }
        if self.mini() {
            self.paint_mini(c);
        }
        self.paint_toast(c);
        self.paint_menu(c);
    }

    /// The text in the search box, where Windows draws it.
    pub(super) fn paint_typed(&self, c: &Canvas) {
        let (text, r, (x, y)) = (side::text(self.edit), self.typing_place(), side::text_corner(self.edit));
        let (text, color) = if text.is_empty() { (HINT.get(), draw::hint(self.look.field)) } else { (text.as_str(), TEXT) };
        c.text_at(text, (r.x + x, r.y + y), r, self.fonts.text, color);
    }

    /// Where the song's cover is.
    pub(super) fn art_place(&self) -> Rc {
        if self.large_art { self.rc((WIDTH - BIG_ART) / 2, 0, BIG_ART, BIG_ART) } else { self.rc((WIDTH - SMALL_ART) / 2, COVER_TOP, SMALL_ART, SMALL_ART) }
    }

    /// How much room the times have beside the bar, under the small cover.
    fn time_room(&self) -> i32 {
        match self.song().map_or(0, |s| s.secs) {
            0..600 => 31,
            600..3600 => 38,
            _ => 50,
        }
    }

    /// Where the player's controls are under the small cover: the bar, how it's played, and the rest.
    /// There's 12 between them, as Apple advises.
    pub(super) fn below_cover(&self, hit: Hit) -> Option<Rc> {
        let left = (WIDTH - SMALL_ART) / 2;
        let right = WIDTH - left;
        // (An icon is 6 smaller than its button on every side.)
        let (first, last, mid) = (left - 6, right + 6 - 28, WIDTH / 2);
        let apart = (mid - first - 14) / 2;
        Some(match hit {
            Hit::Like => self.rc(right + 8 - 32, 290, 32, 32),
            Hit::Bar => self.rc(left + self.time_room(), 328, SMALL_ART - 2 * self.time_room(), 16),
            Hit::Shuffle => self.rc(first, 356, 28, 28),
            Hit::Prev => self.rc(mid - apart - 20, 350, 40, 40),
            Hit::Play => self.rc(mid - 20, 350, 40, 40),
            Hit::Next => self.rc(mid + apart - 20, 350, 40, 40),
            Hit::Repeat => self.rc(last, 356, 28, 28),
            Hit::Mute => self.rc(first, 397, 28, 26),
            Hit::Volume => self.rc(first + 32, 400, last - 64 - 10 - first - 32, 20),
            Hit::Words => self.rc(last - 64, 396, 28, 28),
            Hit::AddTo => self.rc(last - 32, 396, 28, 28),
            Hit::Queue => self.rc(last, 396, 28, 28),
            _ => return None,
        })
    }

    /// The cover fills the top of the player now.
    pub(super) fn fills_top(&self) -> bool {
        self.large_art && self.on_song() && !self.wants_words
    }

    /// How much of the panel's background is over such a cover at this height: more and more
    /// behind the song's name, and all of it below the bar.
    pub(super) fn cover_veil(y: f32) -> f32 {
        soft(y, 254.0, 345.0)
    }

    /// How bright it may be there, so that the name can be read.
    pub(super) fn cover_most(y: f32) -> f32 {
        255.0 - 147.0 * soft(y, 224.0, 274.0) - 30.0 * soft(y, 282.0, 298.0)
    }

    /// The names under the title. (They stand on the cover too, if it fills the top.)
    pub(super) fn by_color(look: &Look, on_cover: bool) -> u32 {
        if on_cover { draw::mix(look.dim, WHITE, 0.5) } else { look.dim }
    }

    /// How much darker it is behind the buttons above.
    pub(super) fn cover_shade(y: f32) -> f32 {
        0.62 * (1.0 - soft(y, 36.0, 92.0))
    }

    fn paint_large_cover(&self, c: &mut Canvas) {
        let r = self.art_place();
        match self.art().map(|a| &a.big).filter(|p| p.size == r.w) {
            Some(p) => {
                c.picture(r, 0.0, p);
                let scale = 96.0 / self.dpi as f32;
                c.shade(r, |y| App::cover_shade((r.y + y) as f32 * scale));
                c.sink(r, &self.look.back, |y| (App::cover_veil((r.y + y) as f32 * scale), App::cover_most((r.y + y) as f32 * scale)));
            }
            None => c.text("\u{ec4f}", self.rc(0, 64, WIDTH, ART), self.fonts.icon_big, self.look.dim, Align::Center),
        }
    }

    pub(super) fn progress(&self) -> f32 {
        if self.length() > 0.0 { (self.pos.as_secs_f32() / self.length()).clamp(0.0, 1.0) } else { 0.0 }
    }

    /// The soft patch behind a button the mouse is on.
    fn lit(&self, c: &mut Canvas, hit: Hit) -> Rc {
        let r = self.place(hit);
        if self.hover == hit && r.w > 0 {
            c.round(r, r.h as f32 / 2.0, WHITE, 0.12);
        }
        r
    }

    fn icon(&self, c: &mut Canvas, hit: Hit, icon: &str, font: HFONT, color: u32) {
        let r = self.lit(c, hit);
        c.text(icon, r, font, if self.hover == hit && color == self.look.dim { TEXT } else { color }, Align::Center);
    }

    fn paint_top(&self, c: &mut Canvas) {
        // (Gray would be hard to see on a cover.)
        let (f, dim) = (&self.fonts, if self.fills_top() { TEXT } else { self.look.dim });
        let field = self.place(Hit::Field);
        let naming = self.page == Page::Name;
        if naming {
            c.round(field.grown(self.px(2)), field.h as f32, self.look.accent, 1.0);
        }
        c.round(field, field.h as f32 / 2.0, self.look.field, 1.0);
        let hint = draw::hint(self.look.field);
        c.text(if naming { "\u{e70f}" } else { "\u{e721}" }, Rc { x: field.x + self.px(4), w: self.px(32), ..field }, f.icon, hint, Align::Center);
        self.icon(c, Hit::Clear, "\u{e711}", f.icon_small, hint);
        let library = matches!(self.page, Page::Library | Page::Songs(Place::Liked | Place::Recent | Place::Playlist(_)));
        self.icon(c, Hit::Home, "\u{e80f}", f.icon, if self.lately() { self.look.accent } else { dim });
        self.icon(c, Hit::Library, "\u{e8f1}", f.icon, if library { self.look.accent } else { dim });
        self.icon(c, Hit::More, "\u{e712}", f.icon, if self.on_options() { self.look.accent } else { dim });
        if self.renewable() && !self.on_options() {
            let r = self.place(Hit::More);
            let d = self.px(7);
            c.round(Rc { x: r.x + r.w - d, y: r.y + self.px(2), w: d, h: d }, d as f32 / 2.0, self.look.accent, 1.0);
        }
        self.icon(c, Hit::Quit, "\u{e8bb}", f.icon_small, dim);
        if let Some((title, more)) = self.title() {
            self.icon(c, Hit::Back, "\u{e72b}", f.icon_small, dim);
            let lines = if more.is_empty() { [54, 0] } else { [46, 66] };
            // (The library is one of the places above, so nothing leads back from it.)
            let mut x = if self.place(Hit::Back).w > 0 { 48 } else { 16 };
            if let Some(s) = self.open_shelf().filter(|s| s.kind() != Kind::List) {
                let r = self.rc(46, 53, THUMB, THUMB);
                self.paint_cover(c, r, if s.kind() == Kind::Artist { r.w as f32 / 2.0 } else { self.px(8) as f32 }, self.covers.get(&s.card().thumb));
                x += 46;
            }
            // Up to the first button.
            let end = [Hit::About, Hit::Save, Hit::Love, Hit::PlayAll, Hit::MixAll].map(|h| self.place(h)).into_iter().filter(|r| r.w > 0).map(|r| r.x).min().unwrap_or(self.px(WIDTH - 14));
            let line = |y| Rc { w: end - self.px(x + 4), ..self.rc(x, y, 0, 36) };
            // (Beside many buttons, a long name is smaller.)
            let font = if c.width(&title, f.title) > line(0).w { f.bold } else { f.title };
            c.text(&title, line(lines[0]), font, TEXT, Align::Left);
            let more = if self.artist_here().is_some() { more.trim_end_matches(" a month") } else { &more };
            c.text(more, line(lines[1]), f.small, dim, Align::Left);
            self.icon(c, Hit::MixAll, SHUFFLE, f.icon, dim);
            let play = self.place(Hit::PlayAll);
            if play.w > 0 {
                let r = if self.hover == Hit::PlayAll { play } else { play.grown(-self.px(2)) };
                c.round(r, r.h as f32 / 2.0, self.look.accent, 1.0);
                c.play(play, self.px(12) as f32, INK);
            }
            self.icon(c, Hit::About, "\u{e712}", f.icon, dim);
            if let Some(card) = self.artist_here() {
                self.paint_heart(c, Hit::Love, self.place(Hit::Love), self.library.loves(&card.id));
            }
            if self.savable() {
                let (icon, color) = if self.has_saved() { ("\u{e73e}", self.look.accent) } else { ("\u{e710}", dim) };
                self.icon(c, Hit::Save, icon, f.icon, color);
            }
        }
    }

    /// A picture in the middle of the panel (the cat without an `icon`) with a line or two under it.
    fn paint_message(&self, c: &mut Canvas, icon: &str, title: &str, more: &str) {
        let area = self.list_area();
        let y = (area.y + area.h / 2) * 96 / self.dpi - 78;
        let disc = self.rc(WIDTH / 2 - 38, y, 76, 76);
        if icon.is_empty() {
            c.round(self.rc(WIDTH / 2 - 46, y - 18, 92, 92), self.px(46) as f32, WHITE, 0.1);
            c.stamp(self.rc(0, y, WIDTH, 80), self.cat.get_or_init(|| Stamp::cat(self.px(120))));
        } else {
            c.round(disc, disc.w as f32 / 2.0, WHITE, 0.08);
            c.text(icon, disc, self.fonts.icon_big, self.look.accent, Align::Center);
        }
        c.text(title, self.rc(16, y + 92, WIDTH - 32, 24), self.fonts.title, TEXT, Align::Center);
        c.text(more, self.rc(16, y + 118, WIDTH - 32, 18), self.fonts.small, self.look.dim, Align::Center);
    }

    fn paint_welcome(&self, c: &mut Canvas) {
        self.paint_message(c, "", "What do you want to hear?", "Type a song or an artist, then press Enter");
        if !self.pinned && !self.mini() {
            c.text("Slides away by itself. Right-click to keep it open.", self.rc(8, HEIGHT - 36, WIDTH - 16, 18), self.fonts.small, self.look.dim, Align::Center);
        }
    }

    fn paint_cover(&self, c: &mut Canvas, r: Rc, radius: f32, pic: Option<&Picture>) {
        match pic {
            Some(p) => c.picture(Rc { w: p.size, h: p.size, ..r }, radius, p),
            None => {
                c.round(r, radius, WHITE, 0.08);
                c.text("\u{ec4f}", r, if r.w > self.px(60) { self.fonts.icon_big } else { self.fonts.icon }, self.look.dim, Align::Center);
            }
        }
    }

    /// The current song's cover, unless what's here is still the last song's.
    pub(super) fn art(&self) -> Option<&Cover> {
        self.art.as_deref().filter(|a| self.song().is_some_and(|s| s.thumb == a.url))
    }

    /// The line under a song's title: who it's by, or what went wrong.
    fn about(&self) -> (&str, u32) {
        if self.trouble.is_empty() { (self.song().map_or("", |s| &s.artist), self.look.dim) } else { (&self.trouble, self.look.accent) }
    }

    fn paint_song(&self, c: &mut Canvas, bare: bool) {
        let Some(song) = self.song() else { return };
        let (f, dim) = (&self.fonts, self.look.dim);
        if self.wants_words {
            self.paint_words(c);
        } else if !bare && !self.large_art {
            let (art, radius) = (self.art_place(), self.px(14) as f32);
            let cover = self.art().map(|a| &a.big).filter(|p| p.size == art.w);
            // (It would be seen through the place of a cover that's on its way.)
            if cover.is_some() {
                c.shadow(Rc { y: art.y + self.px(6), ..art }, radius, self.px(26), 0.45);
            }
            self.paint_cover(c, art, radius, cover);
        }

        // On a large cover the names are in the middle, and under a small one they begin where it does.
        let (small, edge) = (!self.large_art, (WIDTH - SMALL_ART) / 2);
        let side = if small { Align::Left } else { Align::Center };
        if small {
            let line = self.rc(edge, 285, SMALL_ART - 32, 24);
            c.text(&song.title, line, if c.width(&song.title, f.title) > line.w { f.bold } else { f.title }, TEXT, side);
        } else {
            c.text(&song.title, self.rc(20, 269, WIDTH - 40, 24), f.title, TEXT, side);
        }
        let (about, color) = self.about();
        let color = if self.trouble.is_empty() { App::by_color(&self.look, self.fills_top()) } else { color };
        let line = if small { self.rc(edge, 307, SMALL_ART - 32, 18) } else { self.rc(20, 293, WIDTH - 40, 18) };
        if self.trouble.is_empty() {
            // (Every name leads to that artist.)
            let (names, mut spots) = App::names(song, line.w, |t| c.width(t, f.small));
            let left = line.x + if small { 0 } else { (line.w - c.width(&names, f.small)).max(0) / 2 };
            spots.iter_mut().for_each(|s| s.1 += left);
            c.text(&names, line, f.small, color, side);
            if let Some(&(_, x, w)) = spots.iter().find(|s| s.0 == self.hover) {
                let over = Rc { x, w, ..line };
                c.clip(Some(over));
                c.text(&names, line, f.small, TEXT, side);
                c.clip(None);
                c.round(Rc { y: line.y + line.h - self.px(2), h: 1, ..over }, 0.0, TEXT, 0.7);
            }
            *self.by_spots.borrow_mut() = spots;
        } else {
            c.text(about, line, f.small, color, side);
        }

        let dragging = self.drag == Some(Hit::Bar);
        let at = if dragging { self.drag_to } else { self.progress() };
        self.slider(c, Hit::Bar, at, self.look.accent);
        let now = if dragging { (at * self.length()) as u64 } else { self.pos.as_secs() };
        let now = match self.loading && !dragging {
            true if !small => "Loading…".into(),
            // (There's only room for a time. After a jump that's where it goes on.)
            true if now == 0 => "…".into(),
            _ => clock(now),
        };
        let times = if small { self.rc(edge, 328, SMALL_ART, 16) } else { self.rc(24, 331, WIDTH - 48, 16) };
        c.text(&now, times, f.small, dim, Align::Left);
        if song.secs > 0 {
            c.text(&clock(song.secs.into()), times, f.small, dim, Align::Right);
        }

        for (hit, back) in [(Hit::Prev, true), (Hit::Next, false)] {
            let r = self.lit(c, hit);
            c.skip(r, self.px(15) as f32, back, TEXT);
        }
        let play = self.place(Hit::Play);
        let play = if self.hover == Hit::Play { play.grown(self.px(2)) } else { play };
        c.round(play, play.h as f32 / 2.0, TEXT, 1.0);
        self.paint_play(c, play, if small { 16 } else { 18 }, INK);

        self.icon(c, Hit::Queue, "\u{e90b}", f.icon, if self.queue.next().iter().any(|e| e.why == Why::Added) { self.look.accent } else { dim });
        self.paint_heart(c, Hit::Like, self.place(Hit::Like), self.library.likes(&song.id));
        self.icon(c, Hit::Words, "\u{e720}", f.icon, if self.wants_words { self.look.accent } else { dim });
        self.icon(c, Hit::AddTo, "\u{ecc8}", f.icon, dim);
        self.icon(c, Hit::Shuffle, SHUFFLE, f.icon, if self.queue.shuffle { self.look.accent } else { dim });
        let repeat = self.queue.repeat;
        self.icon(c, Hit::Repeat, if repeat == Repeat::One { "\u{e8ed}" } else { "\u{e8ee}" }, f.icon, if repeat == Repeat::Off { dim } else { self.look.accent });
        self.icon(c, Hit::Mute, self.speaker(), f.icon, dim);
        self.slider(c, Hit::Volume, if self.muted { 0.0 } else { self.volume }, draw::mix(dim, WHITE, 0.4));
    }

    fn paint_heart(&self, c: &mut Canvas, hit: Hit, r: Rc, liked: bool) {
        if self.hover == hit {
            c.round(r, r.h as f32 / 2.0, WHITE, 0.12);
        }
        let (icon, color) = if liked { ("\u{eb52}", self.look.accent) } else { ("\u{eb51}", if self.hover == hit { TEXT } else { self.look.dim }) };
        c.text(icon, r, self.fonts.icon, color, Align::Center);
    }

    fn paint_play(&self, c: &mut Canvas, r: Rc, size: i32, color: u32) {
        let size = self.px(size) as f32;
        if self.paused { c.play(r, size, color) } else { c.pause(r, size, color) }
    }

    fn speaker(&self) -> &'static str {
        match self.volume {
            _ if self.muted => "\u{e74f}",
            0.0 => "\u{e74f}",
            v if v < 0.34 => "\u{e993}",
            v if v < 0.67 => "\u{e994}",
            _ => "\u{e995}",
        }
    }

    fn slider(&self, c: &mut Canvas, hit: Hit, at: f32, color: u32) {
        let r = self.place(hit);
        let active = self.hover == hit || self.drag == Some(hit);
        let thick = self.px(if active { 6 } else { 4 });
        let track = Rc { y: r.y + (r.h - thick) / 2, h: thick, ..r };
        c.round(track, thick as f32 / 2.0, WHITE, 0.17);
        let w = (r.w as f32 * at) as i32;
        if w > 0 {
            c.round(Rc { w: w.max(thick), ..track }, thick as f32 / 2.0, color, 1.0);
        }
        if active {
            let d = self.px(12);
            c.round(Rc { x: r.x + ((r.w - d) as f32 * at) as i32, y: r.y + (r.h - d) / 2, w: d, h: d }, d as f32, WHITE, 1.0);
        }
    }

    fn paint_results(&self, c: &mut Canvas) {
        if self.searching {
            self.paint_waiting(c);
        } else if let Some((icon, title, more)) = &self.note {
            self.paint_message(c, icon, title, more);
        } else {
            self.paint_rows(c);
        }
    }

    /// Where the lines will be that are on their way.
    fn paint_waiting(&self, c: &mut Canvas) {
        let area = self.list_area();
        let top = LIST + if self.title().is_some() { HEAD } else { 0 };
        c.clip(Some(area));
        for i in 0..=area.h / self.px(ROW) {
            let y = top + i * ROW;
            c.round(self.rc(16, y + 6, THUMB, THUMB), self.px(8) as f32, WHITE, 0.08);
            c.round(self.rc(66, y + 12, 150 - i * 37 % 60, 10), self.px(5) as f32, WHITE, 0.09);
            c.round(self.rc(66, y + 29, 86 - i * 23 % 40, 8), self.px(4) as f32, WHITE, 0.06);
        }
        c.clip(None);
    }

    fn paint_queue(&self, c: &mut Canvas) {
        if !self.queue.next().is_empty() {
            self.paint_rows(c);
        } else if self.mixing {
            self.paint_message(c, "\u{e90b}", "Finding similar songs…", "");
        } else {
            self.paint_message(c, "\u{e90b}", "Nothing comes next yet", "Right-click a song to add it here");
        }
    }

    fn paint_songs(&self, c: &mut Canvas, place: Place) {
        if let Some(s) = self.open_shelf() {
            if let Some(why) = &s.trouble {
                self.paint_message(c, "\u{e7ba}", why, "Go back and try again");
            } else if s.loading() || matches!(place, Place::Every(_)) && s.more {
                self.paint_waiting(c);
            } else {
                self.paint_rows(c);
            }
        } else if !self.songs().is_empty() {
            self.paint_rows(c);
        } else if place == Place::Liked {
            self.paint_message(c, "\u{eb51}", "No liked songs yet", "Click the heart on songs you like");
        } else if place == Place::Recent {
            self.paint_message(c, "\u{e81c}", "Nothing here now", "Songs you listen to show up here");
        } else {
            self.paint_message(c, "\u{e90b}", "This playlist is empty", "Right-click a song to add it here");
        }
    }

    fn paint_name(&self, c: &mut Canvas) {
        let title = if matches!(self.naming, Some(Naming::Rename(_))) { "Type the new name" } else { "Name your playlist" };
        self.paint_message(c, "\u{e70f}", title, "Type it above, then press Enter");
    }

    /// The lines of the page that are on screen, and a scroll bar if there are more.
    fn paint_rows(&self, c: &mut Canvas) {
        let area = self.list_area();
        c.clip(Some(area));
        for (n, (line, r)) in self.rows().into_iter().enumerate() {
            if r.y + r.h <= area.y {
                continue;
            }
            if r.y >= area.y + area.h {
                break;
            }
            if let Line::Faces(l) = line {
                self.paint_faces(c, l, r);
            } else if line.heading() {
                self.paint_heading(c, n, r, line);
            } else if !self.lift.as_ref().is_some_and(|l| l.moving && self.added_on(line).is_some_and(|e| e.no == l.no)) {
                let on = self.lift.is_none() && self.hover.row() == Some(n) || self.selected == Some(n) || self.menu.as_ref().is_some_and(|m| m.line == Some(n));
                if on {
                    c.round(Rc { y: r.y + 1, h: r.h - 2, ..r }, self.px(10) as f32, WHITE, 0.1);
                }
                match line {
                    Line::Hint(i) => self.paint_hint(c, i, r),
                    Line::Liked | Line::Recent | Line::Playlist(_) | Line::New => self.paint_place(c, n, line, r, on),
                    Line::Artist(_) | Line::Album(_) | Line::Every => self.paint_way(c, n, line, r, on),
                    _ => self.paint_row(c, n, line, r, on),
                }
            }
        }
        // Songs fade away where the list goes on.
        let (soft, end) = (self.px(26), self.scroll_end());
        let fade = |left: f32| (left / self.px(20) as f32).clamp(0.0, 1.0);
        for (left, y, down) in [(self.scroll, area.y, false), (end - self.scroll, area.y + area.h - soft, true)] {
            let much = fade(left);
            if much > 0.0 {
                let at = move |y: i32| (if down { y + 1 } else { soft - y }) as f32 / soft as f32;
                c.veil(Rc { y, h: soft, ..area }, &self.look.back, |y| much * at(y));
            }
        }
        if let Some(l) = self.lift.as_ref().filter(|l| l.moving)
            && let Some((n, (line, r))) = self.rows().into_iter().enumerate().find(|(_, (line, _))| self.added_on(*line).is_some_and(|e| e.no == l.no))
        {
            let r = Rc { y: (l.y - l.grab).min(area.y + area.h - r.h).max(area.y), ..r };
            self.paint_card(c, r, 10);
            self.paint_row(c, n, line, r, true);
        }
        c.clip(None);
        if end > 0.0 {
            let all = area.h as f32 + end;
            let h = ((area.h as f32 * area.h as f32 / all) as i32).max(self.px(24));
            let y = area.y + ((area.h - h) as f32 * self.scroll / end) as i32;
            c.round(Rc { x: self.px(WIDTH - 5), y, w: self.px(3), h }, 2.0, WHITE, 0.25);
        }
    }

    /// Something that lies over the rest.
    fn paint_card(&self, c: &mut Canvas, r: Rc, radius: i32) {
        let radius = self.px(radius) as f32;
        c.shadow(r, radius, self.px(16), 0.4);
        c.round(r.grown(1), radius + 1.0, draw::mix(self.look.card, WHITE, 0.14), 1.0);
        c.round(r, radius, self.look.card, 1.0);
    }

    fn paint_heading(&self, c: &mut Canvas, n: usize, r: Rc, heading: Line) {
        let text = match heading {
            Line::Head(Why::Added) => "Your songs".into(),
            Line::Head(Why::Playlist) => format!("Next from {}", self.queue.from),
            Line::Label(text) => text.into(),
            Line::Lately => "Recently played".into(),
            Line::Loved => "Artists".into(),
            Line::Lists => "Playlists".into(),
            _ => "Similar songs".into(),
        };
        // (They stand out from what's under them, and that doesn't from its neighbours.)
        let f = &self.fonts;
        let page = heading == Line::Lately;
        let line = Rc { x: r.x + self.px(8), y: r.y + self.px(if page { 0 } else { 4 }), w: r.w - self.px(70), h: r.h - self.px(6) };
        c.text(&text, line, if page { f.title } else { f.bold }, TEXT, Align::Left);
        for (hit, r) in self.buttons(n, heading, r) {
            if self.hover == hit {
                c.round(r, r.h as f32 / 2.0, WHITE, 0.12);
            }
            let (what, font) = match heading {
                Line::Lists => ("\u{e710}", f.icon),
                Line::Loved if self.all_artists => ("Show less", f.small),
                Line::Loved => ("Show all", f.small),
                _ => ("Clear", f.small),
            };
            c.text(what, r, font, if self.hover == hit { TEXT } else { self.look.dim }, Align::Center);
        }
    }

    /// A line of artists.
    fn paint_faces(&self, c: &mut Canvas, line: usize, r: Rc) {
        for (i, card) in self.faces_on(line) {
            let (r, on, size) = (self.face(i, r), self.hover == Hit::Face(i), self.px(FACE));
            let at = Rc { x: r.x + (r.w - size) / 2, y: r.y + self.px(6), w: size, h: size };
            if on {
                c.round(at.grown(self.px(3)), size as f32, WHITE, 0.25);
            }
            self.paint_cover(c, at, size as f32 / 2.0, self.covers.get(&face_key(&card.thumb)));
            let name = Rc { x: r.x + self.px(2), y: at.y + size + self.px(5), w: r.w - self.px(4), h: self.px(18) };
            c.text(&card.name, name, self.fonts.small, if on { TEXT } else { self.look.dim }, Align::Center);
        }
    }

    fn paint_hint(&self, c: &mut Canvas, i: usize, r: Rc) {
        let Some(words) = self.hints.as_ref().and_then(|h| h.words.get(i)) else { return };
        c.text("\u{e721}", Rc { x: r.x + self.px(8), w: self.px(THUMB), ..r }, self.fonts.icon_small, self.look.dim, Align::Center);
        let x = r.x + self.px(8 + THUMB + 12);
        c.text(words, Rc { x, w: r.x + r.w - self.px(12) - x, ..r }, self.fonts.text, TEXT, Align::Left);
    }

    /// A line that leads to another page: an artist, an album, or all songs of an artist.
    fn paint_way(&self, c: &mut Canvas, n: usize, line: Line, r: Rc, on: bool) {
        let (f, dim) = (&self.fonts, self.look.dim);
        let tile = Rc { x: r.x + self.px(8), ..r.middle(self.px(THUMB)) };
        let x = tile.x + tile.w + self.px(12);
        let w = r.x + r.w - self.px(34) - x;
        if let Some(card) = self.card_on(line) {
            let artist = matches!(line, Line::Artist(_));
            self.paint_cover(c, tile, if artist { tile.w as f32 / 2.0 } else { self.px(8) as f32 }, self.covers.get(&card.thumb));
            let about = if !artist { card.about.clone() } else if card.about.is_empty() { "Artist".into() } else { format!("Artist · {}", card.about) };
            c.text(&card.name, Rc { x, y: r.y + self.px(6), w, h: self.px(20) }, f.text, TEXT, Align::Left);
            c.text(&about, Rc { x, y: r.y + self.px(25), w, h: self.px(18) }, f.small, dim, Align::Left);
        } else {
            c.round(tile, self.px(8) as f32, WHITE, 0.08);
            c.text("\u{e8d6}", tile, f.icon, dim, Align::Center);
            let text = match self.open_shelf() {
                Some(s) if !s.more => format!("All {}", count(s.songs().len())),
                _ => "All songs".into(),
            };
            c.text(&text, Rc { x, w, ..r }, f.text, TEXT, Align::Left);
        }
        match (self.buttons(n, line, r).first(), self.card_on(line)) {
            (Some(&(hit, b)), Some(card)) if on => self.paint_heart(c, hit, b, self.library.loves(&card.id)),
            _ => c.text("\u{e76c}", Rc { x: r.x + r.w - self.px(30), w: self.px(20), ..r }, f.icon_small, dim, Align::Center),
        }
    }

    /// A line that isn't a song: the liked songs, a playlist, or "New playlist".
    fn paint_place(&self, c: &mut Canvas, n: usize, line: Line, r: Rc, on: bool) {
        let (f, dim, accent) = (&self.fonts, self.look.dim, self.look.accent);
        let tile = Rc { x: r.x + self.px(8), ..r.middle(self.px(THUMB)) };
        let radius = self.px(8) as f32;
        let x = tile.x + tile.w + self.px(12);
        let w = r.x + r.w - self.px(42) - x;
        let two = |c: &mut Canvas, name: &str, more: &str| {
            c.text(name, Rc { x, y: r.y + self.px(6), w, h: self.px(20) }, f.text, TEXT, Align::Left);
            c.text(more, Rc { x, y: r.y + self.px(25), w, h: self.px(18) }, f.small, dim, Align::Left);
        };
        match line {
            Line::Liked => {
                c.round(tile, radius, accent, 1.0);
                c.text("\u{eb52}", tile, f.icon, INK, Align::Center);
                two(c, "Liked songs", &count(self.library.liked.len()));
            }
            Line::Recent => {
                c.round(tile, radius, WHITE, 0.08);
                c.text("\u{e81c}", tile, f.icon, dim, Align::Center);
                two(c, "Recently played", &count(self.history.songs.len()));
            }
            Line::Playlist(no) => {
                let Some(p) = self.library.playlist(no) else { return };
                match p.songs.first() {
                    Some(s) => self.paint_cover(c, tile, radius, self.covers.get(&s.thumb)),
                    None => {
                        c.round(tile, radius, WHITE, 0.08);
                        c.text("\u{e90b}", tile, f.icon, dim, Align::Center);
                    }
                }
                two(c, &p.name, &count(p.songs.len()));
                if self.page == Page::Choose && self.choosing.as_ref().is_some_and(|c| p.songs.iter().any(|s| s.id == c.id)) {
                    c.text("\u{e73e}", Rc { x: r.x + r.w - self.px(38), w: self.px(32), ..r }, f.icon, accent, Align::Center);
                }
            }
            _ => {
                c.round(tile, radius, WHITE, 0.08);
                c.text("\u{e710}", tile, f.icon, dim, Align::Center);
                c.text("New playlist", Rc { x, w, ..r }, f.text, TEXT, Align::Left);
            }
        }
        for (hit, b) in self.buttons(n, line, r) {
            if on {
                if self.hover == hit {
                    c.round(b, b.h as f32 / 2.0, WHITE, 0.14);
                }
                c.text("\u{e712}", b, f.icon, if self.hover == hit { TEXT } else { dim }, Align::Center);
            }
        }
    }

    /// A song in a list; `on` when it's pointed at.
    fn paint_row(&self, c: &mut Canvas, n: usize, line: Line, r: Rc, on: bool) {
        let Some(s) = self.song_on(line) else { return };
        let (f, dim) = (&self.fonts, self.look.dim);
        let added = self.added_on(line).is_some();
        if added {
            // The handle to drag it by. (The icon font's own is a blur at this size.)
            let (thick, gap) = (self.px(1), self.px(4));
            for y in [r.y + (r.h - gap - thick) / 2, r.y + (r.h + gap - thick) / 2] {
                c.round(Rc { x: r.x + self.px(6), y, w: self.px(10), h: thick }, 0.0, dim, 0.85);
            }
        }
        let thumb = Rc { x: r.x + self.px(if self.page == Page::Queue { 22 } else { 8 }), ..r.middle(self.px(THUMB)) };
        let radius = self.px(8) as f32;
        self.paint_cover(c, thumb, radius, self.covers.get(&s.thumb));
        let playing = matches!(line, Line::Song(_)) && self.song().is_some_and(|p| p.id == s.id);
        if on || playing {
            c.round(thumb, radius, 0, 0.5);
            if playing { self.paint_play_bars(c, thumb) } else { c.play(thumb, self.px(15) as f32, WHITE) }
        }
        // (What was played lately only says what it was.)
        let timed = s.secs > 0 && !self.lately();
        let mut end = r.x + r.w - self.px(if timed || on { 52 } else { 12 });
        for (hit, b) in self.buttons(n, line, r) {
            let icon = match hit {
                Hit::Drop(_) => "\u{e711}",
                Hit::Dots(_) if on => "\u{e712}",
                Hit::Heart(_) if on => {
                    self.paint_heart(c, hit, b, self.library.likes(&s.id));
                    end = end.min(b.x);
                    continue;
                }
                _ => continue,
            };
            if self.hover == hit {
                c.round(b, b.h as f32 / 2.0, WHITE, 0.14);
            }
            c.text(icon, b, if icon == "\u{e711}" { f.icon_small } else { f.icon }, if self.hover == hit { TEXT } else { dim }, Align::Center);
            end = end.min(b.x - self.px(2));
        }
        if !on && !added && timed {
            c.text(&clock(s.secs.into()), Rc { x: r.x + r.w - self.px(56), w: self.px(46), ..r }, f.small, dim, Align::Right);
        }
        let x = thumb.x + thumb.w + self.px(12);
        c.text(&s.title, Rc { x, y: r.y + self.px(6), w: end - x, h: self.px(20) }, if playing { f.bold } else { f.text }, TEXT, Align::Left);
        c.text(&s.artist, Rc { x, y: r.y + self.px(25), w: end - x, h: self.px(18) }, f.small, dim, Align::Left);
    }

    fn paint_menu(&self, c: &mut Canvas) {
        let Some(menu) = &self.menu else { return };
        self.paint_card(c, menu.spot, 12);
        for (i, item) in menu.items.iter().enumerate() {
            let r = self.place(Hit::Item(i));
            if self.hover == Hit::Item(i) {
                c.round(Rc { x: r.x + self.px(6), w: r.w - self.px(12), ..r }, self.px(8) as f32, WHITE, 0.12);
            }
            let liked = matches!(&menu.about, Topic::Song(s) if self.library.likes(&s.id));
            let several = matches!(&menu.about, Topic::Song(s) if s.people().len() > 1);
            let name = |i: usize| if let Topic::Song(s) = &menu.about { s.people().into_iter().nth(i).map(|w| w.name) } else { None };
            let one = if let Do::Who(i) = item { name(*i).unwrap_or_default() } else { String::new() };
            let (icon, label) = match item {
                Do::PlayNext => ("\u{e893}", "Play next"),
                Do::Enqueue | Do::EnqueueAll => ("\u{e90b}", "Add to queue"),
                Do::AddTo => ("\u{ecc8}", "Add to playlist…"),
                Do::Like if liked => ("\u{eb52}", "Remove from liked songs"),
                Do::Like => ("\u{eb51}", "Add to liked songs"),
                Do::Unqueue(_) => ("\u{e711}", "Remove from queue"),
                Do::TakeOut(..) => ("\u{e711}", "Remove from this playlist"),
                Do::Forget => ("\u{e711}", "Remove from this list"),
                Do::ForgetAll => ("\u{e74d}", "Clear the list"),
                Do::Artist if several => ("\u{e77b}", "Go to artist…"),
                Do::Artist => ("\u{e77b}", "Go to artist"),
                Do::Who(_) => ("\u{e77b}", one.as_str()),
                Do::PlayAll => ("\u{e768}", "Play"),
                Do::Rename => ("\u{e70f}", "Rename"),
                Do::Delete if menu.sure => ("\u{e74d}", "Click again to delete"),
                Do::Delete => ("\u{e74d}", "Delete playlist"),
                Do::Hide if !self.paused => ("\u{ed1a}", "Hide, keep playing"),
                Do::Hide => ("\u{ed1a}", "Hide"),
                Do::Quit => ("\u{e7e8}", "Quit SideTune"),
            };
            let warn = *item == Do::Delete && menu.sure;
            let (color, faint) = if warn { (draw::WARN, draw::WARN) } else { (TEXT, draw::hint(self.look.card)) };
            c.text(icon, Rc { x: r.x + self.px(8), w: self.px(32), ..r }, self.fonts.icon, faint, Align::Center);
            c.text(label, Rc { x: r.x + self.px(44), w: r.w - self.px(54), ..r }, self.fonts.text, color, Align::Left);
        }
    }

    fn paint_toast(&self, c: &mut Canvas) {
        let Some(toast) = &self.toast else { return };
        let r = self.place(Hit::Toast);
        self.paint_card(c, r, 10);
        let offer = match toast.offer {
            Some(Offer::ShowQueue) => "Show",
            Some(Offer::Undo(_)) => "Undo",
            Some(Offer::Update) => "Update",
            Some(Offer::Download) => "Open",
            None => "",
        };
        let end = if offer.is_empty() { self.px(12) } else { self.px(60) };
        let line = Rc { x: r.x + self.px(12), w: r.w - self.px(12) - end, ..r };
        if let Some((what, more)) = toast.text.split_once('\n') {
            c.text(what, Rc { y: r.y + self.px(8), h: self.px(20), ..line }, self.fonts.bold, draw::WARN, Align::Left);
            c.text(more, Rc { y: r.y + self.px(27), h: self.px(18), ..line }, self.fonts.small, draw::hint(self.look.card), Align::Left);
        } else {
            c.text(&toast.text, line, self.fonts.text, TEXT, Align::Left);
        }
        let r = Rc { x: r.x + r.w - self.px(58), w: self.px(46), ..r };
        c.text(offer, r, self.fonts.bold, self.look.accent, Align::Right);
    }

    /// The little sound bars on the song that's playing.
    fn paint_play_bars(&self, c: &mut Canvas, r: Rc) {
        let w = self.px(3);
        for (i, tall) in [9, 16, 12].into_iter().enumerate() {
            let h = self.px(if self.paused { 4 } else { tall });
            c.round(Rc { x: r.x + r.w / 2 + (i as i32 * 5 - 5) * w / 3 - w / 2, y: r.y + r.h / 2 + self.px(8) - h, w, h }, w as f32 / 2.0, self.look.accent, 1.0);
        }
    }

    fn paint_mini(&self, c: &mut Canvas) {
        let Some(song) = self.song() else { return };
        let r = self.place(Hit::Mini);
        c.round(r, self.px(14) as f32, WHITE, if self.hover == Hit::Mini { 0.15 } else { 0.1 });
        let pad = (r.h - self.px(THUMB)) / 2;
        let art = Rc { x: r.x + pad, ..r.middle(self.px(THUMB)) };
        self.paint_cover(c, art, self.px(8) as f32, self.art().map(|a| &a.small));
        let x = art.x + art.w + self.px(11);
        let w = self.place(Hit::Play).x - x - self.px(4);
        c.text(&song.title, Rc { x, y: r.y + self.px(9), w, h: self.px(20) }, self.fonts.bold, TEXT, Align::Left);
        let (about, color) = self.about();
        c.text(about, Rc { x, y: r.y + self.px(28), w, h: self.px(18) }, self.fonts.small, color, Align::Left);
        let play = self.lit(c, Hit::Play);
        self.paint_play(c, play, 15, TEXT);
        let next = self.lit(c, Hit::Next);
        c.skip(next, self.px(13) as f32, false, TEXT);
        let line = Rc { x: r.x + self.px(16), y: r.y + r.h - self.px(3), w: r.w - self.px(32), h: self.px(2) };
        c.round(line, 1.0, WHITE, 0.14);
        c.round(Rc { w: (line.w as f32 * self.progress()) as i32, ..line }, 1.0, self.look.accent, 1.0);
    }

    /// Buttons side by side to choose from: what each says, and if it's the one.
    pub(super) fn paint_choice(&self, c: &mut Canvas, buttons: &[(Hit, &str, bool)]) {
        let [Some(first), Some(last)] = [buttons.first(), buttons.last()].map(|b| b.map(|b| self.place(b.0))) else { return };
        let round = first.h as f32 / 2.0;
        c.round(Rc { w: last.x + last.w - first.x, ..first }, round, WHITE, 0.1);
        for &(hit, label, on) in buttons {
            let r = self.place(hit);
            if on {
                c.round(r, round, self.look.accent, 1.0);
            } else if self.hover == hit {
                c.round(r, round, WHITE, 0.12);
            }
            c.text(label, r, self.fonts.small, if on { INK } else { TEXT }, Align::Center);
        }
    }
}
