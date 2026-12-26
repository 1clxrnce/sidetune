//! The icon beside the clock: a click brings the panel out or sends it back, and its menu has
//! what's needed most.

use super::*;
use crate::draw::wide;
use side::{TRAY, xy};

use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::LoadIconWithScaleDown;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::core::{BOOL, PCSTR, PCWSTR, w};

/// The icon's number in the app's resources. (The first is the app's own.)
const ICON: PCWSTR = PCWSTR(1 as _);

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

pub(super) struct Tray {
    /// It's there. (When the PC starts, Windows may not be ready for it at once.)
    on: bool,
    icon: HICON,
    /// What it says when the mouse is on it.
    tip: String,
    clicked: Option<Instant>,
    /// Its menu is open.
    pub menu: bool,
}

impl Tray {
    pub fn new() -> Tray {
        Tray { on: false, icon: HICON::default(), tip: "SideTune".into(), clicked: None, menu: false }
    }

    fn data(&self, hwnd: HWND) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        fill(&mut d.szTip, &self.tip);
        d
    }

    /// Shows the icon, also after Windows has forgotten it or wants another size.
    pub fn show(&mut self, hwnd: HWND) {
        unsafe {
            let Ok(bar) = FindWindowW(w!("Shell_TrayWnd"), None) else {
                self.on = false;
                return;
            };
            let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(bar));
            let app = GetModuleHandleW(None).ok().map(|m| m.into());
            if let Ok(icon) = LoadIconWithScaleDown(app, ICON, size, size) {
                _ = DestroyIcon(std::mem::replace(&mut self.icon, icon));
            }
            let d = self.data(hwnd);
            self.on = Shell_NotifyIconW(NIM_ADD, &d).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &d).as_bool();
            if self.on {
                _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
    }

    /// Tries again if that didn't work.
    pub fn retry(&mut self, hwnd: HWND) {
        if !self.on {
            self.show(hwnd);
        }
    }

    pub fn say(&mut self, hwnd: HWND, tip: String) {
        self.tip = tip;
        if self.on {
            let d = NOTIFYICONDATAW { uFlags: NIF_TIP | NIF_SHOWTIP, ..self.data(hwnd) };
            // (If Windows doesn't know it any more, `retry` puts it back.)
            self.on = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool();
        }
    }

    pub fn remove(&mut self, hwnd: HWND) {
        unsafe {
            if self.on {
                _ = Shell_NotifyIconW(NIM_DELETE, &self.data(hwnd));
            }
            _ = DestroyIcon(std::mem::take(&mut self.icon));
        }
    }
}

/// As much of a text as there's room for, with a zero after it.
fn fill(room: &mut [u16], text: &str) {
    let mut n = 0;
    for c in text.chars() {
        if n + c.len_utf16() >= room.len() {
            break;
        }
        n += c.encode_utf16(&mut room[n..]).len();
    }
    room[n] = 0;
}

/// Something was done to the icon. Not from inside `with`, because the menu runs until it's
/// closed.
pub(super) fn used(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    const KEY: u32 = NIN_SELECT | NINF_KEY;
    match lp.0 as u32 & 0xffff {
        NIN_SELECT | KEY => {
            // A double-click counts once, and so does Enter, which Windows tells twice.
            let twice = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
            if with(|a| a.tray.clicked.replace(Instant::now()).is_some_and(|t| t.elapsed() < twice)) == Some(false) {
                show_or_hide(hwnd);
            }
        }
        WM_CONTEXTMENU => {
            let at = xy(LPARAM(wp.0 as isize));
            let chosen = open_menu(hwnd, at);
            choose(hwnd, chosen);
        }
        _ => {}
    }
}

fn show_or_hide(hwnd: HWND) {
    if with(|a| a.open) == Some(true) {
        with(|a| a.conceal());
    } else {
        call(hwnd);
        // The taskbar was in front just now, but it's no place to go back to.
        with(|a| a.before = last_window());
    }
}

fn open_menu(hwnd: HWND, (x, y): (i32, i32)) -> usize {
    let Some((false, open, song, paused, size, style, nap)) = with(|a| (a.tray.menu, a.open, a.song().is_some(), a.paused, a.size, a.style, a.nap)) else { return 0 };
    unsafe {
        let (Ok(menu), Ok(sizes), Ok(styles), Ok(naps)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return 0 };
        let add = |menu, id, text: &str| _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(wide(text).as_ptr()));
        let line = || _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        add(menu, SHOW_HIDE, if open { "Hide SideTune" } else { "Open SideTune" });
        _ = SetMenuDefaultItem(menu, SHOW_HIDE as u32, 0);
        line();
        if song {
            add(menu, PLAY, if paused { "Play" } else { "Pause" });
            add(menu, NEXT, "Next song");
            add(menu, PREVIOUS, "Previous song");
            line();
        }
        for (i, (name, _)) in options::NAPS.into_iter().enumerate() {
            add(naps, NAPS + i, name);
        }
        _ = CheckMenuRadioItem(naps, NAPS as u32, (NAPS + options::NAPS.len() - 1) as u32, (NAPS + nap) as u32, MF_BYCOMMAND.0);
        _ = AppendMenuW(menu, MF_POPUP, naps.0 as usize, w!("Sleep timer"));
        for (i, name) in ["Full", "Little", "Off"].into_iter().enumerate() {
            add(styles, STYLES + i, name);
        }
        _ = CheckMenuRadioItem(styles, STYLES as u32, STYLES as u32 + 2, (STYLES + style as usize) as u32, MF_BYCOMMAND.0);
        _ = AppendMenuW(menu, MF_POPUP, styles.0 as usize, w!("Notch"));
        for (i, name) in ["Small", "Medium", "Large"].into_iter().enumerate() {
            add(sizes, SIZES + i, name);
        }
        if let Some(i) = notch::SIZES.iter().position(|s| *s == size) {
            _ = CheckMenuRadioItem(sizes, SIZES as u32, SIZES as u32 + 2, (SIZES + i) as u32, MF_BYCOMMAND.0);
        }
        _ = AppendMenuW(menu, MF_POPUP, sizes.0 as usize, w!("Notch size"));
        line();
        add(menu, QUIT, "Quit SideTune");

        dress_menus();
        with(|a| a.tray.menu = true);
        // A click elsewhere only closes the menu if the app is in front.
        _ = SetForegroundWindow(hwnd);
        // The app's own loop stands still meanwhile, so a timer moves the notch.
        SetTimer(Some(hwnd), FRAME, 10, None);
        let side = if GetSystemMetrics(SM_MENUDROPALIGNMENT) == 0 { TPM_LEFTALIGN } else { TPM_RIGHTALIGN };
        let chosen = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | side).0, x, y, hwnd, None).0 as usize;
        _ = KillTimer(Some(hwnd), FRAME);
        with(|a| a.tray.menu = false);
        // (Windows wants a message after the menu, or the next one may close at once.)
        _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        _ = DestroyMenu(menu);
        chosen
    }
}

fn choose(hwnd: HWND, chosen: usize) {
    if chosen != SHOW_HIDE && with(|a| a.open) == Some(false) {
        // The keyboard shouldn't stay with a window that can't be seen.
        unsafe {
            if GetForegroundWindow() == hwnd {
                _ = SetForegroundWindow(last_window());
            }
        }
    }
    match chosen {
        SHOW_HIDE => show_or_hide(hwnd),
        PLAY => _ = with(|a| a.toggle()),
        NEXT => _ = with(|a| a.go(1, false)),
        PREVIOUS => _ = with(|a| a.go(-1, false)),
        QUIT => unsafe { _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) },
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

/// The window the user was in last, or the desktop. That's never the taskbar, nor one of this app.
fn last_window() -> HWND {
    unsafe extern "system" fn look(w: HWND, found: LPARAM) -> BOOL {
        unsafe {
            let kind = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
            let mut cloaked = 0u32;
            _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let no = kind.contains(WS_EX_TOOLWINDOW) || kind.contains(WS_EX_NOACTIVATE) || cloaked != 0 || !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool();
            if !no {
                *(found.0 as *mut HWND) = w;
            }
            no.into()
        }
    }
    let mut found = HWND::default();
    unsafe {
        // (From the front to the back. It says "error" when it was stopped.)
        _ = EnumWindows(Some(look), LPARAM(&raw mut found as isize));
        if found.is_invalid() { GetShellWindow() } else { found }
    }
}

/// Makes the menu dark if Windows is. There's no official way, but many apps do it like this.
fn dress_menus() {
    unsafe {
        let Ok(theme) = GetModuleHandleW(w!("uxtheme.dll")) else { return };
        let find = |n: usize| GetProcAddress(theme, PCSTR(n as _));
        // Known since Windows 11 (and a bit before).
        if with(|a| a.rounded) == Some(true)
            && let (Some(allow), Some(refresh)) = (find(135), find(136))
        {
            let allow: extern "system" fn(i32) -> i32 = std::mem::transmute(allow);
            allow(1);
            refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_long_tip_is_cut_between_letters() {
        let cut = |text: &str| {
            let mut room = [7u16; 8];
            super::fill(&mut room, text);
            let end = room.iter().position(|c| *c == 0).unwrap();
            String::from_utf16(&room[..end]).unwrap()
        };
        assert_eq!([cut(""), cut("Ben&Ben"), cut("Lifetime (Reimagined)")], ["", "Ben&Ben", "Lifetim"]);
        // A letter that takes two places isn't cut in half.
        assert_eq!([cut("123456🎵"), cut("12345🎵 more")], ["123456", "12345🎵"]);
    }
}
