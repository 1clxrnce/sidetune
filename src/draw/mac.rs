//! Text and pictures the way a Mac does them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::rc::Rc as Shared;

use anyhow::{Context, Result};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSFont, NSFontWeightRegular, NSFontWeightSemibold, NSGraphicsContext, NSImage, NSImageSymbolConfiguration};
use objc2_core_foundation::{CFAttributedString, CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_core_text::{CTLine, CTLineTruncationType, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName};
use objc2_foundation::NSString;
use objc2_image_io::CGImageSource;

use super::{Align, Picture, Rc, Stamp, mix, rgb};
use crate::sys::{self, Face, HFONT, HWND};

unsafe extern "C-unwind" {
    /// (`objc2` leaves this one out.)
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, space: Option<&CGColorSpace>, info: u32) -> Option<NonNull<CGContext>>;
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
        let make = |face, size| HFONT { face, size, scale };
        Fonts {
            title: make(Face::Bold, 16.0),
            text: make(Face::Text, 13.0),
            bold: make(Face::Bold, 13.0),
            small: make(Face::Text, 11.5),
            icon: make(Face::Icon, 14.0),
            icon_small: make(Face::Icon, 10.5),
            icon_big: make(Face::Icon, 30.0),
        }
    }

    /// For the notch. (Here there are no colour fringes anyway.)
    pub fn plain(scale: f32) -> Fonts {
        Self::new(scale)
    }
}

/// Apple's picture for one of the icons, which are named by their place in Windows' icon font.
fn symbol(icon: char) -> Option<&'static str> {
    Some(match icon {
        '\u{e708}' => "moon",
        '\u{e70f}' => "pencil",
        '\u{e710}' => "plus",
        '\u{e711}' | '\u{e8bb}' => "xmark",
        '\u{e712}' => "ellipsis",
        '\u{e713}' => "gearshape",
        '\u{e718}' => "pin",
        '\u{e7fc}' => "gamecontroller",
        '\u{e71b}' => "link",
        '\u{e720}' => "mic",
        '\u{e721}' => "magnifyingglass",
        '\u{e72b}' => "chevron.left",
        '\u{e73e}' => "checkmark",
        '\u{e740}' => "arrow.up.left.and.arrow.down.right",
        '\u{e74d}' => "trash",
        '\u{e74e}' => "square.and.arrow.down",
        '\u{e896}' => "arrow.down.circle",
        '\u{e74f}' => "speaker.slash",
        '\u{e765}' => "keyboard",
        '\u{e767}' | '\u{e994}' => "speaker.wave.2",
        '\u{e768}' => "play",
        '\u{e76c}' => "chevron.right",
        '\u{e770}' => "desktopcomputer",
        '\u{e771}' => "paintbrush",
        '\u{e77b}' => "person",
        '\u{e790}' => "paintpalette",
        '\u{e7b3}' => "eye",
        '\u{e7ba}' => "exclamationmark.triangle",
        '\u{e7c2}' => "arrow.up.and.down.and.arrow.left.and.right",
        '\u{e7e8}' => "power",
        '\u{e7f4}' => "display",
        '\u{e80f}' => "house",
        '\u{e81c}' => "clock",
        '\u{e893}' => "text.insert",
        '\u{e8b1}' => "shuffle",
        '\u{e8b9}' => "photo",
        '\u{e8d6}' | '\u{ec4f}' => "music.note",
        '\u{e8e5}' => "folder",
        '\u{e8ed}' => "repeat.1",
        '\u{e8ee}' => "repeat",
        '\u{e8f1}' => "books.vertical",
        '\u{e90b}' => "music.note.list",
        '\u{e993}' => "speaker.wave.1",
        '\u{e995}' => "speaker.wave.3",
        '\u{e9e9}' => "slider.horizontal.3",
        '\u{eb42}' => "drop",
        '\u{eb51}' => "heart",
        '\u{eb52}' => "heart.fill",
        '\u{ec0a}' => "leaf",
        '\u{ecc8}' => "plus.circle",
        '\u{ed1a}' => "eye.slash",
        _ => return None,
    })
}

/// How much of each pixel an icon covers.
struct Icon {
    w: i32,
    h: i32,
    cover: Vec<u8>,
}

type Attributes = CFRetained<CFDictionary<CFString, CFType>>;
type Icons = HashMap<(char, u32), Option<Shared<Icon>>>;

/// A line of text, ready to be drawn, and its measures.
struct Laid {
    line: CFRetained<CTLine>,
    size: [f64; 3],
}

/// The text, its font, and how much room it has.
type Said = (String, Face, u32, u64);

thread_local! {
    /// The lines of text on the panel. Scrolling shows the same ones again and again.
    static LINES: RefCell<HashMap<Said, Shared<Laid>>> = RefCell::default();
    /// What's needed for a line of text, by font and size.
    static LETTERS: RefCell<HashMap<(Face, u32), Attributes>> = RefCell::default();
    static ICONS: RefCell<Icons> = RefCell::default();
}

fn letters(font: HFONT) -> Attributes {
    let make = || unsafe {
        let weight = if font.face == Face::Bold { NSFontWeightSemibold } else { NSFontWeightRegular };
        let f = NSFont::systemFontOfSize_weight(font.size as f64, weight);
        // SAFETY: an NSFont is a CTFont as well, and so a CFType. The dictionary keeps it.
        let f = &*(&raw const *f).cast::<CFType>();
        CFDictionary::from_slices(&[kCTFontAttributeName, kCTForegroundColorFromContextAttributeName], &[f, CFBoolean::new(true).as_ref()])
    };
    LETTERS.with_borrow_mut(|l| l.entry((font.face, font.size.to_bits())).or_insert_with(make).clone())
}

fn line(s: &str, font: HFONT) -> Option<CFRetained<CTLine>> {
    unsafe {
        let s = CFAttributedString::new(None, Some(&CFString::from_str(s)), Some(letters(font).as_opaque()))?;
        Some(CTLine::with_attributed_string(&s))
    }
}

/// One line of text, cut with "…" when it's longer than `room`.
fn laid(s: &str, font: HFONT, room: f64) -> Option<Shared<Laid>> {
    const MANY: usize = 300;
    let key = (s.to_owned(), font.face, font.size.to_bits(), room.to_bits());
    if let Some(l) = LINES.with_borrow(|l| l.get(&key).cloned()) {
        return Some(l);
    }
    let whole = line(s, font)?;
    let fits = measure(&whole)[0] <= room + 0.5;
    let line = if fits { whole } else { unsafe { whole.truncated_line(room, CTLineTruncationType::End, line("…", font).as_deref()) }? };
    let laid = Shared::new(Laid { size: measure(&line), line });
    LINES.with_borrow_mut(|l| {
        if l.len() >= MANY {
            l.clear();
        }
        l.insert(key, laid.clone());
    });
    Some(laid)
}

/// How wide a line is, and how far it goes above and below where the letters stand. In points.
fn measure(line: &CTLine) -> [f64; 3] {
    let (mut up, mut down) = (0.0, 0.0);
    let wide = unsafe { line.typographic_bounds(&mut up, &mut down, null_mut()) };
    [wide, up, down]
}

fn icon(c: char, px: f32) -> Option<Shared<Icon>> {
    let make = || {
        autoreleasepool(|_| {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol(c)?), None)?;
            let how = NSImageSymbolConfiguration::configurationWithPointSize_weight(px as f64 * 0.95, unsafe { NSFontWeightRegular });
            let image = image.imageWithSymbolConfiguration(&how)?;
            let size = image.size();
            let (w, h) = (size.width.ceil() as i32, size.height.ceil() as i32);
            let mut pixels = vec![0u32; (w * h).max(1) as usize];
            let to = unsafe { context(pixels.as_mut_ptr(), w, h, true) }?;
            NSGraphicsContext::saveGraphicsState_class();
            NSGraphicsContext::setCurrentContext(Some(&NSGraphicsContext::graphicsContextWithCGContext_flipped(&to, false)));
            image.drawInRect(CGRect::new(CGPoint::new(0.0, 0.0), size));
            NSGraphicsContext::restoreGraphicsState_class();
            Some(Shared::new(Icon { w, h, cover: pixels.iter().map(|p| (p >> 24) as u8).collect() }))
        })
    };
    ICONS.with_borrow_mut(|i| i.entry((c, px.to_bits())).or_insert_with(make).clone())
}

// ---- pixels ----

fn space() -> Option<CFRetained<CGColorSpace>> {
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
}

/// Pixels as the app has them: 0xAARRGGBB, or 0x00RRGGBB if they can't be seen through.
fn kind(clear: bool) -> CGBitmapInfo {
    let alpha = if clear { CGImageAlphaInfo::PremultipliedFirst } else { CGImageAlphaInfo::NoneSkipFirst };
    CGBitmapInfo(alpha.0 | CGImageByteOrderInfo::Order32Little.0)
}

/// Draws into these pixels, the first of which is at the top left.
unsafe fn context(pixels: *mut u32, w: i32, h: i32, clear: bool) -> Option<CFRetained<CGContext>> {
    unsafe {
        let made = CGBitmapContextCreate(pixels.cast(), w as usize, h as usize, 8, w as usize * 4, space().as_deref(), kind(clear).0)?;
        Some(CFRetained::from_raw(made))
    }
}

/// The left part of these lines, each `wide` pixels long, as a picture.
fn image(pixels: &[u32], wide: i32, w: i32, h: i32, clear: bool) -> Option<CFRetained<CGImage>> {
    unsafe {
        let data = CFData::new(None, pixels.as_ptr().cast(), size_of_val(pixels) as isize)?;
        let from = CGDataProvider::with_cf_data(Some(&data))?;
        CGImage::new(w as usize, h as usize, 8, 32, wide as usize * 4, space().as_deref(), kind(clear), Some(&from), null(), false, CGColorRenderingIntent::RenderingIntentDefault)
    }
}

pub struct Canvas {
    /// Its pixels, which `to` draws into as well.
    bits: Box<[std::cell::UnsafeCell<u32>]>,
    to: CFRetained<CGContext>,
    pub w: i32,
    pub h: i32,
    pub(super) clip: Rc,
}

impl Canvas {
    pub fn on_screen(w: i32, h: i32) -> Result<Canvas> {
        let bits: Box<[_]> = (0..(w.max(0) * h.max(0)) as usize).map(|_| std::cell::UnsafeCell::new(0)).collect();
        // SAFETY: the pixels stay where they are, and as long as the context.
        let to = unsafe { context(bits.as_ptr() as *mut u32, w, h, false) }.context("no picture of this size")?;
        CGContext::set_should_smooth_fonts(Some(&to), false);
        Ok(Canvas { bits, to, w, h, clip: Rc { x: 0, y: 0, w, h } })
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: nobody else has them while `self` is borrowed.
        unsafe { std::slice::from_raw_parts_mut(self.bits.as_ptr() as *mut u32, self.bits.len()) }
    }

    /// Limits drawing to `r`, or lifts the limit.
    pub fn clip(&mut self, r: Option<Rc>) {
        self.clip = r.unwrap_or(Rc { x: 0, y: 0, w: self.w, h: self.h });
    }

    /// One line of text, cut with "…" when it doesn't fit.
    pub fn text(&self, s: &str, r: Rc, font: HFONT, color: u32, align: Align) {
        if s.is_empty() || r.w <= 0 {
            return;
        }
        let at = |w: i32| match align {
            Align::Left => r.x,
            Align::Center => r.x + (r.w - w) / 2,
            Align::Right => r.x + r.w - w,
        };
        if font.face == Face::Icon {
            if let Some(i) = s.chars().next().and_then(|c| icon(c, font.size * font.scale)) {
                self.icon(&i, at(i.w), r.y + (r.h - i.h) / 2, color);
            }
            return;
        }
        let scale = font.scale as f64;
        let Some(laid) = laid(s, font, r.w as f64 / scale) else { return };
        let [wide, up, down] = laid.size;
        let y = r.y as f64 + (r.h as f64 - (up + down) * scale) / 2.0 + up * scale;
        self.line(&laid.line, at((wide * scale).round() as i32), y.round() as i32, self.clip, scale, color);
    }

    /// Text that begins at `at`, and is cut off at the end of `r`.
    pub fn text_at(&self, s: &str, at: (i32, i32), r: Rc, font: HFONT, color: u32) {
        let Some(line) = line(s, font) else { return };
        let scale = font.scale as f64;
        self.line(&line, at.0, at.1 + (measure(&line)[1] * scale).round() as i32, r, scale, color);
    }

    /// Draws a line whose letters stand on `y`.
    fn line(&self, line: &CTLine, x: i32, y: i32, clip: Rc, scale: f64, color: u32) {
        let (to, [r, g, b]) = (Some(&*self.to), rgb(color).map(|c| c as f64 / 255.0));
        CGContext::save_g_state(to);
        CGContext::clip_to_rect(to, CGRect::new(CGPoint::new(clip.x as f64, (self.h - clip.y - clip.h) as f64), CGSize::new(clip.w as f64, clip.h as f64)));
        CGContext::translate_ctm(to, x as f64, (self.h - y) as f64);
        CGContext::scale_ctm(to, scale, scale);
        CGContext::set_rgb_fill_color(to, r, g, b, 1.0);
        CGContext::set_text_position(to, 0.0, 0.0);
        unsafe { line.draw(&self.to) };
        CGContext::restore_g_state(to);
    }

    fn icon(&self, i: &Icon, x: i32, y: i32, color: u32) {
        for (n, cover) in i.cover.iter().enumerate().filter(|(_, c)| **c > 0) {
            let (x, y) = (x + n as i32 % i.w, y + n as i32 / i.w);
            if self.clip.has(x, y) && x >= 0 && y >= 0 && x < self.w && y < self.h {
                let p = self.bits[(y * self.w + x) as usize].get();
                // SAFETY: a canvas is only ever used by one thread, and nothing else is drawing.
                unsafe { *p = mix(*p, color, *cover as f32 / 255.0) };
            }
        }
    }

    fn all(&self) -> &[u32] {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts(self.bits.as_ptr() as *const u32, self.bits.len()) }
    }

    /// Shows it as the panel. `clear` says that it can be seen through.
    pub fn show(&self, clear: bool) {
        if let Some(i) = image(self.all(), self.w, self.w, self.h, clear) {
            sys::show(&i);
        }
    }

    /// Hands the top left part of the canvas to the notch's window at `at`, with how solid each
    /// pixel is. (`only` is the part that has changed. Here all of it goes.)
    pub fn layer(&self, _: HWND, at: Rc, _: Option<Rc>) {
        // (While it moves, this happens for every frame. So its pixels are only copied once.)
        let rows = &self.all()[..(self.w * at.h) as usize];
        let Some(solid) = image(rows, self.w, at.w, at.h, true) else { return };
        let Some(back) = sys::notch_back(at.x, at.y, at.w, at.h) else { return sys::show_notch(&solid, None, at.x, at.y, at.w, at.h) };
        // Its rim is half there already, and stays.
        let was: Vec<u32> = rows.chunks_exact(self.w as usize).flat_map(|row| &row[..at.w as usize]).copied().collect();
        let mut part = was.clone();
        let whole = |p: u32| p >> 24 == 255;
        super::see_through(&mut part, |i| whole(was[i]).then_some(back), 0.7, sys::DARK);
        part.iter_mut().zip(was).filter(|(_, was)| !whole(*was)).for_each(|(p, was)| *p = was);
        if let Some(i) = image(&part, at.w, at.w, at.h, true) {
            sys::show_notch(&i, Some(&solid), at.x, at.y, at.w, at.h);
        }
    }

    /// How wide a line of text is.
    pub fn width(&self, s: &str, font: HFONT) -> i32 {
        line(s, font).map_or(0, |l| (measure(&l)[0] * font.scale as f64).ceil() as i32)
    }
}

// ---- pictures in files ----

fn open(bytes: &[u8]) -> Result<CFRetained<CGImage>> {
    unsafe {
        let data = CFData::new(None, bytes.as_ptr(), bytes.len() as isize).context("no memory")?;
        CGImageSource::with_data(&data, None).and_then(|s| s.image_at_index(0, None)).context("not a picture")
    }
}

/// Draws a picture at another size.
fn scaled(i: &CGImage, w: i32, h: i32, clear: bool) -> Result<Vec<u32>> {
    let mut pixels = vec![0u32; (w * h) as usize];
    // SAFETY: the context is gone before the pixels are.
    let to = unsafe { context(pixels.as_mut_ptr(), w, h, clear) }.context("no picture of this size")?;
    CGContext::set_interpolation_quality(Some(&to), CGInterpolationQuality::High);
    CGContext::draw_image(Some(&to), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)), Some(i));
    drop(to);
    Ok(pixels)
}

/// Decodes a JPEG, PNG or WebP with the Mac's own decoder, cropped square and scaled.
pub fn picture(bytes: &[u8], size: i32) -> Result<Picture> {
    let whole = open(bytes)?;
    let (w, h) = (CGImage::width(Some(&whole)) as f64, CGImage::height(Some(&whole)) as f64);
    let side = w.min(h);
    let middle = CGRect::new(CGPoint::new(((w - side) / 2.0).floor(), ((h - side) / 2.0).floor()), CGSize::new(side, side));
    let square = CGImage::with_image_in_rect(Some(&whole), middle).context("not a picture")?;
    Ok(Picture { size, pixels: scaled(&square, size, size, false)?.iter().map(|p| p & 0xffffff).collect() })
}

impl Stamp {
    /// The app's cat.
    pub fn cat(w: i32) -> Stamp {
        let made = open(include_bytes!("../../assets/cat.png")).and_then(|i| {
            let (iw, ih) = (CGImage::width(Some(&i)) as i32, CGImage::height(Some(&i)) as i32);
            let h = (w * ih + iw / 2) / iw;
            Ok(Stamp { w, h, pixels: scaled(&i, w, h, true)? })
        });
        made.unwrap_or(Stamp { w: 0, h: 0, pixels: vec![] })
    }
}
