//! What only Windows has: the windows themselves, their messages, and its settings.

use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{DefSubclassProc, FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog, IFileDialog, SIGDN_FILESYSPATH, SetWindowSubclass};
use windows::core::{BOOL, GUID, PCWSTR, w};

use std::path::PathBuf;

use super::*;
use crate::draw::{colorref, wide};

const EVENT: u32 = WM_APP + 1;
/// Sent by a second copy of the app: show yourself instead.
const SHOW: u32 = WM_APP + 2;
/// Sent by the search box: `wparam` is the key.
const KEY: u32 = WM_APP + 3;
/// Sent by the icon beside the clock.
pub(super) const TRAY: u32 = WM_APP + 4;

/// Windows' number for "the display went on or off".
const DISPLAY: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

pub const CLASS: PCWSTR = w!("SideTunePanel");
const TAB_CLASS: PCWSTR = w!("SideTuneTab");
thread_local! {
    /// The search box's colour. On its own, because Windows asks for it at any time.
    static FIELD: Cell<(u32, HBRUSH)> = const { Cell::new((0, HBRUSH(std::ptr::null_mut()))) };
    /// Windows' message that says the taskbar is new.
    static NEW_TASKBAR: Cell<u32> = const { Cell::new(0) };
}

/// Hands an event to the window from any thread.
pub(super) fn post(hwnd: isize, e: Event) {
    let p = Box::into_raw(Box::new(e));
    unsafe {
        if PostMessageW(Some(HWND(hwnd as _)), EVENT, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}

/// The same, for work that uses Windows' picture decoder.
pub(super) fn spawn_com(f: impl FnOnce() + Send + 'static) {
    spawn(move || unsafe {
        let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        f();
        if ready {
            CoUninitialize();
        }
    });
}

pub(super) fn settings_path() -> Option<std::path::PathBuf> {
    Some(std::env::current_exe().ok()?.with_extension("ini"))
}

// ---- what the app asks of its windows ----

/// Tells Windows about the colours it draws with it
pub(super) fn dress(hwnd: HWND, edit: HWND, look: &Look) {
    unsafe {
        if FIELD.get().0 != look.field || FIELD.get().1.is_invalid() {
            let brush = CreateSolidBrush(colorref(look.field));
            _ = DeleteObject(FIELD.replace((look.field, brush)).1.into());
            _ = InvalidateRect(Some(edit), None, true);
        }
        let edge = colorref(look.edge);
        _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&raw const edge).cast(), 4);
    }
}

/// What's in the search box.
pub(super) fn text(edit: HWND) -> String {
    let mut s = [0u16; 256];
    let n = unsafe { GetWindowTextW(edit, &mut s) };
    String::from_utf16_lossy(&s[..n as usize])
}

pub(super) fn has_text(edit: HWND) -> bool {
    unsafe { GetWindowTextLengthW(edit) > 0 }
}

/// Puts text in the search box, chosen so that typing replaces it.
pub(super) fn write(edit: HWND, text: &str) {
    unsafe {
        _ = SetWindowTextW(edit, PCWSTR(wide(text).as_ptr()));
        choose_all(edit);
        _ = InvalidateRect(Some(edit), None, true);
    }
}

pub(super) fn choose_all(edit: HWND) {
    unsafe { SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))) };
}

/// Where the text in the search box begins, seen from its corner.
pub(super) fn text_corner(edit: HWND) -> (i32, i32) {
    let mut inner = RECT::default();
    unsafe { SendMessageW(edit, EM_GETRECT, None, Some(LPARAM(&raw mut inner as isize))) };
    (inner.left, inner.top)
}

pub(super) fn name(hwnd: HWND, name: &str) {
    unsafe { _ = SetWindowTextW(hwnd, PCWSTR(wide(name).as_ptr())) };
}

/// Asks for a message when the mouse leaves this window.
pub(super) fn tell_when_left(hwnd: HWND) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe { _ = TrackMouseEvent(&mut t) };
}

pub(super) fn paint_now(app: &App) {
    unsafe {
        let dc = GetDC(Some(app.hwnd));
        app.paint(dc);
        ReleaseDC(Some(app.hwnd), dc);
    }
}

/// Something on this screen is full screen, such as a video or a game.
pub(super) fn full_screen(monitor: HMONITOR) -> bool {
    unsafe {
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
            && MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) == monitor
            && GetWindowRect(front, &mut r).is_ok()
            && GetMonitorInfoW(monitor, &mut info).as_bool()
            && r.left <= info.rcMonitor.left
            && r.top <= info.rcMonitor.top
            && r.right >= info.rcMonitor.right
            && r.bottom >= info.rcMonitor.bottom
    }
}

/// Gives Windows back the memory that isn't needed right now.
pub(super) fn give_back() {
    unsafe { _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

/// Windows draws shadows under windows.
pub(super) fn shadows() -> bool {
    let mut on = BOOL(1);
    unsafe { _ = SystemParametersInfoW(SPI_GETDROPSHADOW, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    on.as_bool()
}

/// Lets the user choose a file. None if they'd rather not.
fn choose(save: bool) -> Option<PathBuf> {
    unsafe {
        let d: IFileDialog = CoCreateInstance(if save { &FileSaveDialog } else { &FileOpenDialog }, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("SideTune playlists"), pszSpec: w!("*.json") }]).ok()?;
        d.SetDefaultExtension(w!("json")).ok()?;
        d.SetOptions(d.GetOptions().ok()? | FOS_FORCEFILESYSTEM).ok()?;
        d.SetTitle(if save { w!("Save your playlists and liked songs") } else { w!("Add playlists from a file") }).ok()?;
        if save {
            d.SetFileName(w!("SideTune playlists.json")).ok()?;
        }
        d.Show(None).ok()?;
        let name = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0.cast()));
        path
    }
}

/// The same on a thread of its own, so that the music and the panel go on.
pub(super) fn choose_file(save: bool, then: impl FnOnce(Option<PathBuf>) + Send + 'static) {
    spawn(move || {
        let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let file = choose(save);
        if ready {
            unsafe { CoUninitialize() };
        }
        then(file);
    });
}

// ---- start with Windows ----

pub(super) const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
pub(super) const NAME: PCWSTR = w!("SideTune");

pub(super) fn starts_with_windows() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub(super) fn set_starts_with_windows(on: bool) {
    unsafe {
        if !on {
            _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        } else if let Ok(exe) = std::env::current_exe() {
            let v = wide(&format!("\"{}\" {QUIET}", exe.display()));
            _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2);
        }
    }
}

/// When the app is removed: Windows shouldn't look for it any more. Another copy may start
/// with Windows as well, and that one stays.
pub fn stop_starting(exe: &std::path::Path) {
    let (mut text, mut size) = ([0u16; 600], 1200);
    let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)).is_ok() };
    if found && String::from_utf16_lossy(&text).to_lowercase().contains(&exe.display().to_string().to_lowercase()) {
        set_starts_with_windows(false);
    }
}

// ---- Windows' side ----

pub(super) fn xy(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

pub(super) extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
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
                    let hint: Vec<u16> = HINT.get().encode_utf16().collect();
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

/// The notch at the edge of the screen.
pub(super) extern "system" fn tab_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
            WM_MOUSELEAVE => {
                with(|a| a.off_tab());
                LRESULT(0)
            }
            // While it grows, the mouse is already on the panel behind it.
            WM_NCHITTEST if with(|a| a.open) == Some(true) => LRESULT(HTTRANSPARENT as isize),
            WM_LBUTTONDOWN => {
                with(|a| a.reveal());
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                with(|a| {
                    a.freshen();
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

pub(super) extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let (x, y) = xy(lp);
        let done = match msg {
            EVENT => {
                let e = Box::from_raw(lp.0 as *mut Event);
                with(|a| {
                    a.event(*e);
                    a.nudge();
                })
            }
            KEY => with(|a| a.key(wp.0 as u16, true)),
            WM_KEYDOWN => with(|a| a.key(wp.0 as u16, false)),
            SHOW => {
                call(hwnd);
                Some(())
            }
            WM_HOTKEY if wp.0 as i32 == SHORTCUT => {
                shortcut(hwnd);
                Some(())
            }
            WM_HOTKEY => with(|a| a.far_key(wp.0 as i32)),
            TRAY => {
                tray::used(hwnd, wp, lp);
                Some(())
            }
            n if n == NEW_TASKBAR.get() => with(|a| a.tray.show(hwnd)),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let r = with(|a| {
                    a.paint(dc);
                    a.fetch_covers();
                });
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
                FULLSCREEN => {
                    a.check_fullscreen();
                    a.tray.retry(hwnd);
                    a.look_beside();
                }
                WATCH => a.watch(),
                PEEK => a.peek(),
                TOAST => a.hush(),
                DANCE => a.dance(),
                TELL => a.told(),
                GLASS => a.look_behind(glass::Why::Watch),
                SUGGEST => a.suggest(),
                SLEEP => a.count_down(),
                SHADE => a.shade(),
                CROSS => a.cross(),
                LEFT => a.part(),
                SLIM => a.slim(),
                FRAME if a.busy() => a.step(),
                FRAME => {}
                _ => a.rest(),
            }),
            WM_LBUTTONDOWN => with(|a| a.mouse_down(x, y)),
            // The second half of a double-click.
            WM_LBUTTONDBLCLK => with(|a| {
                if !std::mem::take(&mut a.once) {
                    a.mouse_down(x, y);
                }
            }),
            WM_MOUSEMOVE => {
                let mut p = POINT { x, y };
                _ = ClientToScreen(hwnd, &mut p);
                with(|a| {
                    a.mouse = p;
                    a.mouse_move(x, y);
                })
            }
            WM_LBUTTONUP => with(|a| a.mouse_up(x, y)),
            // Something else took the mouse in the middle of a drag.
            WM_CAPTURECHANGED => with(|a| {
                (a.drag, a.lift) = (None, None);
                a.redraw();
            }),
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
                let typing = with(|a| {
                    let mut p = a.mouse();
                    _ = ScreenToClient(hwnd, &mut p);
                    a.types(a.hit(p.x, p.y))
                }) != Some(false);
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
                if a.notch.panel.is_some() {
                    a.arrive();
                }
                a.look_behind(glass::Why::Follow);
            }),
            WM_MOVE => with(|a| {
                if a.moving {
                    a.xy = (x, y);
                }
            }),
            WM_EXITSIZEMOVE => with(|a| a.moved()),
            WM_RBUTTONUP => with(|a| a.right_click(x, y)),
            WM_NCRBUTTONUP => with(|a| a.show_options(!a.on_options())),
            WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => with(|a| {
                a.touch();
                // Enter searches again now, rather than play the chosen line.
                a.selected = None;
                a.typing();
            }),
            WM_DPICHANGED => with(|a| {
                let old = std::mem::replace(&mut a.dpi, (wp.0 & 0xffff) as i32);
                a.fonts = Fonts::new(a.dpi as f32 / 96.0);
                a.cat = OnceCell::new();
                a.notch_fonts = Fonts::new(a.scale());
                SendMessageW(a.edit, WM_SETFONT, Some(WPARAM(a.fonts.text.0 as usize)), Some(LPARAM(1)));
                a.art = None;
                a.set_look(Look::new(None, a.px(WIDTH), a.px(HEIGHT)));
                a.fetch_art();
                a.covers.have.clear();
                a.menu = None;
                // Dragged to a screen with another scaling: Windows says where it stays under
                // the mouse.
                if a.moving
                    && let Some(r) = (lp.0 as *const RECT).as_ref()
                {
                    a.xy = (r.left, r.top);
                }
                a.fit();
                if a.open {
                    a.look_behind(glass::Why::Fresh);
                }
                a.roll(a.scroll_to * a.dpi as f32 / old as f32, true);
            }),
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => with(|a| a.fit()),
            // The display went on or off. (That's the only news asked for.)
            WM_POWERBROADCAST if wp.0 as u32 == PBT_POWERSETTINGCHANGE => with(|a| {
                a.awake = (lp.0 as *const POWERBROADCAST_SETTING).as_ref().is_none_or(|s| s.Data[0] != 0);
                if a.open && a.awake {
                    a.look_behind(glass::Why::Watch);
                }
                a.nudge();
            }),
            // Windows shuts down. It doesn't wait for the rest.
            WM_ENDSESSION if wp.0 != 0 => with(|a| {
                a.remember(true);
                a.library.finish();
            }),
            WM_DESTROY => {
                with(|a| {
                    a.save();
                    a.remember(true);
                    a.library.finish();
                    a.silence();
                    a.tray.remove(hwnd);
                });
                PostQuitMessage(0);
                Some(())
            }
            _ => None,
        };
        if done.is_some() { LRESULT(0) } else { DefWindowProcW(hwnd, msg, wp, lp) }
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
        NEW_TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: CLASS, hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tab_proc), hInstance: instance, lpszClassName: TAB_CLASS, hCursor: arrow, ..Default::default() });
        let saved = saved_settings();
        let spot = saved_spot(&saved);
        let monitor = MonitorFromPoint(spot, if saved.is_empty() { MONITOR_DEFAULTTOPRIMARY } else { MONITOR_DEFAULTTONEAREST });
        let float = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
        let hwnd = CreateWindowExW(float, CLASS, w!("SideTune"), WS_POPUP | WS_CLIPCHILDREN, spot.x, spot.y, 10, 10, None, None, Some(instance), None)?;
        let tab = CreateWindowExW(float | WS_EX_NOACTIVATE, TAB_CLASS, w!("SideTune"), WS_POPUP, spot.x, spot.y, 10, 10, None, None, Some(instance), None)?;
        let edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(hwnd), None, Some(instance), None)?;
        _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        let dpi = GetDpiForWindow(hwnd) as i32;
        SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(200)), None);
        _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        let corners = DWMWCP_ROUND;
        let rounded = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), 4).is_ok();

        begin(Windows { hwnd, edit, tab, monitor, dpi, rounded }, &saved, quiet);
        if let Some(font) = with(|a| a.fonts.text) {
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        SetTimer(Some(hwnd), FULLSCREEN, 1000, None);
        _ = RegisterPowerSettingNotification(HANDLE(hwnd.0), &DISPLAY, DEVICE_NOTIFY_WINDOW_HANDLE);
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
