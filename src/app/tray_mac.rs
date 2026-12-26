//! The icon in the menu bar. A click brings the panel out or sends it back, and a right click
//! opens a menu with what's needed most.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSControlStateValueOn, NSEventMask, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::{NSString, ns_string};

use super::*;
use side::Helper;

// What the menu can do.
const SHOW_HIDE: usize = 1;
const PLAY: usize = 2;
const NEXT: usize = 3;
const PREVIOUS: usize = 4;
const QUIT: usize = 5;
/// The first of the notch's sizes, and of how much there is of it.
const SIZES: usize = 10;
const STYLES: usize = 20;
/// The first of the sleep timer's choices.
const NAPS: usize = 30;

thread_local! {
    static ICON: OnceCell<(Retained<NSStatusItem>, Retained<NSMenu>)> = const { OnceCell::new() };
}

pub(super) struct Tray {
    /// Its menu is open.
    pub menu: bool,
}

impl Tray {
    pub fn new() -> Tray {
        Tray { menu: false }
    }

    /// The song's name, when the mouse rests on it.
    pub fn say(&mut self, _: HWND, tip: String) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        ICON.with(|i| i.get().and_then(|i| i.0.button(mtm)).inspect(|b| b.setToolTip(Some(&NSString::from_str(&tip)))));
    }
}

/// Puts the icon there.
pub(super) fn show(mtm: MainThreadMarker, helper: &Helper) {
    let icon = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(b) = icon.button(mtm) {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("music.note"), Some(ns_string!("SideTune")));
        b.setImage(image.as_deref());
        b.setToolTip(Some(ns_string!("SideTune")));
        unsafe {
            b.setTarget(Some(helper));
            b.setAction(Some(sel!(clicked:)));
        }
        b.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
    }
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.setDelegate(Some(ProtocolObject::from_ref(helper)));
    ICON.with(|i| _ = i.set((icon, menu)));
}

/// Opens its menu, and waits until that's closed again.
pub(super) fn open_menu(mtm: MainThreadMarker) {
    let Some((icon, menu)) = ICON.with(|i| i.get().cloned()) else { return };
    // With a menu of its own, the icon would open that at every click.
    icon.setMenu(Some(&menu));
    if let Some(b) = icon.button(mtm) {
        unsafe { b.performClick(None) };
    }
    icon.setMenu(None);
}

pub(super) fn show_or_hide(hwnd: HWND) {
    if with(|a| a.open) == Some(true) {
        with(|a| a.conceal());
    } else {
        call(hwnd);
    }
}

/// The menu is about to open: fills it.
pub(super) fn fill(mtm: MainThreadMarker, menu: &NSMenu, helper: &Helper) {
    let Some((open, song, paused, size, style, nap)) = with(|a| (a.open, a.song().is_some(), a.paused, a.size, a.style, a.nap)) else { return };
    let add = |menu: &NSMenu, id: usize, text: &str, on: bool| {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(text));
        item.setTag(id as isize);
        if on {
            item.setState(NSControlStateValueOn);
        }
        unsafe {
            item.setTarget(Some(helper));
            item.setAction(Some(sel!(chosen:)));
        }
        menu.addItem(&item);
    };
    let line = || menu.addItem(&NSMenuItem::separatorItem(mtm));
    let more = |text: &str, first: usize, names: &[&str], now: Option<usize>| {
        let (item, sub) = (NSMenuItem::new(mtm), NSMenu::new(mtm));
        sub.setAutoenablesItems(false);
        names.iter().enumerate().for_each(|(i, name)| add(&sub, first + i, name, now == Some(i)));
        item.setTitle(&NSString::from_str(text));
        item.setSubmenu(Some(&sub));
        menu.addItem(&item);
    };
    menu.removeAllItems();
    add(menu, SHOW_HIDE, if open { "Hide SideTune" } else { "Open SideTune" }, false);
    line();
    if song {
        add(menu, PLAY, if paused { "Play" } else { "Pause" }, false);
        add(menu, NEXT, "Next Song", false);
        add(menu, PREVIOUS, "Previous Song", false);
        line();
    }
    more("Sleep Timer", NAPS, &options::NAPS.map(|n| n.0), Some(nap));
    more("Notch", STYLES, &["Full", "Little", "Off"], Some(style as usize));
    more("Notch Size", SIZES, &["Small", "Medium", "Large"], notch::SIZES.iter().position(|s| *s == size));
    line();
    add(menu, QUIT, "Quit SideTune", false);
}

pub(super) fn choose(hwnd: HWND, chosen: usize) {
    match chosen {
        SHOW_HIDE => show_or_hide(hwnd),
        PLAY => _ = with(|a| a.toggle()),
        NEXT => _ = with(|a| a.go(1, false)),
        PREVIOUS => _ = with(|a| a.go(-1, false)),
        QUIT => side::quit(hwnd),
        _ => {
            if let Some(i) = chosen.checked_sub(NAPS).filter(|i| *i < options::NAPS.len()) {
                with(|a| a.set_nap(i));
            } else if let Some(style) = chosen.checked_sub(STYLES).and_then(|i| Style::ALL.get(i)) {
                with(|a| a.set_style(*style));
            } else if let Some(size) = chosen.checked_sub(SIZES).and_then(|i| notch::SIZES.get(i)) {
                with(|a| a.resize(*size));
            }
        }
    }
}
