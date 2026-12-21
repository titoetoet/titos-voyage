//! The day rhythm strip at the top of Light and night: a day from 0 to 24 h, the warmer
//! light of the evening (a ramp of grays from "warmer from" to "warmest at", then flat until
//! "back to normal at") in its upper lane, the night (dark pages, Wi-Fi off, from "night
//! from" to "morning at") in its lower lane, the times where things change above it and a
//! mark for now. Grays without text on them: drawn with a normal (Gui) update.

use ui::color::{Color, BLACK, GRAY04, GRAY06, GRAY08, GRAY10, GRAY12, WHITE};
use ui::font::Fonts;
use ui::framebuffer::Framebuffer;
use ui::geom::Rectangle;
use ui::{pt, rect};
use crate::ui::*;

/// The strip's height, in pixels at 300 DPI, with two lines of times above it.
const HEIGHT: f32 = 372.0;
const LABEL_H: f32 = 50.0;
const LANE: f32 = 50.0;

/// The evening's warmth: hours of the day (0 to 24).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Warm {
    pub start: f32,
    pub end: f32,
    pub morning: f32,
}

/// The night: from `start` to `morning`, and what happens then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Night {
    pub start: f32,
    pub morning: f32,
    pub dark: bool,
    pub wifi_off: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rhythm {
    pub warm: Option<Warm>,
    pub night: Option<Night>,
    /// Now, in hours.
    pub now: f32,
    /// The upper lane, for the warmth: not on a Kindle without warm light (Voyage, Oasis 2),
    /// where the strip is the night alone.
    pub warmth_lane: bool,
}

/// `"20:30"` → 20.5.
pub fn hours(time: &str) -> Option<f32> {
    let (h, m) = time.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then(|| h as f32 + m as f32 / 60.0)
}

/// From `a` to `b` going forward round the clock.
fn span(a: f32, b: f32) -> f32 {
    (b - a).rem_euclid(24.0)
}

impl Rhythm {
    /// How warm the light is at hour `h`, from 0 (normal) to 1 (the night's warmth).
    pub fn warmth_at(&self, h: f32) -> f32 {
        let Some(w) = self.warm else { return 0.0 };
        let d = span(w.start, h);
        let ramp = span(w.start, w.end);
        let plateau = span(w.end, w.morning);
        if d < ramp {
            d / ramp
        } else if d < ramp + plateau {
            1.0
        } else {
            0.0
        }
    }

    pub fn night_at(&self, h: f32) -> bool {
        self.night.is_some_and(|n| span(n.start, h) < span(n.start, n.morning))
    }

    /// Two lines for the times above the strip, none without a schedule.
    fn label_lines(&self) -> usize {
        if self.warm.is_none() && self.night.is_none() { 0 } else { 2 }
    }

    /// Its height, in pixels at 300 DPI.
    pub fn height(&self) -> f32 {
        HEIGHT - (2 - self.label_lines()) as f32 * LABEL_H - if self.warmth_lane { 0.0 } else { LANE }
    }

    /// The times where something changes, by hour, each label once.
    fn marks(&self) -> Vec<(f32, String)> {
        let mut marks: Vec<(f32, String)> = Vec::new();
        let label = |h: f32| format!("{:02}:{:02}", h as u32, ((h.fract() * 60.0).round() as u32).min(59));
        if let Some(w) = self.warm {
            marks.extend([w.start, w.end, w.morning].map(|h| (h, label(h))));
        }
        if let Some(n) = self.night {
            marks.extend([n.start, n.morning].map(|h| (h, label(h))));
        }
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        marks.dedup_by(|a, b| a.1 == b.1);
        marks
    }
}

/// A warmth (0 to 1) as a gray: white for normal light, mid gray for the warmest.
fn warm_gray(t: f32) -> Color {
    let v = 255.0 - t.clamp(0.0, 1.0) * (255.0 - 0x88 as f32);
    // On the screen's 16 levels.
    Color::Gray(((v / 17.0).round() * 17.0) as u8)
}

/// Draws the strip in `r` (`HEIGHT` high), on white.
pub fn draw(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, rhythm: &Rhythm) {
    let left = r.min.x + px(LIST_MARGIN);
    let right = r.max.x - px(LIST_MARGIN);
    let small = sans(56);
    let sm = metrics(fonts, &small);
    // The lanes' icons, then the day.
    let lane_icon = px(44.0);
    let x0 = left + px(64.0);
    let x1 = right;
    let width = (x1 - x0).max(1);
    let x_of = |h: f32| x0 + (h / 24.0 * width as f32).round() as i32;

    // The times above, on up to two lines when they're close.
    let label_h = px(LABEL_H);
    let bar_top = r.min.y + px(24.0) + rhythm.label_lines() as i32 * label_h + px(14.0);
    let lane = px(LANE);
    let lanes = if rhythm.warmth_lane { 2 } else { 1 };
    let bar = rect![x0, bar_top, x1, bar_top + lanes * lane];
    let night_top = bar.max.y - lane;
    let mut ends = [i32::MIN; 2];
    let mut labels = Vec::new();
    for (h, text) in rhythm.marks() {
        let x = x_of(h);
        let w = text_width(fonts, &small, &text);
        let lx = (x - w / 2).clamp(x0 - px(20.0), x1 - w);
        let line = if lx > ends[0] + px(12.0) { 0 } else if lx > ends[1] + px(12.0) { 1 } else { 0 };
        ends[line] = lx + w;
        let base = bar_top - px(14.0) - line as i32 * label_h - (label_h - sm.ascender) / 2 - px(6.0);
        vline(fb, x - px(1.0), base + px(10.0), bar_top, px(2.0).max(1), GRAY08);
        labels.push((text, lx, w, base));
    }
    // Over the ticks: a tick going up to the upper line passes behind the lower one.
    for (text, lx, w, base) in labels {
        fb.draw_rectangle(&rect![lx - px(6.0), base - sm.ascender - px(2.0), lx + w + px(6.0), base + px(8.0)], WHITE);
        draw_text(fb, fonts, &small, &text, lx, base, None, BLACK);
    }

    // The lanes: warmth above, night below.
    for x in bar.min.x..bar.max.x {
        let h = (x - x0) as f32 / width as f32 * 24.0;
        let t = rhythm.warmth_at(h);
        if t > 0.0 && rhythm.warmth_lane {
            fb.draw_rectangle(&rect![x, bar.min.y, x + 1, bar.min.y + lane], warm_gray(t));
        }
        if rhythm.night_at(h) {
            fb.draw_rectangle(&rect![x, night_top, x + 1, bar.max.y], GRAY04);
        }
    }
    // Every six hours, a faint line; the lanes apart; the frame.
    for h in [6.0, 12.0, 18.0] {
        let x = x_of(h);
        let warm_lane = rhythm.warmth_lane.then_some((bar.min.y, bar.min.y + lane, false));
        for (y0, y1, night) in warm_lane.into_iter().chain([(night_top, bar.max.y, true)]) {
            let on_dark = if night { rhythm.night_at(h) } else { rhythm.warmth_at(h) > 0.6 };
            vline(fb, x, y0 + px(8.0), y1 - px(8.0), px(2.0).max(1), if on_dark { GRAY08 } else { GRAY12 });
        }
    }
    if rhythm.warmth_lane {
        hline(fb, bar.min.x, bar.max.x, bar.min.y + lane - px(1.0), px(2.0).max(1), GRAY10);
    }
    outline(fb, &bar, px(10.0), px(3.0), BLACK);
    if rhythm.warmth_lane {
        draw_icon(fb, "thermometer", lane_icon, pt!(left + lane_icon / 2, bar.min.y + lane / 2), if rhythm.warm.is_some() { BLACK } else { GRAY10 });
    }
    draw_icon(fb, "moon", lane_icon, pt!(left + lane_icon / 2, bar.max.y - lane / 2), if rhythm.night.is_some() { BLACK } else { GRAY10 });

    // Now: a small triangle under the strip.
    let nx = x_of(rhythm.now);
    let tri = px(16.0);
    for i in 0..tri {
        hline(fb, nx - i, nx + i + 1, bar.max.y + px(6.0) + i, 1, BLACK);
    }

    // The hours.
    let scale_y = bar.max.y + px(6.0) + tri + px(8.0) + sm.ascender;
    let now = format!("now {:02}:{:02}", rhythm.now as u32, ((rhythm.now.fract() * 60.0) as u32).min(59));
    let now_w = text_width(fonts, &bold(56), &now);
    let now_x = (nx - now_w / 2).clamp(x0, x1 - now_w);
    draw_text(fb, fonts, &bold(56), &now, now_x, scale_y, None, BLACK);
    for h in [0u32, 6, 12, 18, 24] {
        let text = format!("{:02}", h);
        let w = text_width(fonts, &small, &text);
        let x = (x_of(h as f32) - w / 2).clamp(x0, x1 - w);
        // Not under "now".
        if x + w + px(16.0) < now_x || x > now_x + now_w + px(16.0) {
            draw_text(fb, fonts, &small, &text, x, scale_y, None, GRAY06);
        }
    }

    // What the lanes mean.
    let legend_y = scale_y + px(30.0);
    let lr = rect![left, legend_y, right, r.max.y - px(6.0)];
    let mut x = left;
    let swatch = |fb: &mut dyn Framebuffer, x: i32, color: Color| {
        let s = rect![x, lr.center().y - px(14.0), x + px(44.0), lr.center().y + px(14.0)];
        fb.draw_rectangle(&s, color);
        outline(fb, &s, px(4.0), px(2.0), BLACK);
    };
    if rhythm.warmth_lane {
        let warm_text = if rhythm.warm.is_some() { "Warmer light" } else { "Warm evenings off" };
        swatch(fb, x, if rhythm.warm.is_some() { warm_gray(0.7) } else { WHITE });
        x += px(60.0);
        x += draw_label(fb, fonts, &sans(60), warm_text, &lr, x, GRAY04) + px(40.0);
    }
    let night_text = match rhythm.night {
        Some(Night { dark: true, wifi_off: true, .. }) => "Night: dark pages, Wi-Fi off",
        Some(Night { dark: true, .. }) => "Night: dark pages",
        Some(_) => "Night: Wi-Fi off",
        None => "Nothing at night",
    };
    swatch(fb, x, if rhythm.night.is_some() { GRAY04 } else { WHITE });
    x += px(60.0);
    draw_label(fb, fonts, &sans(60), night_text, &lr, x, GRAY04);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rhythm() -> Rhythm {
        Rhythm { warm: Some(Warm { start: 20.0, end: 23.0, morning: 7.0 }),
                 night: Some(Night { start: 22.0, morning: 7.0, dark: true, wifi_off: false }), now: 12.0,
                 warmth_lane: true }
    }

    #[test]
    fn times() {
        assert_eq!(hours("20:30"), Some(20.5));
        assert_eq!(hours("07:00"), Some(7.0));
        assert_eq!(hours("24:00"), None);
        assert_eq!(hours("x"), None);
    }

    #[test]
    fn warmth_wraps_round_midnight() {
        let r = rhythm();
        assert_eq!(r.warmth_at(12.0), 0.0);
        assert_eq!(r.warmth_at(20.0), 0.0);
        assert!((r.warmth_at(21.5) - 0.5).abs() < 1e-6);
        assert_eq!(r.warmth_at(23.5), 1.0);
        assert_eq!(r.warmth_at(3.0), 1.0);
        assert_eq!(r.warmth_at(7.5), 0.0);
        assert!(r.night_at(23.0) && r.night_at(6.9) && !r.night_at(7.1) && !r.night_at(21.9));
        let off = Rhythm { warm: None, night: None, now: 0.0, warmth_lane: true };
        assert_eq!(off.warmth_at(23.0), 0.0);
        assert!(!off.night_at(23.0));
    }

    #[test]
    fn marks_once_each() {
        // 07:00 is both mornings: one label.
        let m: Vec<String> = rhythm().marks().into_iter().map(|(_, t)| t).collect();
        assert_eq!(m, ["07:00", "20:00", "22:00", "23:00"]);
    }

    #[test]
    fn night_alone() {
        // No warm light (Voyage, Oasis 2): one lane less.
        let r = Rhythm { warm: None, warmth_lane: false, ..rhythm() };
        assert_eq!(r.height(), HEIGHT - LANE);
    }
}
