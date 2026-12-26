//! Drawing without a UI framework or the GPU: smooth shapes written straight into a
//! bitmap, and Windows' own text on top. The bitmap only exists while painting.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect};
use windows::core::PCWSTR;

pub const WHITE: u32 = 0xffffff;
/// On top of the accent, or of white.
pub const INK: u32 = 0x17171d;
/// For what closes or removes something.
pub const RED: u32 = 0xd9393f;
/// The colour of the hint and icons in a search box of colour `field`.
pub fn hint(field: u32) -> u32 {
    mix(field, WHITE, 0.8)
}

/// Something is about to be lost.
pub const WARN: u32 = 0xffbcb4;

/// The accent while no cover is there to take one from.
const CREAM: u32 = 0xf7e7c9;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A 0xRRGGBB colour as GDI wants it.
pub fn colorref(c: u32) -> COLORREF {
    COLORREF((c & 0xff) << 16 | (c & 0xff00) | (c >> 16) & 0xff)
}

/// An edge of the screen the panel can live at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Left,
    Top,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 3] = [Edge::Left, Edge::Top, Edge::Right];
}

/// A rectangle in pixels.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rc {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rc {
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// The same rectangle with `by` more on every side.
    pub fn grown(&self, by: i32) -> Rc {
        Rc { x: self.x - by, y: self.y - by, w: self.w + 2 * by, h: self.h + 2 * by }
    }

    /// What of it is inside a window of this size.
    pub fn within(&self, w: i32, h: i32) -> Rc {
        let (x, y) = (self.x.clamp(0, w), self.y.clamp(0, h));
        Rc { x, y, w: (self.x + self.w).clamp(x, w) - x, h: (self.y + self.h).clamp(y, h) - y }
    }

    /// What it has in common with another one.
    pub fn overlap(&self, r: Rc) -> Rc {
        let (x, y) = (self.x.max(r.x), self.y.max(r.y));
        Rc { x, y, w: ((self.x + self.w).min(r.x + r.w) - x).max(0), h: ((self.y + self.h).min(r.y + r.h) - y).max(0) }
    }

    /// A square of `size` in the middle.
    pub fn middle(&self, size: i32) -> Rc {
        Rc { x: self.x + (self.w - size) / 2, y: self.y + (self.h - size) / 2, w: size, h: size }
    }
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
        // Windows 11's fonts, or what came before them.
        let make = |names: [(&str, i32); 2], size: f32| unsafe {
            // Colour fringes make text crisper, but not icons.
            let quality = if names[0].0.ends_with("Icons") { ANTIALIASED_QUALITY } else { CLEARTYPE_QUALITY };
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

/// Album art, already scaled to the size it's drawn at.
pub struct Picture {
    pub size: i32,
    pub pixels: Vec<u32>,
}

impl Picture {
    /// The average colour of a part of the picture, given in fractions of its size.
    fn average(&self, x: [f32; 2], y: [f32; 2]) -> [f32; 3] {
        let at = |v: f32| ((v * self.size as f32) as i32).clamp(0, self.size - 1);
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for py in at(y[0])..=at(y[1]) {
            for px in at(x[0])..=at(x[1]) {
                let c = rgb(self.pixels[(py * self.size + px) as usize]);
                (0..3).for_each(|i| sum[i] += c[i]);
                n += 1.0;
            }
        }
        sum.map(|s| s / n)
    }

    /// The same, but what has colour counts more, so that a few strong colours don't end up as
    /// one grey.
    fn colour(&self, x: [f32; 2], y: [f32; 2]) -> [f32; 3] {
        let at = |v: f32| ((v * self.size as f32) as i32).clamp(0, self.size - 1);
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for py in at(y[0])..=at(y[1]) {
            for px in at(x[0])..=at(x[1]) {
                let c = rgb(self.pixels[(py * self.size + px) as usize]);
                let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
                let weight = 0.12 + (hi - lo) / 255.0;
                (0..3).for_each(|i| sum[i] += c[i] * weight);
                n += weight;
            }
        }
        sum.map(|s| s / n)
    }

    /// A smaller copy.
    pub fn small(&self, size: i32) -> Picture {
        let part = |i: i32| [i as f32 / size as f32, (i as f32 + 0.99) / size as f32 - 1.0 / self.size as f32];
        let pixels = (0..size * size).map(|i| pack(self.average(part(i % size), part(i / size)))).collect();
        Picture { size, pixels }
    }

    /// The colour at a place between pixels.
    pub fn between(&self, x: f32, y: f32) -> u32 {
        let last = self.size - 1;
        let (x, y) = (x.clamp(0.0, last as f32), y.clamp(0.0, last as f32));
        let (left, top) = (x as i32, y as i32);
        let at = |x: i32, y: i32| self.pixels[(y.min(last) * self.size + x.min(last)) as usize];
        let across = |y: i32| mix(at(left, y), at(left + 1, y), x - left as f32);
        mix(across(top), across(top + 1), y - top as f32)
    }
}

/// A picture that you can see through in places. Its colours are already darker by that much.
pub struct Stamp {
    w: i32,
    h: i32,
    pixels: Vec<u32>,
}

impl Stamp {
    /// The app's cat.
    pub fn cat(w: i32) -> Stamp {
        // (Windows' decoder needs COM, which the window's own thread doesn't have.)
        let made = std::thread::spawn(move || unsafe {
            let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let s = stamp(include_bytes!("../assets/cat.png"), w);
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

pub fn rgb(c: u32) -> [f32; 3] {
    [16, 8, 0].map(|s| (c >> s & 0xff) as f32)
}

pub fn pack(c: [f32; 3]) -> u32 {
    c.iter().fold(0, |all, v| all << 8 | v.clamp(0.0, 255.0) as u32)
}

/// How bright a colour looks, 0 to 255.
pub fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

pub fn mix(under: u32, over: u32, a: f32) -> u32 {
    let (u, o) = (rgb(under), rgb(over));
    pack(std::array::from_fn(|i| (u[i] + (o[i] - u[i]) * a).round()))
}

/// How well one colour can be read on another (the WCAG contrast, 1 to 21).
pub fn contrast(a: u32, b: u32) -> f32 {
    let light = |c: u32| {
        let [r, g, b] = rgb(c).map(|v| if v / 255.0 <= 0.04 { v / 255.0 / 12.92 } else { ((v / 255.0 + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    light(a).max(light(b)) / light(a).min(light(b))
}

/// An accent, made lighter if it would get lost on `behind`.
pub fn over(mut accent: u32, behind: u32) -> u32 {
    for _ in 0..12 {
        if contrast(accent, behind) >= 3.6 {
            break;
        }
        accent = mix(accent, WHITE, 0.12);
    }
    accent
}

/// Colours for every pixel of `w` by `h`, smooth between coarse ones (a cubic B-spline, first
/// across, then down), with a fine pattern of ±½ so that dark areas don't show bands. `x` and
/// `y` say which cell a pixel is at; `cell` is asked for some outside too.
pub fn smooth(cell: impl Fn(i32, i32) -> [f32; 3], w: i32, h: i32, x: impl Fn(i32) -> f32, y: impl Fn(i32) -> f32) -> Vec<u32> {
    const GRAIN: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let taps = |g: f32| {
        let t = g - g.floor();
        (g.floor() as i32 - 1, [(1.0 - t).powi(3), 3.0 * t.powi(3) - 6.0 * t * t + 4.0, -3.0 * t.powi(3) + 3.0 * t * t + 3.0 * t + 1.0, t.powi(3)].map(|v| v / 6.0))
    };
    let across: Vec<_> = (0..w).map(|v| taps(x(v))).collect();
    let (first, last) = (taps(y(0)).0, taps(y(h - 1)).0 + 3);
    let line = |row: i32| -> Vec<[f32; 3]> {
        let mix = |&(from, weights): &(i32, [f32; 4])| {
            let c: [[f32; 3]; 4] = std::array::from_fn(|i| cell(from + i as i32, row));
            std::array::from_fn(|k| (0..4).map(|i| c[i][k] * weights[i]).sum())
        };
        across.iter().map(mix).collect()
    };
    let rows: Vec<_> = (first..=last).map(line).collect();
    let mut out = Vec::with_capacity((w * h) as usize);
    for v in 0..h {
        let (from, weights) = taps(y(v));
        let near: [&Vec<[f32; 3]>; 4] = std::array::from_fn(|i| &rows[(from - first) as usize + i]);
        for x in 0..w as usize {
            let grain = (GRAIN[(v as usize & 3) * 4 + (x & 3)] as f32 + 0.5) / 16.0;
            out.push(pack(std::array::from_fn(|k| (0..4).map(|i| near[i][x][k] * weights[i]).sum::<f32>() + grain)));
        }
    }
    out
}

/// As bright as the eye sees it, 0 to 255: a pure green is brighter than its luma says.
pub fn seen(c: [f32; 3]) -> f32 {
    let light = c.map(|v| (v / 255.0).powf(2.2));
    255.0 * (0.2126 * light[0] + 0.7152 * light[1] + 0.0722 * light[2]).powf(1.0 / 2.2)
}

/// A colour that's `by` times as strong.
pub fn stronger(c: [f32; 3], by: f32) -> [f32; 3] {
    let grey = luma(c);
    c.map(|v| (grey + (v - grey) * by).clamp(0.0, 255.0))
}

const ACROSS: usize = 6;
const DOWN: usize = 8;

/// An album cover as a few large patches of colour, in the panel's shape.
#[derive(Clone, Copy)]
pub struct Wash([[[f32; 3]; ACROSS]; DOWN]);

impl Wash {
    pub const NONE: Wash = Wash([[[0.0; 3]; ACROSS]; DOWN]);

    /// From the middle of the cover. `shape` is the panel's width for a height of 1.
    pub fn new(cover: &Picture, shape: f32) -> Wash {
        let part = |i: usize, n: usize, of: f32| [i, i + 1].map(|i| 0.5 + (i as f32 / n as f32 - 0.5) * of);
        // Each with a bit of the whole cover, so that they go together.
        let all = cover.colour([0.0, 1.0], [0.0, 1.0]);
        Wash(std::array::from_fn(|j| {
            std::array::from_fn(|i| {
                let c = cover.colour(part(i, ACROSS, shape), part(j, DOWN, 1.0));
                stronger(std::array::from_fn(|k| c[k] + (all[k] - c[k]) * 0.2), 1.4)
            })
        }))
    }

    /// The colour at a place on the panel, in fractions of its size.
    pub fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let place = |v: f32, n: usize| {
            let v = (v * n as f32 - 0.5).clamp(0.0, n as f32 - 1.0);
            (v as usize, (v as usize + 1).min(n - 1), v.fract())
        };
        let ((l, r, a), (t, b, d)) = (place(x, ACROSS), place(y, DOWN));
        std::array::from_fn(|k| {
            let across = |j: usize| self.0[j][l][k] + (self.0[j][r][k] - self.0[j][l][k]) * a;
            across(t) + (across(b) - across(t)) * d
        })
    }

    /// Goes a part of the way to another one. How far it still was is what comes back.
    pub fn toward(&mut self, to: &Wash, part: f32) -> f32 {
        let mut far = 0f32;
        for (v, to) in self.0.as_flattened_mut().as_flattened_mut().iter_mut().zip(to.0.as_flattened().as_flattened()) {
            far = far.max((to - *v).abs());
            *v += (to - *v) * part;
        }
        far
    }
}

/// The panel's colours. They come from the album cover: a blurred, darkened copy of it is
/// the background (unless that's glass), and its strongest colour marks what's active.
pub struct Look {
    pub back: Vec<u32>,
    pub accent: u32,
    /// The search box. One flat colour, because Windows' text box can't be see-through.
    pub field: u32,
    /// Menus and messages, which lie over the rest.
    pub card: u32,
    pub dim: u32,
    pub edge: u32,
}

impl Look {
    pub fn new(cover: Option<&Picture>, w: i32, h: i32) -> Look {
        /// White text has to stay readable, so it never gets brighter than this.
        const BRIGHTEST: f32 = 82.0;
        let wash = cover.map(|p| Wash::new(p, w as f32 / h as f32));
        let mut cells = [[[0f32; 3]; ACROSS]; DOWN];
        for (j, row) in cells.iter_mut().enumerate() {
            for (i, cell) in row.iter_mut().enumerate() {
                let (x, y) = ((i as f32 + 0.5) / ACROSS as f32, (j as f32 + 0.5) / DOWN as f32);
                *cell = match &wash {
                    Some(wash) => {
                        let c = wash.0[j][i];
                        let bright = seen(c).max(1.0);
                        let scale = BRIGHTEST * (1.0 - (-bright / BRIGHTEST).exp()) / bright * (1.0 - 0.35 * y);
                        std::array::from_fn(|k| [7.0, 7.0, 9.0][k] + c[k] * scale)
                    }
                    None => {
                        // The logo's own charcoal, lighter where the cat sits.
                        let light = 0.62 + 0.46 * (-((x - 0.45).powi(2) * 0.7 + (y - 0.1).powi(2) * 1.6) / 0.5).exp();
                        [49.0, 46.0, 53.0].map(|v| v * light)
                    }
                };
            }
        }

        let at = |v: i32, size: i32, n: usize| (v as f32 + 0.5) / size as f32 * n as f32 - 0.5;
        let back = smooth(|i, j| cells[j.clamp(0, DOWN as i32 - 1) as usize][i.clamp(0, ACROSS as i32 - 1) as usize], w, h, |x| at(x, w, ACROSS), |y| at(y, h, DOWN));

        let behind = |y: f32| back[((h as f32 * y) as i32 * w + w / 2) as usize];
        let card = mix(mix(behind(0.5), 0x15151b, 0.4), WHITE, 0.1);
        let bright = cells.as_flattened().iter().map(|&c| pack(c)).chain([card]).max_by(|a, b| seen(rgb(*a)).total_cmp(&seen(rgb(*b)))).unwrap();
        Look { accent: cover.map_or(CREAM, |p| over(accent(p), bright)), field: field(behind(0.07)), card, dim: mix(behind(0.5), WHITE, 0.8), edge: mix(behind(0.5), WHITE, 0.25), back }
    }
}

/// The search box on something of this colour: darker, or lighter where that's dark already.
pub fn field(on: u32) -> u32 {
    if luma(rgb(on)) > 50.0 { mix(on, 0, 0.24) } else { mix(on, WHITE, 0.13) }
}

/// The cover's strongest colour, at its brightest. White for a cover without colour.
pub fn accent(p: &Picture) -> u32 {
    const HUES: usize = 12;
    let mut hues = [([0f32; 3], 0f32); HUES];
    let mut all = 0.0;
    for &px in p.pixels.iter().step_by(5) {
        all += 1.0;
        let c = rgb(px);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let (range, strength) = (hi - lo, (hi - lo) / hi.max(1.0));
        if hi < 50.0 || strength < 0.25 {
            continue;
        }
        let hue = if hi == c[0] { ((c[1] - c[2]) / range).rem_euclid(6.0) } else if hi == c[1] { (c[2] - c[0]) / range + 2.0 } else { (c[0] - c[1]) / range + 4.0 };
        let weight = strength * strength * hi / 255.0;
        let bin = &mut hues[(hue / 6.0 * HUES as f32) as usize % HUES];
        (0..3).for_each(|i| bin.0[i] += c[i] * weight);
        bin.1 += weight;
    }
    let best = hues.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    if best.1 / all < 0.006 {
        return 0xf1f1f5;
    }
    let c = best.0.map(|v| v / best.1);
    let top = c[0].max(c[1]).max(c[2]);
    pack(stronger(c.map(|v| v * 250.0 / top), 1.15))
}

// ---- shapes ----

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
    clip: Rc,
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

    /// Fills the canvas with a ready-made background of its size.
    pub fn fill(&mut self, back: &[u32]) {
        let px = self.pixels();
        if px.len() == back.len() {
            px.copy_from_slice(back);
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

    /// Visits every pixel of `r` inside the clip, with its position in `r`.
    fn each(&mut self, r: Rc, mut paint: impl FnMut(&mut u32, i32, i32)) {
        let (w, h, c) = (self.w, self.h, self.clip);
        let px = self.pixels();
        for y in r.y.max(c.y).max(0)..(r.y + r.h).min(c.y + c.h).min(h) {
            for x in r.x.max(c.x).max(0)..(r.x + r.w).min(c.x + c.w).min(w) {
                paint(&mut px[(y * w + x) as usize], x - r.x, y - r.y);
            }
        }
    }

    /// A rounded rectangle; `a` is how solid it is.
    pub fn round(&mut self, r: Rc, radius: f32, color: u32, a: f32) {
        let far = rounded(r, radius);
        self.each(r, |p, x, y| {
            let c = (0.5 - far(x, y)).clamp(0.0, 1.0);
            if c > 0.0 {
                *p = mix(*p, color, c * a);
            }
        });
    }

    /// A line around a rounded rectangle, `thick` wide and inside it.
    pub fn ring(&mut self, r: Rc, radius: f32, thick: f32, color: u32) {
        let far = rounded(r, radius);
        self.each(r, |p, x, y| {
            let d = far(x, y);
            *p = mix(*p, color, (0.5 - d).clamp(0.0, 1.0) * (0.5 + d + thick).clamp(0.0, 1.0));
        });
    }

    /// A switch at the right end of the line `r`.
    pub fn switch(&mut self, r: Rc, scale: f32, accent: u32, on: bool) {
        let px = |v: f32| (v * scale).round() as i32;
        let (w, h, gap) = (px(38.0), px(20.0), px(3.0));
        let t = Rc { x: r.x + r.w - px(12.0) - w, y: r.y + (r.h - h) / 2, w, h };
        self.round(t, h as f32 / 2.0, if on { accent } else { WHITE }, if on { 1.0 } else { 0.2 });
        let d = h - 2 * gap;
        self.round(Rc { x: if on { t.x + w - gap - d } else { t.x + gap }, y: t.y + gap, w: d, h: d }, d as f32, if on { INK } else { WHITE }, 1.0);
    }

    /// A soft shadow around a rounded rectangle.
    pub fn shadow(&mut self, r: Rc, radius: f32, reach: i32, a: f32) {
        let far = rounded(r, radius);
        self.each(r.grown(reach), |p, x, y| {
            let d = far(x - reach, y - reach) / reach as f32;
            if d > -0.2 && d < 1.0 {
                *p = mix(*p, 0, a * (1.0 - d.max(0.0)).powi(3));
            }
        });
    }

    pub fn picture(&mut self, r: Rc, radius: f32, pic: &Picture) {
        let far = rounded(r, radius);
        self.each(r, |p, x, y| {
            if let Some(&color) = pic.pixels.get((y * pic.size + x) as usize).filter(|_| x < pic.size) {
                *p = mix(*p, color, (0.5 - far(x, y)).clamp(0.0, 1.0));
            }
        });
    }

    /// `s` in the middle of `r`, standing on its lower edge.
    pub fn stamp(&mut self, r: Rc, s: &Stamp) {
        let at = Rc { x: r.x + (r.w - s.w) / 2, y: r.y + r.h - s.h, w: s.w, h: s.h };
        self.each(at, |p, x, y| {
            let c = s.pixels[(y * s.w + x) as usize];
            let clear = 1.0 - (c >> 24) as f32 / 255.0;
            let (under, over) = (rgb(*p), rgb(c & 0xffffff));
            *p = pack(std::array::from_fn(|i| (under[i] * clear + over[i]).round().min(255.0)));
        });
    }

    /// A solid triangle with softened corners, pointing right (or left), in the middle of `r`.
    fn triangle(&mut self, r: Rc, size: f32, shift: f32, left: bool, color: u32) {
        let (cx, cy, soft) = (r.w as f32 / 2.0 + shift, r.h as f32 / 2.0, size * 0.1);
        let turn = if left { -1.0 } else { 1.0 };
        let (back, tip, tall) = (-0.42 * size + soft, 0.5 * size - soft * 1.6, 0.5 * size - soft * 1.3);
        let corners = [(back, -tall), (tip, 0.0), (back, tall)];
        self.each(r, |p, x, y| {
            let at = ((x as f32 + 0.5 - cx) * turn, y as f32 + 0.5 - cy);
            let c = (0.5 + soft - polygon(at, &corners)).clamp(0.0, 1.0);
            if c > 0.0 {
                *p = mix(*p, color, c);
            }
        });
    }

    pub fn play(&mut self, r: Rc, size: f32, color: u32) {
        self.triangle(r, size, size * 0.06, false, color);
    }

    pub fn pause(&mut self, r: Rc, size: f32, color: u32) {
        let (bar, gap, tall) = ((size * 0.27).round() as i32, (size * 0.24).round() as i32, (size * 0.86).round() as i32);
        let x = r.x + (r.w - 2 * bar - gap) / 2;
        for x in [x, x + bar + gap] {
            self.round(Rc { x, y: r.y + (r.h - tall) / 2, w: bar, h: tall }, bar as f32 * 0.35, color, 1.0);
        }
    }

    /// Next, or previous.
    pub fn skip(&mut self, r: Rc, size: f32, back: bool, color: u32) {
        let turn = if back { -1.0 } else { 1.0 };
        self.triangle(r, size, -size * 0.1 * turn, back, color);
        let (bar, tall) = ((size * 0.17).round().max(2.0) as i32, (size * 0.86).round() as i32);
        let x = r.x + r.w / 2 + (size * 0.45 * turn) as i32 - bar / 2;
        self.round(Rc { x, y: r.y + (r.h - tall) / 2, w: bar, h: tall }, bar as f32 / 2.0, color, 1.0);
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
    pub fn text_at(&self, s: &[u16], at: (i32, i32), r: Rc, font: HFONT, color: u32) {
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

/// How far a pixel is outside a rounded rectangle (negative inside).
pub fn rounded(r: Rc, radius: f32) -> impl Fn(i32, i32) -> f32 {
    let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
    let radius = radius.min(hw).min(hh);
    move |x, y| {
        let dx = (x as f32 + 0.5 - hw).abs() - (hw - radius);
        let dy = (y as f32 + 0.5 - hh).abs() - (hh - radius);
        dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
    }
}

/// How far a point is outside a polygon (negative inside).
fn polygon(p: (f32, f32), v: &[(f32, f32)]) -> f32 {
    let (mut near, mut side) = (f32::MAX, 1.0);
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + v.len() - 1) % v.len()]);
        let (ex, ey, wx, wy) = (b.0 - a.0, b.1 - a.1, p.0 - a.0, p.1 - a.1);
        let t = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        near = near.min((wx - ex * t).hypot(wy - ey * t));
        let c = [p.1 >= a.1, p.1 < b.1, ex * wy > ey * wx];
        if c == [true; 3] || c == [false; 3] {
            side = -side;
        }
    }
    near * side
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

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(color: u32) -> Picture {
        Picture { size: 40, pixels: vec![color; 1600] }
    }

    #[test]
    fn text_stays_readable_on_any_cover() {
        for color in [0xffffff, 0xffff00, 0x00ff00, 0x00ffff, 0xff0000, 0x0000ff, 0xff00ff, 0x000000, 0x808080, 0xffc0cb] {
            let look = Look::new(Some(&plain(color)), 300, 430);
            assert_eq!(look.back.len(), 300 * 430);
            for &b in look.back.iter().step_by(997) {
                assert!(contrast(b, WHITE) > 5.5, "white on {b:06x} from {color:06x}");
                assert!(contrast(b, look.dim) > 4.5, "dim {:06x} on {b:06x} from {color:06x}", look.dim);
                assert!(contrast(b, look.accent) > 3.5, "accent {:06x} on {b:06x} from {color:06x}", look.accent);
            }
            assert!(contrast(look.field, hint(look.field)) > 4.5, "hint on {:06x} from {color:06x}", look.field);
            assert!(contrast(look.card, look.accent) > 3.5, "accent {:06x} on the card {:06x} from {color:06x}", look.accent, look.card);
            for text in [WHITE, hint(look.card), WARN] {
                assert!(contrast(look.card, text) > 4.5, "{text:06x} on the card {:06x} from {color:06x}", look.card);
            }
        }
    }

    #[test]
    fn accent_follows_the_cover() {
        let [r, g, b] = rgb(accent(&plain(0x802010)));
        assert!(r > g && r > b);
        assert_eq!(accent(&plain(0x777777)), 0xf1f1f5);
        let small = plain(0x123456).small(8);
        assert!(small.pixels.len() == 64 && small.pixels.iter().all(|&p| p == 0x123456));
    }
}
