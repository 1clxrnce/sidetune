//! What only a Mac has: the windows themselves, what happens in them, and starting at login.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{NonNull, null_mut};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_core_graphics::CGColor;
use objc2_foundation::*;
use objc2_quartz_core::{CADisplayLink, CALayer, kCACornerCurveContinuous};

use super::*;
use crate::mac::{self, EDIT, PANEL, TAB, carbon};

// How a Mac calls things.
pub(super) const KEYS_WITH: &str = "⌃⌥";
pub(super) const AUTOSTART: &str = "Open at login";
pub(super) const ICON_IS: &str = "Open it with the icon in the menu bar";

/// How far the search box's text begins inside of it, in points.
const INSET: f64 = 2.0;
/// The timer for the frames of whatever moves. (`mac` has the last number.)
const FRAMES: usize = usize::MAX - 1;

/// Does something with the app from outside, and shows what has come of it.
fn enter<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let r = with(f);
    show();
    r
}

/// Paints the panel if something in it has changed, and keeps going what moves.
fn show() {
    let Some((on, busy, typing)) = with(|a| (a.panel_on, a.busy(), a.typing_place())) else { return };
    if TYPING_AT.replace(typing) != typing {
        unsafe { _ = SetWindowPos(EDIT, None, typing.x, typing.y, typing.w, typing.h, SWP_NOACTIVATE | SWP_NOZORDER) };
    }
    // A trackpad tells of more movements than the screen can show. So what changed is painted at
    // once if nothing was for a moment, and otherwise with the screen's next frame.
    let due = IN_FRAME.get() || PAINTED.get().is_none_or(|p| p.elapsed() > Duration::from_millis(14));
    let mut waits = false;
    if on && mac::stale(false) {
        if due {
            PAINTED.set(Some(Instant::now()));
            with(|a| {
                paint_now(a);
                a.fetch_covers();
            });
        } else {
            mac::stale(true);
            waits = true;
        }
    }
    // The frames go on for a moment: a finger rarely moves only once.
    let was = MOVING.get();
    if busy || waits {
        IDLE.set(0);
    } else if IN_FRAME.get() {
        IDLE.set(IDLE.get() + 1);
    }
    let busy = busy || waits || was && IDLE.get() < 12;
    MOVING.set(busy);
    unsafe {
        if busy && !was {
            // As often as the screen shows something new. The timer goes on if that ever stops,
            // such as when the screen is unplugged.
            let link = link();
            SetTimer(None, FRAMES, if link.is_some() { 100 } else { 16 }, None);
            LINK.set(link);
        } else if was && !busy {
            _ = KillTimer(None, FRAMES);
            if let Some(link) = LINK.take() {
                link.invalidate();
            }
        }
    }
}

/// Calls the helper before every frame of the screen that the notch is on. (Since macOS 14.)
fn link() -> Option<Retained<CADisplayLink>> {
    let mtm = MainThreadMarker::new()?;
    let screen = mac::windows(|w| w.tab.screen().or_else(|| w.panel.screen())).flatten().or_else(|| NSScreen::mainScreen(mtm))?;
    if !screen.respondsToSelector(sel!(displayLinkWithTarget:selector:)) {
        return None;
    }
    HELPER.with(|h| {
        let helper: &AnyObject = h.get()?.as_ref();
        // SAFETY: the helper has this method, and it takes the link.
        unsafe {
            let link = screen.displayLinkWithTarget_selector(helper, sel!(frame:));
            // (Also while a menu is open.)
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
            Some(link)
        }
    })
}

thread_local! {
    /// The search box's colour.
    static FIELD: Cell<u32> = const { Cell::new(0) };
    /// Where the search box is on the panel.
    static TYPING_AT: Cell<Rc> = const { Cell::new(Rc { x: 0, y: 0, w: 0, h: 0 }) };
    /// The frames are being asked for, and how many had nothing to do since the last that did.
    static MOVING: Cell<bool> = const { Cell::new(false) };
    static IDLE: Cell<u32> = const { Cell::new(0) };
    /// This is one of them.
    static IN_FRAME: Cell<bool> = const { Cell::new(false) };
    /// When the panel was painted last.
    static PAINTED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// What's left of a movement on the trackpad that was smaller than a pixel.
    static SLIPPED: Cell<f32> = const { Cell::new(0.0) };
    static LINK: Cell<Option<Retained<CADisplayLink>>> = const { Cell::new(None) };
    static HELPER: OnceCell<Retained<Helper>> = const { OnceCell::new() };
}

fn ring(id: usize) {
    IN_FRAME.set(id == FRAMES);
    rang(id);
    IN_FRAME.set(false);
}

fn rang(id: usize) {
    enter(|a| match id {
        FRAMES => a.step(),
        // The notch's window has become smaller, perhaps without the mouse.
        usize::MAX => {
            let p = a.mouse();
            if a.hovering && !a.notch_zone().has(p.x, p.y) {
                a.off_tab();
            }
            // Now it can be seen through, if it's glass.
            if a.glass_notch {
                a.nudge();
            }
        }
        _ => a.timer(id),
    });
}

/// Runs `f` on the main thread, once it's done with what it does now.
fn later(f: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(f);
}

/// Hands an event to the window from any thread.
pub(super) fn post(_: isize, e: Event) {
    later(move || {
        enter(|a| {
            a.event(e);
            a.nudge();
        });
    });
}

pub(super) fn spawn_com(f: impl FnOnce() + Send + 'static) {
    spawn(f);
}

pub(super) fn settings_path() -> Option<PathBuf> {
    // (Not beside the app: whatever is in there is signed.)
    let file = library::file()?.with_file_name("settings.ini");
    std::fs::create_dir_all(file.parent()?).ok()?;
    Some(file)
}

// ---- what the app asks of its windows ----

fn color(c: u32) -> Retained<NSColor> {
    let [r, g, b] = draw::rgb(c).map(|v| v as f64 / 255.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

pub(super) fn dress(_: HWND, _: HWND, look: &Look) {
    mac::windows(|w| {
        if let Some(layer) = w.view.layer() {
            let edge: Retained<NSColor> = color(look.edge);
            layer.setBorderColor(Some::<&CGColor>(&edge.CGColor()));
        }
    });
    FIELD.set(look.field);
    hint();
}

/// What an empty search box says.
fn hint() {
    mac::windows(|w| {
        let s = NSMutableAttributedString::from_nsstring(&NSString::from_str(HINT.get()));
        let all = NSRange::new(0, s.length());
        unsafe {
            s.addAttribute_value_range(NSForegroundColorAttributeName, &color(draw::hint(FIELD.get())), all);
            s.addAttribute_value_range(NSFontAttributeName, &font(), all);
        }
        w.edit.setPlaceholderAttributedString(Some(&s));
    });
}

fn font() -> Retained<NSFont> {
    NSFont::systemFontOfSize(13.0)
}

/// What's in the search box.
pub(super) fn text(_: HWND) -> String {
    mac::windows(|w| w.edit.stringValue().to_string()).unwrap_or_default().chars().take(200).collect()
}

pub(super) fn has_text(_: HWND) -> bool {
    mac::windows(|w| w.edit.stringValue().length() > 0) == Some(true)
}

/// Puts text in the search box, chosen so that typing replaces it.
pub(super) fn write(edit: HWND, text: &str) {
    mac::windows(|w| w.edit.setStringValue(&NSString::from_str(text)));
    choose_all(edit);
    // (The box may be for something else now.)
    hint();
}

pub(super) fn choose_all(_: HWND) {
    mac::windows(|w| {
        if let Some(e) = w.edit.currentEditor() {
            unsafe { e.selectAll(None) };
        }
    });
}

/// Where the text in the search box begins, seen from its corner.
pub(super) fn text_corner(_: HWND) -> (i32, i32) {
    ((INSET * mac::density()) as i32, 0)
}

pub(super) fn name(_: HWND, name: &str) {
    mac::windows(|w| w.panel.setTitle(&NSString::from_str(name)));
}

/// (A Mac always tells.)
pub(super) fn tell_when_left(_: HWND) {}

pub(super) fn paint_now(app: &App) {
    let (w, h) = (app.px(WIDTH), app.px(HEIGHT));
    let Ok(mut c) = Canvas::on_screen(w, h) else { return };
    app.paint_on(&mut c, false);
    let glass = app.glass.is_some() && app.look.back.len() == (w * h) as usize;
    if glass {
        // Most of the colour comes from the song's cover, or the theme. (With more than this, small
        // text is hard to read in front of a white window.)
        let song = app.theme.is_some() || app.song().is_some() && app.art.is_some();
        let much = if song { [0.42, 0.32, 0.22] } else { [0.62, 0.5, 0.36] }[app.strength as usize];
        // (The cover itself is no glass, not even where it's dark.)
        // (One that fills the top becomes glass where the background covers it.)
        // (More than one thread does this, so they get the pixels and not the app.)
        let (back, row) = (&app.look.back, w as usize);
        let filled = if app.on_song() && app.large_art && !app.wants_words && app.art().is_some() { (app.art_place().y + app.art_place().h).min(h) } else { 0 };
        for y in 0..filled {
            let much = much * App::cover_veil(y as f32 * 96.0 / app.dpi as f32);
            let first = y as usize * row;
            draw::see_through(&mut c.pixels()[first..first + row], |i| Some(back[first + i]), much, mac::DARK);
        }
        let first = filled as usize * row;
        let cover = (app.on_song() && !app.large_art && !app.wants_words).then(|| (app.art_place(), draw::rounded(app.art_place(), app.px(14) as f32)));
        let solid = |i: usize| cover.as_ref().is_some_and(|(r, out)| {
            let (x, y) = (i as i32 % w, i as i32 / w);
            r.has(x, y) && out(x - r.x, y - r.y) < 0.0
        });
        draw::see_through(&mut c.pixels()[first..], |i| (!solid(first + i)).then(|| back[first + i]), much, mac::DARK);
    }
    mac::glaze(glass);
    c.show(glass);
}

pub(super) fn notch_glass(color: Option<u32>) {
    mac::set_notch_back(color);
}

/// Where a screen begins at the top, which is above the menu bar, and the camera that's in it there.
pub(super) fn crown(monitor: HMONITOR, work: RECT) -> (i32, Option<Rc>) {
    mac::crown(monitor).unwrap_or((work.top, None))
}

pub(super) fn full_screen(monitor: HMONITOR) -> bool {
    mac::covered(monitor)
}

/// Opens a page in the browser.
pub(super) fn browse(link: &str) {
    _ = std::process::Command::new("/usr/bin/open").arg(link).spawn();
}

/// Ends the app, once it's done with what it does now.
pub(super) fn quit(_: HWND) {
    later(|| {
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    });
}

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Gives the Mac back the memory that isn't needed right now.
pub(super) fn give_back() {
    unsafe { malloc_zone_pressure_relief(null_mut(), 0) };
}

/// Apple draws shadows under windows.
pub(super) fn shadows() -> bool {
    true
}

/// Lets the user choose a file, while everything else goes on. None if they'd rather not.
pub(super) fn choose_file(save: bool, then: impl FnOnce(Option<PathBuf>) + Send + 'static) {
    later(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let panel: Retained<NSSavePanel> = if save { NSSavePanel::savePanel(mtm) } else { NSOpenPanel::openPanel(mtm).into_super() };
        panel.setMessage(Some(&NSString::from_str(if save { "Save your playlists and liked songs" } else { "Add playlists from a file" })));
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_slice(&[ns_string!("json")])));
        if save {
            panel.setNameFieldStringValue(ns_string!("SideTune playlists.json"));
        }
        panel.setLevel(NSModalPanelWindowLevel);
        let then = Cell::new(Some(then));
        let chosen = panel.clone();
        let done = RcBlock::new(move |answer: NSModalResponse| {
            let file = (answer == NSModalResponseOK).then(|| chosen.URL()?.path()).flatten();
            let file = file.map(|p| PathBuf::from(p.to_string()));
            if let Some(then) = then.take() {
                // (Reading and writing it may take a while.)
                spawn(move || then(file));
            }
        });
        // It's the only thing that needs the app to be in front. (The newer way to ask for that
        // isn't there before macOS 14.)
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        panel.beginWithCompletionHandler(&done);
    });
}

// ---- opening at login ----

fn login_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/LaunchAgents/io.github.1clxrnce.sidetune.plist"))
}

pub(super) fn starts_with_windows() -> bool {
    login_file().is_some_and(|f| f.exists())
}

pub(super) fn set_starts_with_windows(on: bool) {
    let Some(file) = login_file() else { return };
    if !on {
        _ = std::fs::remove_file(file);
    } else if let Ok(exe) = std::env::current_exe() {
        let exe = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>io.github.1clxrnce.sidetune</string>\n<key>ProgramArguments</key><array><string>{exe}</string><string>{QUIET}</string></array>\n<key>RunAtLoad</key><true/>\n<key>ProcessType</key><string>Interactive</string>\n</dict></plist>\n"
        );
        _ = file.parent().map(std::fs::create_dir_all);
        _ = std::fs::write(file, text);
    }
}

// ---- the windows ----

struct Kind {
    /// It's the notch rather than the panel.
    tab: bool,
}

define_class!(
    /// A window that can have the keyboard while another app is in front.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Kind]
    struct Sheet;

    impl Sheet {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            !self.ivars().tab
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }

        /// Apple would push it below the menu bar, and away from the edges.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain(&self, r: NSRect, _: Option<&NSScreen>) -> NSRect {
            r
        }
    }
);

struct Drag {
    /// Where the mouse went down, and where the panel was, on the screen.
    mouse: POINT,
    panel: (i32, i32),
    /// It has moved far enough to mean it.
    moving: bool,
}

struct Ground {
    tab: bool,
    drag: RefCell<Option<Drag>>,
}

define_class!(
    /// What's in the windows: a picture, and the mouse on it.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ground]
    struct Face;

    impl Face {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn first_responder(&self) -> bool {
            !self.ivars().tab
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.down(e);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _: &NSEvent) {
            self.dragged();
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            if let Some(d) = self.ivars().drag.take() {
                if d.moving {
                    enter(|a| a.moved());
                }
            } else {
                on_panel(|a, x, y| a.mouse_up(x, y));
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, _: &NSEvent) {}

        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, _: &NSEvent) {
            if self.at_notch() {
                enter(|a| {
                    a.freshen();
                    a.show_options(true);
                    a.reveal();
                });
            } else {
                on_panel(|a, x, y| if a.hit(x, y) == Hit::Nothing { a.show_options(!a.on_options()) } else { a.right_click(x, y) });
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, _: &NSEvent) {
            self.moved();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _: &NSEvent) {
            self.moved();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            if self.ivars().tab {
                enter(|a| a.off_tab());
            } else {
                enter(unhover);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll(&self, e: &NSEvent) {
            let (by, fine) = (e.scrollingDeltaY() as f32, e.hasPreciseScrollingDeltas());
            // Letting go of a trackpad rolls a list on, but not the volume.
            let rolls = e.momentumPhase() != NSEventPhase::None;
            if by != 0.0 {
                on_panel(|a, x, y| {
                    if fine && a.pushed(x, y, by) {
                        return;
                    }
                    if !rolls || !a.on_song() {
                        a.wheel(x, y, if fine { by / (2 * ROW) as f32 } else { by });
                    }
                });
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let key = VIRTUAL_KEY(e.keyCode());
            // (Enter on the number pad too.)
            let key = if key.0 == 76 { VK_RETURN } else { key };
            if [VK_RETURN, VK_ESCAPE, VK_DOWN, VK_UP, VK_SPACE].contains(&key) {
                enter(|a| a.key(key.0, false));
            }
        }
    }
);

/// Runs `f` with where the mouse is on the panel.
fn on_panel<R>(f: impl FnOnce(&mut App, i32, i32) -> R) -> Option<R> {
    enter(|a| {
        let p = a.mouse();
        let (x, y) = (p.x - a.xy.0, p.y - a.xy.1);
        f(a, x, y)
    })
}

impl App {
    /// Two fingers have moved this far on the trackpad: the list goes along with them, without
    /// the softness that the steps of a wheel need. False if there's no list there.
    fn pushed(&mut self, x: i32, y: i32, by: f32) -> bool {
        if self.on_song() || self.on_options() || !self.list_area().has(x, y) {
            return false;
        }
        self.menu = None;
        let to = self.scroll_to + SLIPPED.get() - by * mac::density() as f32;
        SLIPPED.set(to - to.round());
        self.roll(to, true);
        true
    }
}

/// The mouse isn't on anything any more.
fn unhover(a: &mut App) {
    if a.hover != Hit::Nothing && a.drag.is_none() {
        a.hover = Hit::Nothing;
        a.redraw();
    }
}

impl Face {
    fn new(mtm: MainThreadMarker, tab: bool, all: NSRect) -> Retained<Face> {
        let v = Self::alloc(mtm).set_ivars(Ground { tab, drag: RefCell::default() });
        let v: Retained<Face> = unsafe { msg_send![super(v), initWithFrame: all] };
        v.setWantsLayer(true);
        v.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never);
        let how = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), all, how, Some(&v), None) };
        v.addTrackingArea(&area);
        v
    }

    /// The mouse is on the notch. (While that grows, the mouse is already on the panel behind it.)
    fn at_notch(&self) -> bool {
        self.ivars().tab && with(|a| a.open) != Some(true)
    }

    fn down(&self, e: &NSEvent) {
        if self.at_notch() {
            enter(|a| a.reveal());
            return;
        }
        // The second half of a double-click.
        let second = e.clickCount() % 2 == 0;
        let hit = on_panel(|a, x, y| {
            let hit = a.hit(x, y);
            (hit, a.types(hit))
        });
        let Some((hit, types)) = hit else { return };
        if types {
            // Only typing needs the keyboard; the buttons leave it where it is.
            unsafe { SetForegroundWindow(PANEL) };
        }
        if hit == Hit::Nothing {
            // Anywhere without a control moves the panel.
            let drag = with(|a| Drag { mouse: a.mouse(), panel: a.xy, moving: false });
            self.ivars().drag.replace(drag);
            return;
        }
        on_panel(|a, x, y| {
            if !(second && std::mem::take(&mut a.once)) {
                a.mouse_down(x, y);
            }
        });
    }

    fn dragged(&self) {
        let mut drag = self.ivars().drag.borrow_mut();
        let Some(d) = &mut *drag else {
            drop(drag);
            return self.moved();
        };
        enter(|a| {
            let p = a.mouse();
            let (x, y) = (p.x - d.mouse.x, p.y - d.mouse.y);
            if !d.moving {
                if x.abs().max(y.abs()) < a.px(4) {
                    return;
                }
                d.moving = true;
                a.begin_move();
            }
            a.xy = (d.panel.0 + x, d.panel.1 + y);
            unsafe { _ = SetWindowPos(a.hwnd, None, a.xy.0, a.xy.1, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER) };
        });
    }

    fn moved(&self) {
        if self.at_notch() {
            enter(|a| {
                a.mouse();
                a.near_tab();
            });
            return;
        }
        on_panel(|a, x, y| {
            if a.hit(x, y) == Hit::Nothing && a.drag.is_none() && a.lift.is_none() {
                a.caught();
                unhover(a);
            } else {
                a.mouse_move(x, y);
            }
        });
    }
}

define_class!(
    /// The search box.
    #[unsafe(super(NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Field;

    impl Field {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            unsafe { SetForegroundWindow(PANEL) };
            enter(|a| a.open_list());
            _ = unsafe { SetFocus(Some(EDIT)) };
            unsafe { msg_send![super(self), mouseDown: e] }
        }
    }
);

define_class!(
    /// Hears from Apple's own things: the search box, the menus, and the app.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    pub(super) struct Helper;

    impl Helper {
        #[unsafe(method(frame:))]
        fn frame(&self, _: &CADisplayLink) {
            // (One may still come after the last.)
            if MOVING.get() {
                ring(FRAMES);
            }
        }
    }

    unsafe impl NSObjectProtocol for Helper {}

    unsafe impl NSControlTextEditingDelegate for Helper {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, _: &NSNotification) {
            enter(|a| a.wrote());
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn command(&self, _: &NSControl, _: &NSTextView, what: Sel) -> bool {
            let keys = [(sel!(insertNewline:), VK_RETURN), (sel!(cancelOperation:), VK_ESCAPE), (sel!(moveDown:), VK_DOWN), (sel!(moveUp:), VK_UP)];
            let key = keys.into_iter().find(|k| k.0 == what).map(|k| k.1);
            if let Some(key) = key {
                later(move || _ = enter(|a| a.key(key.0, true)));
            }
            key.is_some()
        }
    }

    unsafe impl NSTextFieldDelegate for Helper {}

    unsafe impl NSMenuDelegate for Helper {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_opens(&self, menu: &NSMenu) {
            tray::fill(self.mtm(), menu, self);
        }

        #[unsafe(method(menuWillOpen:))]
        fn menu_open(&self, _: &NSMenu) {
            with(|a| a.tray.menu = true);
        }

        #[unsafe(method(menuDidClose:))]
        fn menu_closed(&self, _: &NSMenu) {
            with(|a| a.tray.menu = false);
        }
    }

    unsafe impl NSApplicationDelegate for Helper {
        /// Opened again, while it's running already.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, _: bool) -> bool {
            call(PANEL);
            show();
            false
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn ends(&self, _: &NSNotification) {
            with(|a| {
                a.save();
                a.remember(true);
                a.library.finish();
                a.silence();
            });
            // Here rather than when the thread ends: the sound system needs the thread alive.
            APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.take()));
            crate::update::closed();
        }

        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screens(&self, _: &NSNotification) {
            let other = mac::measure();
            enter(|a| if other { a.rescale(dpi(), None) } else { a.fit() });
        }
    }

    impl Helper {
        /// Something in the menu was chosen.
        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &NSMenuItem) {
            tray::choose(PANEL, item.tag().max(0) as usize);
            show();
        }

        /// The icon in the menu bar was clicked.
        #[unsafe(method(clicked:))]
        fn clicked(&self, _: Option<&AnyObject>) {
            let e = NSApplication::sharedApplication(self.mtm()).currentEvent();
            if e.is_some_and(|e| e.r#type() == NSEventType::RightMouseUp || e.modifierFlags().contains(NSEventModifierFlags::Control)) {
                tray::open_menu(self.mtm());
            } else {
                tray::show_or_hide(PANEL);
                show();
            }
        }
    }
);

fn dpi() -> i32 {
    (96.0 * mac::density()).round() as i32
}

/// What's behind a window, blurred by the Mac.
fn blur(mtm: MainThreadMarker, all: NSRect) -> Retained<NSVisualEffectView> {
    let v = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), all);
    v.setMaterial(NSVisualEffectMaterial::HUDWindow);
    v.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    v.setState(NSVisualEffectState::Active);
    v.setHidden(true);
    v
}

/// The shape of the panel, for that.
fn shape() -> Retained<NSImage> {
    // (Apple's own corners are a bit less round than these.)
    let round = edge::CORNER as f64 + 1.0;
    let size = NSSize::new(2.0 * round + 1.0, 2.0 * round + 1.0);
    let draw = RcBlock::new(move |all: NSRect| {
        NSColor::blackColor().set();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(all, round, round).fill();
        true.into()
    });
    let i = NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw);
    i.setCapInsets(NSEdgeInsets { top: round, left: round, bottom: round, right: round });
    i.setResizingMode(NSImageResizingMode::Stretch);
    i
}

fn sheet(mtm: MainThreadMarker, tab: bool, views: &[&NSView]) -> Retained<Sheet> {
    let view = NSView::initWithFrame(NSView::alloc(mtm), views[0].frame());
    view.setWantsLayer(true);
    for v in views {
        v.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        view.addSubview(v);
    }
    let w = Sheet::alloc(mtm).set_ivars(Kind { tab });
    let how = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
    let w: Retained<Sheet> = unsafe { msg_send![super(w), initWithContentRect: view.frame(), styleMask: how, backing: NSBackingStoreType::Buffered, defer: false] };
    w.setBecomesKeyOnlyIfNeeded(true);
    w.setHidesOnDeactivate(false);
    // (The notch lies on the menu bar.)
    w.setLevel(if tab { NSStatusWindowLevel } else { NSFloatingWindowLevel });
    w.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle);
    w.setAnimationBehavior(NSWindowAnimationBehavior::None);
    w.setOpaque(false);
    w.setBackgroundColor(Some(&NSColor::clearColor()));
    w.setHasShadow(!tab);
    unsafe { w.setReleasedWhenClosed(false) };
    w.setContentView(Some(&view));
    w
}

fn make(mtm: MainThreadMarker, helper: &Helper) -> mac::Windows {
    let all = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH as f64, HEIGHT as f64));
    let (view, tab_view) = (Face::new(mtm, false, all), Face::new(mtm, true, NSRect::new(all.origin, NSSize::new(0.0, 0.0))));
    let (glass, notch_glass, dark) = (blur(mtm, all), blur(mtm, tab_view.frame()), NSView::initWithFrame(NSView::alloc(mtm), all));
    glass.setMaskImage(Some(&shape()));
    let shade = CALayer::new();
    shade.setFrame(all);
    shade.setCornerRadius(edge::CORNER as f64);
    shade.setCornerCurve(unsafe { kCACornerCurveContinuous });
    shade.setBackgroundColor(Some(&color(mac::DARK).CGColor()));
    shade.setHidden(true);
    dark.setWantsLayer(true);
    if let Some(layer) = dark.layer() {
        layer.addSublayer(&shade);
    }
    let (panel, tab) = (sheet(mtm, false, &[&glass, &dark, &view]), sheet(mtm, true, &[&tab_view]));
    // (It only is as large as the notch, and not as its window.)
    if let Some(ground) = tab.contentView() {
        ground.addSubview_positioned_relativeTo(&notch_glass, NSWindowOrderingMode::Below, Some(&tab_view));
    }
    let notch = CALayer::new();
    if let Some(layer) = tab_view.layer() {
        layer.addSublayer(&notch);
    }
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(edge::CORNER as f64);
        layer.setCornerCurve(unsafe { kCACornerCurveContinuous });
        layer.setMasksToBounds(true);
        layer.setBorderWidth(1.0 / mac::density());
    }
    let edit: Retained<Field> = unsafe { msg_send![Field::alloc(mtm), initWithFrame: all] };
    edit.setBezeled(false);
    edit.setBordered(false);
    edit.setDrawsBackground(false);
    edit.setFocusRingType(NSFocusRingType::None);
    edit.setFont(Some(&font()));
    edit.setTextColor(Some(&color(TEXT)));
    edit.setUsesSingleLineMode(true);
    if let Some(cell) = edit.cell() {
        cell.setScrollable(true);
        cell.setWraps(false);
    }
    unsafe { edit.setDelegate(Some(ProtocolObject::from_ref(helper))) };
    view.addSubview(&edit);
    panel.setInitialFirstResponder(Some(&view));
    panel.makeFirstResponder(Some(&view));
    mac::Windows { panel: panel.into_super(), view: view.into_super(), glass, shade, tab: tab.into_super(), notch, notch_glass, edit: edit.into_super() }
}

/// The app's menu can't be seen, but the search box needs it for ⌘C, ⌘V and the like.
fn menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let (all, item, edit) = (NSMenu::new(mtm), NSMenuItem::new(mtm), NSMenu::new(mtm));
    let keys = [("Undo", sel!(undo:), "z"), ("Cut", sel!(cut:), "x"), ("Copy", sel!(copy:), "c"), ("Paste", sel!(paste:), "v"), ("Select All", sel!(selectAll:), "a"), ("Quit SideTune", sel!(terminate:), "q")];
    for (name, does, key) in keys {
        let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(name), Some(does), &NSString::from_str(key)) };
        edit.addItem(&i);
    }
    item.setSubmenu(Some(&edit));
    all.addItem(&item);
    all
}

/// One of the keys that work in every app.
extern "C" fn hot_key(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut key = carbon::KeyId::default();
    unsafe { carbon::GetEventParameter(event, carbon::OBJECT, carbon::KEY_ID, null_mut(), size_of::<carbon::KeyId>(), null_mut(), (&raw mut key).cast()) };
    if key.id as i32 == SHORTCUT {
        shortcut(PANEL);
        show();
    } else {
        enter(|a| a.far_key(key.id as i32));
    }
    0
}

/// Hears about the display going off and on again, and about apps that fill the screen.
fn follow_display() {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    for name in unsafe { [NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification] } {
        let block = RcBlock::new(|_: NonNull<NSNotification>| _ = enter(|a| a.check_fullscreen()));
        std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) });
    }
    for (name, awake) in unsafe { [(NSWorkspaceScreensDidSleepNotification, false), (NSWorkspaceScreensDidWakeNotification, true)] } {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            enter(|a| {
                a.awake = awake;
                if a.open && awake {
                    a.look_behind(glass::Why::Watch);
                }
                a.nudge();
            });
        });
        // (For as long as the app runs.)
        std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) });
    }
}

pub fn run() -> Result<()> {
    let quiet = std::env::args().any(|a| a == QUIET);
    let mtm = MainThreadMarker::new().expect("the first thread is the main one");
    let app = NSApplication::sharedApplication(mtm);
    // No icon in the Dock, and nothing in the menu bar but the one icon.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
    if starts_with_windows() {
        // The app may have been moved since that was turned on.
        set_starts_with_windows(true);
    }
    let helper: Retained<Helper> = unsafe { msg_send![Helper::alloc(mtm), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*helper)));
    app.setMainMenu(Some(&menu(mtm)));
    mac::measure();
    mac::have(make(mtm, &helper), ring);

    let saved = saved_settings();
    let how = if saved.is_empty() { MONITOR_DEFAULTTOPRIMARY } else { MONITOR_DEFAULTTONEAREST };
    let monitor = unsafe { MonitorFromPoint(saved_spot(&saved), how) };
    tray::show(mtm, &helper);
    unsafe {
        carbon::InstallEventHandler(carbon::GetApplicationEventTarget(), hot_key, 1, &carbon::PRESSED, null_mut(), null_mut());
    }
    begin(Windows { hwnd: PANEL, edit: EDIT, tab: TAB, monitor, dpi: dpi(), rounded: true }, &saved, quiet);
    unsafe { SetTimer(Some(PANEL), FULLSCREEN, 1000, None) };
    follow_display();
    if !quiet {
        focus_search(PANEL);
    }
    show();
    HELPER.with(|h| _ = h.set(helper));
    app.run();
    Ok(())
}
