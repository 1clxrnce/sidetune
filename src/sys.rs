//! The few things the app asks of the system it runs on: its windows, timers, the mouse and the
//! screens. They have the names Windows gave them. On a Mac, `mac` answers to the same names.

#[cfg(windows)]
pub use windows::Win32::{
    Foundation::*,
    Graphics::Dwm::DwmFlush,
    Graphics::Gdi::{GetMonitorInfoW, HDC, HFONT, HMONITOR, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow},
    UI::Input::KeyboardAndMouse::*,
    UI::WindowsAndMessaging::*,
};

#[cfg(target_os = "macos")]
pub use crate::mac::*;
