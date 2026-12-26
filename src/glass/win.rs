//! Pictures of the screen, without the app's own windows in them.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{BitBlt, GetDC, ReleaseDC, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};

use crate::draw::{Canvas, Rc};

/// Takes the windows out of pictures of the screen, or lets them back in. Says whether they're
/// out now. (Older Windows can't do it.)
pub fn leave_out(windows: [isize; 2], out: bool) -> bool {
    let how = if out { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    let done = windows.iter().filter(|&&w| unsafe { SetWindowDisplayAffinity(HWND(w as _), how) }.is_ok()).count() == 2;
    if out && !done {
        windows.iter().for_each(|&w| _ = unsafe { SetWindowDisplayAffinity(HWND(w as _), WDA_NONE) });
        return false;
    }
    if out {
        // From the next frame on.
        unsafe { _ = DwmFlush() };
    }
    out
}

/// Copies a part of the screen.
pub fn copy(area: Rc) -> Option<Vec<u32>> {
    let mut c = Canvas::on_screen(area.w, area.h).ok()?;
    unsafe {
        let from = GetDC(None);
        let done = BitBlt(c.dc, 0, 0, area.w, area.h, Some(from), area.x, area.y, SRCCOPY);
        ReleaseDC(None, from);
        done.ok()?;
    }
    Some(c.pixels().to_vec())
}
