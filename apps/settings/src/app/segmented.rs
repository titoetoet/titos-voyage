//! A choice of two to four, made in place: a pill split in equal segments, the chosen one
//! filled in black. No gray behind the text (fast updates leave ghosts on gray).

use ui::color::{BLACK, GRAY10, WHITE};
use ui::font::Fonts;
use ui::framebuffer::Framebuffer;
use ui::geom::{Point, Rectangle};
use ui::rect;
use crate::ui::*;

/// Its height, in pixels at 300 DPI.
pub const HEIGHT: f32 = 84.0;
const PAD: f32 = 34.0;
const LABEL: ui::font::Style = sans(66);
const CHOSEN: ui::font::Style = bold(66);

pub struct Segmented<'a> {
    pub options: &'a [String],
    pub chosen: usize,
}

impl Segmented<'_> {
    /// The width it wants: every segment as wide as the widest label.
    pub fn width(&self, fonts: &mut Fonts) -> i32 {
        let widest = self.options.iter().map(|o| text_width(fonts, &CHOSEN, o)).max().unwrap_or(0);
        self.options.len() as i32 * (widest + 2 * px(PAD))
    }

    /// The segments of `r`, left to right.
    pub fn segments(&self, r: &Rectangle) -> Vec<Rectangle> {
        let n = self.options.len().max(1) as i32;
        let w = r.width() as i32;
        (0..n).map(|i| rect![r.min.x + w * i / n, r.min.y, r.min.x + w * (i + 1) / n, r.max.y]).collect()
    }

    /// The segment at `p`, anywhere in the height of `row` (a generous target).
    pub fn hit(&self, r: &Rectangle, row: &Rectangle, p: Point) -> Option<usize> {
        if p.x < r.min.x - px(12.0) || p.x >= r.max.x + px(12.0) || !row.includes(p) {
            return None;
        }
        let x = p.x.clamp(r.min.x, r.max.x - 1);
        self.segments(r).iter().position(|s| x >= s.min.x && x < s.max.x)
    }

    pub fn draw(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) {
        let radius = r.height() as i32 / 2;
        let thick = px(3.0).max(1);
        let segments = self.segments(r);
        for (i, (s, label)) in segments.iter().zip(self.options).enumerate() {
            if i == self.chosen {
                // Inset a little, so the frame shows round it.
                let inset = thick + px(4.0);
                let fill = rect![s.min.x + if i == 0 { inset } else { px(4.0) }, s.min.y + inset,
                                 s.max.x - if i + 1 == segments.len() { inset } else { px(4.0) }, s.max.y - inset];
                rounded(fb, &fill, (radius - inset).max(1), BLACK, None);
                draw_centered(fb, fonts, &CHOSEN, label, s, WHITE);
            } else {
                draw_centered(fb, fonts, &LABEL, label, s, BLACK);
            }
            // Between two segments that aren't chosen, a faint divider.
            if i > 0 && i != self.chosen && i - 1 != self.chosen {
                vline(fb, s.min.x, s.min.y + px(18.0), s.max.y - px(18.0), px(2.0).max(1), GRAY10);
            }
        }
        outline(fb, r, radius, thick, BLACK);
    }
}
