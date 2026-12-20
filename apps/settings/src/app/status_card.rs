//! The card at the top of the main page: what the Kindle is like now. The battery, with a
//! big number and how long it lasts; the storage, with a bar; and a line with the Wi-Fi
//! network and the Bluetooth device. Each part opens its page.

use ui::color::{BLACK, GRAY06, GRAY12};
use ui::font::Fonts;
use ui::framebuffer::Framebuffer;
use ui::geom::Rectangle;
use ui::{pt, rect};
use crate::ui::*;

/// Its height, in pixels at 300 DPI.
pub const HEIGHT: f32 = 404.0;
const LINE_H: f32 = 108.0;

pub struct Card {
    /// `78%`, or `?`.
    pub battery: String,
    /// `Enough for about 9 days`, `Charging`…
    pub battery_note: String,
    pub charging: bool,
    /// `4.9 GB free`, or `Measuring…`.
    pub storage: String,
    /// `1.4 GB of 6.3 GB used`.
    pub storage_note: String,
    /// The share used, when known.
    pub used: Option<f32>,
    pub wifi: String,
    pub wifi_on: bool,
    pub bluetooth: String,
    pub bluetooth_on: bool,
}

/// The card's frame in the row `r`.
fn frame(r: &Rectangle) -> Rectangle {
    let m = px(LIST_MARGIN);
    rect![r.min.x + m - px(8.0), r.min.y + px(18.0), r.max.x - m + px(8.0), r.max.y - px(22.0)]
}

/// Where to tap: the battery, the storage, the connections' line.
pub fn zones(r: &Rectangle) -> [Rectangle; 3] {
    let f = frame(r);
    let line_top = f.max.y - px(LINE_H);
    let mid = f.center().x;
    [rect![f.min.x, f.min.y, mid, line_top], rect![mid, f.min.y, f.max.x, line_top], rect![f.min.x, line_top, f.max.x, f.max.y]]
}

pub fn draw(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, card: &Card) {
    let f = frame(r);
    let [bz, sz, lz] = zones(r);
    let pad = px(40.0);
    let thin = px(2.0).max(1);

    // The battery: a big number, the icon beside it, how long it lasts below.
    let big = bold(200);
    let bm = metrics(fonts, &big);
    let base = bz.min.y + px(48.0) + bm.ascender;
    let x = bz.min.x + pad;
    let w = draw_text(fb, fonts, &big, &card.battery, x, base, None, BLACK);
    draw_icon(fb, if card.charging { "bolt" } else { "battery" }, px(64.0), pt!(x + w + px(50.0), base - bm.x_height / 2), BLACK);
    let note = sans(64);
    let lines = wrap_words(fonts, &note, &card.battery_note, bz.width() as i32 - 2 * pad);
    let nm = metrics(fonts, &note);
    let mut y = base + px(30.0) + nm.ascender;
    for line in lines.iter().take(2) {
        draw_text(fb, fonts, &note, line, x, y, None, GRAY06);
        y += nm.line_height;
    }

    vline(fb, sz.min.x, sz.min.y + px(36.0), sz.max.y - px(28.0), thin, GRAY12);

    // The storage: what's free, a bar of what's used.
    let x = sz.min.x + pad;
    let right = sz.max.x - pad;
    let title = bold(96);
    let tm = metrics(fonts, &title);
    let base = sz.min.y + px(64.0) + tm.ascender;
    draw_text(fb, fonts, &title, &card.storage, x, base, Some(right - x), BLACK);
    let bar = rect![x, base + px(36.0), right, base + px(36.0) + px(34.0)];
    if let Some(used) = card.used {
        let w = (bar.width() as f32 * used.clamp(0.0, 1.0)).round() as i32;
        if w > 0 {
            rounded(fb, &rect![bar.min.x, bar.min.y, bar.min.x + w, bar.max.y], px(8.0), BLACK, None);
        }
    }
    outline(fb, &bar, px(8.0), px(3.0), BLACK);
    let base = bar.max.y + px(24.0) + nm.ascender;
    draw_text(fb, fonts, &note, &card.storage_note, x, base, Some(right - x), GRAY06);

    // The connections.
    hline(fb, f.min.x + px(20.0), f.max.x - px(20.0), lz.min.y, thin, GRAY12);
    let st = sans(68);
    let mut x = lz.min.x + pad;
    let icon = px(50.0);
    let half = (lz.width() as i32 - 2 * pad - px(60.0)) / 2;
    for (name, label, on) in [("wifi", &card.wifi, card.wifi_on), ("bluetooth", &card.bluetooth, card.bluetooth_on)] {
        draw_icon(fb, if name == "wifi" && !on { "wifi-off" } else { name }, icon, pt!(x + icon / 2, lz.center().y), if on { BLACK } else { GRAY06 });
        let tx = x + icon + px(20.0);
        let mm = metrics(fonts, &st);
        draw_text(fb, fonts, &st, label, tx, lz.center().y + mm.x_height / 2, Some(half - icon - px(36.0)), if on { BLACK } else { GRAY06 });
        x += half;
    }
    draw_icon(fb, "chevron-right", px(44.0), pt!(lz.max.x - pad + px(4.0), lz.center().y), BLACK);

    outline(fb, &f, px(24.0), px(3.0), BLACK);
}
