//! The panel: one small always-on-top window that lives at the edge of the screen.
//!
//! At rest it's only a small notch there, which shows the song playing. Pointing at the notch
//! makes it grow into the panel, and moving away makes it shrink again, unless it's pinned open.
//!
//! Everything slow (web requests, decoding) runs on its own thread and reports back with
//! an `Event`, so the window never freezes. Each search and each song has a number; an
//! answer whose number is out of date is dropped.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::Result;
use rodio::cpal::{BufferSize, ErrorKind};
use rodio::source::EmptyCallback;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::draw::{self, Align, Canvas, Edge, Fonts, Look, Picture, Rc, Stamp, WHITE, Wash};
use crate::glass::{self, Glass, Shades, Strength};
use crate::history::History;
use crate::library::{self, Library, Playlist};
use crate::media::{self, Media};
use crate::meter::{Levels, Meter};
use crate::notch::{self, Notch};
use crate::queue::{self, Entry, Queue, Repeat, Why};
use crate::session::{self, Session};
use crate::stream::{self, Buf};
use crate::sys::*;
use crate::update;
use crate::voice::Voice;
use crate::yt::{self, Card, Song};

mod artist;
mod lyrics;
mod color;
mod edge;
mod files;
mod options;
mod sound;
mod speaker;
mod paint;
mod renew;
#[cfg_attr(target_os = "macos", path = "app/tray_mac.rs")]
mod tray;
mod typed;

// What only one system has: its windows and its messages.
#[cfg(target_os = "macos")]
#[path = "app/mac.rs"]
mod side;
#[cfg(windows)]
#[path = "app/win.rs"]
mod side;

use artist::{Found, Kind, Shelf};
use options::{Group, Opt};
use renew::Renew;
use side::{post, set_starts_with_windows, settings_path, spawn_com, starts_with_windows};
#[cfg(windows)]
pub use side::{CLASS, stop_starting};
pub use side::run;
use tray::Tray;

// Sizes, in pixels at 100% display scaling.
const WIDTH: i32 = 300;
const HEIGHT: i32 = 430;
/// Between the open panel and the edge of the screen.
const GAP: i32 = 10;
const ART: i32 = 192;
/// The small cover on the player, and where it begins.
const SMALL_ART: i32 = 220;
const COVER_TOP: i32 = 58;
const THUMB: i32 = 38;
const LIST: i32 = 58;
/// The buttons beside the search box, and what they leave for it.
const TOP: i32 = 26;
const FIELD_WIDTH: i32 = WIDTH - 24 - 4 * TOP - 4;
const ROW: i32 = 50;
/// The title of a page, above its list.
const HEAD: i32 = 36;
/// A heading between songs, and one that's the whole page's.
const HEADING: i32 = 34;
const HEADLINE: i32 = 34;
/// A search that's suggested.
const HINT_ROW: i32 = 34;
/// The pictures of artists played lately, and the line they're on.
const FACE: i32 = 54;
const FACES: i32 = 94;
/// How many there are.
const MANY_FACES: usize = 4;
/// The song playing, at the bottom while something else fills the panel.
const MINI: i32 = 56;
const MENU: i32 = 210;
const ITEM: i32 = 34;
/// How many of a song's artists a menu has room for.
const MOST_ARTISTS: usize = 10;

const TEXT: u32 = 0xf4f5f8;
/// Less important text on the notch.
const FAINT: u32 = 0xa9aab4;

const TICK: usize = 1;
const FULLSCREEN: usize = 2;
const REST: usize = 3;
const WATCH: usize = 4;
const PEEK: usize = 5;
const TOAST: usize = 6;
const DANCE: usize = 7;
const TELL: usize = 8;
const FRAME: usize = 9;
const GLASS: usize = 10;
const SUGGEST: usize = 11;
const SLEEP: usize = 12;
const SHADE: usize = 13;
const CROSS: usize = 14;
const LEFT: usize = 15;
const SLIM: usize = 16;
const RENEW: usize = 17;
const SPEAKER: usize = 18;
const WORDS: usize = 19;

/// Numbers for the keys that work in every app. The first opens the search.
const SHORTCUT: i32 = 1;
const LIKE: i32 = 2;
const LOUDER: i32 = 3;
const QUIETER: i32 = 4;

/// How long the mouse rests on the notch before the panel comes out, so that passing by (or
/// using the scroll bar beneath) doesn't open it.
const DWELL: u32 = 110;
/// The same at the top, where the mouse has more to do.
const DWELL_TOP: u32 = 220;
/// How often the open panel looks where the mouse is, in ms. It leaves as soon as the mouse does.
const LOOK: u32 = 25;
/// After a key it waits this long, so that the next letters don't end up in another window.
const TYPING: Duration = Duration::from_millis(1000);
/// How long nothing is typed before suggestions are asked for, in ms.
const PAUSE: u32 = 200;
/// How long the panel waits for the mouse after it was opened without it, or was last used with
/// the keyboard.
const WELCOME: u64 = 8000;
/// How often the glass looks what's behind it, in ms: while that changes, after it has, and
/// after nothing has happened for a while.
const GLASS_LIVELY: u32 = 60;
const GLASS_CALM: u32 = 250;
const GLASS_IDLE: u32 = 1000;
/// For moving the open panel to its place.
const SLIDE: Duration = Duration::from_millis(230);

/// Start as only the notch, for starting with Windows.
pub const QUIET: &str = "--quiet";

const SEARCH_HINT: &str = "Song, artist or link";

enum Event {
    Found(u64, Result<Found>),
    /// What's suggested for the text being typed.
    Hints(u64, Result<yt::Hints>),
    /// The song of a link, and whether to play it.
    Linked(u64, bool, Result<Song>),
    /// Who a song that was played is by.
    Face(Song, Card),
    /// The same for a song by several artists.
    Artists(Song),
    /// The page of an artist, an album or a playlist, and then all of its songs.
    Shelf(u32, Result<yt::Shelf>),
    Every(u32, Vec<Song>),
    /// A small cover for a list, by its link.
    Thumb(String, Option<Picture>),
    Ready(u64, Duration, Result<(Arc<Buf>, Box<dyn Source + Send>)>),
    /// The next song, fetched early.
    Ahead(String, Arc<Buf>),
    Similar(u64, Vec<Song>),
    /// The words of the song with this id, if there are any.
    Words(String, Result<Option<yt::Lyrics>>),
    Art(Box<Cover>, Look),
    Ended(u64),
    AudioLost,
    /// The glass has looked at what's behind it, and whether that's changing.
    Glass(bool),
    /// The colours beside the notch.
    Beside(Option<Shades>),
    /// A media key.
    Key(media::Key),
    /// The library couldn't be written.
    Unsaved,
    /// The user has chosen a file for a backup, or not: whether it's written, or what's in it.
    Kept(Option<bool>),
    Brought(Option<Option<Library>>),
    /// Whether there's a newer version, and if the user asked for that.
    Newer(bool, Result<Option<String>>),
    /// How much of it is there, in percent, and that it's in its place.
    Coming(u32),
    Renewed(Result<()>),
}

/// A song's album art, and the link it came from.
struct Cover {
    url: String,
    big: Picture,
    small: Picture,
    /// For the notch: at rest, beside a name, and on the way to the panel.
    notch: [Picture; 3],
    /// For the glass.
    wash: Wash,
    accent: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Nothing,
    Field,
    Clear,
    Home,
    Library,
    More,
    /// For the song playing: the heart, the button for adding it to a playlist, and who it's by.
    Like,
    AddTo,
    By(usize),
    /// The names that don't fit.
    Artists,
    /// Shows the song's words, and one of its verses.
    Words,
    Verse(usize),
    Shuffle,
    Repeat,
    Prev,
    Play,
    Next,
    Bar,
    Mute,
    Volume,
    /// The queue button.
    Queue,
    /// The song playing, at the bottom of other pages.
    Mini,
    Back,
    /// Beside a page's title.
    PlayAll,
    MixAll,
    About,
    /// Keeps a playlist that's shown.
    Save,
    /// Likes the artist whose page this is.
    Love,
    /// One of the artists played lately, or liked.
    Face(usize),
    /// A line of the page, and the buttons on it.
    Row(usize),
    Heart(usize),
    Dots(usize),
    Drop(usize),
    /// Clears what the user added to the queue, or what was played.
    Empty(usize),
    Choice(usize),
    /// One of the option's pages.
    Tab(Group),
    /// How large the cover is on the player.
    Design(bool),
    /// What the panel is made of: colour, one of the glasses, or black. And one of the sleep timer's choices.
    Glass(usize),
    Nap(usize),
    /// Saves the playlists to a file, or adds them from one.
    File(bool),
    Dock(Edge),
    /// How much there is of the notch, and how large it is.
    Style(Style),
    Size(usize),
    /// How long songs overlap.
    Smooth(usize),
    /// One of the colours, and the bar with all others.
    Swatch(usize),
    Hue,
    /// The ✕ in the corner. It asks whether to put the panel away or to close the app.
    Quit,
    /// A line of the menu, and everything outside the menu.
    Item(usize),
    Shade,
    Toast,
}

impl Hit {
    /// The line it's on.
    fn row(self) -> Option<usize> {
        match self {
            Hit::Row(n) | Hit::Heart(n) | Hit::Dots(n) | Hit::Drop(n) => Some(n),
            _ => None,
        }
    }
}

/// How much there is of the notch.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Full,
    /// Only a thin line.
    Little,
    Off,
}

impl Style {
    const ALL: [Style; 3] = [Style::Full, Style::Little, Style::Off];
    /// What they're called in the settings.
    const NAMES: [&str; 3] = ["full", "little", "off"];
}

/// What fills the panel below the search box.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    /// The song playing, or a welcome.
    Home,
    Results,
    /// Suggestions while something is typed, and what was played lately while nothing is.
    Typing,
    /// What comes next.
    Queue,
    /// Liked songs and playlists.
    Library,
    Songs(Place),
    /// The playlists, to add a song to one.
    Choose,
    /// A playlist gets its name. It's typed in the search box.
    Name,
    /// The options, or some of them.
    Options(Group),
}

/// Where songs are kept.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Liked,
    /// The playlist with this number.
    Playlist(u32),
    /// The songs played lately.
    Recent,
    /// The page of an artist, an album or someone's playlist, and the one with all songs of the artist.
    Shelf(u32),
    Every(u32),
}

/// What the name being typed is for.
#[derive(Clone)]
enum Naming {
    /// A new playlist, perhaps to put a song in.
    New(Option<Song>),
    Rename(u32),
}

/// One line of the page that's open.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Line {
    /// A song of the page, by its place.
    Song(usize),
    /// A song that comes next, by its place.
    Next(usize),
    /// A heading above songs in the queue, and any other heading.
    Head(Why),
    Label(&'static str),
    /// The heading above what was played lately.
    Lately,
    /// One of the lines with artists.
    Faces(usize),
    /// A search that's suggested, by its place.
    Hint(usize),
    /// An artist or an album of the page, by its place, and "All songs".
    Artist(usize),
    Album(usize),
    Every,
    Liked,
    Recent,
    /// The heading above the artists the user likes, with a button for all of them.
    Loved,
    /// The heading above the playlists, with a button for a new one.
    Lists,
    Playlist(u32),
    /// Makes a new playlist.
    New,
}

impl Line {
    /// It can't be clicked, or only parts of it.
    fn heading(self) -> bool {
        matches!(self, Line::Head(_) | Line::Label(_) | Line::Lately | Line::Loved | Line::Lists | Line::Faces(_))
    }
}

/// A menu over the page.
struct Menu {
    about: Topic,
    items: Vec<Do>,
    /// The line it belongs to.
    line: Option<usize>,
    spot: Rc,
    /// "Delete" was clicked once.
    sure: bool,
}

enum Topic {
    Song(Song),
    Playlist(u32),
    Recent,
    /// SideTune itself, under the ✕.
    App,
}

/// What a menu can do.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    PlayNext,
    Enqueue,
    AddTo,
    Like,
    /// Takes out the queue's entry with this number.
    Unqueue(u64),
    /// Takes the song out of this playlist, where it has this place.
    TakeOut(u32, usize),
    /// Takes the song out of those played lately, and all of them.
    Forget,
    ForgetAll,
    Artist,
    /// One of the song's artists, by their place.
    Who(usize),
    PlayAll,
    EnqueueAll,
    Rename,
    Delete,
    /// Puts the panel away, and closes the app.
    Hide,
    Quit,
}

/// A short message at the bottom, that may offer something to click.
struct Toast {
    /// Two lines are for trouble.
    text: String,
    offer: Option<Offer>,
    /// How long it stays.
    ms: u32,
    /// The panel has been closed ever since it came.
    unseen: bool,
}

enum Offer {
    ShowQueue,
    Undo(Undo),
    /// The newer version, or the page to download it from.
    Update,
    Download,
}

/// What to put back.
enum Undo {
    Queue(Vec<(usize, Entry)>),
    /// (With the place it had.)
    Like(usize, Song),
    TakeOut(u32, usize, Song),
    Delete(usize, Playlist),
    Forget(History),
}

/// A song the user added to the queue, pressed or dragged to another place.
struct Lift {
    no: u64,
    /// How far below the line's top it was pressed.
    grab: i32,
    from: i32,
    /// Where the mouse is now.
    y: i32,
    moving: bool,
}

/// The small covers in lists, by link. Only what's on screen is fetched, and only so many
/// are kept.
#[derive(Default)]
struct Covers {
    /// With when it was last on screen. None is one that couldn't be had.
    have: HashMap<String, (Option<Picture>, u64)>,
    todo: VecDeque<String>,
    busy: Vec<String>,
    now: u64,
}

impl Covers {
    const KEEP: usize = 150;
    /// In lightweight mode, about two pages.
    const LESS: usize = 24;

    fn get(&self, url: &str) -> Option<&Picture> {
        self.have.get(url)?.0.as_ref()
    }

    /// These are on screen now. What's missing of them is next, and the oldest others go.
    fn want(&mut self, urls: Vec<String>, light: bool) {
        self.now += 1;
        self.todo.clear();
        for url in urls {
            match self.have.get_mut(&url) {
                Some(c) => c.1 = self.now,
                None if !self.busy.contains(&url) && !self.todo.contains(&url) => self.todo.push_back(url),
                None => {}
            }
        }
        let keep = if light { Self::LESS } else { Self::KEEP };
        if self.have.len() > keep {
            let mut seen: Vec<u64> = self.have.values().map(|c| c.1).collect();
            seen.sort_unstable();
            let oldest = seen[seen.len() - keep];
            self.have.retain(|_, c| c.1 >= oldest);
        }
    }

    /// The next one to fetch, three at a time.
    fn take(&mut self) -> Option<String> {
        let url = if self.busy.len() < 3 { self.todo.pop_front()? } else { return None };
        self.busy.push(url.clone());
        Some(url)
    }

    fn arrived(&mut self, url: String, picture: Option<Picture>) {
        self.busy.retain(|b| *b != url);
        self.have.insert(url, (picture, self.now));
    }

    /// Those that couldn't be had may be tried again.
    fn retry(&mut self) {
        self.have.retain(|_, c| c.0.is_some());
    }
}

/// Where things go.
struct Spots {
    /// The open panel's top left corner.
    home: (i32, i32),
    size: (i32, i32),
    /// The middle of the notch, on the edge of the screen.
    middle: (i32, i32),
}

/// The open panel on its way to another place.
struct Glide {
    from: (i32, i32),
    began: Instant,
}

/// Decides when the open panel leaves.
#[derive(Default)]
struct Watch {
    /// Stay until then, or until the mouse has been on the panel.
    hold: Option<Instant>,
}

impl Watch {
    fn leave(&mut self, inside: bool, busy: bool, now: Instant) -> bool {
        if inside {
            self.hold = None;
        }
        !inside && !busy && self.hold.is_none_or(|h| now >= h)
    }
}

struct App {
    hwnd: HWND,
    edit: HWND,
    tab: HWND,
    fonts: Fonts,
    dpi: i32,
    look: Look,
    /// The cover's accent. The glass may need it lighter.
    accent: u32,
    /// The page of the options that was open last.
    group: Group,
    /// The panel's own colour, instead of the cover's.
    theme: Option<u32>,
    /// If the panel is glass, and what kind.
    glass: Option<Glass>,
    strength: Strength,
    /// The user wants glass. (In lightweight mode there's none all the same.)
    wants_glass: bool,
    /// The user wants everything black, except for the sound bars.
    black: bool,
    /// Lightweight mode: less memory and less work.
    light: bool,
    /// The brightest colour of the glass on the panel. None while the cover is behind it.
    shine: Option<u32>,
    /// How long until the glass looks again.
    glass_wait: u32,

    edge: Edge,
    /// Where the panel was put along the sides and along the top. It only moves from there to
    /// fit the screen.
    top: i32,
    left: i32,
    monitor: HMONITOR,
    /// How large the notch is, and the fonts for that.
    size: f32,
    style: Style,
    notch_fonts: Fonts,
    /// For the words that are sung.
    words_fonts: Fonts,
    tray: Tray,
    media: Option<Media>,
    /// The keys that work in every app are on. (Another app may have some of them.)
    wants_keys: bool,

    /// The sleep timer's choice, and when the time is up, if it's not the song that decides.
    nap: usize,
    nap_end: Option<Instant>,
    /// How much of the volume is left while the music fades away.
    fade: f32,

    /// Quiet songs are raised.
    even: Arc<AtomicBool>,
    /// For how many seconds one song goes over into the next.
    smooth: u32,
    /// Makes the song playing fade away, in this many ms.
    leave: Arc<AtomicU32>,
    /// The song before, while it does.
    leaving: Option<(Player, Arc<Buf>)>,
    /// How long the next one takes to fade in.
    come: Duration,
    /// The user is choosing a file.
    asking: bool,

    /// Stays open without the mouse on it.
    pinned: bool,
    open: bool,
    glide: Option<Glide>,
    /// When the last frame of whatever moves was.
    stepped: Option<Instant>,
    /// Where the panel is now.
    xy: (i32, i32),
    /// Windows makes its corners round. (Before Windows 11 it doesn't.)
    rounded: bool,
    watch: Watch,
    /// The search box was last used then.
    typed: Option<Instant>,
    /// Sent away with Esc, while the mouse was here: resting there, it doesn't call it back.
    dismissed: Option<POINT>,
    /// Being dragged to another place.
    moving: bool,
    /// The mouse's last known place on the screen.
    mouse: POINT,
    peeking: bool,
    /// When the panel went away.
    gone: Option<Instant>,
    /// The window that had the keyboard before the panel.
    before: HWND,
    /// Something is full screen, and SideTune steps aside for that.
    hidden: bool,
    /// It doesn't step aside, but stays in front.
    over_full: bool,
    panel_on: bool,
    tab_on: bool,

    notch: Notch,
    /// The mouse is on the notch.
    hovering: bool,
    /// The song began while the panel was away, and nobody has seen its name yet.
    fresh: bool,
    /// The notch shows its name, or (`saying`) what a key has done.
    telling: bool,
    saying: bool,
    /// The notch is glass too: its colours now, the ones it's on the way to, and whether
    /// somebody is looking for new ones.
    glass_notch: bool,
    shades: Shades,
    shades_to: Shades,
    looking: bool,
    /// The sound bars are moving.
    dancing: bool,
    levels: Arc<Levels>,
    /// The display is on.
    awake: bool,
    /// Stands for a missing cover on the notch.
    blank: Picture,
    /// The cat on the first page, once it has been drawn at this scaling.
    cat: OnceCell<Stamp>,
    started: Instant,

    page: Page,
    /// The pages behind this one, with how far they were scrolled. The song is behind them all.
    trail: Vec<(Page, f32)>,
    /// How far the page is scrolled, in pixels, and where it's rolling to.
    scroll: f32,
    scroll_to: f32,
    /// The line chosen with the arrow keys.
    selected: Option<usize>,
    covers: Covers,
    menu: Option<Menu>,
    toast: Option<Toast>,
    renew: Renew,
    /// The user was told about the newer version.
    mentioned: bool,
    lift: Option<Lift>,
    autostart: bool,

    library: Library,
    history: History,
    /// The song that was put in there last, by its `play_no`.
    noted: u64,
    /// The song that's being added to a playlist.
    choosing: Option<Song>,
    naming: Option<Naming>,
    /// What was in the search box before a name was typed there.
    aside: String,

    /// The user wants suggestions. What there is of them, and the number of the last request.
    suggests: bool,
    hints: Option<yt::Hints>,
    hints_no: u64,

    results: Vec<Song>,
    /// The artists found. The first one is above the songs if it was meant.
    artists: Vec<Card>,
    first_artist: bool,
    /// Artists and albums that were opened.
    shelves: Vec<Shelf>,
    last_shelf: u32,
    /// The library shows every artist the user likes, not only a line of them.
    all_artists: bool,
    searching: bool,
    /// What to say in place of the results: an icon, a line, and a smaller one.
    note: Option<(&'static str, String, &'static str)>,
    /// How far the results were scrolled when they were left.
    found_at: f32,
    search_no: u64,

    queue: Queue,
    mix_no: u64,
    mixing: bool,
    /// The user wants the next song, but there's none yet: go on as soon as more arrive.
    waiting: bool,
    /// The last song has ended.
    over: bool,

    play_no: u64,
    device: Option<MixerDeviceSink>,
    /// How often it was tried in vain to open one.
    tries: u32,
    player: Option<Player>,
    buf: Option<Arc<Buf>>,
    ahead: Option<(String, Arc<Buf>)>,
    asked_ahead: String,
    loading: bool,
    paused: bool,
    /// Where the current decoder started.
    base: Duration,
    /// The last position shown.
    pos: Duration,
    trouble: String,
    /// Songs in a row that wouldn't play.
    fails: u32,
    auto: bool,
    art: Option<Box<Cover>>,
    /// The cover fills the top of the player.
    large_art: bool,
    /// The song's words are shown instead of the cover.
    wants_words: bool,
    words: lyrics::Words,
    /// The notch shows what's sung, and which part of the words that is right now.
    sings: bool,
    singing: Option<usize>,
    /// Where the artists' names are under the song's title: from where, and how wide.
    by_spots: RefCell<Vec<(Hit, i32, i32)>>,

    volume: f32,
    muted: bool,
    hover: Hit,
    drag: Option<Hit>,
    drag_to: f32,
    /// If the last click is the first half of a double-click, the second half does nothing.
    once: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// What an empty search box says.
    static HINT: Cell<&'static str> = const { Cell::new(SEARCH_HINT) };
}

/// Runs `f` on the app, or does nothing when a Windows call made by the app itself has
/// sent it another message.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    _ = std::thread::Builder::new().stack_size(1024 * 1024).spawn(f);
}

/// Downloads a cover at about the size it's drawn at.
fn cover(url: &str, size: i32) -> Option<Picture> {
    let bytes = match url.rsplit_once('=') {
        Some((base, _)) if url.contains("googleusercontent") => yt::image(&format!("{base}=w{size}-h{size}-l90-rj")),
        _ => yt::image(url),
    };
    draw::picture(&bytes.ok()?, size).ok()
}

/// Marks the link of a cover that's kept larger, for `Covers`.
const LARGER: &str = "#larger";

fn face_key(url: &str) -> String {
    format!("{url}{LARGER}")
}

fn count(songs: usize) -> String {
    match songs {
        0 => "No songs yet".into(),
        1 => "1 song".into(),
        n => format!("{n} songs"),
    }
}

fn clock(secs: u64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

fn offline(e: &anyhow::Error) -> bool {
    e.is::<std::io::Error>() || e.downcast_ref::<ureq::Error>().is_some_and(|e| !matches!(e, ureq::Error::StatusCode(_)))
}

/// An error in words for the panel.
fn say(e: &anyhow::Error) -> String {
    if e.is::<std::io::Error>() {
        return "Connection lost. Press play to go on".into();
    }
    match e.downcast_ref::<ureq::Error>() {
        Some(ureq::Error::StatusCode(n)) => format!("YouTube said no (error {n})"),
        Some(_) => "No internet connection".into(),
        None => e.to_string(),
    }
}

impl App {
    fn px(&self, v: i32) -> i32 {
        (v * self.dpi + 48) / 96
    }

    fn rc(&self, x: i32, y: i32, w: i32, h: i32) -> Rc {
        Rc { x: self.px(x), y: self.px(y), w: self.px(x + w) - self.px(x), h: self.px(y + h) - self.px(y) }
    }

    fn song(&self) -> Option<&Song> {
        self.queue.now()
    }

    fn length(&self) -> f32 {
        self.song().map_or(0.0, |s| s.secs as f32)
    }

    // ---- pages ----

    /// Opens a page on top of this one.
    fn open(&mut self, page: Page) {
        if self.page != page {
            // (A name that's half typed is nothing to come back to.)
            if self.page != Page::Name {
                self.trail.push((self.page, self.scroll_to));
            }
            self.turn_to(page, 0.0);
        }
    }

    fn back(&mut self) {
        let (page, scroll) = self.trail.pop().unwrap_or((Page::Home, 0.0));
        self.turn_to(page, scroll);
    }

    /// Opens a page with only the song behind it.
    fn visit(&mut self, page: Page) {
        self.trail.clear();
        self.turn_to(page, 0.0);
    }

    fn turn_to(&mut self, page: Page, scroll: f32) {
        if self.page == Page::Results {
            self.found_at = self.scroll_to;
        }
        if self.page == Page::Name && page != Page::Name {
            // The search box is for searching again.
            self.naming = None;
            HINT.set(SEARCH_HINT);
            let text = std::mem::take(&mut self.aside);
            self.write(&text);
        }
        if page == Page::Queue && self.toast.as_ref().is_some_and(|t| matches!(t.offer, Some(Offer::ShowQueue))) {
            self.toast = None;
        }
        self.no_hints();
        self.page = page;
        self.selected = None;
        self.menu = None;
        self.lift = None;
        self.covers.retry();
        self.roll(scroll, true);
        self.follow_words(true);
    }

    /// The songs on this page.
    fn songs(&self) -> &[Song] {
        match self.page {
            Page::Results => &self.results,
            Page::Songs(place) => self.kept(place),
            _ if self.lately() => &self.history.songs,
            Page::Typing => self.hints.as_ref().map_or(&[], |h| &h.songs),
            _ => &[],
        }
    }

    /// The songs kept in a place.
    fn kept(&self, place: Place) -> &[Song] {
        match place {
            Place::Liked => &self.library.liked,
            Place::Recent => &self.history.songs,
            Place::Playlist(no) => self.library.playlist(no).map_or(&[], |p| &p.songs),
            Place::Shelf(no) | Place::Every(no) => self.shelf(no).map_or(&[], |s| s.songs()),
        }
    }

    fn name_of(&self, place: Place) -> String {
        match place {
            Place::Liked => "Liked songs".into(),
            Place::Recent => "Recently played".into(),
            Place::Playlist(no) => self.library.playlist(no).map_or(String::new(), |p| p.name.clone()),
            Place::Shelf(no) | Place::Every(no) => self.shelf(no).map_or(String::new(), |s| s.card().name.clone()),
        }
    }

    /// A page's title, and a smaller line under it.
    fn title(&self) -> Option<(String, String)> {
        match self.page {
            Page::Queue => Some(("Queue".into(), String::new())),
            Page::Library => Some(("Library".into(), String::new())),
            Page::Songs(place @ Place::Shelf(no)) => Some((self.name_of(place), self.shelf(no).map_or(String::new(), Shelf::about))),
            Page::Songs(place) => Some((self.name_of(place), count(self.kept(place).len()))),
            // (Its pages are named there.)
            Page::Options(_) => Some((String::new(), String::new())),
            Page::Choose => Some(("Add to playlist".into(), self.choosing.as_ref().map_or(String::new(), |s| s.title.clone()))),
            _ => None,
        }
    }

    fn lines(&self) -> Vec<Line> {
        match self.page {
            Page::Queue => {
                let (mut lines, mut last) = (vec![], None);
                for (i, e) in self.queue.next().iter().enumerate() {
                    if last.replace(e.why) != Some(e.why) {
                        lines.push(Line::Head(e.why));
                    }
                    lines.push(Line::Next(i));
                }
                lines
            }
            Page::Library | Page::Choose => {
                let library = self.page == Page::Library;
                let own = library.then_some(Line::Liked).into_iter().chain((library && !self.history.is_empty()).then_some(Line::Recent));
                let some = if self.all_artists { usize::MAX } else { 1 };
                let faces = (0..self.library.artists.len().div_ceil(MANY_FACES).min(some)).map(Line::Faces);
                let artists = (library && !self.library.artists.is_empty()).then(|| [Line::Loved].into_iter().chain(faces)).into_iter().flatten();
                let own = own.chain(artists);
                let lists = self.library.playlists.iter().map(|p| Line::Playlist(p.no));
                if library && !self.library.playlists.is_empty() { own.chain([Line::Lists]).chain(lists).collect() } else { own.chain(lists).chain([Line::New]).collect() }
            }
            Page::Results => self.found_lines(),
            Page::Songs(Place::Shelf(no)) => self.shelf_lines(no),
            _ if self.lately() => self.lately_lines(),
            Page::Typing => self.hint_lines(),
            _ => (0..self.songs().len()).map(Line::Song).collect(),
        }
    }

    fn height(&self, line: Line) -> i32 {
        self.px(match line {
            Line::Faces(_) => FACES,
            Line::Hint(_) => HINT_ROW,
            Line::Lately => HEADLINE,
            _ if line.heading() => HEADING,
            _ => ROW,
        })
    }

    /// The song on a line.
    fn song_on(&self, line: Line) -> Option<&Song> {
        match line {
            Line::Song(i) => self.songs().get(i),
            Line::Next(i) => self.queue.next().get(i).map(|e| &e.song),
            _ => None,
        }
    }

    /// The queue's entry on a line, if the user added it.
    fn added_on(&self, line: Line) -> Option<&Entry> {
        let Line::Next(i) = line else { return None };
        self.queue.next().get(i).filter(|e| e.why == Why::Added)
    }

    /// The buttons at the end of line `n`, which is at `r`.
    fn buttons(&self, n: usize, line: Line, r: Rc) -> Vec<(Hit, Rc)> {
        let spot = |from_end: i32| Rc { x: r.x + r.w - self.px(from_end), w: self.px(32), ..r.middle(self.px(32)) };
        match line {
            Line::Faces(l) => self.faces_on(l).iter().map(|f| (Hit::Face(f.0), self.face(f.0, r))).collect(),
            Line::Loved if self.library.artists.len() > MANY_FACES => vec![(Hit::Empty(n), Rc { x: r.x + r.w - self.px(70), y: r.y + self.px(6), w: self.px(66), h: self.px(24) })],
            // (Where the arrow is, while the mouse is on the line.)
            Line::Artist(_) => vec![(Hit::Heart(n), spot(38))],
            Line::Head(Why::Added) => vec![(Hit::Empty(n), Rc { x: r.x + r.w - self.px(54), y: r.y + self.px(6), w: self.px(50), h: self.px(24) })],
            Line::Lists => vec![(Hit::Empty(n), Rc { x: r.x + r.w - self.px(36), y: r.y + self.px(4), w: self.px(28), h: self.px(28) })],
            Line::Head(_) | Line::Label(_) | Line::Lately | Line::Loved | Line::Hint(_) | Line::Album(_) | Line::Every => vec![],
            Line::Playlist(_) if self.page == Page::Library => vec![(Hit::Dots(n), spot(38))],
            Line::Liked | Line::Recent | Line::Playlist(_) | Line::New => vec![],
            _ if self.added_on(line).is_some() => vec![(Hit::Drop(n), spot(38)), (Hit::Dots(n), spot(70))],
            Line::Song(_) | Line::Next(_) => {
                // Hours take more room.
                let long = self.song_on(line).is_some_and(|s| s.secs >= 3600);
                vec![(Hit::Dots(n), spot(38)), (Hit::Heart(n), spot(if long { 88 } else { 70 }))]
            }
        }
    }

    /// Every line of the page, with where it is now (which may be off the screen).
    fn rows(&self) -> Vec<(Line, Rc)> {
        let r = self.rc(8, 0, WIDTH - 16, 0);
        let mut y = self.list_area().y - self.scroll.round() as i32;
        let below = |l| {
            let r = Rc { y, h: self.height(l), ..r };
            y += r.h;
            (l, r)
        };
        self.lines().into_iter().map(below).collect()
    }

    /// The link of the cover a line shows.
    fn cover_of(&self, line: Line) -> Option<&str> {
        let song = match line {
            Line::Playlist(no) => self.library.playlist(no)?.songs.first(),
            _ => self.song_on(line),
        };
        song.map(|s| s.thumb.as_str()).or_else(|| self.card_on(line).map(|c| c.thumb.as_str()))
    }

    /// Fetches the covers that are missing on this page, or will be when it's scrolled a bit.
    fn fetch_covers(&mut self) {
        let area = self.list_area();
        let near = |r: &Rc| r.y + r.h > area.y && r.y < area.y + area.h + self.px(4 * ROW);
        let title = self.open_shelf().map(|s| s.card().thumb.as_str());
        let rows: Vec<Line> = self.rows().iter().filter(|(_, r)| near(r)).map(|r| r.0).collect();
        let faces = rows.iter().filter_map(|l| if let Line::Faces(l) = l { Some(self.faces_on(*l)) } else { None }).flatten();
        let faces = faces.filter(|f| !f.1.thumb.is_empty()).map(|f| face_key(&f.1.thumb));
        let urls = title.into_iter().chain(rows.iter().filter_map(|l| self.cover_of(*l))).filter(|u| !u.is_empty()).map(str::to_owned).chain(faces).collect();
        self.covers.want(urls, self.light);
        let hwnd = self.hwnd.0 as isize;
        while let Some(url) = self.covers.take() {
            let size = self.cover_size(&url);
            spawn_com(move || {
                let p = cover(url.trim_end_matches(LARGER), size);
                post(hwnd, Event::Thumb(url, p));
            });
        }
    }

    /// How large a small cover is, by the key it has in `covers`.
    fn cover_size(&self, key: &str) -> i32 {
        self.px(if key.ends_with(LARGER) { FACE } else { THUMB })
    }

    // ---- where things are ----

    /// The song that's playing fills the panel, rather than a line at its bottom.
    fn on_song(&self) -> bool {
        self.page == Page::Home && self.song().is_some()
    }

    fn mini(&self) -> bool {
        self.page != Page::Home && self.song().is_some()
    }

    /// The part of the panel that lists scroll in.
    fn list_area(&self) -> Rc {
        if self.on_words() {
            return self.words_area();
        }
        let top = LIST + if self.title().is_some() { HEAD } else { 0 };
        let bottom = HEIGHT - if self.mini() { MINI + 14 } else { 8 };
        self.rc(0, top, WIDTH, bottom - top)
    }

    fn scroll_end(&self) -> f32 {
        if self.on_words() {
            return self.words_end();
        }
        let all: i32 = self.lines().into_iter().map(|l| self.height(l)).sum();
        (all - self.list_area().h).max(0) as f32
    }

    /// Where a control is. (For lines, see `rows`.)
    fn place(&self, hit: Hit) -> Rc {
        let song = self.on_song();
        let y = HEIGHT - MINI - 8;
        match hit {
            Hit::Field => self.rc(12, 12, FIELD_WIDTH, 36),
            Hit::Clear if matches!(self.page, Page::Results | Page::Name) || self.has_text() => self.rc(12 + FIELD_WIDTH - 32, 14, 30, 32),
            Hit::Home => self.rc(WIDTH - 12 - 4 * TOP, 16, TOP, TOP),
            Hit::Library => self.rc(WIDTH - 12 - 3 * TOP, 16, TOP, TOP),
            Hit::More => self.rc(WIDTH - 12 - 2 * TOP, 16, TOP, TOP),
            Hit::Quit => self.rc(WIDTH - 12 - TOP, 16, TOP, TOP),
            // With the small cover, everything ends where the cover does.
            _ if song && !self.large_art && self.below_cover(hit).is_some() => self.below_cover(hit).unwrap_or_default(),
            Hit::Bar if song => self.rc(24, 316, WIDTH - 48, 16),
            Hit::Prev if song => self.rc(WIDTH / 2 - 24 - 18 - 40, 348, 40, 40),
            Hit::Play if song => self.rc(WIDTH / 2 - 24, 344, 48, 48),
            Hit::Next if song => self.rc(WIDTH / 2 + 24 + 18, 348, 40, 40),
            // (Below the heart and the queue.)
            Hit::Shuffle if song => self.rc(28, 394, 28, 28),
            Hit::Mute if song => self.rc(64, 395, 28, 26),
            Hit::Volume if song => self.rc(96, 398, WIDTH - 96 - 132, 20),
            Hit::Words if song => self.rc(WIDTH - 64 - 28 - 36, 394, 28, 28),
            Hit::AddTo if song => self.rc(WIDTH - 64 - 28, 394, 28, 28),
            Hit::Repeat if song => self.rc(WIDTH - 28 - 28, 394, 28, 28),
            Hit::By(_) | Hit::Artists if song && self.trouble.is_empty() => {
                let spots = self.by_spots.borrow();
                spots.iter().find(|s| s.0 == hit).map_or(Rc::default(), |&(_, x, w)| Rc { x: x - self.px(3), w: w + self.px(6), ..self.rc(0, if self.large_art { 292 } else { 306 }, 0, 20) })
            }
            Hit::Like if song => self.rc(24, 350, 36, 36),
            Hit::Queue if song => self.rc(WIDTH - 24 - 36, 350, 36, 36),
            Hit::Back if self.title().is_some() && self.page != Page::Library => self.rc(10, 56, 32, 32),
            Hit::About if matches!(self.page, Page::Songs(Place::Playlist(_))) || self.page == Page::Songs(Place::Recent) && !self.history.is_empty() => self.rc(WIDTH - 12 - 32, 56, 32, 32),
            Hit::PlayAll | Hit::MixAll if matches!(self.page, Page::Songs(_)) && self.songs().len() > (hit == Hit::MixAll) as usize => {
                let about = if self.place(Hit::About).w + self.place(Hit::Save).w + self.place(Hit::Love).w > 0 { 32 } else { 0 };
                self.rc(WIDTH - 12 - about - if hit == Hit::PlayAll { 32 } else { 66 }, 56, 32, 32)
            }
            Hit::Save if self.savable() => self.rc(WIDTH - 12 - 32, 56, 32, 32),
            Hit::Love if self.artist_here().is_some() => self.rc(WIDTH - 12 - 32, 56, 32, 32),
            Hit::Play if self.mini() => self.rc(WIDTH - 90, y + 11, 34, 34),
            Hit::Next if self.mini() => self.rc(WIDTH - 54, y + 11, 34, 34),
            Hit::Mini if self.mini() => self.rc(8, y, WIDTH - 16, MINI),
            Hit::Toast if self.toast.is_some() => {
                let bottom = if song { if self.large_art { 64 + ART - 10 } else { COVER_TOP + SMALL_ART - 10 } } else { HEIGHT - if self.mini() { MINI + 16 } else { 10 } };
                let h = if self.toast.as_ref().is_some_and(|t| t.text.contains('\n')) { 54 } else { 36 };
                self.rc(16, bottom - h, WIDTH - 32, h)
            }
            Hit::Item(i) => self.menu.as_ref().map_or(Rc::default(), |m| Rc { x: m.spot.x, y: m.spot.y + self.px(6) + i as i32 * self.px(ITEM), w: m.spot.w, h: self.px(ITEM) }),
            Hit::Choice(i) => self.whole_option(i),
            Hit::Tab(group) => self.option_tab(group),
            Hit::Design(large) => self.one_of(Opt::Design, large as usize),
            Hit::Glass(i) => self.one_of(Opt::Glass, i),
            Hit::Nap(i) => self.one_of(Opt::Nap, i),
            Hit::File(save) => self.one_of(Opt::File, !save as usize),
            Hit::Dock(edge) => self.one_of(Opt::Edge, edge as usize),
            Hit::Style(style) => self.one_of(Opt::Style, style as usize),
            Hit::Size(i) => self.one_of(Opt::Size, i),
            Hit::Smooth(i) => self.one_of(Opt::Smooth, i),
            Hit::Swatch(i) => self.swatch(i),
            Hit::Hue => self.hue_bar(),
            _ => Rc::default(),
        }
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        use Hit::*;
        if let Some(m) = &self.menu {
            return (0..m.items.len()).map(Item).find(|&h| self.place(h).has(x, y)).unwrap_or(Shade);
        }
        let controls = [Toast, Clear, Field, Home, Library, More, Quit, Back, PlayAll, MixAll, About, Save, Love, Like, Prev, Play, Next, Queue, Bar, Mute, Volume, Words, AddTo, Shuffle, Repeat, Mini];
        let names = self.by_spots.borrow();
        if let Some(h) = controls.into_iter().chain(names.iter().map(|s| s.0)).find(|&h| self.place(h).has(x, y)) {
            return h;
        }
        if let Some(verse) = self.verse_at(x, y) {
            return verse;
        }
        if self.on_options() {
            let choices = Edge::ALL.map(Dock).into_iter().chain(crate::app::Style::ALL.map(Style)).chain([0, 1, 2].map(Size)).chain([0, 1, 2].map(Smooth));
            let more = Group::ALL.map(Tab).into_iter().chain([false, true].map(Design)).chain((0..options::BACKS.len()).map(Glass)).chain((0..options::NAPS.len()).map(Nap)).chain([true, false].map(File));
            let colors = (0..color::THEMES.len()).map(Swatch).chain([Hue]);
            return choices.chain(more).chain(colors).chain((0..self.options().len()).map(Choice)).find(|&h| self.place(h).has(x, y)).unwrap_or(Nothing);
        }
        if !self.list_area().has(x, y) {
            return Nothing;
        }
        let Some((n, (line, r))) = self.rows().into_iter().enumerate().find(|(_, (_, r))| r.has(x, y)) else { return Nothing };
        match self.buttons(n, line, r).into_iter().find(|(_, r)| r.has(x, y)) {
            Some((button, _)) => button,
            None if line.heading() => Nothing,
            None => Row(n),
        }
    }

    fn work(&mut self) -> RECT {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            if !GetMonitorInfoW(self.monitor, &mut info).as_bool() {
                self.monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
                _ = GetMonitorInfoW(self.monitor, &mut info);
            }
        }
        info.rcWork
    }

    /// The panel's place in the middle of the screen.
    fn middle(&mut self) -> (i32, i32) {
        let work = self.work();
        ((work.left + work.right - self.px(WIDTH)) / 2, (work.top + work.bottom - self.px(HEIGHT)) / 2)
    }

    fn spots(&mut self) -> Spots {
        let work = self.work();
        let (w, h, gap) = (self.px(WIDTH), self.px(HEIGHT), self.px(GAP));
        let y = self.top.min(work.bottom - h - gap).max(work.top + gap);
        let (home, middle) = match self.edge {
            Edge::Left => ((work.left + gap, y), (work.left, y + h / 2)),
            Edge::Right => ((work.right - w - gap, y), (work.right, y + h / 2)),
            Edge::Top => {
                let x = self.left.min(work.right - w - gap).max(work.left + gap);
                ((x, work.top + gap), (x + w / 2, side::crown(self.monitor, work).0))
            }
        };
        Spots { home, size: (w, h), middle }
    }

    // ---- coming and going ----

    /// Sizes and places everything again. A slide in progress goes on, and so does a drag.
    fn fit(&mut self) {
        if self.notch.panel.is_some() {
            self.arrive();
        }
        let s = self.spots();
        if self.glide.is_none() && !self.moving {
            self.xy = s.home;
        }
        unsafe {
            _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), self.xy.0, self.xy.1, s.size.0, s.size.1, SWP_NOACTIVATE);
            let r = self.typing_place();
            _ = SetWindowPos(self.edit, None, r.x, r.y, r.w, r.h, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        self.sync();
        let to = self.pose();
        self.notch.jump(to);
        self.nudge();
        self.redraw();
    }

    /// Where the text in the search box is: a window of its own.
    fn typing_place(&self) -> Rc {
        let (f, h) = (self.place(Hit::Field), self.px(18));
        // (Apple's letters are wider: the hint needs the room of the cross, which isn't there yet.)
        let end = if cfg!(target_os = "macos") && !self.has_text() { 8 } else { 30 };
        Rc { x: f.x + self.px(34), y: f.y + (f.h - h) / 2, w: f.w - self.px(34 + end), h }
    }

    /// Shows or hides the two windows as things stand.
    fn sync(&mut self) {
        let grows = self.notch.panel.is_some();
        let panel = !self.hidden && self.open;
        let tab = !self.hidden && (grows || !self.open && self.style != Style::Off);
        unsafe {
            if tab != self.tab_on {
                self.tab_on = tab;
                if !grows {
                    self.nudge();
                }
                _ = ShowWindow(self.tab, if tab { SW_SHOWNA } else { SW_HIDE });
            }
            if panel != self.panel_on {
                self.panel_on = panel;
                if panel {
                    // While the notch grows, it's already there but can't be seen. (At zero it
                    // wouldn't get the mouse either.)
                    _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), if grows { 1 } else { 255 }, LWA_ALPHA);
                }
                _ = ShowWindow(self.hwnd, if panel { SW_SHOWNA } else { SW_HIDE });
                if panel {
                    // Now, so that it doesn't appear with an old picture.
                    side::paint_now(self);
                }
            }
        }
    }

    /// Moves the open panel to its place.
    fn slide(&mut self) {
        self.glide = Some(Glide { from: self.xy, began: Instant::now() });
        self.step();
        self.look_behind(glass::Why::Follow);
    }

    fn reveal(&mut self) {
        self.peeking = false;
        self.dismissed = None;
        (self.hovering, self.fresh, self.telling) = (false, false, false);
        if !self.open {
            self.freshen();
            self.open = true;
            self.xy = self.spots().home;
            unsafe { _ = SetWindowPos(self.hwnd, None, self.xy.0, self.xy.1, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER) };
            // (If it only turns back, it has its glass still.)
            if self.notch.panel.is_none() {
                self.look_first();
            }
            self.glass_wait = 0;
            self.look_later(GLASS_CALM);
            self.grow();
            // (Only the first time, or it never goes while the panel opens again and again.)
            if let Some(t) = self.toast.as_mut().filter(|t| t.unseen) {
                t.unseen = false;
                unsafe { SetTimer(Some(self.hwnd), TOAST, t.ms, None) };
            }
            self.mention();
            self.follow_words(true);
        }
        self.guard();
    }

    /// Starts watching for the mouse to leave, unless the panel stays anyway.
    fn guard(&mut self) {
        unsafe {
            if self.open && !self.pinned {
                SetTimer(Some(self.hwnd), WATCH, LOOK, None);
            } else {
                _ = KillTimer(Some(self.hwnd), WATCH);
            }
        }
    }

    fn hold(&mut self, ms: u64) {
        self.watch.hold = Some(Instant::now() + Duration::from_millis(ms));
    }

    /// The keyboard is in use, or an answer to it has come. If the panel is open without the
    /// mouse, it stays for the next key.
    fn touch(&mut self) {
        self.typed = Some(Instant::now());
        if self.watch.hold.is_some() {
            self.hold(WELCOME);
        }
    }

    fn conceal(&mut self) {
        self.open = false;
        unsafe { _ = KillTimer(Some(self.hwnd), GLASS) };
        self.guard();
        self.hover = Hit::Nothing;
        // A hidden window shouldn't keep the keyboard: Space would still stop the music.
        unsafe {
            if GetForegroundWindow() == self.hwnd && IsWindow(Some(self.before)).as_bool() {
                _ = SetForegroundWindow(self.before);
            }
        }
        self.glide = None;
        self.follow_words(false);
        self.grow();
    }

    /// Esc: leave now, even with the mouse on the panel.
    fn dismiss(&mut self) {
        if !self.pinned {
            self.put_away();
        }
    }

    /// The same, but also if it's pinned open: it was asked for by name.
    fn put_away(&mut self) {
        if self.open {
            self.dismissed = Some(self.mouse());
            self.conceal();
        }
    }

    /// The mouse is on the panel. If that was leaving, it comes back.
    fn caught(&mut self) {
        if !self.open && self.dismissed.is_none() {
            self.reveal();
        }
    }

    fn busy(&self) -> bool {
        self.glide.is_some() || self.tab_on && self.notch.moving() || self.scroll != self.scroll_to || self.pull() != 0
    }

    /// Which way the list scrolls, if a song is dragged to the end of what's visible.
    fn pull(&self) -> i32 {
        let Some(l) = self.lift.as_ref().filter(|l| l.moving) else { return 0 };
        let (area, near) = (self.list_area(), self.px(6));
        let (top, bottom) = (l.y - l.grab, l.y - l.grab + self.px(ROW));
        // Only as far as the user's own songs go, because it can't be put anywhere else.
        let mine: Vec<Rc> = self.rows().into_iter().filter(|(line, _)| self.added_on(*line).is_some()).map(|(_, r)| r).collect();
        match (mine.first(), mine.last()) {
            (Some(r), _) if top < area.y + near && r.y < area.y => -1,
            (_, Some(r)) if bottom > area.y + area.h - near && r.y + r.h > area.y + area.h => 1,
            _ => 0,
        }
    }

    /// The next frame of whatever is moving.
    fn step(&mut self) {
        if let Some(g) = &self.glide {
            let (from, t) = (g.from, (g.began.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0));
            let to = self.spots().home;
            let ease = 1.0 - (1.0 - t).powi(3);
            let go = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
            self.xy = (go(from.0, to.0), go(from.1, to.1));
            unsafe { _ = SetWindowPos(self.hwnd, None, self.xy.0, self.xy.1, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER) };
            if t >= 1.0 {
                self.glide = None;
            }
        }
        if self.tab_on && self.notch.moving() {
            self.frame();
        }
        // How many frames at 60 a second this is. Some screens show twice as many.
        let now = Instant::now();
        let since = self.stepped.replace(now).map_or(1.0, |t| (now - t).as_secs_f32() * 60.0);
        let frames = if since > 6.0 { 1.0 } else { since };
        if self.scroll != self.scroll_to {
            self.scroll += (self.scroll_to - self.scroll) * (1.0 - 0.72f32.powf(frames));
            if (self.scroll - self.scroll_to).abs() < 0.6 {
                self.scroll = self.scroll_to;
            }
            self.redraw();
        }
        let pull = self.pull();
        if pull != 0 {
            self.roll(self.scroll + (pull * self.px(5)) as f32 * frames, true);
            self.carry(self.lift.as_ref().map_or(0, |l| l.y));
        }
    }

    /// The mouse's place, or the last one known (Windows doesn't tell while locked).
    fn mouse(&mut self) -> POINT {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_ok() {
            self.mouse = p;
        }
        self.mouse
    }

    /// Again and again while the panel is open: is it time to leave?
    fn watch(&mut self) {
        // On its way to another edge it leaves the mouse behind.
        if self.glide.is_some() {
            return;
        }
        let p = self.mouse();
        let s = self.spots();
        // Up to the edge of the screen counts too.
        let (near, edge) = (self.px(3), self.px(GAP));
        let zone = Rc { x: self.xy.0, y: self.xy.1, w: s.size.0, h: s.size.1 }.grown(near);
        let zone = match self.edge {
            Edge::Left => Rc { x: zone.x - edge, w: zone.w + edge, ..zone },
            // (On a Mac there's the menu bar between the two.)
            Edge::Top => {
                let top = s.middle.1.min(zone.y - edge);
                Rc { y: top, h: zone.y + zone.h - top, ..zone }
            }
            Edge::Right => Rc { w: zone.w + edge, ..zone },
        };
        let typing = unsafe {
            let front = GetForegroundWindow();
            if front != self.hwnd && !front.is_invalid() {
                self.before = front;
            }
            front == self.hwnd && GetFocus() == self.edit && self.typed.is_some_and(|t| t.elapsed() < TYPING)
        };
        let busy = typing || self.moving || self.drag.is_some() || self.lift.is_some() || self.tray.menu || self.hidden;
        if self.watch.leave(zone.has(p.x, p.y), busy, Instant::now()) {
            self.conceal();
        }
    }

    /// The mouse is on the notch, which swells a little. The panel comes out if it stays there.
    fn near_tab(&mut self) {
        let p = self.mouse;
        // (Windows also tells when the notch comes under a mouse that doesn't move.)
        if self.open || self.dismissed == Some(p) || !self.notch_zone().has(p.x, p.y) {
            return;
        }
        if self.lingers() {
            return self.caught();
        }
        if !std::mem::replace(&mut self.hovering, true) {
            side::tell_when_left(self.tab);
            self.nudge();
        }
        if !self.peeking {
            self.peeking = true;
            let rest = if self.edge == Edge::Top { DWELL_TOP } else { DWELL };
            unsafe { SetTimer(Some(self.hwnd), PEEK, rest, None) };
            // So that it's there when the panel comes.
            self.look_behind(glass::Why::Fresh);
        }
    }

    /// The mouse isn't on the notch any more.
    fn off_tab(&mut self) {
        self.hovering = false;
        self.nudge();
    }

    fn peek(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), PEEK) };
        let p = self.mouse();
        // Not while something is being dragged past.
        let held = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
        if !std::mem::take(&mut self.peeking) {
            return;
        }
        if !self.notch_zone().has(p.x, p.y) {
            self.off_tab();
        } else if !held {
            self.reveal();
        }
    }

    fn redraw(&self) {
        unsafe { _ = InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn set_look(&mut self, look: Look) {
        side::dress(self.hwnd, self.edit, &look);
        self.accent = self.natural();
        self.shine = None;
        self.look = look;
        self.make_blank();
        self.redraw();
        self.nudge();
    }

    // ---- glass ----

    /// Puts the glass on or takes it off, as the user wants. On may also mean that it's another
    /// kind now.
    fn wear(&mut self) {
        stream::LIGHT.store(self.light, Relaxed);
        let on = self.wants_glass && !self.light;
        if !on {
            self.glass = None;
        } else if self.glass.is_none() {
            let hwnd = self.hwnd.0 as isize;
            self.glass = Some(Glass::new([self.hwnd, self.tab], move |lively| post(hwnd, Event::Glass(lively))));
        }
        if !on {
            self.set_look(self.plain_look());
        } else if self.open {
            self.look_behind(glass::Why::Fresh);
        }
    }

    /// Asks what's behind the panel, or behind the place where it's about to open.
    fn look_behind(&mut self, why: glass::Why) {
        unsafe { _ = KillTimer(Some(self.hwnd), GLASS) };
        if self.glass.is_none() || self.hidden || !self.awake {
            return self.look_later(GLASS_IDLE);
        }
        let s = self.spots();
        let (x, y) = if self.open { self.xy } else { s.home };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: x + s.size.0 / 2, y: y + s.size.1 / 2 }, MONITOR_DEFAULTTONEAREST), &mut info) };
        let m = info.rcMonitor;
        let scale = self.dpi as f32 / 96.0;
        // (Until a new song's cover is here, the last one's colours stay.)
        let wash = self.theme.map(|c| (Wash::plain(c), glass::THEME)).or(self.song().and(self.art.as_deref()).map(|a| (a.wash, glass::ALBUM)));
        if let Some(g) = &mut self.glass {
            g.ask(why, Rc { x, y, w: s.size.0, h: s.size.1 }, Rc { x: m.left, y: m.top, w: m.right - m.left, h: m.bottom - m.top }, scale, self.strength, wash);
        }
    }

    fn look_later(&mut self, ms: u32) {
        if self.glass.is_some() && self.open {
            unsafe { SetTimer(Some(self.hwnd), GLASS, ms, None) };
        }
    }

    /// Before the panel opens: gets its glass, if that didn't happen while the mouse was resting
    /// on the notch.
    fn look_first(&mut self) {
        if self.glass.is_none() {
            return;
        }
        let wait = |a: &App| a.glass.as_ref().map(|g| g.wait(Duration::from_millis(150)));
        wait(self);
        if !self.glaze() {
            self.look_behind(glass::Why::Fresh);
            wait(self);
            self.glaze();
        }
    }

    /// Puts on the newest glass. False if there's none for this place.
    fn glaze(&mut self) -> bool {
        let Some(mut s) = self.glass.as_ref().and_then(Glass::take) else { return false };
        let fits = s.look.back.len() == (self.px(WIDTH) * self.px(HEIGHT)) as usize;
        if !fits || !self.panel_on && ((s.spot.x, s.spot.y) != self.xy || s.at.elapsed() > Duration::from_millis(500)) {
            return false;
        }
        s.look.accent = draw::over(self.accent, s.bright);
        self.shine = Some(s.bright);
        side::dress(self.hwnd, self.edit, &s.look);
        let accent = std::mem::replace(&mut self.look, s.look).accent;
        if accent != self.look.accent {
            self.make_blank();
        }
        self.redraw();
        true
    }

    /// An answer from the glass.
    fn glazed(&mut self, lively: bool) {
        // (Before the panel opens, `look_first` takes it.)
        if self.glass.is_none() || !self.open {
            return;
        }
        self.glaze();
        if self.moving || self.glide.is_some() {
            return self.look_behind(glass::Why::Follow);
        }
        self.glass_wait = if lively { GLASS_LIVELY } else { (self.glass_wait + 50).clamp(GLASS_CALM, GLASS_IDLE) };
        self.look_later(self.glass_wait);
    }

    // ---- searching ----

    fn query(&self) -> String {
        side::text(self.edit).trim().to_owned()
    }

    /// Puts text in the search box, chosen so that typing replaces it.
    fn write(&self, text: &str) {
        side::write(self.edit, text);
    }

    fn has_text(&self) -> bool {
        side::has_text(self.edit)
    }

    fn search(&mut self) {
        let q = self.query();
        self.no_hints();
        self.hints = None;
        if let Some(link) = yt::link(&q) {
            return self.follow(link, true);
        }
        self.search_no += 1;
        self.results.clear();
        self.artists.clear();
        self.note = None;
        self.searching = !q.is_empty();
        if q.is_empty() {
            return if self.page == Page::Results { self.visit(Page::Home) };
        }
        self.visit(Page::Results);
        let (hwnd, no) = (self.hwnd.0 as isize, self.search_no);
        spawn(move || post(hwnd, Event::Found(no, artist::search(&q))));
    }

    fn roll(&mut self, to: f32, now: bool) {
        self.scroll_to = to.clamp(0.0, self.scroll_end()).round();
        if now {
            self.scroll = self.scroll_to;
        }
        self.redraw();
    }

    /// The search box was clicked: show what was there last again.
    fn open_list(&mut self) {
        self.typed = Some(Instant::now());
        if self.page == Page::Name {
            return;
        }
        self.show_options(false);
        if self.query().is_empty() {
            self.show_lately();
        } else if self.hints.is_some() {
            self.open(Page::Typing);
        } else if self.page != Page::Results && !(self.results.is_empty() && self.artists.is_empty()) {
            let at = self.found_at;
            self.visit(Page::Results);
            self.roll(at, true);
        }
        self.redraw();
    }

    // ---- playing ----

    fn silence(&mut self) {
        if let Some(b) = self.buf.take() {
            b.cancel();
        }
        self.player = None;
        self.part();
    }

    /// Plays a song of this page. In a playlist the rest of it follows, and otherwise
    /// similar songs.
    fn pick(&mut self, i: usize) {
        if let Page::Songs(place) = self.page {
            return self.play_kept(place, i, false);
        }
        let Some(song) = self.songs().get(i).cloned() else { return };
        self.visit(Page::Home);
        self.forget_mix();
        let id = song.id.clone();
        self.queue.play(song);
        self.mix(id);
        self.begin(false);
    }

    /// Plays what's kept in a place, starting with song `i`. With `auto`, songs that won't
    /// play are skipped from the start.
    fn play_kept(&mut self, place: Place, i: usize, auto: bool) {
        let songs = self.kept(place).to_vec();
        if i < songs.len() {
            self.forget_mix();
            self.queue.play_list(songs, i, &self.name_of(place));
            self.begin(auto);
        }
    }

    /// Plays all of it from the first song, or in any order.
    fn play_all(&mut self, place: Place, shuffle: bool) {
        self.queue.shuffle = shuffle;
        let i = if shuffle { queue::any(self.kept(place).len()) } else { 0 };
        self.play_kept(place, i, true);
    }

    /// Similar songs that are on their way belong to what played before.
    fn forget_mix(&mut self) {
        self.mix_no += 1;
        self.mixing = false;
    }

    /// The user has picked something to play.
    fn begin(&mut self, auto: bool) {
        self.fails = 0;
        // Long enough to see the song start, when it was picked without the mouse.
        self.hold(2500);
        self.start(auto);
        // Leaves the search box, so that clicking it again brings the results back.
        unsafe { _ = SetFocus(Some(self.hwnd)) };
    }

    /// Adds songs like `id` to the end of the queue.
    fn mix(&mut self, id: String) {
        if !std::mem::replace(&mut self.mixing, true) {
            let (hwnd, no) = (self.hwnd.0 as isize, self.mix_no);
            spawn(move || post(hwnd, Event::Similar(no, yt::radio(&id).unwrap_or_default())));
        }
    }

    /// Makes sure there's something to play later on.
    fn refill(&mut self) {
        if !self.queue.come_round()
            && self.queue.next().len() < 3
            && let Some(last) = self.queue.last().map(|s| s.id.clone())
        {
            self.mix(last);
        }
    }

    /// Plays a song from further on in the queue now.
    fn jump(&mut self, no: u64) {
        if self.queue.jump(no) {
            self.fails = 0;
            self.start(false);
        }
    }

    /// Adds songs to the queue for the user: next, or after the others they added.
    fn enqueue(&mut self, songs: Vec<Song>, first: bool) {
        let idle = self.song().is_none();
        let many = songs.len();
        for s in songs {
            self.queue.add(s, first);
        }
        if idle {
            self.start(many > 1);
        } else if self.over {
            self.go(1, true);
        } else {
            let text = if first { "Plays next".into() } else if many == 1 { "Added to your queue".into() } else { format!("{many} songs added to your queue") };
            self.tell(text, (self.page != Page::Queue).then_some(Offer::ShowQueue));
        }
        self.redraw();
    }

    /// Shows a message for a while.
    fn tell(&mut self, text: String, offer: Option<Offer>) {
        let ms = if text.contains('\n') { 10_000 } else if offer.is_some() { 5000 } else { 2500 };
        self.toast = Some(Toast { text, offer, ms, unseen: !self.open });
        unsafe { SetTimer(Some(self.hwnd), TOAST, ms, None) };
        self.redraw();
    }

    /// The message goes, unless it's about trouble and the panel was closed all the time.
    fn hush(&mut self) {
        if self.toast.as_ref().is_none_or(|t| !t.unseen || !t.text.contains('\n')) {
            unsafe { _ = KillTimer(Some(self.hwnd), TOAST) };
            self.toast = None;
            self.redraw();
        }
    }

    fn take_offer(&mut self) {
        match self.toast.take().and_then(|t| t.offer) {
            Some(Offer::ShowQueue) => self.open(Page::Queue),
            Some(Offer::Undo(Undo::Queue(gone))) => self.queue.restore(gone),
            Some(Offer::Undo(Undo::Like(i, song))) => {
                library::put_back(&mut self.library.liked, i, song);
                self.keep();
            }
            Some(Offer::Undo(Undo::TakeOut(no, i, song))) => {
                if let Some(p) = self.library.playlist_mut(no) {
                    library::put_back(&mut p.songs, i, song);
                }
                self.keep();
            }
            Some(Offer::Undo(Undo::Delete(i, playlist))) => {
                self.library.restore(i, playlist);
                self.keep();
            }
            Some(Offer::Undo(Undo::Forget(history))) => {
                self.history = history;
                self.history.save();
            }
            Some(Offer::Update) => self.update(),
            Some(Offer::Download) => side::browse(update::PAGE),
            None => {}
        }
        self.redraw();
    }

    // ---- liked songs and playlists ----

    /// Saves the library after a change.
    fn keep(&mut self) {
        let hwnd = self.hwnd.0 as isize;
        self.library.save(move |done| {
            if !done {
                post(hwnd, Event::Unsaved);
            }
        });
        self.roll(self.scroll_to, false);
    }

    /// Likes a song, or stops liking it.
    fn like(&mut self, song: Song) {
        // (On the page of liked songs it's gone at once, perhaps by mistake.)
        if let Some(i) = self.library.like(&song)
            && self.page == Page::Songs(Place::Liked)
        {
            self.tell("Removed from liked songs".into(), Some(Offer::Undo(Undo::Like(i, song))));
        }
        self.keep();
    }

    /// Asks which playlist a song should go to.
    fn ask_playlist(&mut self, song: Song) {
        self.choosing = Some(song);
        self.open(Page::Choose);
    }

    fn add_to(&mut self, no: u32) {
        let Some(song) = self.choosing.clone() else { return };
        let new = self.library.add(no, song);
        let name = self.name_of(Place::Playlist(no));
        self.back();
        self.tell(if new { format!("Added to {name}") } else { format!("Already in {name}") }, None);
        if new {
            self.keep();
        }
    }

    /// Asks for a playlist's name, which is typed in the search box.
    fn ask_name(&mut self, what: Naming) {
        self.open(Page::Name);
        self.aside = self.query();
        HINT.set("Playlist name");
        self.write(&match what {
            Naming::Rename(no) => self.name_of(Place::Playlist(no)),
            Naming::New(_) => String::new(),
        });
        self.naming = Some(what);
        unsafe { _ = SetFocus(Some(self.edit)) };
    }

    /// The name is typed.
    fn name(&mut self) {
        let name = self.query();
        let what = self.naming.take();
        self.back();
        match what {
            Some(Naming::New(None)) => {
                let no = self.library.create(&name);
                self.open(Page::Songs(Place::Playlist(no)));
            }
            Some(Naming::New(Some(_))) => {
                let no = self.library.create(&name);
                self.add_to(no);
            }
            Some(Naming::Rename(no)) if !name.is_empty() => self.library.rename(no, &name),
            _ => return,
        }
        self.keep();
        unsafe { _ = SetFocus(Some(self.hwnd)) };
    }

    fn delete(&mut self, no: u32) {
        if self.page == Page::Songs(Place::Playlist(no)) {
            self.back();
        }
        if let Some((i, playlist)) = self.library.delete(no) {
            self.tell(format!("{} is deleted", playlist.name), Some(Offer::Undo(Undo::Delete(i, playlist))));
            self.keep();
        }
    }

    // ---- the song that plays ----

    /// Keeps what plays for the next time the app starts.
    fn remember(&self, at_once: bool) {
        session::save(&self.queue, self.pos.as_secs_f64(), at_once);
        if at_once {
            self.history.finish();
        }
    }

    /// Goes back to what played when the app was closed, but doesn't play it yet.
    fn resume(&mut self, was: Session) {
        self.queue = was.queue;
        if self.song().is_some() {
            self.pos = Duration::from_secs_f64(was.secs.min(f64::from(self.length()) - 2.0).max(0.0));
            self.base = self.pos;
            self.name_windows();
            self.fetch_art();
            self.look_up_artists(self.song());
            self.follow_words(true);
        }
    }

    /// The song's name for the window and the icon.
    fn name_windows(&mut self) {
        let Some(song) = self.song() else { return };
        let name = format!("{} – {}", song.title, song.artist);
        side::name(self.hwnd, &name);
        self.tray.say(self.hwnd, name);
    }

    /// Tells Windows what plays, for its own panel and the media keys. Only once something has
    /// played, so that the keys keep working for other apps until then.
    fn tell_windows(&mut self) {
        let playing = !self.paused;
        if self.media.is_none() && playing && self.song().is_some() {
            let hwnd = self.hwnd.0 as isize;
            self.media = Media::new(self.hwnd, move |key| post(hwnd, Event::Key(key))).ok();
        }
        if let (Some(m), Some(song)) = (&mut self.media, self.queue.now()) {
            m.tell(song, playing);
        }
    }

    /// Starts the queue's current song from its beginning.
    fn start(&mut self, auto: bool) {
        self.silence();
        self.auto = auto;
        self.paused = false;
        self.waiting = false;
        self.trouble.clear();
        self.pos = Duration::ZERO;
        self.base = Duration::ZERO;
        self.asked_ahead.clear();
        // Its name appears on the notch if the panel is away.
        (self.fresh, self.telling) = (!self.open, false);
        let Some(id) = self.song().map(|s| s.id.clone()) else { return };
        self.buf = self.ahead.take().and_then(|(ahead, b)| {
            if ahead == id {
                return Some(b);
            }
            b.cancel();
            None
        });
        self.name_windows();
        self.fetch_art();
        self.look_up_artists(self.song());
        self.follow_words(false);
        self.load(Duration::ZERO);
        self.refill();
        self.remember(false);
        // The queue has moved on, if that's what is on screen.
        self.roll(self.scroll_to, false);
    }

    /// Gets the current song's cover, unless it's here already. The colours stay until then.
    fn fetch_art(&mut self) {
        let Some(url) = self.song().map(|s| s.thumb.clone()) else { return };
        if self.art.as_ref().is_some_and(|a| a.url == url && a.big.size == self.art_place().w) {
            return;
        }
        let (hwnd, size, half, small, w, h) = (self.hwnd.0 as isize, self.art_place().w, self.px(ART) / 2, self.px(THUMB), self.px(WIDTH), self.px(HEIGHT));
        let [rest, card] = notch::cover_sizes(self.scale());
        spawn_com(move || {
            if let Some(big) = cover(&url, size) {
                let (wash, accent) = (Wash::new(&big, w as f32 / h as f32), draw::accent(&big));
                let look = Look::new(Some((wash, accent)), w, h);
                let notch = [rest, card, half].map(|s| big.small(s));
                post(hwnd, Event::Art(Box::new(Cover { small: big.small(small), notch, wash, accent, big, url }), look));
            }
        });
    }

    /// Gets the current song ready to play from `at`.
    fn load(&mut self, at: Duration) {
        let Some(id) = self.song().map(|s| s.id.clone()) else { return };
        self.play_no += 1;
        self.loading = true;
        self.over = false;
        let (hwnd, no, id, buf) = (self.hwnd.0 as isize, self.play_no, id, self.buf.clone());
        spawn(move || {
            let got = buf.map_or_else(|| Buf::open(&id), Ok).and_then(|b| match b.source(at) {
                Ok(s) => Ok((b, s)),
                Err(e) => {
                    b.cancel();
                    Err(e)
                }
            });
            post(hwnd, Event::Ready(no, at, got));
        });
        self.redraw();
    }

    fn ready(&mut self, at: Duration, buf: Arc<Buf>, source: Box<dyn Source + Send>) {
        self.loading = false;
        let hwnd = self.hwnd.0 as isize;
        self.queue.lasts(buf.secs.round() as u32);
        self.buf = Some(buf);
        self.base = at;
        self.pos = at;
        if !self.find_speakers() {
            return;
        }
        let Some(device) = &self.device else { return };
        self.fails = 0;
        self.trouble.clear();
        let player = Player::connect_new(device.mixer());
        if self.paused {
            player.pause();
            unsafe { SetTimer(Some(self.hwnd), REST, 30_000, None) };
        }
        let no = self.play_no;
        player.set_volume(self.loudness());
        self.leave = Arc::default();
        let voice = Voice::new(source, self.buf.as_ref().map_or(0.0, |b| b.loud_db), self.even.clone(), self.leave.clone(), std::mem::take(&mut self.come));
        player.append(Meter::new(voice, self.levels.clone()));
        player.append(EmptyCallback::new(Box::new(move || post(hwnd, Event::Ended(no)))));
        self.player = Some(player);
        unsafe { SetTimer(Some(self.hwnd), TICK, 500, None) };
        self.redraw();
    }

    fn failed(&mut self, why: String, offline: bool) {
        self.loading = false;
        self.silence();
        self.fails += 1;
        self.paused = true;
        self.trouble = why;
        // One bad song is skipped; without internet they would all be.
        if self.auto && !offline && self.fails < 4 && !self.queue.next().is_empty() {
            return self.go(1, true);
        }
        self.redraw();
    }

    fn ended(&mut self) {
        // A download that died ends early: stay there, so Play can pick it up again.
        if self.buf.as_ref().is_some_and(|b| b.failed()) {
            self.silence();
            self.base = self.pos;
            self.paused = true;
            self.trouble = "Connection lost. Press play to go on".into();
            return self.redraw();
        }
        if self.sleeps_now() {
            return;
        }
        if self.queue.repeat == Repeat::One {
            return self.seek(0.0);
        }
        self.go(1, true);
    }

    fn go(&mut self, by: isize, auto: bool) {
        if by < 0 && (self.pos.as_secs() >= 4 || self.queue.first()) {
            return self.seek(0.0);
        }
        if self.queue.step(by) {
            return self.start(auto || by > 0);
        }
        // Nothing left: keep playing if the user skipped, and go on when more arrives.
        self.waiting = true;
        if auto {
            self.silence();
            self.over = true;
            self.paused = true;
            self.base = Duration::ZERO;
            self.pos = Duration::ZERO;
        }
        self.refill();
        self.redraw();
    }

    fn seek(&mut self, secs: f32) {
        if self.song().is_some() {
            let to = Duration::from_secs_f32(secs.clamp(0.0, (self.length() - 1.0).max(0.0)));
            self.player = None;
            self.part();
            self.pos = to;
            self.base = to;
            self.load(to);
        }
    }

    fn toggle(&mut self) {
        if self.song().is_none() {
            return;
        }
        self.paused = !self.paused;
        self.trouble.clear();
        self.part();
        match &self.player {
            Some(p) if self.paused => {
                p.pause();
                // Lets go of the speakers after a while, so the PC can go to sleep.
                unsafe { SetTimer(Some(self.hwnd), REST, 30_000, None) };
                self.remember(false);
            }
            Some(p) => p.play(),
            None if !self.paused && !self.loading => self.load(self.base),
            None => {}
        }
        self.nudge();
        self.redraw();
    }

    fn rest(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), REST) };
        if self.paused && !self.loading {
            self.tick();
            self.base = self.pos;
            self.player = None;
            self.device = None;
        }
    }

    fn tick(&mut self) {
        let Some(p) = &self.player else {
            unsafe { _ = KillTimer(Some(self.hwnd), TICK) };
            return;
        };
        if self.loading {
            return;
        }
        let pos = self.base + p.get_pos();
        if pos != self.pos {
            // At the very end the player already counts from zero again.
            self.pos = if p.get_pos().is_zero() { self.pos } else { pos };
            if self.panel_on {
                self.redraw();
            } else {
                self.nudge();
            }
            if self.noted != self.play_no && self.heard() {
                self.note();
            }
            // Its cover should be there, but it doesn't wait forever.
            if self.fresh && (self.art().is_some() || self.pos.as_millis() > 1500) {
                self.tell_name();
            }
        }
        self.follow_words(false);
        self.near_end();
        // Fetch the next song early, so it starts without a gap and Next is quick. Lightweight
        // mode has only one song in memory for most of the time.
        if (self.pos.as_secs() >= 10 && !self.light || self.length() - self.pos.as_secs_f32() < 25.0)
            && let Some(next) = self.queue.next().first().filter(|n| n.song.id != self.asked_ahead)
        {
            let (hwnd, id) = (self.hwnd.0 as isize, next.song.id.clone());
            self.asked_ahead = id.clone();
            spawn(move || {
                if let Ok(b) = Buf::open(&id) {
                    post(hwnd, Event::Ahead(id, b));
                }
            });
        }
    }

    /// The song has played for half a minute, or half of it has.
    fn heard(&self) -> bool {
        self.pos.as_secs() >= 30 || self.length() > 0.0 && self.pos.as_secs_f32() * 2.0 >= self.length()
    }

    fn shuffle(&mut self) {
        self.queue.set_shuffle(!self.queue.shuffle);
        self.refill();
        self.remember(false);
        self.redraw();
    }

    fn repeat(&mut self) {
        self.queue.set_repeat(match self.queue.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        });
        self.refill();
        self.remember(false);
        self.redraw();
    }

    /// Volume as the ear hears it.
    fn loudness(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume * self.volume * self.fade }
    }

    fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        self.muted = false;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        self.pass_volume();
        self.redraw();
    }

    fn pass_volume(&self) {
        for p in self.player.iter().chain(self.leaving.as_ref().map(|l| &l.0)) {
            p.set_volume(self.loudness());
        }
    }

    // ---- events ----

    fn event(&mut self, e: Event) {
        match e {
            Event::Found(no, r) if no == self.search_no => {
                self.searching = false;
                self.touch();
                match r {
                    Ok((songs, first, others)) => {
                        if songs.is_empty() && first.is_none() && others.is_empty() {
                            self.note = Some(("\u{e721}", "Nothing found".into(), "Check the spelling, or try another word"));
                        }
                        self.results = songs;
                        self.first_artist = first.is_some();
                        self.artists = first.into_iter().chain(others).collect();
                    }
                    Err(e) => self.note = Some(("\u{e7ba}", say(&e), "Press Enter to try again")),
                }
                self.found_at = 0.0;
                self.redraw();
            }
            Event::Hints(no, hints) if no == self.hints_no => self.hints_came(hints),
            Event::Linked(no, play, song) if no == self.search_no => self.link_came(play, song),
            Event::Face(song, card) => {
                self.history.meet(&song, card);
                self.history.save();
                self.redraw();
            }
            Event::Words(id, words) => self.words_came(id, words),
            Event::Artists(song) => self.artists_came(&song),
            Event::Shelf(no, page) => self.shelf_came(no, page),
            Event::Every(no, songs) => self.every_came(no, songs),
            Event::Thumb(url, picture) => {
                // (One asked for before the display scaling changed has the wrong size.)
                if picture.as_ref().is_none_or(|p| p.size == self.cover_size(&url)) {
                    self.covers.arrived(url, picture);
                } else {
                    self.covers.busy.retain(|b| *b != url);
                }
                self.redraw();
            }
            Event::Ready(no, at, Ok((buf, source))) if no == self.play_no => self.ready(at, buf, source),
            Event::Ready(no, _, Err(e)) if no == self.play_no => self.failed(say(&e), offline(&e)),
            // An answer that came too late: stop its download, unless it's the song playing.
            Event::Ready(_, _, Ok((buf, _))) if self.buf.as_ref().is_none_or(|b| !Arc::ptr_eq(b, &buf)) => buf.cancel(),
            Event::Ahead(id, buf) => {
                if self.queue.next().first().is_some_and(|n| n.song.id == id) {
                    if let Some((_, old)) = self.ahead.replace((id, buf)) {
                        old.cancel();
                    }
                } else {
                    buf.cancel();
                }
            }
            Event::Similar(no, songs) if no == self.mix_no => {
                self.mixing = false;
                self.queue.extend(songs);
                self.redraw();
                if (std::mem::take(&mut self.waiting) || self.over) && !self.queue.next().is_empty() {
                    self.go(1, true);
                }
            }
            // The second check: the panel's size may have changed since it was asked for.
            Event::Art(art, look) if self.song().is_some_and(|s| s.thumb == art.url) && art.big.size == self.art_place().w => {
                self.art = Some(art);
                if self.black {
                    // (Only the bars take on its colour.)
                    self.recolor();
                } else if self.theme.is_some() {
                    self.redraw();
                    self.nudge();
                } else if self.shine.is_some() {
                    self.recolor();
                } else {
                    self.set_look(look);
                }
            }
            Event::Ended(no) if no == self.play_no => self.ended(),
            Event::Newer(wanted, found) => self.newer_came(wanted, found),
            Event::Coming(much) => self.coming(much),
            Event::Renewed(done) => self.renewed(done),
            Event::AudioLost => self.speakers_changed(),
            Event::Glass(lively) => self.glazed(lively),
            Event::Beside(new) => self.beside(new),
            Event::Key(media::Key::Next) => self.go(1, false),
            Event::Key(media::Key::Previous) => self.go(-1, false),
            Event::Key(key) if self.paused == (key == media::Key::Play) => self.toggle(),
            Event::Kept(done) => self.kept_file(done),
            Event::Brought(what) => self.brought(what),
            Event::Unsaved if self.library.locked() => self.tell(library::LOCKED.into(), None),
            Event::Unsaved => self.tell("Couldn't save your library\nIt tries again with your next change".into(), None),
            _ => {}
        }
    }

    // ---- mouse and keys ----

    fn fraction(&self, hit: Hit, x: i32) -> f32 {
        let r = self.place(hit);
        ((x - r.x) as f32 / r.w.max(1) as f32).clamp(0.0, 1.0)
    }

    fn mouse_down(&mut self, x: i32, y: i32) {
        self.watch.hold = None;
        let hit = self.hit(x, y);
        self.click(hit, x, y);
        if self.drag.is_none() {
            self.hover = self.hit(x, y);
        }
        // The second click counts too on buttons like Next, unless it would land on something
        // else than the first.
        self.once = matches!(hit, Hit::Row(_) | Hit::Item(_) | Hit::Heart(_) | Hit::Like | Hit::Love) || self.hit(x, y) != hit;
    }

    fn click(&mut self, hit: Hit, x: i32, y: i32) {
        // Anywhere else, a click only closes the menu.
        if let Some(menu) = self.menu.take() {
            if let Hit::Item(i) = hit {
                self.act(menu, i);
            }
            return self.redraw();
        }
        match hit {
            Hit::Field => {
                self.open_list();
                unsafe { _ = SetFocus(Some(self.edit)) };
            }
            Hit::Clear if self.page == Page::Name => self.back(),
            Hit::Clear => {
                if matches!(self.page, Page::Results | Page::Typing) {
                    self.visit(Page::Home);
                }
                self.typed = Some(Instant::now());
                self.write("");
                self.show_lately();
                unsafe { _ = SetFocus(Some(self.edit)) };
            }
            Hit::Home => self.go_home(),
            Hit::Library => self.visit(if self.page == Page::Library { Page::Home } else { Page::Library }),
            Hit::Like => {
                if let Some(s) = self.song().cloned() {
                    self.like(s);
                }
            }
            Hit::AddTo => {
                if let Some(s) = self.song().cloned() {
                    self.ask_playlist(s);
                }
            }
            Hit::PlayAll => {
                if let Page::Songs(place) = self.page {
                    self.play_all(place, false);
                }
            }
            Hit::MixAll => {
                if let Page::Songs(place) = self.page {
                    self.play_all(place, true);
                }
            }
            Hit::By(i) => {
                if let Some(s) = self.song().cloned() {
                    self.go_to_artist(&s, i);
                }
            }
            Hit::Artists => {
                let by = self.place(Hit::Artists);
                if let Some(s) = self.song().cloned() {
                    self.ask_artist(s, None, by);
                }
            }
            Hit::Words => self.toggle_words(),
            Hit::Verse(i) => self.go_to_verse(i),
            Hit::Shuffle => self.shuffle(),
            Hit::Repeat => self.repeat(),
            Hit::About => {
                let spot = self.place(Hit::About);
                match self.page {
                    Page::Songs(Place::Playlist(no)) => self.show_menu(Topic::Playlist(no), self.playlist_items(no, false), None, spot, true),
                    Page::Songs(Place::Recent) => self.show_menu(Topic::Recent, vec![Do::ForgetAll], None, spot, true),
                    _ => {}
                }
            }
            Hit::Save => self.save_shelf(),
            Hit::Love => {
                if let Some(card) = self.artist_here().cloned() {
                    self.love(card);
                }
            }
            Hit::Face(i) => {
                if let Some(card) = self.faces().get(i).cloned() {
                    let card = if self.page == Page::Library { card } else { self.history.who(card) };
                    self.show_shelf(Kind::Artist, card);
                }
            }
            Hit::Heart(n) => {
                if let Some(card) = self.lines().get(n).filter(|l| matches!(l, Line::Artist(_))).and_then(|l| self.card_on(*l)).cloned() {
                    self.love(card);
                }
                if let Some(s) = self.lines().get(n).and_then(|l| self.song_on(*l)).cloned() {
                    self.like(s);
                }
            }
            Hit::More => self.show_options(!self.on_options()),
            Hit::Mini => self.visit(Page::Home),
            Hit::Prev => self.go(-1, false),
            Hit::Next => self.go(1, false),
            Hit::Play => self.toggle(),
            Hit::Mute => {
                self.muted = !self.muted;
                self.apply_volume();
            }
            Hit::Queue => self.open(Page::Queue),
            Hit::Back => self.back(),
            Hit::Toast => self.take_offer(),
            // The user's own songs in the queue can be dragged, so a click only counts when
            // the button comes up.
            Hit::Row(n) => match self.rows().get(n).and_then(|&(line, r)| Some((self.added_on(line)?.no, r))) {
                Some((no, r)) => {
                    self.lift = Some(Lift { no, grab: y - r.y, from: y, y, moving: false });
                    unsafe { SetCapture(self.hwnd) };
                }
                None => self.press(n),
            },
            Hit::Dots(n) => {
                let r = self.rows().get(n).and_then(|&(line, r)| self.buttons(n, line, r).into_iter().find(|b| b.0 == hit));
                self.open_menu(n, r.map_or(Rc::default(), |b| b.1), true);
            }
            Hit::Drop(n) => {
                if let Some(no) = self.lines().get(n).and_then(|l| self.added_on(*l)).map(|e| e.no) {
                    self.unqueue(no);
                }
            }
            Hit::Empty(n) if self.lines().get(n) == Some(&Line::Loved) => {
                self.all_artists = !self.all_artists;
                self.roll(self.scroll_to, false);
            }
            Hit::Empty(n) if self.lines().get(n) == Some(&Line::Lists) => self.ask_name(Naming::New(None)),
            Hit::Empty(_) => {
                let gone = self.queue.clear();
                self.unqueued(gone);
            }
            Hit::Choice(i) => self.choose(i),
            Hit::Tab(group) => self.turn_options(group),
            Hit::Design(large) => self.choose_design(large),
            Hit::Glass(i) => self.choose_glass(i),
            Hit::Nap(i) => self.set_nap(i),
            Hit::File(save) => self.ask_file(save),
            Hit::Dock(edge) => self.dock(edge),
            Hit::Style(style) => self.set_style(style),
            Hit::Size(i) => self.resize(notch::SIZES[i]),
            Hit::Smooth(i) => {
                self.smooth = sound::SMOOTH[i];
                self.save();
                self.redraw();
            }
            // Many take a ✕ for "put this away", so it doesn't stop the music by itself.
            Hit::Quit => {
                let by = self.place(Hit::Quit);
                self.show_menu(Topic::App, vec![Do::Hide, Do::Quit], None, by, true);
            }
            Hit::Swatch(i) => {
                // (The one that's on already goes away.)
                let color = Some(color::THEMES[i].1);
                self.set_theme(color.filter(|_| self.theme != color));
                self.save();
            }
            Hit::Bar | Hit::Volume | Hit::Hue => {
                self.drag = Some(hit);
                unsafe { SetCapture(self.hwnd) };
                self.drag(hit, x);
            }
            Hit::Nothing | Hit::Item(_) | Hit::Shade => {}
        }
    }

    /// A line was clicked, or chosen with the keyboard.
    fn press(&mut self, n: usize) {
        match self.lines().get(n) {
            Some(&Line::Song(i)) => self.pick(i),
            Some(&Line::Next(i)) => self.jump(self.queue.next()[i].no),
            Some(&Line::Hint(i)) => {
                if let Some(words) = self.hints.as_ref().and_then(|h| h.words.get(i)).cloned() {
                    self.write(&words);
                    self.search();
                }
            }
            Some(Line::Liked) => self.open(Page::Songs(Place::Liked)),
            Some(Line::Recent) => self.open(Page::Songs(Place::Recent)),
            Some(&Line::Playlist(no)) if self.page == Page::Choose => self.add_to(no),
            Some(&Line::Playlist(no)) => self.open(Page::Songs(Place::Playlist(no))),
            Some(Line::New) => self.ask_name(Naming::New(self.choosing.clone().filter(|_| self.page == Page::Choose))),
            Some(&line @ (Line::Artist(_) | Line::Album(_))) => {
                if let Some(card) = self.card_on(line).cloned() {
                    self.show_shelf(if matches!(line, Line::Artist(_)) { Kind::Artist } else { Kind::Album }, card);
                }
            }
            Some(Line::Every) => {
                if let Page::Songs(Place::Shelf(no)) = self.page {
                    self.open(Page::Songs(Place::Every(no)));
                }
            }
            Some(Line::Head(_) | Line::Label(_) | Line::Lately | Line::Loved | Line::Lists | Line::Faces(_)) | None => {}
        }
    }

    fn unqueue(&mut self, no: u64) {
        if let Some(gone) = self.queue.remove(no) {
            self.unqueued(vec![gone]);
        }
    }

    /// Offers to put back what was just taken out of the queue. Several in a row come back
    /// together, the last one first.
    fn unqueued(&mut self, mut gone: Vec<(usize, Entry)>) {
        if let Some(Offer::Undo(Undo::Queue(before))) = self.toast.take().and_then(|t| t.offer) {
            gone.extend(before);
        }
        self.roll(self.scroll_to, false);
        let text = if gone.len() == 1 { "Removed from your queue".into() } else { format!("{} songs removed", gone.len()) };
        self.tell(text, Some(Offer::Undo(Undo::Queue(gone))));
    }

    /// Opens the menu for line `n`: under its button, or where the mouse is.
    fn open_menu(&mut self, n: usize, by: Rc, button: bool) -> bool {
        let Some(&line) = self.lines().get(n) else { return false };
        if let (Line::Playlist(no), Page::Library) = (line, self.page) {
            self.show_menu(Topic::Playlist(no), self.playlist_items(no, true), Some(n), by, button);
            return true;
        }
        let Some(song) = self.song_on(line).cloned() else { return false };
        let mut items = vec![Do::PlayNext, Do::Enqueue, Do::AddTo, Do::Like];
        if let Some(e) = self.added_on(line) {
            items = vec![Do::AddTo, Do::Like, Do::Unqueue(e.no)];
        }
        if let (Line::Song(i), Page::Songs(Place::Playlist(no))) = (line, self.page) {
            items.push(Do::TakeOut(no, i));
        }
        if self.lately() || self.page == Page::Songs(Place::Recent) {
            items.push(Do::Forget);
        }
        if !self.other_artists(&song).is_empty() {
            items.push(Do::Artist);
        }
        self.look_up_artists(Some(&song));
        self.show_menu(Topic::Song(song), items, Some(n), by, button);
        true
    }

    /// What can be done with a playlist.
    fn playlist_items(&self, no: u32, play: bool) -> Vec<Do> {
        let some = !self.kept(Place::Playlist(no)).is_empty();
        [(play && some, Do::PlayAll), (some, Do::EnqueueAll), (true, Do::Rename), (true, Do::Delete)].into_iter().filter(|i| i.0).map(|i| i.1).collect()
    }

    fn show_menu(&mut self, about: Topic, items: Vec<Do>, line: Option<usize>, by: Rc, button: bool) {
        let (w, h, gap) = (self.px(MENU), items.len() as i32 * self.px(ITEM) + self.px(12), self.px(2));
        // Not over the search box: that's a window of its own, and would cover the menu.
        let (top, bottom) = (self.px(LIST - 4), self.px(HEIGHT - 6));
        let x = if button { by.x + by.w - w } else { by.x }.min(self.px(WIDTH - 8) - w).max(self.px(8));
        let below = (by.y + by.h + gap).max(top);
        let above = by.y - gap - h;
        // Without room for all of it on either side, it covers as little of the button as it can.
        let y = if below + h - bottom <= (top - above).max(0) { below.min(bottom - h) } else { above.max(top) };
        self.menu = Some(Menu { about, items, line, spot: Rc { x, y, w, h }, sure: false });
        self.selected = None;
        self.redraw();
    }

    /// Does what line `i` of a menu says.
    fn act(&mut self, menu: Menu, i: usize) {
        let Some(&what) = menu.items.get(i) else { return };
        match (what, menu.about) {
            (Do::PlayNext, Topic::Song(s)) => self.enqueue(vec![s], true),
            (Do::Enqueue, Topic::Song(s)) => self.enqueue(vec![s], false),
            (Do::AddTo, Topic::Song(s)) => self.ask_playlist(s),
            (Do::Like, Topic::Song(s)) => self.like(s),
            (Do::Unqueue(no), _) => self.unqueue(no),
            (Do::TakeOut(no, i), Topic::Song(s)) => {
                if let Some(p) = self.library.playlist_mut(no).filter(|p| p.songs.get(i).is_some_and(|x| x.id == s.id)) {
                    p.songs.remove(i);
                    let text = format!("Removed from {}", p.name);
                    self.tell(text, Some(Offer::Undo(Undo::TakeOut(no, i, s))));
                    self.keep();
                }
            }
            (Do::Forget, Topic::Song(s)) => self.forget(Some(&s.id)),
            (Do::ForgetAll, _) => self.forget(None),
            (Do::Artist, Topic::Song(s)) => match self.other_artists(&s)[..] {
                [Do::Who(only)] => self.go_to_artist(&s, only),
                // (In the same place.)
                _ => self.ask_artist(s, menu.line, Rc { y: menu.spot.y - self.px(2), h: 0, ..menu.spot }),
            },
            (Do::Who(i), Topic::Song(s)) => self.go_to_artist(&s, i),
            (Do::PlayAll, Topic::Playlist(no)) => self.play_all(Place::Playlist(no), false),
            (Do::EnqueueAll, Topic::Playlist(no)) => self.enqueue(self.kept(Place::Playlist(no)).to_vec(), false),
            (Do::Rename, Topic::Playlist(no)) => self.ask_name(Naming::Rename(no)),
            (Do::Delete, Topic::Playlist(no)) if menu.sure => self.delete(no),
            // It takes a second click.
            (Do::Hide, _) => self.put_away(),
            (Do::Quit, _) => side::quit(self.hwnd),
            (Do::Delete, about) => self.menu = Some(Menu { about, sure: true, ..menu }),
            _ => {}
        }
    }

    fn right_click(&mut self, x: i32, y: i32) {
        self.menu = None;
        if let Some(n) = self.hit(x, y).row()
            && self.open_menu(n, Rc { x, y, w: 0, h: 0 }, false)
        {
            self.hover = self.hit(x, y);
        } else {
            self.show_options(!self.on_options());
        }
    }

    /// The song being dragged follows the mouse, and the others make room for it.
    fn carry(&mut self, y: i32) {
        let far = self.px(4);
        let Some(l) = &mut self.lift else { return };
        if !l.moving && (y - l.from).abs() < far {
            return;
        }
        l.moving = true;
        l.y = y;
        let (no, middle) = (l.no, y - l.grab + self.px(ROW) / 2);
        let places = self.rows().into_iter().filter_map(|(line, r)| match line {
            Line::Next(i) if self.added_on(line).is_some() => Some((i, (r.y + r.h / 2 - middle).abs())),
            _ => None,
        });
        if let Some((i, _)) = places.min_by_key(|p| p.1) {
            self.queue.shift(no, i);
        }
        self.redraw();
    }

    /// Typing goes on after clicking this, so the panel needs the keyboard.
    fn types(&self, hit: Hit) -> bool {
        match hit {
            Hit::Field | Hit::Clear => true,
            Hit::Row(n) => self.lines().get(n) == Some(&Line::New),
            Hit::Empty(n) => self.lines().get(n) == Some(&Line::Lists),
            Hit::Item(i) => self.menu.as_ref().is_some_and(|m| m.items.get(i) == Some(&Do::Rename)),
            _ => false,
        }
    }

    fn pin(&mut self) {
        self.pinned = !self.pinned;
        self.guard();
        self.save();
        self.redraw();
    }

    /// Moves to another edge of the screen.
    fn dock(&mut self, edge: Edge) {
        if self.edge != edge {
            self.edge = edge;
            self.hold(2500);
            self.slide();
            self.save();
            self.redraw();
        }
    }

    fn drag(&mut self, h: Hit, x: i32) {
        self.drag_to = self.fraction(h, x);
        if h == Hit::Volume {
            self.set_volume(self.drag_to);
        } else if h == Hit::Hue {
            self.slide_color(self.drag_to);
        }
        self.redraw();
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        self.caught();
        if let Some(h) = self.drag {
            return self.drag(h, x);
        }
        if self.lift.is_some() {
            return self.carry(y);
        }
        let hit = self.hit(x, y);
        if hit != self.hover {
            if hit != Hit::Nothing {
                side::tell_when_left(self.hwnd);
            }
            self.hover = hit;
            self.selected = None;
            self.redraw();
        }
    }

    fn mouse_up(&mut self, x: i32, y: i32) {
        unsafe { _ = ReleaseCapture() };
        if let Some(l) = self.lift.take() {
            if !l.moving {
                self.jump(l.no);
            }
            self.hover = self.hit(x, y);
            return self.redraw();
        }
        let Some(h) = self.drag.take() else { return };
        if h == Hit::Bar {
            self.seek(self.drag_to * self.length());
        } else {
            self.save();
        }
        self.redraw();
    }

    fn wheel(&mut self, x: i32, y: i32, turns: f32) {
        if self.menu.take().is_some() {
            self.redraw();
        }
        if (!self.on_song() || self.on_words()) && !self.on_options() && self.list_area().has(x, y) {
            self.words_scrolled();
            self.roll(self.scroll_to - turns * self.px(ROW) as f32 * 2.0, false);
        } else if !self.on_options() && self.song().is_some() {
            self.set_volume(self.volume + turns * 0.04);
        }
    }

    /// A key, pressed in the search box (`typing`) or elsewhere on the panel.
    fn key(&mut self, key: u16, typing: bool) {
        self.touch();
        match VIRTUAL_KEY(key) {
            VK_RETURN if self.page == Page::Name => self.name(),
            VK_RETURN => match self.selected {
                Some(n) => self.press(n),
                None if typing => self.search(),
                None => {}
            },
            // One step back at a time, and then away.
            VK_ESCAPE if self.menu.take().is_some() => self.redraw(),
            VK_ESCAPE if self.page != Page::Home => self.back(),
            VK_ESCAPE if typing && self.has_text() => {
                self.no_hints();
                self.hints = None;
                self.write("");
            }
            VK_ESCAPE => self.dismiss(),
            VK_SPACE => self.toggle(),
            k @ (VK_DOWN | VK_UP) => {
                if self.page == Page::Home {
                    self.open_list();
                }
                self.select(k == VK_DOWN);
            }
            _ => {}
        }
    }

    /// Moves the keyboard's choice to the next line, or the one before.
    fn select(&mut self, down: bool) {
        let lines = self.lines();
        let able = |n: &usize| !lines[*n].heading();
        let n = match self.selected.filter(|&n| n < lines.len()) {
            None => (0..lines.len()).find(able),
            Some(n) if down => (n + 1..lines.len()).find(able).or(Some(n)),
            Some(n) => (0..n).rev().find(able).or(Some(n)),
        };
        let Some(n) = n else { return };
        self.menu = None;
        self.selected = Some(n);
        self.hover = Hit::Nothing;
        let top: i32 = lines[..n].iter().map(|l| self.height(*l)).sum();
        let bottom = top + self.height(lines[n]);
        self.roll(self.scroll_to.clamp((bottom - self.list_area().h) as f32, top as f32), false);
    }

    /// The text in the search box is another one now.
    fn wrote(&mut self) {
        self.touch();
        // Enter searches again now, rather than play the chosen line.
        self.selected = None;
        self.typing();
    }

    /// The user takes hold of the panel, to put it elsewhere.
    fn begin_move(&mut self) {
        self.moving = true;
        self.glide = None;
        if self.notch.panel.is_some() {
            self.arrive();
        }
        self.look_behind(glass::Why::Follow);
    }

    /// After being dragged: glide to the edge it was dropped at.
    fn moved(&mut self) {
        self.moving = false;
        unsafe {
            let mut r = RECT::default();
            _ = GetWindowRect(self.hwnd, &mut r);
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if std::mem::replace(&mut self.monitor, monitor) != monitor {
                // At this screen's other edges it hasn't been put anywhere yet.
                (self.left, self.top) = self.middle();
            }
            self.edge = dropped(self.edge, r, self.work(), self.px(60));
            if self.edge == Edge::Top { self.left = r.left } else { self.top = r.top }
            self.xy = (r.left, r.top);
        }
        self.hold(1500);
        self.slide();
        self.guard();
        self.save();
    }

    /// Steps aside for full-screen videos and games, or stays in front of them.
    fn check_fullscreen(&mut self) {
        let full = side::full_screen(self.monitor);
        let hidden = full && !self.over_full;
        if hidden != self.hidden {
            self.hidden = hidden;
            self.sync();
        }
        if full && self.over_full {
            // Games like to put themselves in front, again and again. (The notch comes last: it's above the panel.)
            for (window, on) in [(self.hwnd, self.panel_on), (self.tab, self.tab_on)] {
                if on {
                    unsafe { _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) };
                }
            }
        }
    }

    /// A timer went off.
    fn timer(&mut self, id: usize) {
        match id {
            TICK => self.tick(),
            FULLSCREEN => {
                self.check_fullscreen();
                self.look_beside();
            }
            WATCH => self.watch(),
            PEEK => self.peek(),
            TOAST => self.hush(),
            DANCE => self.dance(),
            TELL => self.told(),
            GLASS => self.look_behind(glass::Why::Watch),
            SUGGEST => self.suggest(),
            SLEEP => self.count_down(),
            SHADE => self.shade(),
            CROSS => self.cross(),
            SPEAKER => self.change_speakers(),
            WORDS => {
                self.follow_words(false);
                self.redraw();
            }
            LEFT => self.part(),
            SLIM => self.slim(),
            RENEW => self.ask_newer(false),
            FRAME if self.busy() => self.step(),
            FRAME => {}
            _ => self.rest(),
        }
    }

    /// The screen's scaling is another one now. While the panel is being dragged, `at` is where
    /// it has to be.
    fn rescale(&mut self, dpi: i32, at: Option<(i32, i32)>) {
        let old = std::mem::replace(&mut self.dpi, dpi);
        self.fonts = Fonts::new(self.dpi as f32 / 96.0);
        self.cat = OnceCell::new();
        (self.notch_fonts, self.words_fonts) = edge::fonts(self.scale());
        self.art = None;
        self.set_look(self.plain_look());
        self.fetch_art();
        self.lay_words();
        self.covers.have.clear();
        self.menu = None;
        if let Some(at) = at.filter(|_| self.moving) {
            self.xy = at;
        }
        self.fit();
        if self.open {
            self.look_behind(glass::Why::Fresh);
        }
        self.roll(self.scroll_to * self.dpi as f32 / old as f32, true);
    }

    // ---- settings, in a small text file ----

    fn save(&mut self) {
        // (x and y only say which screen it's on.)
        let (x, y) = self.spots().home;
        let edge = match self.edge {
            Edge::Left => "left",
            Edge::Top => "top",
            Edge::Right => "right",
        };
        let style = Style::NAMES[self.style as usize];
        let glass = if self.wants_glass { Strength::NAMES[self.strength as usize] } else { "off" };
        if let Some(p) = settings_path() {
            let color = self.theme.map_or("cover".into(), |c| format!("{c:06x}"));
            let s = format!("x={x}\ny={y}\nedge={edge}\ntop={}\nleft={}\nnotch={}\nstyle={style}\nglass={glass}\nglassnotch={}\nshortcut={}\nsuggest={}\npinned={}\nvolume={:.2}\neven={}\nsmooth={}\nlight={}\nblack={}\ncolor={color}\ncover={}\nlyrics={}\nnotchlyrics={}\nfullscreen={}\n", self.top, self.left, self.size, self.glass_notch, self.wants_keys, self.suggests, self.pinned, self.volume, self.even.load(Relaxed), self.smooth, self.light, self.black, if self.large_art { "big" } else { "small" }, self.wants_words, self.sings, self.over_full);
            _ = std::fs::write(p, s);
        }
    }
}

/// The edge for a panel that was at `edge` and is let go at `r`.
fn dropped(edge: Edge, r: RECT, screen: RECT, near: i32) -> Edge {
    let (left, top, right) = (r.left - screen.left, r.top - screen.top, screen.right - r.right);
    let still = match edge {
        Edge::Left => left,
        Edge::Top => top,
        Edge::Right => right,
    };
    let (side, far) = if left < right { (Edge::Left, left) } else { (Edge::Right, right) };
    if still < near {
        // Moved along its edge, perhaps into a corner.
        edge
    } else if top < far && top < (screen.bottom - screen.top) / 5 {
        Edge::Top
    } else {
        side
    }
}

fn saved_style(text: &str) -> Style {
    let i = Style::NAMES.iter().position(|n| setting::<String>(text, "style").as_deref() == Some(n));
    Style::ALL[i.unwrap_or(0)]
}

/// Whether the panel is glass, and what kind. (Before there were kinds, it said "true" or "false".)
fn saved_glass(text: &str) -> (bool, Strength) {
    let how = setting::<String>(text, "glass").unwrap_or_default();
    let i = Strength::NAMES.iter().position(|n| *n == how);
    (how != "off" && how != "false", i.map_or(Strength::Medium, |i| Strength::ALL[i]))
}

fn setting<T: std::str::FromStr>(text: &str, name: &str) -> Option<T> {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')?.trim().parse().ok())
}

/// The edge in saved settings. Older ones only say whether it's the right side.
fn saved_edge(text: &str) -> Edge {
    match setting::<String>(text, "edge").as_deref() {
        Some("left") => Edge::Left,
        Some("top") => Edge::Top,
        Some("right") => Edge::Right,
        _ if setting(text, "right") == Some(false) => Edge::Left,
        _ => Edge::Right,
    }
}

/// Brings the panel out without the mouse, ready for typing.
fn call(hwnd: HWND) {
    with(|a| {
        a.hold(WELCOME);
        a.reveal();
    });
    focus_search(hwnd);
}

/// The search shortcut: opens the panel, or sends it back.
fn shortcut(hwnd: HWND) {
    let front = unsafe { GetForegroundWindow() } == hwnd;
    match with(|a| (a.open, a.hidden)) {
        // Something is full screen, and stays that way.
        Some((_, true)) | None => {}
        Some((true, _)) if front => _ = with(|a| a.conceal()),
        _ => call(hwnd),
    }
}

/// Puts the keyboard in the search box. Not from inside `with`, so that the messages this
/// causes arrive.
fn focus_search(hwnd: HWND) {
    let edit = with(|a| {
        let front = unsafe { GetForegroundWindow() };
        if front != a.hwnd {
            a.before = front;
        }
        a.edit
    });
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() {
            _ = SetFocus(edit);
        }
        // What's in there goes with the first letter.
        if let Some(edit) = edit {
            side::choose_all(edit);
        }
    }
}

/// The windows the system's side has made, and what it knows about them.
struct Windows {
    hwnd: HWND,
    edit: HWND,
    tab: HWND,
    monitor: HMONITOR,
    dpi: i32,
    rounded: bool,
}

fn saved_settings() -> String {
    settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default()
}

/// Where the panel was, on the whole desktop.
fn saved_spot(saved: &str) -> POINT {
    POINT { x: setting(saved, "x").unwrap_or(0), y: setting(saved, "y").or_else(|| setting(saved, "top")).unwrap_or(0) }
}

/// Everything begins, once the windows are there.
fn begin(win: Windows, saved: &str, quiet: bool) {
    let (dpi, monitor, rounded) = (win.dpi, win.monitor, win.rounded);
    let fonts = Fonts::new(dpi as f32 / 96.0);
    let size = setting(saved, "notch").unwrap_or(notch::SIZES[1]).clamp(0.8, 2.5);
    let (notch_fonts, words_fonts) = edge::fonts(dpi as f32 / 96.0 * size);
    let (library, trouble) = Library::open(library::file());
    let mut app = App {
        hwnd: win.hwnd,
        edit: win.edit,
        tab: win.tab,
        fonts,
        dpi,
        look: Look::new(None, 1, 1),
        accent: 0,
        group: Group::Look,
        theme: color::saved_theme(saved),
        glass: None,
        strength: saved_glass(saved).1,
        wants_glass: saved_glass(saved).0 && setting(saved, "black") != Some(true),
        black: setting(saved, "black").unwrap_or(false),
        light: setting(saved, "light").unwrap_or(false),
        shine: None,
        glass_wait: 0,
        edge: saved_edge(saved),
        top: 0,
        left: 0,
        monitor,
        size,
        style: saved_style(saved),
        notch_fonts,
        words_fonts,
        tray: Tray::new(),
        media: None,
        wants_keys: setting(saved, "shortcut").unwrap_or(true),
        nap: 0,
        nap_end: None,
        fade: 1.0,
        even: Arc::new(setting(saved, "even").unwrap_or(true).into()),
        smooth: setting(saved, "smooth").filter(|s| sound::SMOOTH.contains(s)).unwrap_or(0),
        leave: Arc::default(),
        leaving: None,
        come: Duration::ZERO,
        asking: false,
        pinned: setting(saved, "pinned").unwrap_or(false),
        open: false,
        glide: None,
        stepped: None,
        xy: (0, 0),
        rounded,
        watch: Watch::default(),
        typed: None,
        dismissed: None,
        moving: false,
        mouse: POINT { x: i32::MIN, y: i32::MIN },
        peeking: false,
        gone: None,
        before: HWND::default(),
        hidden: false,
        panel_on: false,
        tab_on: false,
        notch: Notch::new(win.tab),
        hovering: false,
        fresh: false,
        telling: false,
        saying: false,
        glass_notch: setting(saved, "glassnotch").unwrap_or(false),
        shades: glass::DARK,
        shades_to: glass::DARK,
        looking: false,
        dancing: false,
        levels: Arc::default(),
        awake: true,
        blank: Picture { size: 1, pixels: vec![0] },
        cat: OnceCell::new(),
        started: Instant::now(),
        page: Page::Home,
        trail: vec![],
        scroll: 0.0,
        scroll_to: 0.0,
        selected: None,
        covers: Covers::default(),
        menu: None,
        toast: None,
        renew: Renew::Unknown,
        mentioned: false,
        lift: None,
        autostart: false,
        library,
        history: History::open(),
        noted: 0,
        choosing: None,
        naming: None,
        aside: String::new(),
        suggests: setting(saved, "suggest").unwrap_or(true),
        hints: None,
        hints_no: 0,
        results: vec![],
        artists: vec![],
        first_artist: false,
        shelves: vec![],
        last_shelf: 0,
        all_artists: false,
        large_art: setting::<String>(saved, "cover").is_some_and(|c| c == "big"),
        wants_words: setting(saved, "lyrics").unwrap_or(false),
        words: lyrics::Words::default(),
        sings: setting(saved, "notchlyrics").unwrap_or(false),
        over_full: setting(saved, "fullscreen").unwrap_or(true),
        singing: None,
        by_spots: RefCell::default(),
        searching: false,
        note: None,
        found_at: 0.0,
        search_no: 0,
        queue: Queue::default(),
        mix_no: 0,
        mixing: false,
        waiting: false,
        over: false,
        play_no: 0,
        device: None,
        tries: 0,
        player: None,
        buf: None,
        ahead: None,
        asked_ahead: String::new(),
        loading: false,
        paused: true,
        base: Duration::ZERO,
        pos: Duration::ZERO,
        trouble: String::new(),
        fails: 0,
        auto: false,
        art: None,
        volume: setting(saved, "volume").unwrap_or(0.7f32).clamp(0.0, 1.0),
        muted: false,
        hover: Hit::Nothing,
        drag: None,
        drag_to: 0.0,
        once: false,
    };
    let (left, top) = app.middle();
    app.top = setting(saved, "top").unwrap_or(top);
    app.left = setting(saved, "left").unwrap_or(left);
    app.set_look(app.plain_look());
    app.fit();
    app.wear();
    app.resume(session::open());
    if app.song().is_none() && app.history.is_empty() && !app.library.is_empty() {
        app.visit(Page::Library);
    }
    if app.wants_keys {
        app.take_keys();
    }
    if let Some(t) = trouble {
        app.tell(t.into(), None);
    }
    let told = |what: &str| std::env::args().any(|a| a == what);
    if told(update::UPDATED) {
        app.tell(format!("Updated to version {}", update::VERSION), None);
    }
    if app.pinned || !quiet {
        app.hold(WELCOME);
        app.reveal();
    }
    // Music that played before an update goes on.
    if told(update::GO_ON) && app.song().is_some() && app.paused {
        app.toggle();
    }
    update::tidy();
    unsafe { SetTimer(Some(app.hwnd), RENEW, renew::SOON, None) };
    APP.with(|a| *a.borrow_mut() = Some(app));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_still_say_if_its_glass() {
        let read = ["", "glass=true\n", "glass=false\n", "glass=off\n", "x=1\nglass=clear\n", "glass=medium\n", "glass=frosted\n"].map(saved_glass);
        let (on, off) = (|how| (true, how), (false, Strength::Medium));
        assert_eq!(read, [on(Strength::Medium), on(Strength::Medium), off, off, on(Strength::Clear), on(Strength::Medium), on(Strength::Frosted)]);
    }

    #[test]
    fn docks_where_it_is_dropped() {
        // A panel of 300 by 430 on a screen of 1920 by 1040.
        let drop = |from, x, y| dropped(from, RECT { left: x, top: y, right: x + 300, bottom: y + 430 }, RECT { left: 0, top: 0, right: 1920, bottom: 1040 }, 60);
        for from in [Edge::Left, Edge::Top, Edge::Right] {
            // The middle of the top, and even a bit past it; the sides; lower down in the middle.
            assert_eq!([drop(from, 800, 20), drop(from, 500, -30), drop(from, 700, 190)], [Edge::Top; 3]);
            assert_eq!([drop(from, 5, 300), drop(from, 1610, 300)], [Edge::Left, Edge::Right]);
            assert_eq!([drop(from, 700, 400), drop(from, 1000, 400)], [Edge::Left, Edge::Right]);
        }
        // In a corner it stays at the edge it was moved along.
        assert_eq!([drop(Edge::Right, 1600, 2), drop(Edge::Top, 1600, 2), drop(Edge::Left, 1600, 2)], [Edge::Right, Edge::Top, Edge::Top]);
        assert_eq!([drop(Edge::Left, 12, 0), drop(Edge::Top, 0, 12)], [Edge::Left, Edge::Top]);
    }

    #[test]
    fn reads_settings_of_older_versions() {
        assert_eq!(saved_edge(""), Edge::Right);
        assert_eq!(saved_edge("x=13\ntop=241\nright=false\npinned=false\nvolume=0.67\n"), Edge::Left);
        assert_eq!(saved_edge("right=true\n"), Edge::Right);
        assert_eq!(saved_edge("x=5\ny=3\nedge=top\ntop=241\nleft=600\n"), Edge::Top);
        assert_eq!([saved_style("notch=1.25\n"), saved_style("style=little\n"), saved_style("style=off\n"), saved_style("style=?\n")], [Style::Full, Style::Little, Style::Off, Style::Full]);
        assert_eq!(setting::<i32>("x=5\ny=3\nedge=top\ntop=241\nleft=600\n", "left"), Some(600));
    }

    #[test]
    fn covers_come_three_at_a_time_and_old_ones_go() {
        let dot = || Some(Picture { size: 1, pixels: vec![0] });
        let urls = |from: usize, n: usize| (from..from + n).map(|i| format!("u{i}")).collect::<Vec<_>>();
        let mut c = Covers::default();
        c.want(urls(0, 5), false);
        let busy: Vec<_> = std::iter::from_fn(|| c.take()).collect();
        assert_eq!(busy, urls(0, 3));
        // Scrolled on: what's out of sight isn't fetched any more, and nothing twice.
        c.want(urls(2, 4), false);
        assert!(c.take().is_none());
        c.arrived("u0".into(), dot());
        assert_eq!(c.take().unwrap(), "u3");
        // One that failed isn't asked for again until the next page.
        c.arrived("u1".into(), None);
        c.want(urls(1, 1), false);
        assert!(c.take().is_none() && c.get("u1").is_none());
        c.retry();
        c.want(urls(1, 1), false);
        assert_eq!(c.take().unwrap(), "u1");
        // Only so many stay, and those on screen always do.
        let mut c = Covers::default();
        for page in 0..60 {
            c.want(urls(0, 1).into_iter().chain(urls(page * 8, 8)).collect(), false);
            while let Some(u) = c.take() {
                c.arrived(u, dot());
            }
            assert!(c.have.len() < Covers::KEEP + 20);
        }
        assert!(c.get("u0").is_some() && c.get("u479").is_some() && c.get("u9").is_none());
    }

    #[test]
    fn leaves_only_when_the_mouse_is_really_away() {
        let t = |ms: u64| Duration::from_millis(ms);
        let now = Instant::now();
        let mut w = Watch::default();
        assert!(!w.leave(true, false, now));
        assert!(w.leave(false, false, now + t(25)));
        // In the middle of a drag, or of typing, it stays.
        assert!(!w.leave(false, true, now + t(50)));

        // Just opened without the mouse: stays a while, or until the mouse has been there.
        let mut w = Watch { hold: Some(now + t(5000)) };
        assert!(!w.leave(false, false, now + t(4900)));
        assert!(w.leave(false, false, now + t(5000)));
        let mut w = Watch { hold: Some(now + t(5000)) };
        assert!(!w.leave(true, false, now + t(100)));
        assert!(w.leave(false, false, now + t(125)));
    }
}
