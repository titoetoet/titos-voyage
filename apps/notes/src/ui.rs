//! Notes' own drawing helpers, on top of ui crate's drawing kit (`ui::widgets`,
//! re-exported here, with its labels, centered text and word wrapping): checkboxes, and
//! the black and white framebuffer used while typing. Sizes of the text styles are in
//! tenths of a point.

use ui::color::{Color, BLACK, WHITE};
use ui::anyhow::Error;
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Point, Rectangle};
use ui::{pt, rect};
pub use ui::widgets::{px, style, sans, bold, font, metrics, text_width, draw_text, draw_icon,
                              draw_label, draw_centered, wrap_words, hline, rounded, outline, Metrics};

/// A checkbox `size` pixels wide, its top left corner at `origin`.
pub fn draw_checkbox(fb: &mut dyn Framebuffer, origin: Point, size: i32, checked: bool) {
    let r = rect![origin.x, origin.y, origin.x + size, origin.y + size];
    if checked {
        rounded(fb, &r, px(5.0), BLACK, None);
        let (w, t) = (size, px(3.5) as f32);
        let a = pt!(r.min.x + w / 5, r.min.y + w / 2);
        let b = pt!(r.min.x + w * 2 / 5, r.max.y - w / 4);
        let c = pt!(r.max.x - w / 5, r.min.y + w / 4);
        fb.draw_segment(a, b, t, t, WHITE);
        fb.draw_segment(b, c, t, t, WHITE);
    } else {
        fb.draw_rectangle(&r, WHITE);
        outline(fb, &r, px(5.0), px(3.0), BLACK);
    }
}

/// Draws on a framebuffer in black and white only: colors are rounded, glyphs and
/// antialiased edges thresholded. For text shown with the fast (A2) waveform, which
/// can only show black and white: when it's then drawn again normally, its edges
/// change, so a plain partial update redraws them in grays (no full, flashing, one).
pub struct MonoFb<'a>(pub &'a mut dyn Framebuffer);

fn mono(color: Color) -> Color {
    if color.gray() < 0xA0 { BLACK } else { WHITE }
}

impl Framebuffer for MonoFb<'_> {
    fn set_pixel(&mut self, x: u32, y: u32, color: Color) {
        self.0.set_pixel(x, y, mono(color));
    }

    fn set_blended_pixel(&mut self, x: u32, y: u32, color: Color, alpha: f32) {
        if alpha >= 0.5 {
            self.0.set_pixel(x, y, mono(color));
        }
    }

    fn draw_rectangle(&mut self, rect: &Rectangle, color: Color) {
        self.0.draw_rectangle(rect, mono(color));
    }

    fn draw_alpha_mask(&mut self, mask: &[u8], width: u32, height: u32, pt: Point, color: Color) {
        let color = mono(color);
        let (w, h) = (self.0.width() as i32, self.0.height() as i32);
        for y in 0..height as i32 {
            for x in 0..width as i32 {
                let (px, py) = (pt.x + x, pt.y + y);
                if px >= 0 && py >= 0 && px < w && py < h && mask[(y * width as i32 + x) as usize] >= 128 {
                    self.0.set_pixel(px as u32, py as u32, color);
                }
            }
        }
    }

    fn invert_region(&mut self, rect: &Rectangle) {
        self.0.invert_region(rect);
    }

    fn shift_region(&mut self, rect: &Rectangle, drift: u8) {
        self.0.shift_region(rect, drift);
    }

    fn update(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error> {
        self.0.update(rect, mode)
    }

    fn wait(&self, token: u32) -> Result<i32, Error> {
        self.0.wait(token)
    }

    fn save(&self, path: &str) -> Result<(), Error> {
        self.0.save(path)
    }

    fn set_rotation(&mut self, n: i8) -> Result<(u32, u32), Error> {
        self.0.set_rotation(n)
    }

    fn set_monochrome(&mut self, enable: bool) {
        self.0.set_monochrome(enable);
    }

    fn set_dithered(&mut self, enable: bool) {
        self.0.set_dithered(enable);
    }

    fn set_inverted(&mut self, enable: bool) {
        self.0.set_inverted(enable);
    }

    fn monochrome(&self) -> bool {
        self.0.monochrome()
    }

    fn dithered(&self) -> bool {
        self.0.dithered()
    }

    fn inverted(&self) -> bool {
        self.0.inverted()
    }

    fn width(&self) -> u32 {
        self.0.width()
    }

    fn height(&self) -> u32 {
        self.0.height()
    }
}
