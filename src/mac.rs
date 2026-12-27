//! What the app asks of the system, answered by a Mac.
//!
//! The app counts in the pixels of the sharpest screen, from the top left corner of the main
//! one. Apple counts in points, from the bottom left. Everything is turned from one into the
//! other here.

#![allow(non_camel_case_types, non_snake_case, dead_code, clippy::upper_case_acronyms, clippy::missing_safety_doc)]

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};

use anyhow::{Result, bail};
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{AnyThread, sel};
use objc2_app_kit::{NSEvent, NSImage, NSPanel, NSScreen, NSTextField, NSView, NSVisualEffectView, NSWorkspace};
use objc2_core_graphics::{CGImage, CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer, ns_string};
use objc2_quartz_core::{CALayer, CATransaction};

macro_rules! handles {
    ($($name:ident)*) => {$(
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct $name(pub *mut c_void);

        impl Default for $name {
            fn default() -> Self {
                $name(null_mut())
            }
        }

        impl $name {
            pub fn is_invalid(self) -> bool {
                self.0.is_null()
            }
        }
    )*};
}
handles!(HWND HMONITOR HDC);

impl HWND {
    const fn no(n: usize) -> HWND {
        HWND(n as *mut c_void)
    }
}

/// The app's windows. (Any other number is another app.)
pub const PANEL: HWND = HWND::no(1);
pub const TAB: HWND = HWND::no(2);
pub const EDIT: HWND = HWND::no(3);

/// A yes or no.
#[derive(Clone, Copy, PartialEq)]
pub struct BOOL(bool);

impl BOOL {
    pub fn as_bool(self) -> bool {
        self.0
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Default)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
}

/// Which font, how large it is at 100% scaling, and the scaling.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HFONT {
    pub face: Face,
    pub size: f32,
    pub scale: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    Text,
    Bold,
    Icon,
}

pub struct COLORREF(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VIRTUAL_KEY(pub u16);
pub const VK_RETURN: VIRTUAL_KEY = VIRTUAL_KEY(36);
pub const VK_SPACE: VIRTUAL_KEY = VIRTUAL_KEY(49);
pub const VK_ESCAPE: VIRTUAL_KEY = VIRTUAL_KEY(53);
pub const VK_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(125);
pub const VK_UP: VIRTUAL_KEY = VIRTUAL_KEY(126);
pub const VK_L: VIRTUAL_KEY = VIRTUAL_KEY(37);
pub const VK_M: VIRTUAL_KEY = VIRTUAL_KEY(46);
/// The mouse's buttons, for `GetAsyncKeyState`.
pub const VK_LBUTTON: VIRTUAL_KEY = VIRTUAL_KEY(1 << 0);
pub const VK_RBUTTON: VIRTUAL_KEY = VIRTUAL_KEY(1 << 1);
pub const VK_MBUTTON: VIRTUAL_KEY = VIRTUAL_KEY(1 << 2);

macro_rules! flags {
    ($($name:ident: $($flag:ident = $value:expr),+;)*) => {$(
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub struct $name(pub u32);
        $(pub const $flag: $name = $name($value);)+

        impl std::ops::BitOr for $name {
            type Output = $name;
            fn bitor(self, other: $name) -> $name {
                $name(self.0 | other.0)
            }
        }
    )*};
}
flags! {
    SetWindowPosFlags: SWP_NOSIZE = 1, SWP_NOMOVE = 2, SWP_NOZORDER = 4, SWP_NOACTIVATE = 16;
    ShowWindowCommand: SW_HIDE = 0, SW_SHOWNA = 8;
    MonitorChoice: MONITOR_DEFAULTTOPRIMARY = 1, MONITOR_DEFAULTTONEAREST = 2;
    LayeredFlags: LWA_ALPHA = 2;
    HOT_KEY_MODIFIERS: MOD_CONTROL = 0x1000, MOD_ALT = 0x800, MOD_NOREPEAT = 0;
}
/// (These windows always are.)
pub const HWND_TOPMOST: HWND = HWND(null_mut());

/// What the glass is made in front of. The real thing behind it comes on top of that.
pub const DARK: u32 = 0x1c1c22;

/// The real things behind the numbers.
pub struct Windows {
    pub panel: Retained<NSPanel>,
    pub view: Retained<NSView>,
    /// What's behind the panel, blurred. In front of it is something dark, which goes away once
    /// the panel is open: the notch can't show what's behind while it grows.
    pub glass: Retained<NSVisualEffectView>,
    pub shade: Retained<CALayer>,
    pub tab: Retained<NSPanel>,
    /// The notch's picture. Its window is larger while it moves.
    pub notch: Retained<CALayer>,
    /// What's behind the notch, while it's at rest and made of glass.
    pub notch_glass: Retained<NSVisualEffectView>,
    pub edit: Retained<NSTextField>,
}

thread_local! {
    static WINDOWS: OnceCell<Windows> = const { OnceCell::new() };
    static TIMERS: RefCell<HashMap<usize, Retained<NSTimer>>> = RefCell::default();
    /// Pixels in a point.
    static DENSITY: Cell<f64> = const { Cell::new(1.0) };
    /// The panel has to be painted again.
    static STALE: Cell<bool> = const { Cell::new(false) };
    /// Where the notch was drawn last.
    static NOTCH_AT: Cell<NSRect> = const { Cell::new(NSRect::ZERO) };
    /// It has been there for a moment.
    static NOTCH_RESTS: Cell<bool> = const { Cell::new(false) };
    /// The colour of its glass, if it's made of that.
    static NOTCH_BACK: Cell<Option<u32>> = const { Cell::new(None) };
    /// What happens when a timer goes off.
    static RING: Cell<fn(usize)> = const { Cell::new(|_| {}) };
}

/// Only the main thread has windows. All that needs one runs there.
fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("not on the main thread")
}

pub fn windows<R>(f: impl FnOnce(&Windows) -> R) -> Option<R> {
    WINDOWS.with(|w| w.get().map(f))
}

pub fn have(windows: Windows, ring: fn(usize)) {
    WINDOWS.with(|w| _ = w.set(windows));
    RING.set(ring);
}

/// Whether the panel has to be painted. Asking makes it `then`.
pub fn stale(then: bool) -> bool {
    STALE.replace(then)
}

// ---- screens ----

pub fn density() -> f64 {
    DENSITY.get()
}

/// Looks at the screens again. True if the app has to count differently now.
pub fn measure() -> bool {
    let sharpest = NSScreen::screens(main_thread()).iter().map(|s| s.backingScaleFactor()).fold(1.0, f64::max);
    DENSITY.replace(sharpest) != sharpest
}

/// How high the main screen is. Apple counts from its lower edge.
fn height() -> f64 {
    NSScreen::screens(main_thread()).firstObject().map_or(0.0, |s| s.frame().size.height)
}

fn from_apple(r: NSRect) -> RECT {
    let (d, top) = (density(), height() - r.origin.y - r.size.height);
    let px = |v: f64| (v * d).round() as i32;
    RECT { left: px(r.origin.x), top: px(top), right: px(r.origin.x + r.size.width), bottom: px(top + r.size.height) }
}

pub fn to_apple(x: i32, y: i32, w: i32, h: i32) -> NSRect {
    let d = density();
    let (w, h) = (w as f64 / d, h as f64 / d);
    NSRect::new(NSPoint::new(x as f64 / d, height() - y as f64 / d - h), NSSize::new(w, h))
}

fn number(s: &NSScreen) -> HMONITOR {
    let no = s.deviceDescription().objectForKey(ns_string!("NSScreenNumber")).and_then(|n| n.downcast::<NSNumber>().ok());
    HMONITOR(no.map_or(0, |n| n.as_u32()) as usize as *mut c_void)
}

pub unsafe fn GetMonitorInfoW(monitor: HMONITOR, info: &mut MONITORINFO) -> BOOL {
    let screen = NSScreen::screens(main_thread()).iter().find(|s| !monitor.is_invalid() && number(s) == monitor);
    if let Some(s) = &screen {
        // Without the menu bar and the Dock.
        (info.rcMonitor, info.rcWork) = (from_apple(s.frame()), from_apple(s.visibleFrame()));
    }
    BOOL(screen.is_some())
}

/// How high the camera is that's in the upper edge of a MacBook's screen.
fn camera(screen: &NSScreen) -> f64 {
    if screen.respondsToSelector(sel!(safeAreaInsets)) { screen.safeAreaInsets().top } else { 0.0 }
}

/// Where this screen begins, above its menu bar, and its camera, if that's in the way there.
pub fn crown(monitor: HMONITOR) -> Option<(i32, Option<crate::draw::Rc>)> {
    let screen = NSScreen::screens(main_thread()).iter().find(|s| number(s) == monitor)?;
    let (d, all, high) = (density(), from_apple(screen.frame()), camera(&screen));
    let camera = (high > 0.0).then(|| {
        // (There's a part of the menu bar on both sides of it.)
        let side = |r: NSRect| (r.size.width * d).round() as i32;
        let (left, right) = (all.left + side(screen.auxiliaryTopLeftArea()), all.right - side(screen.auxiliaryTopRightArea()));
        crate::draw::Rc { x: left, y: all.top, w: right - left, h: (high * d).ceil() as i32 }
    });
    Some((all.top, camera))
}

/// The app in front fills this screen. (That's how a Mac shows videos, for example.)
pub fn covered(monitor: HMONITOR) -> bool {
    let Some(screen) = NSScreen::screens(main_thread()).iter().find(|s| number(s) == monitor) else { return false };
    let Some(front) = NSWorkspace::sharedWorkspace().frontmostApplication() else { return false };
    // Beside the camera of a MacBook it stays black.
    let camera = camera(&screen);
    let (all, r) = (height(), screen.frame());
    let (left, top, right, low) = (r.origin.x, all - r.max().y, r.max().x, all - r.origin.y);
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, 0) else { return false };
    // SAFETY: Apple's two kinds of lists are the same thing, and so are the texts and numbers in it.
    let list = unsafe { &*(&raw const *list).cast::<NSArray<NSDictionary<NSString, AnyObject>>>() };
    let read = |d: &NSDictionary<NSString, AnyObject>, key: &str| d.objectForKey(&NSString::from_str(key)).and_then(|v| v.downcast::<NSNumber>().ok()).map_or(f64::NAN, |n| n.as_f64());
    let (mut filled, mut below, mut bar) = (false, false, false);
    for w in list {
        let Some(b) = w.objectForKey(ns_string!("kCGWindowBounds")).and_then(|b| b.downcast::<NSDictionary>().ok()) else { continue };
        // SAFETY: it's four numbers by name.
        let b = unsafe { &*(&raw const *b).cast::<NSDictionary<NSString, AnyObject>>() };
        let (x, y, wide, high) = (read(b, "X"), read(b, "Y"), read(b, "Width"), read(b, "Height"));
        match read(&w, "kCGWindowLayer") {
            0.0 if read(&w, "kCGWindowOwnerPID") == front.processIdentifier() as f64 && x <= left && x + wide >= right && y + high >= low => {
                filled |= y <= top;
                below |= camera > 0.0 && y <= top + camera + 1.0;
            }
            // The menu bar.
            24.0 => bar |= x < right && x + wide > left && y <= top && y + high > top,
            _ => {}
        }
    }
    // (A large window below the menu bar looks the same as a full screen below the camera.)
    filled || below && !bar
}

pub unsafe fn MonitorFromPoint(p: POINT, otherwise: MonitorChoice) -> HMONITOR {
    let screens = NSScreen::screens(main_thread());
    let far = |s: &NSScreen| {
        let r = from_apple(s.frame());
        let (x, y) = ((r.left - p.x).max(p.x - r.right + 1).max(0) as i64, (r.top - p.y).max(p.y - r.bottom + 1).max(0) as i64);
        x * x + y * y
    };
    let nearest = screens.iter().min_by_key(|s| far(s));
    let screen = nearest.filter(|s| otherwise == MONITOR_DEFAULTTONEAREST || far(s) == 0).or_else(|| screens.firstObject());
    screen.map_or(HMONITOR::default(), |s| number(&s))
}

pub unsafe fn MonitorFromWindow(hwnd: HWND, otherwise: MonitorChoice) -> HMONITOR {
    let mut r = RECT::default();
    unsafe {
        _ = GetWindowRect(hwnd, &mut r);
        MonitorFromPoint(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, otherwise)
    }
}

// ---- windows ----

fn panel(hwnd: HWND) -> Option<Retained<NSPanel>> {
    windows(|w| match hwnd {
        PANEL => Some(w.panel.clone()),
        TAB => Some(w.tab.clone()),
        _ => None,
    })?
}

pub unsafe fn GetWindowRect(hwnd: HWND, r: &mut RECT) -> Result<()> {
    match panel(hwnd) {
        Some(p) => *r = from_apple(p.frame()),
        None => bail!("no such window"),
    }
    Ok(())
}

pub unsafe fn SetWindowPos(hwnd: HWND, _: Option<HWND>, x: i32, y: i32, w: i32, h: i32, how: SetWindowPosFlags) -> Result<()> {
    let is = |f: SetWindowPosFlags| how.0 & f.0 != 0;
    if hwnd == EDIT {
        windows(|win| {
            let (d, all) = (density(), win.view.bounds().size.height);
            let (y, h) = (y as f64 / d, h as f64 / d);
            win.edit.setFrame(NSRect::new(NSPoint::new(x as f64 / d, all - y - h), NSSize::new(w as f64 / d, h)));
        });
    }
    let Some(p) = panel(hwnd) else { return Ok(()) };
    if !is(SWP_NOMOVE) {
        let mut r = to_apple(x, y, w, h);
        if is(SWP_NOSIZE) {
            r.size = p.frame().size;
            r.origin.y = height() - y as f64 / density() - r.size.height;
        }
        p.setFrame_display(r, false);
    }
    if !is(SWP_NOZORDER) && p.isVisible() {
        p.orderFrontRegardless();
    }
    Ok(())
}

pub unsafe fn ShowWindow(hwnd: HWND, how: ShowWindowCommand) -> BOOL {
    if let Some(p) = panel(hwnd) {
        if how == SW_HIDE {
            p.orderOut(None);
        } else {
            p.orderFrontRegardless();
            // The notch stays in front of the panel it grows into.
            if hwnd == PANEL {
                STALE.set(true);
                windows(|w| w.tab.isVisible().then(|| w.tab.orderFrontRegardless()));
            }
        }
    }
    BOOL(true)
}

pub unsafe fn SetLayeredWindowAttributes(hwnd: HWND, _: COLORREF, alpha: u8, _: LayeredFlags) -> Result<()> {
    if let Some(p) = panel(hwnd) {
        p.setAlphaValue(alpha as f64 / 255.0);
        windows(|w| {
            CATransaction::begin();
            CATransaction::setAnimationDuration(0.25);
            CATransaction::setDisableActions(alpha < 255);
            w.shade.setOpacity(if alpha < 255 { 1.0 } else { 0.0 });
            CATransaction::commit();
        });
    }
    Ok(())
}

/// A change made so far is on the screen after this.
pub unsafe fn DwmFlush() -> Result<()> {
    CATransaction::flush();
    Ok(())
}

pub unsafe fn InvalidateRect(_: Option<HWND>, _: Option<*const RECT>, _: bool) -> BOOL {
    STALE.set(true);
    BOOL(true)
}

/// Shows a picture of the whole panel.
pub fn show(image: &CGImage) {
    windows(|w| {
        if let Some(layer) = w.view.layer() {
            unsafe { layer.setContents(Some(image.as_ref())) };
        }
    });
}

/// Puts what's behind the panel there, or takes it away.
pub fn glaze(on: bool) {
    windows(|w| {
        if w.glass.isHidden() == on {
            w.glass.setHidden(!on);
            w.shade.setHidden(!on);
        }
    });
}

/// The notch is made of glass of this colour, or not of glass.
pub fn set_notch_back(back: Option<u32>) {
    NOTCH_BACK.set(back);
}

/// That colour, if the notch is at rest at this place.
pub fn notch_back(x: i32, y: i32, w: i32, h: i32) -> Option<u32> {
    NOTCH_BACK.get().filter(|_| NOTCH_RESTS.get() && NOTCH_AT.get() == to_apple(x, y, w, h))
}

/// Shows the notch at this place on the screen. Its window has some room to spare while it
/// moves, because a window and its picture don't change in the same moment.
/// If it can be seen through, `solid` is its shape.
pub fn show_notch(image: &CGImage, solid: Option<&CGImage>, x: i32, y: i32, w: i32, h: i32) {
    let at = to_apple(x, y, w, h);
    windows(|win| {
        let now = win.tab.frame();
        let inside = at.origin.x >= now.origin.x && at.origin.y >= now.origin.y && at.max().x <= now.max().x && at.max().y <= now.max().y;
        let still = NOTCH_AT.replace(at) == at;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if !inside {
            let more = if now.size.width < 1.0 { 0.0 } else { at.size.width.max(at.size.height).round() };
            win.tab.setFrame_display(whole(at, more), false);
        }
        place(win, at);
        unsafe { win.notch.setContents(Some(image.as_ref())) };
        if solid.is_none() != win.notch_glass.isHidden() {
            if let Some(solid) = solid {
                win.notch_glass.setFrame(win.notch.frame());
                win.notch_glass.setMaskImage(Some(&NSImage::initWithCGImage_size(NSImage::alloc(), solid, at.size)));
            }
            win.notch_glass.setHidden(solid.is_none());
        }
        CATransaction::commit();
        if !still {
            NOTCH_RESTS.set(false);
            let settle = RcBlock::new(|_: NonNull<NSTimer>| settle());
            ring_in(usize::MAX, 0.25, false, &settle);
        }
    });
}

/// `r` with `more` on every side, on whole points.
fn whole(r: NSRect, more: f64) -> NSRect {
    let (left, low) = ((r.origin.x - more).floor(), (r.origin.y - more).floor());
    NSRect::new(NSPoint::new(left, low), NSSize::new((r.max().x + more).ceil() - left, (r.max().y + more).ceil() - low))
}

fn place(win: &Windows, at: NSRect) {
    let from = win.tab.frame().origin;
    win.notch.setFrame(NSRect::new(NSPoint::new(at.origin.x - from.x, at.origin.y - from.y), at.size));
}

/// The notch has come to rest: its window is as large as it is again.
fn settle() {
    windows(|win| {
        let at = NOTCH_AT.get();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        win.tab.setFrame_display(whole(at, 0.0), false);
        place(win, at);
        CATransaction::commit();
    });
    NOTCH_RESTS.set(true);
    RING.get()(usize::MAX);
}

// ---- timers ----

fn ring_in(id: usize, seconds: f64, again: bool, block: &RcBlock<dyn Fn(NonNull<NSTimer>)>) {
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(seconds, again, block) };
    // (Also while a menu is open.)
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    if let Some(old) = TIMERS.with_borrow_mut(|t| t.insert(id, timer)) {
        old.invalidate();
    }
}

/// Calls the app with `id` again and again, every so many ms.
pub unsafe fn SetTimer(_: Option<HWND>, id: usize, ms: u32, _: Option<()>) -> usize {
    ring_in(id, ms as f64 / 1000.0, true, &RcBlock::new(move |_: NonNull<NSTimer>| RING.get()(id)));
    id
}

pub unsafe fn KillTimer(_: Option<HWND>, id: usize) -> Result<()> {
    if let Some(timer) = TIMERS.with_borrow_mut(|t| t.remove(&id)) {
        timer.invalidate();
    }
    Ok(())
}

// ---- mouse and keyboard ----

pub unsafe fn GetCursorPos(p: &mut POINT) -> Result<()> {
    let at = NSEvent::mouseLocation();
    let r = from_apple(NSRect::new(at, NSSize::new(0.0, 0.0)));
    *p = POINT { x: r.left, y: r.top };
    Ok(())
}

/// Below zero if this button of the mouse is held.
pub unsafe fn GetAsyncKeyState(button: i32) -> i16 {
    if NSEvent::pressedMouseButtons() & button as usize != 0 { -1 } else { 0 }
}

/// (A Mac does this by itself.)
pub unsafe fn SetCapture(_: HWND) {}

pub unsafe fn ReleaseCapture() -> Result<()> {
    Ok(())
}

/// The window with the keyboard. If it isn't one of the app's, it's a number for the app in front.
pub unsafe fn GetForegroundWindow() -> HWND {
    if windows(|w| w.panel.isKeyWindow()) == Some(true) {
        return PANEL;
    }
    NSWorkspace::sharedWorkspace().frontmostApplication().map_or(HWND::default(), |a| HWND::no(1000 + a.processIdentifier().max(0) as usize))
}

/// Gives the panel the keyboard. The app in front stays in front, so there's no need to give it
/// back: it goes with the panel.
pub unsafe fn SetForegroundWindow(hwnd: HWND) -> BOOL {
    if hwnd == PANEL {
        windows(|w| w.panel.makeKeyWindow());
    }
    BOOL(true)
}

pub unsafe fn IsWindow(hwnd: Option<HWND>) -> BOOL {
    BOOL(hwnd.is_some_and(|h| !h.is_invalid()))
}

pub unsafe fn SetFocus(hwnd: Option<HWND>) -> Result<()> {
    windows(|w| {
        if hwnd != Some(EDIT) {
            w.panel.makeFirstResponder(Some(&w.view));
        } else if w.edit.currentEditor().is_none() {
            w.panel.makeFirstResponder(Some(&w.edit));
        }
    });
    Ok(())
}

pub unsafe fn GetFocus() -> HWND {
    if windows(|w| w.edit.currentEditor().is_some()) == Some(true) { EDIT } else { PANEL }
}

// ---- keys that work in every app ----

/// A few things from Carbon, which still is Apple's way to have such keys.
pub mod carbon {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct KeyId {
        pub sign: u32,
        pub id: u32,
    }

    #[repr(C)]
    pub struct Kind {
        pub class: u32,
        pub kind: u32,
    }

    /// 'keyb', and a key that was pressed.
    pub const PRESSED: Kind = Kind { class: u32::from_be_bytes(*b"keyb"), kind: 5 };
    /// '----' and 'hkid', for asking which key it was.
    pub const OBJECT: u32 = u32::from_be_bytes(*b"----");
    pub const KEY_ID: u32 = u32::from_be_bytes(*b"hkid");

    pub type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        pub fn GetApplicationEventTarget() -> *mut c_void;
        pub fn InstallEventHandler(target: *mut c_void, handler: Handler, count: usize, kinds: *const Kind, data: *mut c_void, out: *mut *mut c_void) -> i32;
        pub fn GetEventParameter(event: *mut c_void, name: u32, kind: u32, got: *mut u32, size: usize, wrote: *mut usize, out: *mut c_void) -> i32;
        pub fn RegisterEventHotKey(key: u32, with: u32, id: KeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
        pub fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    }
}

thread_local! {
    static KEYS: RefCell<HashMap<i32, usize>> = RefCell::default();
}

pub unsafe fn RegisterHotKey(_: Option<HWND>, id: i32, with: HOT_KEY_MODIFIERS, key: u32) -> Result<()> {
    let mut made = null_mut();
    let about = carbon::KeyId { sign: u32::from_be_bytes(*b"tune"), id: id as u32 };
    unsafe {
        _ = UnregisterHotKey(None, id);
        if carbon::RegisterEventHotKey(key, with.0, about, carbon::GetApplicationEventTarget(), 0, &mut made) != 0 {
            bail!("another app has it");
        }
    }
    KEYS.with_borrow_mut(|k| k.insert(id, made as usize));
    Ok(())
}

pub unsafe fn UnregisterHotKey(_: Option<HWND>, id: i32) -> Result<()> {
    if let Some(key) = KEYS.with_borrow_mut(|k| k.remove(&id)) {
        unsafe { carbon::UnregisterEventHotKey(key as *mut c_void) };
    }
    Ok(())
}
