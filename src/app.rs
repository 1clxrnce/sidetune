//! The panel: one small always-on-top window that lives at the edge of the screen.
//!
//! At rest it's only a slim tab there. Pointing at the tab slides the panel in, and moving
//! away slides it out again, unless it's pinned open.
//!
//! Everything slow (web requests, decoding) runs on its own thread and reports back with
//! an `Event`, so the window never freezes. Each search and each song has a number; an
//! answer whose number is out of date is dropped.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use rodio::cpal::ErrorKind;
use rodio::source::EmptyCallback;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::draw::{self, Align, Canvas, Fonts, Look, Picture, Rc, WHITE, colorref, wide};
use crate::stream::Buf;
use crate::yt::{self, Song};

// Sizes, in pixels at 100% display scaling.
const WIDTH: i32 = 300;
const HEIGHT: i32 = 430;
/// Between the open panel and the edge of the screen.
const GAP: i32 = 10;
const TAB_W: i32 = 12;
const TAB_H: i32 = 104;
const ART: i32 = 192;
const THUMB: i32 = 38;
const LIST: i32 = 58;
const ROW: i32 = 50;
/// The song playing, at the bottom while something else fills the panel.
const MINI: i32 = 56;
const OPTION: i32 = 44;

const TEXT: u32 = 0xf4f5f8;

const EVENT: u32 = WM_APP + 1;
/// Sent by a second copy of the app: show yourself instead.
const SHOW: u32 = WM_APP + 2;
/// Sent by the search box: `wparam` is the key.
const KEY: u32 = WM_APP + 3;

const TICK: usize = 1;
const FULLSCREEN: usize = 2;
const REST: usize = 3;
const WATCH: usize = 4;
const PEEK: usize = 5;

/// How long the mouse rests on the tab before the panel comes out, so that passing by (or
/// using the scroll bar beneath) doesn't open it.
const DWELL: u32 = 110;
/// How long the mouse is away before the panel leaves.
const LINGER: Duration = Duration::from_millis(450);
/// How long after the last key (or answer) the search box still counts as in use.
const TYPING: Duration = Duration::from_secs(10);
/// How long the panel waits for the mouse after it was opened without it.
const WELCOME: u64 = 8000;
const SLIDE: Duration = Duration::from_millis(230);

const CLASS: PCWSTR = w!("SideTunePanel");
const TAB_CLASS: PCWSTR = w!("SideTuneTab");
/// Start as only the tab, for starting with Windows.
const QUIET: &str = "--quiet";

/// The number of the latest search, for the threads that fetch its pictures.
static LATEST: AtomicU64 = AtomicU64::new(0);

enum Event {
    Found(u64, Result<Vec<Song>>),
    Thumb(u64, usize, Picture),
    Ready(u64, Duration, Result<(Arc<Buf>, Box<dyn Source + Send>)>),
    /// The next song, fetched early.
    Ahead(String, Arc<Buf>),
    Similar(u64, Vec<Song>),
    Art(Box<Cover>, Look),
    Ended(u64),
    AudioLost,
}

/// A song's album art, and the link it came from.
struct Cover {
    url: String,
    big: Picture,
    small: Picture,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Nothing,
    Field,
    Clear,
    Pin,
    More,
    Prev,
    Play,
    Next,
    Bar,
    Mute,
    Volume,
    /// The song playing, at the bottom of the results.
    Mini,
    Row(usize),
    Choice(usize),
}

/// What fills the panel below the search box.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Idle,
    Song,
    List,
    Options,
}

/// Where the window goes.
struct Spots {
    /// Its top left corner when open, and when it has left.
    home: (i32, i32),
    away: (i32, i32),
    size: (i32, i32),
    tab: Rc,
    /// Another screen starts at this edge, so the panel fades instead of sliding over it.
    fade: bool,
}

/// A move in progress.
struct Glide {
    from: (i32, i32),
    /// How solid the panel was.
    solid: f32,
    began: Instant,
}

/// Decides when the open panel leaves.
#[derive(Default)]
struct Watch {
    away: Option<Instant>,
    /// Stay until then, or until the mouse has been on the panel.
    hold: Option<Instant>,
}

impl Watch {
    fn leave(&mut self, inside: bool, busy: bool, now: Instant) -> bool {
        if inside || busy {
            self.away = None;
            if inside {
                self.hold = None;
            }
            return false;
        }
        if self.hold.is_some_and(|h| now < h) {
            return false;
        }
        now - *self.away.get_or_insert(now) >= LINGER
    }
}

struct App {
    hwnd: HWND,
    edit: HWND,
    tab: HWND,
    fonts: Fonts,
    dpi: i32,
    look: Look,

    right: bool,
    /// Where the panel's top was put; it moves up from there only to fit the screen.
    top: i32,
    monitor: HMONITOR,

    /// Stays open without the mouse on it.
    pinned: bool,
    open: bool,
    glide: Option<Glide>,
    /// Where the panel is now.
    xy: (i32, i32),
    /// 1 is solid, 0 is invisible.
    solid: f32,
    watch: Watch,
    /// The search box was last used then.
    typed: Option<Instant>,
    /// Sent away with Esc: the mouse resting on it doesn't call it back.
    dismissed: bool,
    /// Being dragged to another place.
    moving: bool,
    /// The mouse's last known place on the screen.
    mouse: POINT,
    peeking: bool,
    /// The window that had the keyboard before the panel.
    before: HWND,
    /// Something is full screen.
    hidden: bool,
    panel_on: bool,
    tab_on: bool,
    /// What the tab shows: its light's height and colour.
    tab_drawn: (i32, u32),

    list: Vec<Song>,
    thumbs: Vec<Option<Picture>>,
    searching: bool,
    /// What to say in place of the list: an icon, a line, and a smaller one.
    note: Option<(&'static str, String, &'static str)>,
    list_open: bool,
    options: bool,
    autostart: bool,
    /// In pixels, and where it's rolling to.
    scroll: f32,
    scroll_to: f32,
    selected: Option<usize>,
    search_no: u64,

    queue: Vec<Song>,
    at: usize,
    mix_no: u64,
    mixing: bool,
    /// The queue ran out: go on as soon as more songs arrive.
    waiting: bool,

    play_no: u64,
    device: Option<MixerDeviceSink>,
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

    volume: f32,
    muted: bool,
    hover: Hit,
    drag: Option<Hit>,
    drag_to: f32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// The search box's colour. On its own, because Windows asks for it at any time.
    static FIELD: Cell<(u32, HBRUSH)> = const { Cell::new((0, HBRUSH(std::ptr::null_mut()))) };
}

/// Runs `f` on the app, or does nothing when a Windows call made by the app itself has
/// sent it another message.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

/// Hands an event to the window from any thread.
fn post(hwnd: isize, e: Event) {
    let p = Box::into_raw(Box::new(e));
    unsafe {
        if PostMessageW(Some(HWND(hwnd as _)), EVENT, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    _ = std::thread::Builder::new().stack_size(1024 * 1024).spawn(f);
}

/// The same, for work that uses Windows' picture decoder.
fn spawn_com(f: impl FnOnce() + Send + 'static) {
    spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
            f();
            CoUninitialize();
        }
    });
}

/// Downloads a cover at about the size it's drawn at.
fn cover(url: &str, size: i32) -> Option<Picture> {
    let bytes = match url.rsplit_once('=') {
        Some((base, _)) if url.contains("googleusercontent") => yt::image(&format!("{base}=w{size}-h{size}-l90-rj")),
        _ => yt::image(url),
    };
    draw::picture(&bytes.ok()?, size).ok()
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
        self.queue.get(self.at)
    }

    fn length(&self) -> f32 {
        self.song().map_or(0.0, |s| s.secs as f32)
    }

    // ---- where things are ----

    fn view(&self) -> View {
        if self.options {
            View::Options
        } else if self.list_open {
            View::List
        } else if self.song().is_some() {
            View::Song
        } else {
            View::Idle
        }
    }

    fn mini(&self) -> bool {
        self.song().is_some() && self.view() != View::Song
    }

    /// The part of the panel that results scroll in.
    fn list_area(&self) -> Rc {
        let bottom = HEIGHT - if self.mini() { MINI + 14 } else { 8 };
        self.rc(0, LIST, WIDTH, bottom - LIST)
    }

    fn scroll_end(&self) -> f32 {
        (self.list.len() as i32 * self.px(ROW) - self.list_area().h).max(0) as f32
    }

    fn place(&self, hit: Hit) -> Rc {
        let view = self.view();
        let song = view == View::Song;
        let y = HEIGHT - MINI - 8;
        match hit {
            Hit::Field => self.rc(12, 12, WIDTH - 24 - 68, 36),
            Hit::Clear if self.list_open || self.has_text() => self.rc(12 + WIDTH - 24 - 68 - 32, 14, 30, 32),
            Hit::Pin => self.rc(WIDTH - 12 - 64, 14, 32, 32),
            Hit::More => self.rc(WIDTH - 12 - 32, 14, 32, 32),
            Hit::Bar if song => self.rc(24, 316, WIDTH - 48, 16),
            Hit::Prev if song => self.rc(WIDTH / 2 - 24 - 18 - 40, 348, 40, 40),
            Hit::Play if song => self.rc(WIDTH / 2 - 24, 344, 48, 48),
            Hit::Next if song => self.rc(WIDTH / 2 + 24 + 18, 348, 40, 40),
            Hit::Mute if song => self.rc(48, 395, 28, 26),
            Hit::Volume if song => self.rc(82, 398, WIDTH - 82 - 56, 20),
            Hit::Play if self.mini() => self.rc(WIDTH - 90, y + 11, 34, 34),
            Hit::Next if self.mini() => self.rc(WIDTH - 54, y + 11, 34, 34),
            Hit::Mini if self.mini() => self.rc(8, y, WIDTH - 16, MINI),
            Hit::Row(i) if view == View::List && i < self.list.len() => {
                let r = self.rc(8, 0, WIDTH - 16, ROW);
                Rc { y: self.list_area().y + i as i32 * self.px(ROW) - self.scroll.round() as i32, h: self.px(ROW), ..r }
            }
            Hit::Choice(i) if view == View::Options => self.rc(8, LIST + 4 + i as i32 * OPTION, WIDTH - 16, OPTION),
            _ => Rc::default(),
        }
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        use Hit::*;
        let rows = if self.list_area().has(x, y) { self.list.len() } else { 0 };
        [Clear, Field, Pin, More, Prev, Play, Next, Bar, Mute, Volume, Mini]
            .into_iter()
            .chain((0..4).map(Choice))
            .chain((0..rows).map(Row))
            .find(|&h| self.place(h).has(x, y))
            .unwrap_or(Nothing)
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

    fn spots(&mut self) -> Spots {
        let work = self.work();
        let (w, h, gap) = (self.px(WIDTH), self.px(HEIGHT), self.px(GAP));
        let y = self.top.min(work.bottom - h - gap).max(work.top + gap);
        let x = if self.right { work.right - w - gap } else { work.left + gap };
        let past = if self.right { work.right + 1 } else { work.left - 2 };
        let fade = unsafe { !MonitorFromPoint(POINT { x: past, y: y + h / 2 }, MONITOR_DEFAULTTONULL).is_invalid() };
        let far = if fade { gap } else { w + gap };
        let (tw, th) = (self.px(TAB_W), self.px(TAB_H));
        Spots {
            home: (x, y),
            away: (if self.right { x + far } else { x - far }, y),
            size: (w, h),
            tab: Rc { x: if self.right { work.right - tw } else { work.left }, y: y + (h - th) / 2, w: tw, h: th },
            fade,
        }
    }

    // ---- coming and going ----

    /// Sizes and places everything again. A slide in progress goes on.
    fn fit(&mut self) {
        let s = self.spots();
        if self.glide.is_none() {
            self.xy = if self.open { s.home } else { s.away };
        }
        unsafe {
            _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), self.xy.0, self.xy.1, s.size.0, s.size.1, SWP_NOACTIVATE);
            let f = self.place(Hit::Field);
            let line = self.px(18);
            _ = SetWindowPos(self.edit, None, f.x + self.px(36), f.y + (f.h - line) / 2, f.w - self.px(36 + 34), line, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        self.tab_drawn.0 = -1;
        self.sync();
        self.draw_tab();
        self.redraw();
    }

    /// Shows or hides the two windows as things stand.
    fn sync(&mut self) {
        let panel = !self.hidden && (self.open || self.glide.is_some());
        let tab = !self.hidden && !(self.open && self.glide.is_none());
        unsafe {
            if tab != self.tab_on {
                self.tab_on = tab;
                self.draw_tab();
                _ = ShowWindow(self.tab, if tab { SW_SHOWNA } else { SW_HIDE });
            }
            if panel != self.panel_on {
                self.panel_on = panel;
                _ = ShowWindow(self.hwnd, if panel { SW_SHOWNA } else { SW_HIDE });
                if panel {
                    // Now, so that it doesn't slide in with an old picture.
                    let dc = GetDC(Some(self.hwnd));
                    self.paint(dc);
                    ReleaseDC(Some(self.hwnd), dc);
                }
            }
        }
    }

    fn slide(&mut self) {
        if !self.panel_on {
            let s = self.spots();
            (self.xy, self.solid) = (s.away, if s.fade { 0.0 } else { 1.0 });
            unsafe {
                _ = SetWindowPos(self.hwnd, None, self.xy.0, self.xy.1, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
                _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), (self.solid * 255.0) as u8, LWA_ALPHA);
            }
        }
        self.glide = Some(Glide { from: self.xy, solid: self.solid, began: Instant::now() });
        self.sync();
        self.step();
    }

    fn reveal(&mut self) {
        self.peeking = false;
        self.dismissed = false;
        if !self.open {
            self.open = true;
            self.slide();
        }
        self.guard();
    }

    /// Starts watching for the mouse to leave, unless the panel stays anyway.
    fn guard(&mut self) {
        self.watch.away = None;
        unsafe {
            if self.open && !self.pinned {
                SetTimer(Some(self.hwnd), WATCH, 100, None);
            } else {
                _ = KillTimer(Some(self.hwnd), WATCH);
            }
        }
    }

    fn hold(&mut self, ms: u64) {
        self.watch.hold = Some(Instant::now() + Duration::from_millis(ms));
    }

    fn conceal(&mut self) {
        self.open = false;
        self.guard();
        self.hover = Hit::Nothing;
        // A hidden window shouldn't keep the keyboard: Space would still stop the music.
        unsafe {
            if GetForegroundWindow() == self.hwnd && IsWindow(Some(self.before)).as_bool() {
                _ = SetForegroundWindow(self.before);
            }
        }
        self.slide();
    }

    /// Esc: leave now, even with the mouse on the panel.
    fn dismiss(&mut self) {
        if !self.pinned && self.open {
            self.dismissed = true;
            self.conceal();
        }
    }

    /// The mouse is on the panel. If it was leaving, it comes back.
    fn caught(&mut self) {
        if !self.open && !self.dismissed {
            self.reveal();
        }
    }

    fn busy(&self) -> bool {
        self.glide.is_some() || self.scroll != self.scroll_to
    }

    /// The next frame of whatever is moving.
    fn step(&mut self) {
        if let Some(g) = &self.glide {
            let (from, solid, t) = (g.from, g.solid, (g.began.elapsed().as_secs_f32() / SLIDE.as_secs_f32()).min(1.0));
            let s = self.spots();
            let to = if self.open { s.home } else { s.away };
            let ease = 1.0 - (1.0 - t).powi(3);
            let go = |a: i32, b: i32| a + ((b - a) as f32 * ease).round() as i32;
            self.xy = (go(from.0, to.0), go(from.1, to.1));
            self.solid = if !s.fade { 1.0 } else { solid + (if self.open { 1.0 } else { 0.0 } - solid) * ease };
            unsafe {
                _ = SetWindowPos(self.hwnd, None, self.xy.0, self.xy.1, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
                _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), (self.solid * 255.0) as u8, LWA_ALPHA);
            }
            if t >= 1.0 {
                self.glide = None;
                if !self.open && self.song().is_some() {
                    // Next time, start from the song playing.
                    self.list_open = false;
                    self.options = false;
                    self.selected = None;
                }
                self.sync();
            }
        }
        if self.scroll != self.scroll_to {
            self.scroll += (self.scroll_to - self.scroll) * 0.28;
            if (self.scroll - self.scroll_to).abs() < 0.6 {
                self.scroll = self.scroll_to;
            }
            self.redraw();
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

    /// Ten times a second while the panel is open: is it time to leave?
    fn watch(&mut self) {
        let p = self.mouse();
        let s = self.spots();
        // Up to the edge of the screen counts too.
        let zone = Rc { x: self.xy.0, y: self.xy.1, w: s.size.0, h: s.size.1 }.grown(self.px(GAP + 4));
        let typing = unsafe {
            let front = GetForegroundWindow();
            if front != self.hwnd && !front.is_invalid() {
                self.before = front;
            }
            front == self.hwnd && GetFocus() == self.edit && self.typed.is_some_and(|t| t.elapsed() < TYPING)
        };
        let busy = typing || self.moving || self.drag.is_some() || self.hidden;
        if self.watch.leave(zone.has(p.x, p.y), busy, Instant::now()) {
            self.conceal();
        }
    }

    /// The mouse is on the tab: come out if it stays there.
    fn near_tab(&mut self) {
        if !self.peeking {
            self.peeking = true;
            unsafe { SetTimer(Some(self.hwnd), PEEK, DWELL, None) };
        }
    }

    fn peek(&mut self) {
        unsafe { _ = KillTimer(Some(self.hwnd), PEEK) };
        let p = self.mouse();
        // Not while something is being dragged past.
        let held = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
        if std::mem::take(&mut self.peeking) && !held && self.spots().tab.has(p.x, p.y) {
            self.reveal();
        }
    }

    fn draw_tab(&mut self) {
        let color = if self.song().is_none() { 0x8a8b95 } else if self.paused { draw::mix(0x5b5c66, self.look.accent, 0.55) } else { self.look.accent };
        let done = if self.song().is_none() { 0.0 } else { self.progress() };
        let new = ((done * self.px(TAB_H) as f32) as i32, color);
        if !self.tab_on || new == self.tab_drawn {
            return;
        }
        self.tab_drawn = new;
        let r = self.spots().tab;
        unsafe {
            let dc = GetDC(None);
            if let Ok(mut c) = Canvas::new(dc, r.w, r.h) {
                c.show_tab(self.tab, (r.x, r.y), self.right, done, color);
            }
            ReleaseDC(None, dc);
        }
    }

    fn redraw(&self) {
        unsafe { _ = InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn set_look(&mut self, look: Look) {
        unsafe {
            let brush = CreateSolidBrush(colorref(look.field));
            _ = DeleteObject(FIELD.replace((look.field, brush)).1.into());
            let edge = colorref(look.edge);
            _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, (&raw const edge).cast(), 4);
            _ = InvalidateRect(Some(self.edit), None, true);
        }
        self.look = look;
        self.redraw();
        self.draw_tab();
    }

    // ---- searching ----

    fn query(&self) -> String {
        let mut s = [0u16; 256];
        let n = unsafe { GetWindowTextW(self.edit, &mut s) };
        String::from_utf16_lossy(&s[..n as usize]).trim().to_owned()
    }

    fn has_text(&self) -> bool {
        unsafe { GetWindowTextLengthW(self.edit) > 0 }
    }

    fn search(&mut self) {
        let q = self.query();
        self.search_no += 1;
        LATEST.store(self.search_no, Ordering::Relaxed);
        if q.is_empty() {
            return self.close_list();
        }
        self.list.clear();
        self.thumbs.clear();
        self.note = None;
        self.searching = true;
        self.options = false;
        self.list_open = true;
        self.roll(0.0, true);
        self.selected = None;
        self.redraw();
        let (hwnd, no) = (self.hwnd.0 as isize, self.search_no);
        spawn(move || post(hwnd, Event::Found(no, yt::search(&q))));
    }

    /// Fetches the pictures of the results, two at a time from the top.
    fn load_thumbs(&mut self) {
        self.thumbs = self.list.iter().map(|_| None).collect();
        let (hwnd, no, size) = (self.hwnd.0 as isize, self.search_no, self.px(THUMB));
        let links: Arc<Vec<String>> = Arc::new(self.list.iter().map(|s| s.thumb.clone()).collect());
        for first in 0..2 {
            let links = links.clone();
            spawn_com(move || {
                for (i, url) in links.iter().enumerate().skip(first).step_by(2) {
                    if LATEST.load(Ordering::Relaxed) != no {
                        return;
                    }
                    if let Some(p) = cover(url, size) {
                        post(hwnd, Event::Thumb(no, i, p));
                    }
                }
            });
        }
    }

    fn roll(&mut self, to: f32, now: bool) {
        self.scroll_to = to.clamp(0.0, self.scroll_end()).round();
        if now {
            self.scroll = self.scroll_to;
        }
        self.redraw();
    }

    fn close_list(&mut self) {
        self.list_open = false;
        self.selected = None;
        self.redraw();
    }

    /// The search box was clicked: show the last results again.
    fn open_list(&mut self) {
        self.typed = Some(Instant::now());
        self.options = false;
        if !self.list_open && !self.list.is_empty() {
            self.list_open = true;
            self.roll(self.scroll, true);
        }
        self.redraw();
    }

    // ---- playing ----

    fn silence(&mut self) {
        if let Some(b) = self.buf.take() {
            b.cancel();
        }
        self.player = None;
    }

    /// Plays a song from the results, with similar songs after it.
    fn pick(&mut self, i: usize) {
        let Some(song) = self.list.get(i).cloned() else { return };
        self.mix_no += 1;
        self.mixing = false;
        self.queue = vec![song];
        self.at = 0;
        self.fails = 0;
        self.list_open = false;
        self.selected = None;
        // Long enough to see the song start, when it was picked without the mouse.
        self.hold(2500);
        self.start(false);
        self.mix();
        // Leaves the search box, so that clicking it again brings the results back.
        unsafe { _ = SetFocus(Some(self.hwnd)) };
    }

    /// Adds songs like the last one to the end of the queue.
    fn mix(&mut self) {
        let Some(last) = self.queue.last().filter(|_| !self.mixing) else { return };
        self.mixing = true;
        let (hwnd, no, id) = (self.hwnd.0 as isize, self.mix_no, last.id.clone());
        spawn(move || post(hwnd, Event::Similar(no, yt::radio(&id).unwrap_or_default())));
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
        let Some(song) = self.song().cloned() else { return };
        self.buf = self.ahead.take().and_then(|(id, b)| {
            if id == song.id {
                return Some(b);
            }
            b.cancel();
            None
        });
        unsafe { _ = SetWindowTextW(self.hwnd, PCWSTR(wide(&format!("{} – {}", song.title, song.artist)).as_ptr())) };
        self.fetch_art();
        self.load(Duration::ZERO);
        if self.at + 3 >= self.queue.len() && auto {
            self.mix();
        }
    }

    /// Gets the current song's cover, unless it's here already. The colours stay until then.
    fn fetch_art(&mut self) {
        let Some(url) = self.song().map(|s| s.thumb.clone()) else { return };
        if self.art.as_ref().is_some_and(|a| a.url == url) {
            return;
        }
        let (hwnd, size, small, w, h) = (self.hwnd.0 as isize, self.px(ART), self.px(THUMB), self.px(WIDTH), self.px(HEIGHT));
        spawn_com(move || {
            if let Some(big) = cover(&url, size) {
                let look = Look::new(Some(&big), w, h);
                post(hwnd, Event::Art(Box::new(Cover { small: big.small(small), big, url }), look));
            }
        });
    }

    /// Gets the current song ready to play from `at`.
    fn load(&mut self, at: Duration) {
        let Some(id) = self.song().map(|s| s.id.clone()) else { return };
        self.play_no += 1;
        self.loading = true;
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
        if self.device.is_none() {
            let lost = move |e: rodio::cpal::Error| {
                if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::DeviceChanged) {
                    post(hwnd, Event::AudioLost);
                }
            };
            self.device = DeviceSinkBuilder::from_default_device().and_then(|d| d.with_error_callback(lost).open_stream()).ok();
            if let Some(d) = &mut self.device {
                d.log_on_drop(false);
            }
        }
        self.buf = Some(buf);
        self.base = at;
        self.pos = at;
        let Some(device) = &self.device else {
            self.trouble = "No speakers or headphones found".into();
            self.paused = true;
            return self.redraw();
        };
        self.fails = 0;
        self.trouble.clear();
        let player = Player::connect_new(device.mixer());
        if self.paused {
            player.pause();
        }
        let no = self.play_no;
        player.set_volume(self.loudness());
        player.append(source);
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
        if self.auto && !offline && self.fails < 4 && self.at + 1 < self.queue.len() {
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
        self.go(1, true);
    }

    fn go(&mut self, by: isize, auto: bool) {
        if by < 0 && (self.pos.as_secs() >= 4 || self.at == 0) {
            return self.seek(0.0);
        }
        let to = self.at.saturating_add_signed(by);
        if to < self.queue.len() {
            self.at = to;
            self.start(auto || by > 0);
        } else {
            // Nothing left: keep playing if the user skipped, and go on when more arrives.
            self.waiting = true;
            if auto {
                self.silence();
                self.paused = true;
                self.base = Duration::ZERO;
                self.pos = Duration::ZERO;
            }
            self.mix();
            self.redraw();
        }
    }

    fn seek(&mut self, secs: f32) {
        if self.song().is_some() {
            let to = Duration::from_secs_f32(secs.clamp(0.0, (self.length() - 1.0).max(0.0)));
            self.player = None;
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
        match &self.player {
            Some(p) if self.paused => {
                p.pause();
                // Lets go of the speakers after a while, so the PC can go to sleep.
                unsafe { SetTimer(Some(self.hwnd), REST, 30_000, None) };
            }
            Some(p) => p.play(),
            None if !self.paused && !self.loading => self.load(self.base),
            None => {}
        }
        self.draw_tab();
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

    fn audio_lost(&mut self) {
        if self.device.take().is_none() {
            return;
        }
        self.player = None;
        self.base = self.pos;
        if !self.paused {
            self.load(self.pos);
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
                self.draw_tab();
            }
        }
        // Fetch the next song early, so it starts without a gap and Next is quick.
        if (self.pos.as_secs() >= 10 || self.length() - self.pos.as_secs_f32() < 20.0)
            && let Some(next) = self.queue.get(self.at + 1).filter(|n| n.id != self.asked_ahead)
        {
            let (hwnd, id) = (self.hwnd.0 as isize, next.id.clone());
            self.asked_ahead = id.clone();
            spawn(move || {
                if let Ok(b) = Buf::open(&id) {
                    post(hwnd, Event::Ahead(id, b));
                }
            });
        }
    }

    /// Volume as the ear hears it.
    fn loudness(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume * self.volume }
    }

    fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        self.muted = false;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if let Some(p) = &self.player {
            p.set_volume(self.loudness());
        }
        self.redraw();
    }

    // ---- events ----

    fn event(&mut self, e: Event) {
        match e {
            Event::Found(no, r) if no == self.search_no => {
                self.searching = false;
                self.typed = Some(Instant::now());
                match r {
                    Ok(l) if l.is_empty() => self.note = Some(("\u{e721}", "No songs found".into(), "Check the spelling, or try the artist")),
                    Ok(l) => {
                        self.list = l;
                        self.load_thumbs();
                    }
                    Err(e) => self.note = Some(("\u{e7ba}", say(&e), "Press Enter to try again")),
                }
                self.roll(0.0, true);
            }
            Event::Thumb(no, i, p) if no == self.search_no => {
                if let Some(t) = self.thumbs.get_mut(i) {
                    *t = Some(p);
                    self.redraw();
                }
            }
            Event::Ready(no, at, Ok((buf, source))) if no == self.play_no => self.ready(at, buf, source),
            Event::Ready(no, _, Err(e)) if no == self.play_no => self.failed(say(&e), offline(&e)),
            // An answer that came too late: stop its download, unless it's the song playing.
            Event::Ready(_, _, Ok((buf, _))) if self.buf.as_ref().is_none_or(|b| !Arc::ptr_eq(b, &buf)) => buf.cancel(),
            Event::Ahead(id, buf) => {
                if self.queue.get(self.at + 1).is_some_and(|n| n.id == id) {
                    if let Some((_, old)) = self.ahead.replace((id, buf)) {
                        old.cancel();
                    }
                } else {
                    buf.cancel();
                }
            }
            Event::Similar(no, songs) if no == self.mix_no => {
                self.mixing = false;
                for s in songs {
                    if !self.queue.iter().any(|q| q.id == s.id || (q.title == s.title && q.artist == s.artist)) {
                        self.queue.push(s);
                    }
                }
                if std::mem::take(&mut self.waiting) && self.at + 1 < self.queue.len() {
                    self.go(1, true);
                }
            }
            // The second check: the panel's size may have changed since it was asked for.
            Event::Art(art, look) if self.song().is_some_and(|s| s.thumb == art.url) && art.big.size == self.px(ART) => {
                self.art = Some(art);
                self.set_look(look);
            }
            Event::Ended(no) if no == self.play_no => self.ended(),
            Event::AudioLost => self.audio_lost(),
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
        match self.hit(x, y) {
            Hit::Field => {
                self.open_list();
                unsafe { _ = SetFocus(Some(self.edit)) };
            }
            Hit::Clear => {
                self.close_list();
                self.typed = Some(Instant::now());
                unsafe {
                    _ = SetWindowTextW(self.edit, w!(""));
                    _ = SetFocus(Some(self.edit));
                }
            }
            Hit::Pin => self.pin(),
            Hit::More => self.show_options(!self.options),
            Hit::Mini => {
                self.options = false;
                self.close_list();
            }
            Hit::Prev => self.go(-1, false),
            Hit::Next => self.go(1, false),
            Hit::Play => self.toggle(),
            Hit::Mute => {
                self.muted = !self.muted;
                self.apply_volume();
            }
            Hit::Row(i) => self.pick(i),
            Hit::Choice(i) => self.choose(i),
            h @ (Hit::Bar | Hit::Volume) => {
                self.drag = Some(h);
                unsafe { SetCapture(self.hwnd) };
                self.drag(h, x);
            }
            Hit::Nothing => {}
        }
    }

    fn pin(&mut self) {
        self.pinned = !self.pinned;
        self.guard();
        self.save();
        self.redraw();
    }

    fn show_options(&mut self, on: bool) {
        self.options = on;
        self.autostart = starts_with_windows();
        self.redraw();
    }

    fn choose(&mut self, i: usize) {
        match i {
            0 => self.pin(),
            1 => {
                set_starts_with_windows(!self.autostart);
                self.autostart = starts_with_windows();
                self.redraw();
            }
            2 => {
                self.right = !self.right;
                self.options = false;
                self.hover = Hit::Nothing;
                self.hold(2500);
                self.slide();
                self.save();
                self.redraw();
            }
            _ => unsafe { _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) },
        }
    }

    fn drag(&mut self, h: Hit, x: i32) {
        self.drag_to = self.fraction(h, x);
        if h == Hit::Volume {
            self.set_volume(self.drag_to);
        }
        self.redraw();
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        self.caught();
        if let Some(h) = self.drag {
            return self.drag(h, x);
        }
        let hit = self.hit(x, y);
        if hit != self.hover {
            if self.hover == Hit::Nothing {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                unsafe { _ = TrackMouseEvent(&mut t) };
            }
            self.hover = hit;
            self.selected = None;
            self.redraw();
        }
    }

    fn mouse_up(&mut self) {
        let Some(h) = self.drag.take() else { return };
        unsafe { _ = ReleaseCapture() };
        if h == Hit::Bar {
            self.seek(self.drag_to * self.length());
        } else {
            self.save();
        }
        self.redraw();
    }

    fn wheel(&mut self, x: i32, y: i32, turns: f32) {
        if self.view() == View::List && self.list_area().has(x, y) {
            self.roll(self.scroll_to - turns * self.px(ROW) as f32 * 2.0, false);
        } else if self.view() != View::Options && self.song().is_some() {
            self.set_volume(self.volume + turns * 0.04);
        }
    }

    fn key(&mut self, key: u16) {
        self.typed = Some(Instant::now());
        match VIRTUAL_KEY(key) {
            VK_RETURN => match self.selected {
                Some(i) if self.list_open => self.pick(i),
                _ => self.search(),
            },
            VK_ESCAPE if self.options => self.show_options(false),
            VK_ESCAPE if self.list_open => self.close_list(),
            VK_ESCAPE if self.has_text() => unsafe { _ = SetWindowTextW(self.edit, w!("")) },
            VK_ESCAPE => self.dismiss(),
            k @ (VK_DOWN | VK_UP) if !self.list.is_empty() => {
                self.open_list();
                let last = self.list.len() - 1;
                let i = match self.selected {
                    None => 0,
                    Some(i) if k == VK_DOWN => (i + 1).min(last),
                    Some(i) => i.saturating_sub(1),
                };
                self.selected = Some(i);
                self.hover = Hit::Nothing;
                let (row, page) = (self.px(ROW) as f32, self.list_area().h as f32);
                self.roll(self.scroll_to.clamp((i as f32 + 1.0) * row - page, i as f32 * row), false);
            }
            _ => {}
        }
    }

    /// After being dragged: glide to whichever side is nearer.
    fn moved(&mut self) {
        self.moving = false;
        unsafe {
            let mut r = RECT::default();
            _ = GetWindowRect(self.hwnd, &mut r);
            self.monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let work = self.work();
            self.right = r.left + r.right > work.left + work.right;
            self.top = r.top;
            self.xy = (r.left, r.top);
        }
        self.hold(1500);
        self.slide();
        self.guard();
        self.save();
    }

    /// Steps aside for full-screen videos and games.
    fn check_fullscreen(&mut self) {
        let full = unsafe {
            let front = GetForegroundWindow();
            let mut r = RECT::default();
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let mut name = [0u16; 32];
            let n = GetClassNameW(front, &mut name) as usize;
            let desktop = ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&name[..n]).as_str());
            let framed = GetWindowLongW(front, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
            !front.is_invalid()
                && !desktop
                && !framed
                && MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) == self.monitor
                && GetWindowRect(front, &mut r).is_ok()
                && GetMonitorInfoW(self.monitor, &mut info).as_bool()
                && r.left <= info.rcMonitor.left
                && r.top <= info.rcMonitor.top
                && r.right >= info.rcMonitor.right
                && r.bottom >= info.rcMonitor.bottom
        };
        if full != self.hidden {
            self.hidden = full;
            self.sync();
        }
    }

    // ---- drawing ----

    fn paint(&self, dc: HDC) {
        let Ok(mut c) = Canvas::new(dc, self.px(WIDTH), self.px(HEIGHT)) else { return };
        c.fill(&self.look.back);
        self.paint_top(&mut c);
        match self.view() {
            View::Idle => self.paint_idle(&mut c),
            View::Song => self.paint_song(&mut c),
            View::List => self.paint_list(&mut c),
            View::Options => self.paint_options(&mut c),
        }
        if self.mini() {
            self.paint_mini(&mut c);
        }
        c.show(dc);
    }

    fn progress(&self) -> f32 {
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
        let (f, dim) = (&self.fonts, self.look.dim);
        let field = self.place(Hit::Field);
        c.round(field, field.h as f32 / 2.0, self.look.field, 1.0);
        let hint = draw::hint(self.look.field);
        c.text("\u{e721}", Rc { x: field.x + self.px(4), w: self.px(32), ..field }, f.icon, hint, Align::Center);
        self.icon(c, Hit::Clear, "\u{e711}", f.icon_small, hint);
        if self.pinned {
            self.icon(c, Hit::Pin, "\u{e840}", f.icon, self.look.accent);
        } else {
            self.icon(c, Hit::Pin, "\u{e718}", f.icon, dim);
        }
        self.icon(c, Hit::More, "\u{e712}", f.icon, if self.options { self.look.accent } else { dim });
    }

    /// A picture in the middle of the panel with a line or two under it.
    fn paint_message(&self, c: &mut Canvas, icon: &str, title: &str, more: &str) {
        let area = self.list_area();
        let y = (area.y + area.h / 2) * 96 / self.dpi - 78;
        let disc = self.rc(WIDTH / 2 - 38, y, 76, 76);
        c.round(disc, disc.w as f32 / 2.0, WHITE, 0.08);
        c.text(icon, disc, self.fonts.icon_big, self.look.accent, Align::Center);
        c.text(title, self.rc(16, y + 92, WIDTH - 32, 24), self.fonts.title, TEXT, Align::Center);
        c.text(more, self.rc(16, y + 118, WIDTH - 32, 18), self.fonts.small, self.look.dim, Align::Center);
    }

    fn paint_idle(&self, c: &mut Canvas) {
        self.paint_message(c, "\u{ec4f}", "What do you want to hear?", "Type a song or artist, then press Enter");
        if !self.pinned {
            c.text("Slides away by itself. Pin it to keep it open.", self.rc(8, HEIGHT - 36, WIDTH - 16, 18), self.fonts.small, self.look.dim, Align::Center);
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
    fn art(&self) -> Option<&Cover> {
        self.art.as_deref().filter(|a| self.song().is_some_and(|s| s.thumb == a.url))
    }

    /// The line under a song's title: who it's by, or what went wrong.
    fn about(&self) -> (&str, u32) {
        if self.trouble.is_empty() { (self.song().map_or("", |s| &s.artist), self.look.dim) } else { (&self.trouble, self.look.accent) }
    }

    fn paint_song(&self, c: &mut Canvas) {
        let Some(song) = self.song() else { return };
        let (f, dim) = (&self.fonts, self.look.dim);
        let art = self.rc((WIDTH - ART) / 2, 64, ART, ART);
        let radius = self.px(14) as f32;
        c.shadow(Rc { y: art.y + self.px(6), ..art }, radius, self.px(26), 0.45);
        self.paint_cover(c, art, radius, self.art().map(|a| &a.big));

        c.text(&song.title, self.rc(20, 269, WIDTH - 40, 24), f.title, TEXT, Align::Center);
        let (about, color) = self.about();
        c.text(about, self.rc(20, 293, WIDTH - 40, 18), f.small, color, Align::Center);

        let dragging = self.drag == Some(Hit::Bar);
        let at = if dragging { self.drag_to } else { self.progress() };
        self.slider(c, Hit::Bar, at, self.look.accent);
        let now = if dragging { (at * self.length()) as u64 } else { self.pos.as_secs() };
        let now = if self.loading && !dragging { "Loading…".into() } else { clock(now) };
        c.text(&now, self.rc(24, 331, 80, 16), f.small, dim, Align::Left);
        if song.secs > 0 {
            c.text(&clock(song.secs.into()), self.rc(WIDTH - 104, 331, 80, 16), f.small, dim, Align::Right);
        }

        for (hit, back) in [(Hit::Prev, true), (Hit::Next, false)] {
            let r = self.lit(c, hit);
            c.skip(r, self.px(15) as f32, back, TEXT);
        }
        let play = self.place(Hit::Play);
        let play = if self.hover == Hit::Play { play.grown(self.px(2)) } else { play };
        c.round(play, play.h as f32 / 2.0, TEXT, 1.0);
        self.paint_play(c, play, 18, 0x17171d);

        self.icon(c, Hit::Mute, self.speaker(), f.icon, dim);
        self.slider(c, Hit::Volume, if self.muted { 0.0 } else { self.volume }, draw::mix(dim, WHITE, 0.4));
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

    fn paint_list(&self, c: &mut Canvas) {
        let (f, dim) = (&self.fonts, self.look.dim);
        let area = self.list_area();
        if self.searching {
            // Where the results will be.
            c.clip(Some(area));
            for i in 0..=area.h / self.px(ROW) {
                let y = LIST + i * ROW;
                c.round(self.rc(16, y + 6, THUMB, THUMB), self.px(8) as f32, WHITE, 0.08);
                c.round(self.rc(66, y + 12, 150 - i * 37 % 60, 10), self.px(5) as f32, WHITE, 0.09);
                c.round(self.rc(66, y + 29, 86 - i * 23 % 40, 8), self.px(4) as f32, WHITE, 0.06);
            }
            c.clip(None);
        } else if let Some((icon, title, more)) = &self.note {
            self.paint_message(c, icon, title, more);
        } else {
            c.clip(Some(area));
            for (i, s) in self.list.iter().enumerate() {
                let r = self.place(Hit::Row(i));
                if r.y + r.h <= area.y || r.y >= area.y + area.h {
                    continue;
                }
                let on = self.hover == Hit::Row(i) || self.selected == Some(i);
                if on {
                    c.round(Rc { y: r.y + 1, h: r.h - 2, ..r }, self.px(10) as f32, WHITE, 0.1);
                }
                let thumb = Rc { x: r.x + self.px(8), ..r }.middle(self.px(THUMB));
                let thumb = Rc { x: r.x + self.px(8), ..thumb };
                let radius = self.px(8) as f32;
                self.paint_cover(c, thumb, radius, self.thumbs.get(i).and_then(|t| t.as_ref()));
                let playing = self.song().is_some_and(|p| p.id == s.id);
                if on || playing {
                    c.round(thumb, radius, 0, 0.5);
                    if playing { self.paint_play_bars(c, thumb) } else { c.play(thumb, self.px(15) as f32, WHITE) }
                }
                let x = thumb.x + thumb.w + self.px(12);
                let w = r.x + r.w - self.px(52) - x;
                c.text(&s.title, Rc { x, y: r.y + self.px(6), w, h: self.px(20) }, f.bold, if playing { self.look.accent } else { TEXT }, Align::Left);
                c.text(&s.artist, Rc { x, y: r.y + self.px(25), w, h: self.px(18) }, f.small, dim, Align::Left);
                c.text(&clock(s.secs.into()), Rc { x: r.x + r.w - self.px(56), w: self.px(46), ..r }, f.small, dim, Align::Right);
            }
            c.clip(None);
            if self.scroll_end() > 0.0 {
                let all = area.h as f32 + self.scroll_end();
                let h = (area.h as f32 * area.h as f32 / all) as i32;
                let y = area.y + (area.h as f32 * self.scroll / all) as i32;
                c.round(Rc { x: self.px(WIDTH - 5), y, w: self.px(3), h }, 2.0, WHITE, 0.25);
            }
        }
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

    fn paint_options(&self, c: &mut Canvas) {
        let rows = [
            ("\u{e718}", "Keep open", Some(self.pinned)),
            ("\u{e770}", "Start with Windows", Some(self.autostart)),
            ("\u{e8ab}", if self.right { "Move to the left side" } else { "Move to the right side" }, None),
            ("\u{e7e8}", "Quit SideTune", None),
        ];
        for (i, (icon, label, on)) in rows.into_iter().enumerate() {
            let r = self.place(Hit::Choice(i));
            if self.hover == Hit::Choice(i) {
                c.round(r, self.px(10) as f32, WHITE, 0.1);
            }
            c.text(icon, Rc { x: r.x + self.px(8), w: self.px(32), ..r }, self.fonts.icon, self.look.dim, Align::Center);
            c.text(label, Rc { x: r.x + self.px(48), w: r.w - self.px(108), ..r }, self.fonts.text, TEXT, Align::Left);
            if let Some(on) = on {
                let (w, h, gap) = (self.px(38), self.px(20), self.px(3));
                let t = Rc { x: r.x + r.w - self.px(12) - w, y: r.y + (r.h - h) / 2, w, h };
                c.round(t, h as f32 / 2.0, if on { self.look.accent } else { WHITE }, if on { 1.0 } else { 0.2 });
                let d = h - 2 * gap;
                c.round(Rc { x: if on { t.x + w - gap - d } else { t.x + gap }, y: t.y + gap, w: d, h: d }, d as f32, if on { 0x17171d } else { WHITE }, 1.0);
            }
        }
    }

    // ---- settings, in a small text file beside the app ----

    fn save(&mut self) {
        let x = self.spots().home.0;
        if let Some(p) = settings_path() {
            let s = format!("x={x}\ntop={}\nright={}\npinned={}\nvolume={:.2}\n", self.top, self.right, self.pinned, self.volume);
            _ = std::fs::write(p, s);
        }
    }
}

fn settings_path() -> Option<std::path::PathBuf> {
    Some(std::env::current_exe().ok()?.with_extension("ini"))
}

fn setting<T: std::str::FromStr>(text: &str, name: &str) -> Option<T> {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=')?.trim().parse().ok())
}

// ---- start with Windows ----

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("SideTune");

fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

fn set_starts_with_windows(on: bool) {
    unsafe {
        if !on {
            _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        } else if let Ok(exe) = std::env::current_exe() {
            let v = wide(&format!("\"{}\" {QUIET}", exe.display()));
            _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2);
        }
    }
}

// ---- Windows' side ----

fn xy(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_KEYDOWN if [VK_RETURN, VK_ESCAPE, VK_DOWN, VK_UP].contains(&VIRTUAL_KEY(wp.0 as u16)) => {
                if let Ok(parent) = GetParent(hwnd) {
                    _ = PostMessageW(Some(parent), KEY, wp, LPARAM(0));
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with(|a| a.open_list());
                DefSubclassProc(hwnd, msg, wp, lp)
            }
            // The hint. (Windows' own is too dark to read here.)
            WM_PAINT => {
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                if GetWindowTextLengthW(hwnd) == 0 {
                    let dc = GetDC(Some(hwnd));
                    let old = SelectObject(dc, HGDIOBJ(SendMessageW(hwnd, WM_GETFONT, None, None).0 as _));
                    let mut area = RECT::default();
                    SendMessageW(hwnd, EM_GETRECT, None, Some(LPARAM(&raw mut area as isize)));
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, colorref(draw::hint(FIELD.get().0)));
                    let hint: Vec<u16> = "Search songs".encode_utf16().collect();
                    _ = ExtTextOutW(dc, area.left, area.top, ETO_OPTIONS(0), None, PCWSTR(hint.as_ptr()), hint.len() as u32, None);
                    SelectObject(dc, old);
                    ReleaseDC(Some(hwnd), dc);
                }
                r
            }
            // Enter and Esc would beep.
            WM_CHAR if wp.0 == 13 || wp.0 == 27 => LRESULT(0),
            _ => DefSubclassProc(hwnd, msg, wp, lp),
        }
    }
}

/// The slim tab at the edge of the screen.
extern "system" fn tab_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                let mut p = POINT { x, y };
                _ = ClientToScreen(hwnd, &mut p);
                with(|a| {
                    a.mouse = p;
                    a.near_tab();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with(|a| a.reveal());
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                with(|a| {
                    a.show_options(true);
                    a.reveal();
                });
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let (x, y) = xy(lp);
        let done = match msg {
            EVENT => {
                let e = Box::from_raw(lp.0 as *mut Event);
                with(|a| {
                    a.event(*e);
                    a.draw_tab();
                })
            }
            KEY => with(|a| a.key(wp.0 as u16)),
            WM_KEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_SPACE => with(|a| a.toggle()),
            WM_KEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_ESCAPE => with(|a| a.dismiss()),
            SHOW => {
                with(|a| {
                    a.hold(WELCOME);
                    a.reveal();
                });
                focus_search(hwnd);
                Some(())
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let r = with(|a| a.paint(dc));
                _ = EndPaint(hwnd, &ps);
                r.or(Some(()))
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => {
                let (color, brush) = FIELD.get();
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, colorref(TEXT));
                SetBkColor(dc, colorref(color));
                return LRESULT(brush.0 as isize);
            }
            WM_TIMER => with(|a| match wp.0 {
                TICK => a.tick(),
                FULLSCREEN => a.check_fullscreen(),
                WATCH => a.watch(),
                PEEK => a.peek(),
                _ => a.rest(),
            }),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => with(|a| a.mouse_down(x, y)),
            WM_MOUSEMOVE => {
                let mut p = POINT { x, y };
                _ = ClientToScreen(hwnd, &mut p);
                with(|a| {
                    a.mouse = p;
                    a.mouse_move(x, y);
                })
            }
            WM_LBUTTONUP => with(|a| a.mouse_up()),
            WM_MOUSELEAVE | WM_NCMOUSEMOVE => with(|a| {
                if msg == WM_NCMOUSEMOVE {
                    a.caught();
                }
                if a.hover != Hit::Nothing && a.drag.is_none() {
                    a.hover = Hit::Nothing;
                    a.redraw();
                }
            }),
            WM_MOUSEWHEEL => {
                let mut p = POINT { x, y };
                _ = ScreenToClient(hwnd, &mut p);
                with(|a| a.wheel(p.x, p.y, (wp.0 >> 16) as i16 as f32 / 120.0))
            }
            // Only typing needs the keyboard; the buttons leave it where it is.
            WM_MOUSEACTIVATE => {
                let mut p = POINT::default();
                _ = GetCursorPos(&mut p);
                _ = ScreenToClient(hwnd, &mut p);
                let typing = with(|a| matches!(a.hit(p.x, p.y), Hit::Field | Hit::Clear)) != Some(false);
                return LRESULT(if typing { MA_ACTIVATE } else { MA_NOACTIVATE } as isize);
            }
            // Anywhere without a control moves the panel.
            WM_NCHITTEST => {
                let mut p = POINT { x, y };
                _ = ScreenToClient(hwnd, &mut p);
                if with(|a| a.hit(p.x, p.y) == Hit::Nothing) == Some(true) {
                    return LRESULT(HTCAPTION as isize);
                }
                None
            }
            WM_ENTERSIZEMOVE => with(|a| {
                a.moving = true;
                a.glide = None;
            }),
            WM_EXITSIZEMOVE => with(|a| a.moved()),
            WM_RBUTTONUP | WM_NCRBUTTONUP => with(|a| a.show_options(!a.options)),
            WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => with(|a| {
                a.typed = Some(Instant::now());
                a.redraw();
            }),
            WM_DPICHANGED => with(|a| {
                a.dpi = (wp.0 & 0xffff) as i32;
                a.fonts = Fonts::new(a.dpi as f32 / 96.0);
                SendMessageW(a.edit, WM_SETFONT, Some(WPARAM(a.fonts.text.0 as usize)), Some(LPARAM(1)));
                a.art = None;
                a.set_look(Look::new(None, a.px(WIDTH), a.px(HEIGHT)));
                a.fetch_art();
                a.load_thumbs();
                a.fit();
            }),
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => with(|a| a.fit()),
            WM_DESTROY => {
                with(|a| {
                    a.save();
                    a.silence();
                });
                PostQuitMessage(0);
                Some(())
            }
            _ => None,
        };
        if done.is_some() { LRESULT(0) } else { DefWindowProcW(hwnd, msg, wp, lp) }
    }
}

/// Puts the keyboard in the search box. Not from inside `with`, so that the messages this
/// causes arrive.
fn focus_search(hwnd: HWND) {
    let edit = with(|a| {
        a.before = unsafe { GetForegroundWindow() };
        a.edit
    });
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() {
            _ = SetFocus(edit);
        }
    }
}

pub fn run() -> Result<()> {
    let quiet = std::env::args().any(|a| a == QUIET);
    unsafe {
        if let Ok(other) = FindWindowW(CLASS, None) {
            if !quiet {
                _ = AllowSetForegroundWindow(ASFW_ANY);
                _ = PostMessageW(Some(other), SHOW, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        if starts_with_windows() {
            // The app may have been moved since that was turned on.
            set_starts_with_windows(true);
        }
        _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_STANDARD_CLASSES });
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: CLASS, hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tab_proc), hInstance: instance, lpszClassName: TAB_CLASS, hCursor: arrow, ..Default::default() });
        let saved = settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let spot = POINT { x: setting(&saved, "x").unwrap_or(0), y: setting(&saved, "top").unwrap_or(0) };
        let monitor = MonitorFromPoint(spot, if saved.is_empty() { MONITOR_DEFAULTTOPRIMARY } else { MONITOR_DEFAULTTONEAREST });
        let float = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
        let hwnd = CreateWindowExW(float, CLASS, w!("SideTune"), WS_POPUP | WS_CLIPCHILDREN, spot.x, spot.y, 10, 10, None, None, Some(instance), None)?;
        let tab = CreateWindowExW(float | WS_EX_NOACTIVATE, TAB_CLASS, w!("SideTune"), WS_POPUP, spot.x, spot.y, 10, 10, None, None, Some(instance), None)?;
        let edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(hwnd), None, Some(instance), None)?;
        _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        let dpi = GetDpiForWindow(hwnd) as i32;
        let fonts = Fonts::new(dpi as f32 / 96.0);
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(fonts.text.0 as usize)), Some(LPARAM(0)));
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(200)), None);
        _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        let corners = DWMWCP_ROUND;
        _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), 4);

        let mut app = App {
            hwnd,
            edit,
            tab,
            fonts,
            dpi,
            look: Look::new(None, 1, 1),
            right: setting(&saved, "right").unwrap_or(true),
            top: 0,
            monitor,
            pinned: setting(&saved, "pinned").unwrap_or(false),
            open: false,
            glide: None,
            xy: (0, 0),
            solid: 0.0,
            watch: Watch::default(),
            typed: None,
            dismissed: false,
            moving: false,
            mouse: POINT { x: i32::MIN, y: i32::MIN },
            peeking: false,
            before: HWND::default(),
            hidden: false,
            panel_on: false,
            tab_on: false,
            tab_drawn: (-1, 0),
            list: vec![],
            thumbs: vec![],
            searching: false,
            note: None,
            list_open: false,
            options: false,
            autostart: false,
            scroll: 0.0,
            scroll_to: 0.0,
            selected: None,
            search_no: 0,
            queue: vec![],
            at: 0,
            mix_no: 0,
            mixing: false,
            waiting: false,
            play_no: 0,
            device: None,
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
            volume: setting(&saved, "volume").unwrap_or(0.7f32).clamp(0.0, 1.0),
            muted: false,
            hover: Hit::Nothing,
            drag: None,
            drag_to: 0.0,
        };
        let work = app.work();
        app.top = setting(&saved, "top").unwrap_or((work.top + work.bottom - app.px(HEIGHT)) / 2);
        app.set_look(Look::new(None, app.px(WIDTH), app.px(HEIGHT)));
        app.fit();
        if app.pinned || !quiet {
            app.hold(WELCOME);
            app.reveal();
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        SetTimer(Some(hwnd), FULLSCREEN, 1000, None);
        if !quiet {
            focus_search(hwnd);
        }

        let mut m = MSG::default();
        loop {
            // While something moves, a frame for each time the screen redraws.
            let moving = with(|a| a.busy()) == Some(true);
            if !moving {
                _ = GetMessageW(&mut m, None, 0, 0);
            }
            if !moving || PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    break;
                }
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
                continue;
            }
            with(|a| a.step());
            let began = Instant::now();
            if DwmFlush().is_err() || began.elapsed() < Duration::from_millis(1) {
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        // Here rather than when the thread ends: the sound system needs the thread alive.
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_only_when_the_mouse_is_really_away() {
        let t = |ms: u64| Duration::from_millis(ms);
        let now = Instant::now();
        let mut w = Watch::default();
        assert!(!w.leave(true, false, now));
        assert!(!w.leave(false, false, now + t(100)));
        assert!(!w.leave(false, false, now + t(500)));
        assert!(w.leave(false, false, now + t(560)));

        // A short trip outside doesn't count, and neither does being busy.
        let mut w = Watch::default();
        assert!(!w.leave(false, false, now));
        assert!(!w.leave(true, false, now + t(300)));
        assert!(!w.leave(false, false, now + t(400)));
        assert!(!w.leave(false, true, now + t(2000)));
        assert!(!w.leave(false, false, now + t(2100)));
        assert!(w.leave(false, false, now + t(2600)));

        // Just opened without the mouse: stays a while, or until the mouse has been there.
        let mut w = Watch { hold: Some(now + t(5000)), ..Watch::default() };
        assert!(!w.leave(false, false, now + t(4900)));
        assert!(!w.leave(false, false, now + t(5000)));
        assert!(w.leave(false, false, now + t(5500)));
        let mut w = Watch { hold: Some(now + t(5000)), ..Watch::default() };
        assert!(!w.leave(true, false, now + t(100)));
        assert!(!w.leave(false, false, now + t(200)));
        assert!(w.leave(false, false, now + t(700)));
    }
}
