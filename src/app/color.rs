//! The panel's own colour, if the user wants one: some to choose from, and a bar with all the
//! others. Without one, the colours come from the album cover.

use super::*;

use crate::draw::{hsv, to_hsv};

/// What there is to choose from. Each is the accent; the background is made from it.
pub(super) const THEMES: [(&str, u32); 10] = [
    ("Pink", 0xff8ac2),
    ("Red", 0xff7a78),
    ("Orange", 0xffa968),
    ("Yellow", 0xffdc72),
    ("Green", 0x8ae38c),
    ("Teal", 0x6be0d0),
    ("Sky", 0x7accff),
    ("Blue", 0x8ca2ff),
    ("Purple", 0xc698ff),
    ("Gray", 0xe6e6ec),
];
/// In one line.
pub(super) const IN_LINE: usize = 5;

/// The colour at a place on the bar, 0 to 1.
fn on_bar(at: f32) -> u32 {
    hsv([at * 359.9, 0.47, 1.0])
}

pub(super) fn saved_theme(text: &str) -> Option<u32> {
    let c = setting::<String>(text, "color")?;
    u32::from_str_radix(&c, 16).ok().filter(|_| c.len() == 6)
}

impl App {
    /// The accent, before it's made to fit what's behind it.
    pub(super) fn natural(&self) -> u32 {
        self.theme.or(self.art.as_deref().map(|a| a.accent)).unwrap_or(draw::CREAM)
    }

    /// How it looks without glass.
    pub(super) fn plain_look(&self) -> Look {
        let (w, h) = (self.px(WIDTH), self.px(HEIGHT));
        match self.theme {
            Some(c) => Look::plain(c, w, h),
            None => Look::new(self.art.as_deref().map(|a| (a.wash, a.accent)), w, h),
        }
    }

    pub(super) fn set_theme(&mut self, color: Option<u32>) {
        if self.theme != color {
            self.theme = color;
            self.recolor();
        }
    }

    /// The colours come from something else now.
    pub(super) fn recolor(&mut self) {
        let Some(bright) = self.shine else { return self.set_look(self.plain_look()) };
        self.accent = self.natural();
        self.look.accent = draw::over(self.accent, bright);
        self.make_blank();
        self.redraw();
        self.nudge();
        // The glass takes them on, bit by bit.
        if self.open {
            self.look_behind(glass::Why::Watch);
        }
    }

    /// The bar was pressed or dragged to here.
    pub(super) fn slide_color(&mut self, at: f32) {
        self.set_theme(Some(on_bar(at)));
    }

    pub(super) fn theme_name(&self) -> &'static str {
        match self.theme {
            None => "From the cover",
            Some(c) => THEMES.iter().find(|t| t.1 == c).map_or("My color", |t| t.0),
        }
    }

    pub(super) fn swatch(&self, i: usize) -> Rc {
        let r = self.option(Opt::Swatches(i / IN_LINE));
        if r.w == 0 {
            return r;
        }
        let (side, d) = (self.px(10), self.px(32));
        let each = (r.w - 2 * side) as f32 / IN_LINE as f32;
        Rc { x: r.x + side + (each * ((i % IN_LINE) as f32 + 0.5)) as i32 - d / 2, ..r.middle(d) }
    }

    pub(super) fn hue_bar(&self) -> Rc {
        let (r, side, h) = (self.option(Opt::Hue), self.px(20), self.px(28));
        if r.w == 0 { r } else { Rc { x: r.x + side, w: r.w - 2 * side, y: r.y + (r.h - h) / 2, h } }
    }

    pub(super) fn paint_swatches(&self, c: &mut Canvas, line: usize) {
        for (i, &(_, color)) in THEMES.iter().enumerate().skip(line * IN_LINE).take(IN_LINE) {
            let r = self.swatch(i);
            let chosen = self.theme == Some(color);
            let dot = r.grown(-self.px(if chosen { 5 } else if self.hover == Hit::Swatch(i) { 2 } else { 4 }));
            c.round(dot, dot.w as f32 / 2.0, color, 1.0);
            if chosen {
                c.ring(r, r.w as f32 / 2.0, self.px(2) as f32, WHITE);
            }
        }
    }

    pub(super) fn paint_hues(&self, c: &mut Canvas) {
        let r = self.hue_bar();
        let thick = self.px(12);
        let track = Rc { y: r.y + (r.h - thick) / 2, h: thick, ..r };
        c.each_across(track, thick as f32 / 2.0, on_bar);
        // Where the colour is on it. (Gray isn't.)
        let Some((theme, [hue, strength, _])) = self.theme.map(|t| (t, to_hsv(t))).filter(|t| t.1[1] > 0.1) else { return };
        let d = self.px(if self.drag == Some(Hit::Hue) || self.hover == Hit::Hue { 24 } else { 20 });
        let k = Rc { x: r.x + (r.w as f32 * hue / 360.0) as i32 - d / 2, y: r.y + (r.h - d) / 2, w: d, h: d };
        c.shadow(k, d as f32 / 2.0, self.px(5), 0.35);
        c.round(k, d as f32 / 2.0, WHITE, 1.0);
        let inside = k.grown(-self.px(3));
        c.round(inside, inside.w as f32 / 2.0, if strength > 0.0 { theme } else { WHITE }, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_kept_as_it_was() {
        assert_eq!(["", "color=cover\n", "color=ff8ec8\n", "volume=0.70\ncolor=00ff00\nx=1\n", "color=pink\n", "color=ff8ec8ff\n"].map(saved_theme), [None, None, Some(0xff8ec8), Some(0x00ff00), None, None]);
    }

    #[test]
    fn text_can_be_read_on_every_theme() {
        let bar = (0..=36).map(|i| on_bar(i as f32 / 36.0));
        for color in THEMES.iter().map(|t| t.1).chain(bar) {
            let look = Look::plain(color, 300, 430);
            for &b in look.back.iter().step_by(997) {
                for (text, least) in [(WHITE, 5.5), (look.dim, 4.5), (look.accent, 3.5)] {
                    assert!(draw::contrast(b, text) > least, "{text:06x} on {b:06x} from {color:06x}");
                }
            }
            assert!(draw::contrast(look.field, draw::hint(look.field)) > 4.5 && draw::contrast(look.card, look.accent) > 3.5, "{color:06x}");
        }
    }
}
