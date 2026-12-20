//! Drawing the rows: the shared list rows of the ui crate (`ListRow`) for links, switches,
//! choices and information, and the rows of Settings' own: the status card, the day's
//! rhythm, choices made in place, Wi-Fi networks, pictures, storage, forms.

use std::path::Path;
use ui::color::{Color, BLACK, WHITE, GRAY06, GRAY07, GRAY08, GRAY10, GRAY12, GRAY14};
use ui::device::CURRENT_DEVICE;
use ui::font::Fonts;
use ui::framebuffer::Framebuffer;
use ui::geom::{Point, Rectangle};
use ui::image::Image;
use ui::{pt, rect};
use crate::sys;
use super::*;

/// Where a choice made in place goes: on the title's line when it fits, else below it.
pub(super) struct ChoiceGeometry {
    pub title_center: i32,
    pub control: Rectangle,
    pub sub_baseline: i32,
}

fn choice_fits(fonts: &mut Fonts, width: i32, title: &str, options: &[String]) -> bool {
    let seg = Segmented { options, chosen: 0 };
    text_width(fonts, &bold(TITLE_SIZE), title) + px(40.0) + seg.width(fonts) <= width
}

/// The height of a choice row.
pub(super) fn choice_height(fonts: &mut Fonts, row_width: i32, title: &str, sub: bool, options: &[String]) -> i32 {
    let width = row_width - 2 * px(MARGIN) - px(TEXT_X);
    px(match (choice_fits(fonts, width, title, options), sub) {
        (true, false) => ROW,
        (true, true) => 180.0,
        (false, false) => 214.0,
        (false, true) => 264.0,
    })
}

pub(super) fn choice_geometry(fonts: &mut Fonts, r: &Rectangle, title: &str, sub: bool, options: &[String]) -> ChoiceGeometry {
    let left = r.min.x + px(MARGIN) + px(TEXT_X);
    let right = r.max.x - px(MARGIN);
    let h = px(segmented::HEIGHT);
    if choice_fits(fonts, right - left, title, options) {
        let seg_w = Segmented { options, chosen: 0 }.width(fonts);
        let cy = r.min.y + if sub { px(70.0) } else { r.height() as i32 / 2 };
        ChoiceGeometry { title_center: cy, control: rect![right - seg_w, cy - h / 2, right, cy + h / 2], sub_baseline: cy + px(84.0) }
    } else {
        let cy = r.min.y + px(58.0);
        let top = r.min.y + px(104.0);
        ChoiceGeometry { title_center: cy, control: rect![left, top, right, top + h], sub_baseline: top + h + px(58.0) }
    }
}

/// The button of a pack's row (Download, Update, Remove): at the right, before the ring
/// when the pack can be chosen.
pub(super) fn pack_button(fonts: &mut Fonts, r: &Rectangle, label: &str, ring: bool) -> Rectangle {
    let right = r.max.x - px(MARGIN) - if ring { px(54.0) + px(32.0) } else { 0 };
    let w = text_width(fonts, &bold(SUB_SIZE), label) + px(56.0);
    let h = px(76.0);
    let cy = r.center().y;
    rect![right - w, cy - h / 2, right, cy + h - h / 2]
}

impl SettingsApp {
    pub(super) fn row_height(&self, row: &Row, fonts: &mut Fonts) -> i32 {
        match &row.kind {
            Kind::Nav { big: true, .. } => px(MAIN_ROW),
            Kind::Nav { sub, .. } | Kind::Toggle { sub, .. } | Kind::Radio { sub, .. } => px(if sub.is_some() { ROW_SUB } else { ROW }),
            Kind::Choice { title, sub, options, .. } => choice_height(fonts, self.rect.width() as i32, title, sub.is_some(), options),
            Kind::Status => px(status_card::HEIGHT),
            Kind::Rhythm => px(self.rhythm().height()),
            Kind::Hint { text, .. } => {
                let width = self.rect.width() as i32 - 2 * px(MARGIN) - px(84.0);
                let lines = wrap_words(fonts, &sans(SUB_SIZE), text, width).len().max(1);
                lines as i32 * metrics(fonts, &sans(SUB_SIZE)).line_height + px(52.0)
            },
            Kind::Section(_) => px(SECTION_H),
            Kind::Current { .. } => px(150.0),
            Kind::Net { .. } => px(NET_ROW),
            Kind::Info { .. } => px(INFO_ROW),
            Kind::Picture { .. } => px(PICTURE_ROW),
            Kind::Pack { .. } => px(ROW_SUB),
            Kind::Layout { .. } => px(PICTURE_ROW),
            Kind::Sketch(_) => px(SKETCH_H),
            Kind::Storage => px(560.0),
            Kind::Text(text) => {
                let lines = wrap_words(fonts, &sans(SUB_SIZE), text, self.rect.width() as i32 - 2 * px(MARGIN)).len().max(1);
                lines as i32 * metrics(fonts, &sans(SUB_SIZE)).line_height + px(56.0)
            },
            Kind::Field { .. } => px(190.0),
            Kind::Button { .. } => px(160.0),
        }
    }

    pub(super) fn render_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle, row: &Row) {
        let m = px(MARGIN);
        let left = r.min.x + m;
        let right = r.max.x - m;
        let icon_c = |r: &Rectangle| pt!(left + px(ICON) / 2, r.center().y);
        let text_x = left + px(TEXT_X);
        let mut sep_x = text_x;
        let sep = |s: Separator| if row.last { Separator::None } else { s };
        match &row.kind {
            Kind::Nav { icon, title, sub, value, chevron, big, dim } => {
                let mut lr = ListRow::new(title).icon(icon).subtitle(sub.as_deref()).value(value.as_deref()).dim(*dim)
                    .size(if *big { RowSize::Big } else { RowSize::Normal });
                if *chevron {
                    lr = lr.chevron();
                }
                lr.separator(sep(Separator::Text)).draw(fb, fonts, &r);
                return;
            },
            Kind::Toggle { icon, title, sub, on } => {
                ListRow::new(title).icon(icon).subtitle(sub.as_deref()).control(Control::Switch(*on))
                    .separator(sep(Separator::Text)).draw(fb, fonts, &r);
                return;
            },
            Kind::Choice { icon, title, sub, options, chosen, .. } => {
                let g = choice_geometry(fonts, &r, title, sub.is_some(), options);
                draw_icon(fb, icon, px(ICON), pt!(left + px(ICON) / 2, g.title_center), BLACK);
                let ts = bold(TITLE_SIZE);
                let tm = metrics(fonts, &ts);
                draw_text(fb, fonts, &ts, title, text_x, g.title_center + tm.x_height / 2, Some(g.control.min.x.max(right) - text_x), BLACK);
                Segmented { options, chosen: *chosen }.draw(fb, fonts, &g.control);
                if let Some(sub) = sub {
                    draw_text(fb, fonts, &sans(SUB_SIZE), sub, text_x, g.sub_baseline, Some(right - text_x), GRAY06);
                }
            },
            Kind::Status => {
                status_card::draw(fb, fonts, &r, &self.card());
                sep_x = i32::MAX;
            },
            Kind::Rhythm => {
                rhythm::draw(fb, fonts, &r, &self.rhythm());
                sep_x = i32::MAX;
            },
            Kind::Hint { icon, text } => {
                let st = sans(SUB_SIZE);
                let mm = metrics(fonts, &st);
                let lines = wrap_words(fonts, &st, text, right - left - px(84.0));
                let block = lines.len() as i32 * mm.line_height;
                let mut y = r.center().y - block / 2 + mm.ascender - px(4.0);
                draw_icon(fb, icon, px(48.0), pt!(left + px(24.0), r.center().y), GRAY06);
                for line in lines {
                    draw_text(fb, fonts, &st, &line, left + px(84.0), y, None, GRAY06);
                    y += mm.line_height;
                }
                sep_x = i32::MAX;
            },
            Kind::Section(title) => {
                draw_section(fb, fonts, &r, title);
                sep_x = i32::MAX;
            },
            Kind::Current { essid, state } => {
                let card = rect![left - px(6.0), r.min.y + px(10.0), right + px(6.0), r.max.y - px(10.0)];
                rounded(fb, &card, px(18.0), GRAY14, None);
                draw_icon(fb, "wifi", px(ICON), icon_c(&card), BLACK);
                draw_icon(fb, "info", px(52.0), pt!(right - px(26.0), card.center().y), BLACK);
                self.title_sub(fb, fonts, &card, text_x, right - px(70.0), essid, Some(state), TITLE_SIZE, BLACK);
                sep_x = i32::MAX;
            },
            Kind::Net { essid, secured, signal, signal_max } => {
                let x = left + px(28.0);
                if *signal_max > 0 {
                    draw_wifi_bars(fb, pt!(x + px(22.0), r.center().y), *signal, *signal_max);
                } else {
                    draw_icon(fb, "wifi", px(46.0), pt!(x + px(22.0), r.center().y), GRAY07);
                }
                draw_icon(fb, "chevron-right", px(42.0), pt!(right - px(18.0), r.center().y), BLACK);
                if *secured {
                    draw_icon(fb, "lock", px(40.0), pt!(right - px(96.0), r.center().y), BLACK);
                }
                draw_label(fb, fonts, &sans(TITLE_SIZE), essid, &rect![r.min.x, r.min.y, right - px(140.0), r.max.y], x + px(84.0), BLACK);
                sep_x = x + px(84.0);
            },
            Kind::Info { label, value } => {
                ListRow::new(label).regular().value(value.as_str()).separator(sep(Separator::Full)).draw(fb, fonts, &r);
                return;
            },
            Kind::Radio { title, sub, on } => {
                ListRow::new(title).regular().subtitle(sub.as_deref()).control(Control::Radio(*on))
                    .separator(sep(Separator::Full)).draw(fb, fonts, &r);
                return;
            },
            Kind::Pack { title, sub, on, button, dim } => {
                let mut max_x = right;
                if let Some(on) = on {
                    let size = px(54.0);
                    draw_radio(fb, pt!(right - size / 2, r.center().y), size, *on);
                    max_x = right - size - px(32.0);
                }
                if let Some((label, _)) = button {
                    let b = pack_button(fonts, &r, label, on.is_some());
                    rounded(fb, &b, b.height() as i32 / 2, WHITE, Some((px(3.0).max(1), BLACK)));
                    draw_centered(fb, fonts, &bold(SUB_SIZE), label, &b, BLACK);
                    max_x = b.min.x - px(28.0);
                }
                self.title_sub(fb, fonts, &r, left, max_x, title, Some(sub), CHOICE_SIZE, if *dim { GRAY08 } else { BLACK });
                sep_x = left;
            },
            Kind::Picture { path, title, sub, on } => {
                let size = px(54.0);
                draw_radio(fb, pt!(right - size / 2, r.center().y), size, *on);
                let ring = rect![right - size, r.min.y, right, r.max.y];
                let th = px(THUMB_H);
                let (sw, sh) = CURRENT_DEVICE.dims;
                let tw = th * sw as i32 / sh as i32;
                let frame = rect![left + px(4.0), r.center().y - th / 2, left + px(4.0) + tw, r.center().y + th / 2];
                self.draw_thumb(fb, path, &frame);
                let x = frame.max.x + px(36.0);
                self.title_sub(fb, fonts, &r, x, ring.min.x - px(24.0), title, Some(sub), CHOICE_SIZE, BLACK);
                sep_x = left;
            },
            Kind::Layout { sketch, title, sub, on, button } => {
                let mut max_x = right;
                if let Some(on) = on {
                    let size = px(54.0);
                    draw_radio(fb, pt!(right - size / 2, r.center().y), size, *on);
                    max_x = right - size - px(32.0);
                }
                if let Some((label, _)) = button {
                    let b = pack_button(fonts, &r, label, on.is_some());
                    rounded(fb, &b, b.height() as i32 / 2, WHITE, Some((px(3.0).max(1), BLACK)));
                    draw_centered(fb, fonts, &bold(SUB_SIZE), label, &b, BLACK);
                    max_x = b.min.x - px(28.0);
                }
                let th = px(THUMB_H);
                let (sw, sh) = CURRENT_DEVICE.dims;
                let tw = th * sw as i32 / sh as i32;
                let frame = rect![left + px(4.0), r.center().y - th / 2, left + px(4.0) + tw, r.center().y + th / 2];
                draw_sketch(fb, fonts, &frame, sketch.as_ref(), false);
                self.title_sub(fb, fonts, &r, frame.max.x + px(36.0), max_x, title, Some(sub), CHOICE_SIZE, BLACK);
                sep_x = left;
            },
            Kind::Sketch(sketch) => {
                let h = r.height() as i32 - px(40.0);
                let (sw, sh) = CURRENT_DEVICE.dims;
                let w = h * sw as i32 / sh as i32;
                let x = r.center().x - w / 2;
                draw_sketch(fb, fonts, &rect![x, r.min.y + px(20.0), x + w, r.min.y + px(20.0) + h], sketch.as_ref(), true);
                sep_x = i32::MAX;
            },
            Kind::Storage => {
                self.render_storage(fb, fonts, &r);
                sep_x = left;
            },
            Kind::Text(text) => {
                let st = sans(SUB_SIZE);
                let mm = metrics(fonts, &st);
                let mut y = r.min.y + px(28.0) + mm.ascender;
                for line in wrap_words(fonts, &st, text, right - left) {
                    draw_text(fb, fonts, &st, &line, left, y, None, GRAY06);
                    y += mm.line_height;
                }
                sep_x = i32::MAX;
            },
            Kind::Field { label, text, focused, secret, show } => {
                let st = sans(SUB_SIZE);
                draw_text(fb, fonts, &st, label, left, r.min.y + px(52.0), None, GRAY06);
                let field = rect![left, r.min.y + px(72.0), right, r.max.y - px(14.0)];
                text.render(fb, fonts, &field, *focused, *secret && !*show);
                sep_x = i32::MAX;
            },
            Kind::Button { title } => {
                let b = rect![left, r.min.y + px(28.0), right, r.max.y - px(28.0)];
                // Nothing to do (in use, on its way): an outline.
                if row.action.is_some() {
                    rounded(fb, &b, px(18.0), BLACK, None);
                    draw_centered(fb, fonts, &bold(TITLE_SIZE), title, &b, WHITE);
                } else {
                    rounded(fb, &b, px(18.0), WHITE, Some((px(3.0).max(1), GRAY08)));
                    draw_centered(fb, fonts, &bold(TITLE_SIZE), title, &b, GRAY06);
                }
                sep_x = i32::MAX;
            },
        }
        if !row.last && sep_x < right {
            let line = px(2.0).max(1);
            hline(fb, sep_x, right, r.max.y - line, line, GRAY12);
        }
    }

    /// The picture fitted in `frame`, on white, with a thin border.
    fn draw_thumb(&self, fb: &mut dyn Framebuffer, path: &Path, frame: &Rectangle) {
        fb.draw_rectangle(frame, WHITE);
        let mut thumbs = self.thumbs.lock().unwrap();
        let thumb = thumbs.entry(path.to_path_buf()).or_insert_with(|| {
            let image = Image::open(path)?;
            let (w, h) = image.dims();
            let scale = (frame.width() as f32 / w).min(frame.height() as f32 / h);
            image.pixmap(scale, CURRENT_DEVICE.color_samples())
        });
        match thumb {
            Some(pixmap) => {
                let pt = pt!(frame.min.x + (frame.width() as i32 - pixmap.width as i32) / 2,
                             frame.min.y + (frame.height() as i32 - pixmap.height as i32) / 2);
                fb.draw_pixmap(pixmap, pt);
                if fb.inverted() {
                    fb.invert_region(&(pixmap.rect() + pt));
                }
            },
            None => draw_icon(fb, "image", px(ICON), frame.center(), GRAY08),
        }
        outline(fb, frame, 0, px(2.0).max(1), GRAY10);
    }

    #[allow(clippy::too_many_arguments)]
    fn title_sub(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, x: i32, max_x: i32,
                 title: &str, sub: Option<&str>, size: u32, color: Color) {
        // Choices are in regular weight, like the values.
        let ts = if size == CHOICE_SIZE { sans(size) } else { bold(size) };
        let ss = sans(SUB_SIZE);
        let tm = metrics(fonts, &ts);
        let width = Some((max_x - x).max(px(40.0)));
        match sub {
            Some(sub) => {
                let sm = metrics(fonts, &ss);
                let gap = px(16.0);
                let block = tm.x_height + gap + sm.ascender + tm.ascender - tm.x_height;
                let base1 = r.center().y - block / 2 + tm.ascender;
                draw_text(fb, fonts, &ts, title, x, base1, width, color);
                draw_text(fb, fonts, &ss, sub, x, base1 + gap + sm.ascender + px(6.0), width, GRAY06);
            },
            None => {
                draw_text(fb, fonts, &ts, title, x, r.center().y + tm.x_height / 2, width, color);
            },
        }
    }

    fn render_storage(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) {
        let m = px(MARGIN);
        let (left, right) = (r.min.x + m, r.max.x - m);
        let head = rect![r.min.x, r.min.y + px(10.0), r.max.x, r.min.y + px(150.0)];
        draw_icon(fb, "database", px(66.0), pt!(left + px(ICON) / 2 + px(4.0), head.center().y), BLACK);
        let Some(s) = &self.data.storage else {
            self.title_sub(fb, fonts, &head, left + px(TEXT_X), right, "Internal storage", Some("Measuring…"), MAIN_TITLE_SIZE, BLACK);
            return;
        };
        let sub = format!("{} of {} used", sys::human_size(s.used), sys::human_size(s.total));
        self.title_sub(fb, fonts, &head, left + px(TEXT_X), right, "Internal storage", Some(&sub), MAIN_TITLE_SIZE, BLACK);
        let other = s.used.saturating_sub(s.documents + s.apps);
        let parts: [(&str, u64, Color); 4] = [("Books & Documents", s.documents, BLACK), ("Apps", s.apps, GRAY06),
                                              ("Other", other, GRAY10), ("Available", s.free, WHITE)];
        let bar = rect![left, head.max.y + px(18.0), right, head.max.y + px(58.0)];
        let total = s.total.max(1) as f64;
        let mut x = bar.min.x;
        let bw = bar.width() as f64;
        for (_, size, color) in &parts[..3] {
            let w = (*size as f64 / total * bw).round() as i32;
            fb.draw_rectangle(&rect![x, bar.min.y, (x + w).min(bar.max.x), bar.max.y], *color);
            x += w;
        }
        outline(fb, &bar, px(8.0), px(3.0), BLACK);
        let mut y = bar.max.y + px(36.0);
        let st = sans(SUB_SIZE.max(68));
        for (name, size, color) in parts {
            let row = rect![left, y, right, y + px(64.0)];
            let sq = rect![left + px(4.0), row.center().y - px(14.0), left + px(32.0), row.center().y + px(14.0)];
            fb.draw_rectangle(&sq, color);
            outline(fb, &sq, px(3.0), px(2.0), BLACK);
            draw_label(fb, fonts, &st, name, &row, left + px(60.0), BLACK);
            let v = sys::human_size(size);
            let w = text_width(fonts, &st, &v);
            draw_label(fb, fonts, &st, &v, &row, right - w, BLACK);
            y += px(64.0);
        }
        if let Some(u) = s.system {
            let row = rect![left, y + px(8.0), right, y + px(72.0)];
            let text = format!("System partition: {} free of {}", sys::human_size(u.free), sys::human_size(u.total));
            draw_label(fb, fonts, &sans(SUB_SIZE), &text, &row, left + px(4.0), GRAY06);
        }
    }
}

/// Signal strength as Wi-Fi arcs: the filled ones in black, the others in light gray.
fn draw_wifi_bars(fb: &mut dyn Framebuffer, center: Point, signal: u32, max: u32) {
    let size = px(48.0);
    let strong = (signal * 3 + max - 1) / max.max(1);
    let icon = match strong {
        0 | 1 => "wifi-1",
        2 => "wifi-2",
        _ => "wifi",
    };
    if strong < 3 {
        draw_icon(fb, "wifi", size, center, GRAY12);
    }
    draw_icon(fb, icon, size, center, BLACK);
}

/// The sleep screen, drawn straight to the framebuffer before `powerd` suspends: the
/// picture chosen for it (`wallpaper`), else Titos' name (Settings has no book covers).
pub fn render_sleep(fb: &mut dyn Framebuffer, fonts: &mut Fonts, wallpaper: &str) {
    let rect = fb.rect();
    fb.draw_rectangle(&rect, WHITE);
    if !is_special_wallpaper(wallpaper) {
        // Like Titos' intermission: fitted, centered, on white.
        if let Some(pixmap) = Image::open(wallpaper).and_then(|image| {
            let (w, h) = image.dims();
            image.pixmap((rect.width() as f32 / w).min(rect.height() as f32 / h), CURRENT_DEVICE.color_samples())
        }) {
            let pt = rect.min + pt!((rect.width() as i32 - pixmap.width as i32) / 2,
                                    (rect.height() as i32 - pixmap.height as i32) / 2);
            fb.draw_pixmap(&pixmap, pt);
            if fb.inverted() {
                fb.invert_region(&(pixmap.rect() + pt));
            }
            return;
        }
    }
    let c = rect.center();
    let top = rect![rect.min.x, c.y - px(120.0), rect.max.x, c.y];
    draw_centered(fb, fonts, &bold(HEADING_SIZE), "Titos", &top, BLACK);
    let bottom = rect![rect.min.x, c.y + px(20.0), rect.max.x, c.y + px(120.0)];
    draw_centered(fb, fonts, &sans(STATUS_SIZE), "Sleeping — press the power button to wake up", &bottom, GRAY07);
}

/// A home layout as a sketch of the screen in `frame` (the screen's shape): the status bar,
/// the layout's cards where Titos puts them (`ui::home_layout::place`, the same code), named,
/// and the bottom bar. `large`: names in a larger font. No layout: a question mark.
pub(super) fn draw_sketch(fb: &mut dyn Framebuffer, fonts: &mut Fonts, frame: &Rectangle, layout: Option<&ui::home_layout::Layout>, large: bool) {
    use ui::home_layout::{BlockKind, Metrics, Style};
    let (sw, sh) = CURRENT_DEVICE.dims;
    let (sw, sh) = (sw as i32, sh as i32);
    let fw = frame.width() as i32;
    let fh = frame.height() as i32;
    let map = |r: &Rectangle| rect![frame.min.x + r.min.x * fw / sw, frame.min.y + r.min.y * fh / sh,
                                     frame.min.x + r.max.x * fw / sw, frame.min.y + r.max.y * fh / sh];
    let line = px(if large { 3.0 } else { 2.0 }).max(1);
    rounded(fb, frame, px(if large { 18.0 } else { 8.0 }), WHITE, Some((line, GRAY08)));
    let Some(layout) = layout else {
        draw_centered(fb, fonts, &bold(TITLE_SIZE), "?", frame, GRAY08);
        return;
    };
    // The status bar and the bottom bar, as Titos has them.
    let status = px(ui::widgets::STATUS_BAR_HEIGHT);
    let nav = px(172.0);
    let bar = map(&rect![0, status - 1, sw, status]);
    fb.draw_rectangle(&rect![bar.min.x + line, bar.min.y, bar.max.x - line, bar.min.y + line], GRAY10);
    let pill = map(&rect![sw * 22 / 100, sh - nav + px(40.0), sw * 78 / 100, sh - px(14.0)]);
    rounded(fb, &pill, pill.height() as i32 / 2, WHITE, Some((line, GRAY10)));

    let area = rect![0, status, sw, sh - nav];
    let m = Metrics { px: &|v| px(v), card_inset: px(6.0) };
    let placed = ui::home_layout::place(layout, area, &m, &|_| true);
    let wibu = layout.style == Style::Wibu;
    let radius = |r: &Rectangle| (r.width().min(r.height()) as i32 / 6).min(px(if wibu { 14.0 } else { 6.0 }) * fw / 400 + 1);
    let label_style = if large { sans(SUB_SIZE) } else { sans(32) };
    for p in &placed {
        let r = map(&p.rect);
        if r.width() < 2 || r.height() < 2 {
            continue;
        }
        match p.block.kind {
            BlockKind::Space | BlockKind::Column => continue,
            BlockKind::Card => {
                rounded(fb, &r, radius(&r), WHITE, Some((line, GRAY06)));
                for y in &p.dividers {
                    let y = frame.min.y + y * fh / sh;
                    fb.draw_rectangle(&rect![r.min.x + line * 4, y, r.max.x - line * 4, y + line], GRAY12);
                }
                continue;
            },
            BlockKind::Art => rounded(fb, &r, radius(&r), WHITE, Some((line, GRAY12))),
            BlockKind::Rail => {
                fb.draw_rectangle(&r, GRAY14);
                fb.draw_rectangle(&rect![r.max.x - line, r.min.y, r.max.x, r.max.y], GRAY10);
            },
            BlockKind::Strip => rounded(fb, &r, radius(&r), GRAY14, None),
            _ if p.in_card => (),
            _ => rounded(fb, &r, radius(&r), GRAY14, Some((line, GRAY08))),
        }
        let label = p.block.kind.label();
        if !label.is_empty() && text_width(fonts, &label_style, label) + px(8.0) <= r.width() as i32
           && metrics(fonts, &label_style).line_height <= r.height() as i32 {
            draw_centered(fb, fonts, &label_style, label, &r, GRAY06);
        }
    }
}
