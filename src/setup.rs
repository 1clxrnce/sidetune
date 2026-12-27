//! Puts the app on this PC, and takes it off again. What people download is the app itself:
//! opened for the first time, it offers to move in, with a shortcut on the desktop.

use std::cell::RefCell;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, Interface, PCWSTR, w};

use crate::app;
use crate::draw::{Align, Canvas, Fonts, INK, Look, RED, Rc, Stamp, WARN, WHITE, wide};

/// What Windows' settings call when the app is removed there.
const REMOVE: &str = "--uninstall";
const CLASS: PCWSTR = w!("SideTuneSetup");
const LINK: &str = "SideTune.lnk";
const PAGE: &str = "https://github.com/1clxrnce/sidetune";
/// The liked songs, playlists and what was played last.
const DATA: [&str; 8] = ["library.json", "library.bak", "library.new", "library.damaged.json", "history.json", "history.new", "last.json", "last.new"];

// ---- where things go ----

struct Places {
    /// The app's own folder.
    home: PathBuf,
    desktop: PathBuf,
    menu: PathBuf,
    /// Where Windows' settings look for apps that can be removed.
    list: PCWSTR,
}

fn folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        path
    }
}

fn places() -> Option<Places> {
    Some(Places {
        home: folder(&FOLDERID_LocalAppData)?.join("Programs").join("SideTune"),
        desktop: folder(&FOLDERID_Desktop)?,
        menu: folder(&FOLDERID_Programs)?,
        list: w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\SideTune"),
    })
}

impl Places {
    fn exe(&self) -> PathBuf {
        self.home.join("SideTune.exe")
    }

    /// Writes a line of what Windows' settings know about the app.
    fn set(&self, name: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> Result<()> {
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, self.list, PCWSTR(wide(name).as_ptr()), kind.0, Some(bytes.as_ptr().cast()), bytes.len() as u32).ok().map_err(Error::other) }
    }

    fn say(&self, name: &str, text: &str) -> Result<()> {
        self.set(name, REG_SZ, &wide(text).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>())
    }

    fn count(&self, name: &str, n: u32) -> Result<()> {
        self.set(name, REG_DWORD, &n.to_le_bytes())
    }
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

// ---- installing and removing ----

/// Asks a SideTune that's open to close, and waits until it has.
fn close_app() {
    unsafe {
        let Ok(window) = FindWindowW(app::CLASS, None) else { return };
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, id);
        _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Ok(p) = process {
            WaitForSingleObject(p, 5000);
            _ = CloseHandle(p);
        }
    }
}

/// Shortcuts are made by Windows, which needs COM. The window's own thread doesn't have that.
fn shortcut(at: PathBuf, exe: PathBuf) -> Result<()> {
    let made = std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let save = || -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let text = |p: &Path| wide(&p.to_string_lossy());
            link.SetPath(PCWSTR(text(&exe).as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(text(exe.parent().unwrap_or(&exe)).as_ptr()))?;
            link.SetDescription(w!("Music at the edge of your screen"))?;
            link.cast::<IPersistFile>()?.Save(PCWSTR(text(&at).as_ptr()), true)
        };
        let saved = save();
        CoUninitialize();
        saved
    });
    made.join().map_err(|_| Error::other("the shortcut wasn't made"))?.map_err(Error::other)
}

fn install(to: &Places, on_desktop: bool) -> Result<()> {
    // (Read and written, not copied: a copy would still be marked as a file from the internet,
    // and Windows would ask again whether to open it.)
    let app = std::fs::read(std::env::current_exe()?)?;
    std::fs::create_dir_all(&to.home)?;
    let new = to.home.join("SideTune.new");
    std::fs::write(&new, &app)?;
    close_app();
    // Something may still be looking at the old one, such as a virus scanner.
    let began = Instant::now();
    while let Err(e) = std::fs::rename(&new, to.exe()) {
        if began.elapsed() > Duration::from_secs(3) {
            _ = std::fs::remove_file(&new);
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    shortcut(to.menu.join(LINK), to.exe())?;
    if on_desktop {
        shortcut(to.desktop.join(LINK), to.exe())?;
    } else {
        _ = std::fs::remove_file(to.desktop.join(LINK));
    }
    let exe = to.exe().display().to_string();
    let words = [
        ("DisplayName", "SideTune".into()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("DisplayIcon", exe.clone()),
        ("Publisher", "1clxrnce".into()),
        ("URLInfoAbout", PAGE.into()),
        ("InstallLocation", to.home.display().to_string()),
        ("UninstallString", format!("\"{exe}\" {REMOVE}")),
        ("QuietUninstallString", format!("\"{exe}\" {REMOVE} {}", app::QUIET)),
    ];
    for (name, text) in words {
        to.say(name, &text)?;
    }
    for (name, n) in [("EstimatedSize", app.len() as u32 / 1024), ("NoModify", 1), ("NoRepair", 1)] {
        to.count(name, n)?;
    }
    Ok(())
}

/// The app has updated itself. If it's the one that was installed, Windows' settings say so.
pub fn is_now(exe: &Path, version: &str, size: usize) {
    if let Some(p) = places().filter(|p| same(exe, &p.exe())) {
        _ = p.say("DisplayVersion", version);
        _ = p.count("EstimatedSize", size as u32 / 1024);
    }
}

fn remove(from: &Places, songs_too: bool) -> Result<()> {
    close_app();
    // An app can't delete itself while it runs, but it can be moved out of the way. Windows
    // empties that folder now and then.
    let exe = from.exe();
    if exe.exists() && std::fs::remove_file(&exe).is_err() {
        std::fs::rename(&exe, std::env::temp_dir().join(format!("SideTune-removed-{}.exe", std::process::id())))?;
    }
    app::stop_starting(&exe);
    for file in [from.desktop.join(LINK), from.menu.join(LINK), from.home.join("SideTune.ini"), from.home.join("SideTune.new"), from.home.join("SideTune.old")] {
        _ = std::fs::remove_file(file);
    }
    // (Only if nothing else is in it.)
    _ = std::fs::remove_dir(&from.home);
    unsafe { _ = RegDeleteTreeW(HKEY_CURRENT_USER, from.list) };
    if let Some(data) = crate::library::file().as_deref().and_then(Path::parent).filter(|_| songs_too) {
        DATA.iter().for_each(|f| _ = std::fs::remove_file(data.join(f)));
        _ = std::fs::remove_dir(data);
    }
    Ok(())
}

// ---- when the app is opened ----

/// Whether the app should go on and open as usual.
pub fn first() -> bool {
    let has = |what: &str| std::env::args().any(|a| a == what);
    let (Some(to), Ok(me)) = (places(), std::env::current_exe()) else { return true };
    if has(REMOVE) {
        if has(app::QUIET) {
            _ = remove(&to, false);
        } else {
            ask(to, Job::Remove);
        }
        return false;
    }
    // One with its settings beside it has been told to stay where it is.
    if has(app::QUIET) || has(crate::update::UPDATED) || same(&me, &to.exe()) || me.with_extension("ini").exists() {
        return true;
    }
    let job = if to.exe().exists() { Job::Update } else { Job::Install };
    ask(to, job)
}

// ---- the window ----

const WIDTH: i32 = 340;
const HEIGHT: i32 = 388;

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Install,
    Update,
    Remove,
}

#[derive(Clone, Copy, PartialEq)]
enum Spot {
    Close,
    Switch,
    Go,
    Other,
}

struct Setup {
    hwnd: HWND,
    to: Places,
    job: Job,
    on: bool,
    hover: Option<Spot>,
    /// What the keyboard is at, once Tab was pressed.
    focus: Option<Spot>,
    trouble: Option<String>,
    /// Open the app where it is.
    stay: bool,
    scale: f32,
    fonts: Fonts,
    look: Look,
    cat: Stamp,
}

thread_local!(static SETUP: RefCell<Option<Setup>> = const { RefCell::new(None) });

impl Setup {
    fn px(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }

    fn rc(&self, x: i32, y: i32, w: i32, h: i32) -> Rc {
        Rc { x: self.px(x), y: self.px(y), w: self.px(w), h: self.px(h) }
    }

    fn place(&self, spot: Spot) -> Rc {
        match spot {
            Spot::Close => self.rc(WIDTH - 40, 12, 28, 28),
            Spot::Switch => self.rc(24, 212, WIDTH - 48, 48),
            Spot::Go => self.rc(24, 280, WIDTH - 48, 44),
            Spot::Other => self.rc(24, 334, WIDTH - 48, 32),
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<Spot> {
        [Spot::Close, Spot::Switch, Spot::Go, Spot::Other].into_iter().find(|&s| self.place(s).has(x, y))
    }

    fn dress(&mut self, dpi: u32) {
        self.scale = dpi as f32 / 96.0;
        self.fonts = Fonts::new(self.scale);
        self.look = Look::new(None, self.px(WIDTH), self.px(HEIGHT));
        self.cat = Stamp::cat(self.px(124));
    }

    fn paint(&self, to: HDC) {
        let Ok(mut c) = Canvas::new(to, self.px(WIDTH), self.px(HEIGHT)) else { return };
        let (look, f) = (&self.look, &self.fonts);
        c.fill(&look.back);
        let close = self.place(Spot::Close);
        let over = self.hover == Some(Spot::Close);
        if over {
            c.round(close, close.w as f32 / 2.0, RED, 1.0);
        }
        c.text("\u{e8bb}", close, f.icon_small, if over { WHITE } else { look.dim }, Align::Center);
        c.stamp(self.rc(0, 34, WIDTH, 84), &self.cat);

        let version = concat!("Version ", env!("CARGO_PKG_VERSION"), " replaces the one on this PC.");
        let (title, says, switch, go, other) = match self.job {
            Job::Install => ("Install SideTune", ["Your music, at the edge of your screen.", "It takes 3 MB and needs no account."], ("\u{e7f4}", "Desktop shortcut"), "Install", "Just open it, don't install"),
            Job::Update => ("Update SideTune", [version, "Your songs, playlists and options stay."], ("\u{e7f4}", "Desktop shortcut"), "Update", "Not now"),
            Job::Remove => ("Remove SideTune?", ["The app, its shortcuts and its options go.", if self.on { "Your liked songs and playlists go too." } else { "Your liked songs and playlists stay." }], ("\u{e74d}", "Remove my playlists too"), "Remove", "Keep it"),
        };
        c.text(title, self.rc(16, 130, WIDTH - 32, 26), f.title, WHITE, Align::Center);
        let lines = match &self.trouble {
            Some(t) => ["That didn't work. Please try again.", t.as_str()],
            None => says,
        };
        for (i, line) in lines.into_iter().enumerate() {
            c.text(line, self.rc(16, 158 + 19 * i as i32, WIDTH - 32, 20), f.text, if self.trouble.is_some() { WARN } else { look.dim }, Align::Center);
        }

        let (row, round) = (self.place(Spot::Switch), self.px(10) as f32);
        c.round(row, round, WHITE, if self.hover == Some(Spot::Switch) { 0.12 } else { 0.08 });
        c.text(switch.0, Rc { x: row.x + self.px(8), w: self.px(34), ..row }, f.icon, WHITE, Align::Center);
        c.text(switch.1, Rc { x: row.x + self.px(48), w: row.w - self.px(110), ..row }, f.text, WHITE, Align::Left);
        c.switch(row, self.scale, look.accent, self.on);

        let button = self.place(Spot::Go);
        let color = if self.job == Job::Remove { RED } else { look.accent };
        c.round(button, round, color, 1.0);
        if self.hover == Some(Spot::Go) {
            c.round(button, round, WHITE, 0.14);
        }
        c.text(go, button, f.bold, if self.job == Job::Remove { WHITE } else { INK }, Align::Center);
        let o = self.place(Spot::Other);
        c.text(other, o, f.text, if self.hover == Some(Spot::Other) { WHITE } else { look.dim }, Align::Center);
        if let Some(r) = self.focus.map(|s| self.place(s)) {
            c.ring(r.grown(self.px(3)), round + self.px(3) as f32, self.px(2) as f32, WHITE);
        }
        c.show(to);
    }

    fn press(&mut self, spot: Spot) {
        match spot {
            Spot::Close => self.close(),
            Spot::Switch => self.on = !self.on,
            Spot::Other => {
                if self.job == Job::Install {
                    // From now on its settings are beside it, and it doesn't ask again.
                    self.stay = true;
                    _ = std::env::current_exe().and_then(|e| std::fs::write(e.with_extension("ini"), ""));
                }
                self.close();
            }
            Spot::Go => {
                let done = match self.job {
                    Job::Remove => remove(&self.to, self.on),
                    _ => install(&self.to, self.on).and_then(|_| std::process::Command::new(self.to.exe()).current_dir(&self.to.home).spawn().map(drop)),
                };
                match done {
                    Ok(()) => self.close(),
                    Err(e) => self.trouble = Some(e.to_string()),
                }
            }
        }
        unsafe { _ = InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn close(&self) {
        unsafe { _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    fn key(&mut self, key: VIRTUAL_KEY, back: bool) {
        const ROUND: [Spot; 3] = [Spot::Switch, Spot::Go, Spot::Other];
        match key {
            VK_ESCAPE => self.close(),
            VK_RETURN => self.press(self.focus.unwrap_or(Spot::Go)),
            VK_SPACE => self.press(self.focus.unwrap_or(Spot::Switch)),
            VK_TAB => {
                let now = self.focus.and_then(|f| ROUND.iter().position(|&s| s == f));
                self.focus = Some(ROUND[now.map_or(if back { 2 } else { 0 }, |i| (i + if back { 2 } else { 1 }) % 3)]);
                unsafe { _ = InvalidateRect(Some(self.hwnd), None, false) };
            }
            _ => {}
        }
    }
}

fn with<R>(f: impl FnOnce(&mut Setup) -> R) -> Option<R> {
    SETUP.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Shows the window until it's answered. Says whether the app should open where it is.
fn ask(to: Places, job: Job) -> bool {
    unsafe {
        if let Ok(other) = FindWindowW(CLASS, None) {
            _ = SetForegroundWindow(other);
            return false;
        }
        _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Ok(instance) = GetModuleHandleW(None).map(HINSTANCE::from) else { return true };
        let icon = LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: CLASS, hIcon: icon, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        let Ok(hwnd) = CreateWindowExW(WS_EX_APPWINDOW, CLASS, w!("SideTune"), WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0, 10, 10, None, None, Some(instance), None) else { return true };
        let corners = DWMWCP_ROUND;
        _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), 4);
        // An update leaves the desktop as it is.
        let on = match job {
            Job::Install => true,
            Job::Update => to.desktop.join(LINK).exists(),
            Job::Remove => false,
        };
        let mut s = Setup { hwnd, to, job, on, hover: None, focus: None, trouble: None, stay: false, scale: 1.0, fonts: Fonts::new(1.0), look: Look::new(None, 1, 1), cat: Stamp::cat(1) };
        s.dress(GetDpiForWindow(hwnd));
        let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut screen);
        let (r, w, h) = (screen.rcWork, s.px(WIDTH), s.px(HEIGHT));
        SETUP.with(|x| *x.borrow_mut() = Some(s));
        _ = SetWindowPos(hwnd, None, (r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2, w, h, SWP_NOZORDER | SWP_SHOWWINDOW);
        _ = SetForegroundWindow(hwnd);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        SETUP.with(|s| s.borrow_mut().take()).is_some_and(|s| s.stay)
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    let again = || unsafe { _ = InvalidateRect(Some(hwnd), None, false) };
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                with(|s| s.paint(dc));
                _ = EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => {
                _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 });
                let moved = with(|s| {
                    let now = s.at(x, y);
                    std::mem::replace(&mut s.hover, now) != now
                });
                if moved == Some(true) {
                    again();
                }
            }
            WM_MOUSELEAVE => {
                with(|s| s.hover = None);
                again();
            }
            WM_LBUTTONDOWN if with(|s| s.at(x, y).is_none()) == Some(true) => {
                // An empty part moves the window.
                _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(lp));
            }
            WM_LBUTTONUP => {
                with(|s| {
                    s.focus = None;
                    if let Some(spot) = s.at(x, y) {
                        s.press(spot);
                    }
                });
            }
            WM_KEYDOWN => _ = with(|s| s.key(VIRTUAL_KEY(wp.0 as u16), GetKeyState(VK_SHIFT.0 as i32) < 0)),
            WM_DPICHANGED => {
                with(|s| s.dress(wp.0 as u32 & 0xffff));
                let r = *(lp.0 as *const RECT);
                _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                again();
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_where_things_go() {
        let p = places().unwrap();
        assert!(p.desktop.is_dir() && p.menu.is_dir());
        assert!(p.exe().ends_with("Programs\\SideTune\\SideTune.exe") && p.home.parent().unwrap().parent().unwrap().is_dir());
        assert!(!same(&p.desktop, &p.menu) && same(&p.desktop, &p.desktop.join(".")));
    }
}
