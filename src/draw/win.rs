//! Text and pictures the way Windows does them.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect};
use windows::core::PCWSTR;

use super::{Align, Picture, Rc, Stamp};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A 0xRRGGBB colour as GDI wants it.
pub fn colorref(c: u32) -> COLORREF {
    COLORREF((c & 0xff) << 16 | (c & 0xff00) | (c >> 16) & 0xff)
}

pub struct Fonts {
    pub title: HFONT,
    pub text: HFONT,
    pub bold: HFONT,
    pub small: HFONT,
    pub icon: HFONT,
    pub icon_small: HFONT,
    pub icon_big: HFONT,
}

impl Fonts {
    pub fn new(scale: f32) -> Fonts {
        Self::made(scale, CLEARTYPE_QUALITY)
    }

    /// Without colour fringes, as on a Mac. For the notch.
    pub fn plain(scale: f32) -> Fonts {
        Self::made(scale, ANTIALIASED_QUALITY)
    }

    fn made(scale: f32, text: FONT_QUALITY) -> Fonts {
        // Windows 11's fonts, or what came before them.
        let make = |names: [(&str, i32); 2], size: f32| unsafe {
            // Colour fringes make text crisper, but not icons.
            let quality = if names[0].0.ends_with("Icons") { ANTIALIASED_QUALITY } else { text };
            let dc = CreateCompatibleDC(None);
            let [first, second] = names.map(|(name, weight)| {
                let f = CreateFontW(-(size * scale).round() as i32, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, quality, 0, PCWSTR(wide(name).as_ptr()));
                let old = SelectObject(dc, f.into());
                let mut got = [0u16; 64];
                let n = GetTextFaceW(dc, Some(&mut got)) as usize;
                SelectObject(dc, old);
                // (Windows shortens long names when asked, but not when answering.)
                (f, String::from_utf16_lossy(&got[..n]).starts_with(name))
            });
            _ = DeleteDC(dc);
            let (keep, drop) = if first.1 { (first.0, second.0) } else { (second.0, first.0) };
            _ = DeleteObject(drop.into());
            keep
        };
        let icons = [("Segoe Fluent Icons", 400), ("Segoe MDL2 Assets", 400)];
        Fonts {
            title: make([("Segoe UI Variable Display Semib", 600), ("Segoe UI", 600)], 16.5),
            text: make([("Segoe UI Variable Text", 400), ("Segoe UI", 400)], 13.0),
            bold: make([("Segoe UI Variable Text Semibold", 600), ("Segoe UI", 600)], 13.0),
            small: make([("Segoe UI Variable Text", 400), ("Segoe UI", 400)], 12.0),
            icon: make(icons, 14.0),
            icon_small: make(icons, 10.0),
            icon_big: make(icons, 30.0),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for f in [self.title, self.text, self.bold, self.small, self.icon, self.icon_small, self.icon_big] {
            unsafe { _ = DeleteObject(f.into()) };
        }
    }
}

impl Stamp {
    /// The app's cat.
    pub fn cat(w: i32) -> Stamp {
        // (Windows' decoder needs COM, which the window's own thread doesn't have.)
        let made = std::thread::spawn(move || unsafe {
            let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let s = stamp(include_bytes!("../../assets/cat.png"), w);
            if ready {
                CoUninitialize();
            }
            s
        });
        made.join().ok().and_then(Result::ok).unwrap_or(Stamp { w: 0, h: 0, pixels: vec![] })
    }
}

fn stamp(bytes: &[u8], w: i32) -> windows::core::Result<Stamp> {
    use windows::Win32::Graphics::Imaging::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut fw, mut fh) = (0, 0);
        frame.GetSize(&mut fw, &mut fh)?;
        let h = (w * fh as i32 + fw as i32 / 2) / fw as i32;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let scale = wic.CreateBitmapScaler()?;
        scale.Initialize(&conv, w as u32, h as u32, WICBitmapInterpolationModeFant)?;
        let mut raw = vec![0u8; (w * h * 4) as usize];
        scale.CopyPixels(std::ptr::null(), w as u32 * 4, &mut raw)?;
        Ok(Stamp { w, h, pixels: raw.as_chunks().0.iter().map(|&p| u32::from_le_bytes(p)).collect() })
    }
}

// ---- colours ----

pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
    pub(super) clip: Rc,
}

impl Canvas {
    pub fn new(like: HDC, w: i32, h: i32) -> windows::core::Result<Canvas> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(like), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(Some(like));
            let old = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            Ok(Canvas { dc, bitmap, old, bits: bits.cast(), w, h, clip: Rc { x: 0, y: 0, w, h } })
        }
    }

    /// One that has nothing to copy its format from.
    pub fn on_screen(w: i32, h: i32) -> windows::core::Result<Canvas> {
        unsafe {
            let dc = GetDC(None);
            let c = Canvas::new(dc, w, h);
            ReleaseDC(None, dc);
            c
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the bitmap is w*h 32-bit pixels and lives as long as `self`; GDI's
        // batched drawing is flushed before the memory is touched.
        unsafe {
            _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }

    /// Limits drawing to `r`, or lifts the limit.
    pub fn clip(&mut self, r: Option<Rc>) {
        self.clip = r.unwrap_or(Rc { x: 0, y: 0, w: self.w, h: self.h });
        unsafe {
            SelectClipRgn(self.dc, None);
            if let Some(r) = r {
                IntersectClipRect(self.dc, r.x, r.y, r.x + r.w, r.y + r.h);
            }
        }
    }

    /// One line of text, cut with "…" when it doesn't fit.
    pub fn text(&self, s: &str, r: Rc, font: HFONT, color: u32, align: Align) {
        let mut s: Vec<u16> = s.encode_utf16().collect();
        if s.is_empty() || r.w <= 0 {
            return;
        }
        let mut rc = RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
        let side = match align {
            Align::Left => DT_LEFT,
            Align::Center => DT_CENTER,
            Align::Right => DT_RIGHT,
        };
        unsafe {
            SelectObject(self.dc, font.into());
            SetTextColor(self.dc, colorref(color));
            DrawTextW(self.dc, &mut s, &mut rc, side | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
        }
    }

    /// Text that begins at `at`, and is cut off at the end of `r`.
    pub fn text_at(&self, s: &str, at: (i32, i32), r: Rc, font: HFONT, color: u32) {
        let s: Vec<u16> = s.encode_utf16().collect();
        let r = RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
        unsafe {
            SelectObject(self.dc, font.into());
            SetTextColor(self.dc, colorref(color));
            _ = ExtTextOutW(self.dc, at.0, at.1, ETO_CLIPPED, Some(&r), PCWSTR(s.as_ptr()), s.len() as u32, None);
        }
    }

    pub fn show(&self, to: HDC) {
        unsafe { _ = BitBlt(to, 0, 0, self.w, self.h, Some(self.dc), 0, 0, SRCCOPY) };
    }

    /// Hands the top left part of the canvas to a layered window at `at`, with how solid each
    /// pixel is. If only a part has changed, that's `only`.
    pub fn layer(&self, window: HWND, at: Rc, only: Option<Rc>) {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (to, from, size) = (POINT { x: at.x, y: at.y }, POINT::default(), SIZE { cx: at.w, cy: at.h });
        let dirty = only.map(|r| RECT { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &to,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &from,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(std::ptr::null(), |r| r),
            ..Default::default()
        };
        unsafe {
            _ = GdiFlush();
            _ = UpdateLayeredWindowIndirect(window, &info);
        }
    }

    /// How wide a line of text is.
    pub fn width(&self, s: &str, font: HFONT) -> i32 {
        let (s, mut size) = (s.encode_utf16().collect::<Vec<_>>(), SIZE::default());
        unsafe {
            SelectObject(self.dc, font.into());
            _ = GetTextExtentPoint32W(self.dc, &s, &mut size);
        }
        size.cx
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            _ = DeleteObject(self.bitmap.into());
            _ = DeleteDC(self.dc);
        }
    }
}

/// Decodes a JPEG, PNG or WebP with Windows' own decoder, cropped square and scaled.
/// The calling thread must have COM started.
pub fn picture(bytes: &[u8], size: i32) -> windows::core::Result<Picture> {
    use windows::Win32::Graphics::Imaging::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let side = w.min(h) as i32;
        let clip = wic.CreateBitmapClipper()?;
        clip.Initialize(&frame, &WICRect { X: (w as i32 - side) / 2, Y: (h as i32 - side) / 2, Width: side, Height: side })?;
        let scale = wic.CreateBitmapScaler()?;
        scale.Initialize(&clip, size as u32, size as u32, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scale, &GUID_WICPixelFormat32bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut raw = vec![0u8; (size * size * 4) as usize];
        conv.CopyPixels(std::ptr::null(), size as u32 * 4, &mut raw)?;
        let pixels = raw.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])).collect();
        Ok(Picture { size, pixels })
    }
}
