//! Building blocks of the home screen: status bar, "continue reading" card, side
//! navigation, library grid and bottom navigation, and the pieces every component
//! draws the same way (cards, headings, tabs, quotes, book tiles).
//!
//! No component belongs to a layout: each home layout (`[home] layout`) only chooses
//! which ones it shows, and where (`Home::rebuild`).
//!
//! Every panel is a leaf view: it draws itself entirely and hit-tests its own regions,
//! then reports what was tapped to the home view through `Event::Home`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use chrono::{Local, DateTime};
use fxhash::FxHashMap;
use lazy_static::lazy_static;
use crate::color::{Color, BLACK, WHITE, GRAY03, GRAY04, GRAY08, GRAY09, GRAY10, GRAY11, GRAY12, GRAY13, GRAY14};
use crate::context::Context;
use crate::device::CURRENT_DEVICE;
use crate::document::image::Image;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use crate::geom::{Rectangle, BorderSpec, Dir, CycleDir};
use crate::gesture::GestureEvent;
use crate::metadata::{Info, Status};
use crate::settings::RotationLock;
use crate::input::DeviceEvent;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId, EntryId};
use crate::view::ui::{self, Wifi, style, font, draw_icon, draw_text, text_width,
                      centered_baseline, wrap_text, rounded, disk, hline, vline};
pub use crate::view::ui::px;
use super::{Action, Entry, Mode, Section, Tab};

// ------------------------------------------------------------------ Styles

// Hero title in bold serif so the book title leads the visual hierarchy over the author.
const CARD_TITLE: Style = style(Family::Serif, Variant::BOLD, 118);
// Long titles: smaller, so that most of them are whole on their line.
const CARD_TITLE_SMALLER: [Style; 2] = [style(Family::Serif, Variant::BOLD, 104),
                                        style(Family::Serif, Variant::BOLD, 92)];
const CARD_AUTHOR: Style = style(Family::SansSerif, Variant::REGULAR, 68);
const CARD_CHAPTER: Style = style(Family::SansSerif, Variant::REGULAR, 66);
const CARD_BODY: Style = style(Family::SansSerif, Variant::REGULAR, 80);
const CARD_META: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const CARD_CTA: Style = style(Family::SansSerif, Variant::BOLD, 68);
pub(super) const SIDE_SMALL: Style = style(Family::SansSerif, Variant::REGULAR, 72);
pub(super) const HEADING: Style = style(Family::SansSerif, Variant::BOLD, 102);
pub(super) const HEADING_SUB: Style = style(Family::SansSerif, Variant::REGULAR, 74);
pub(super) const TAB: Style = style(Family::SansSerif, Variant::REGULAR, 70);
pub(super) const TAB_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 70);
const TILE_TITLE: Style = style(Family::SansSerif, Variant::REGULAR, 66);
const TILE_AUTHOR: Style = style(Family::SansSerif, Variant::REGULAR, 56);
const PROGRESS: Style = style(Family::SansSerif, Variant::BOLD, 64);
const LIST_TITLE: Style = style(Family::Serif, Variant::BOLD, 82);
const LIST_AUTHOR: Style = style(Family::SansSerif, Variant::REGULAR, 70);
const LIST_PAGES: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const BADGE: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const BADGE_NEW: Style = style(Family::SansSerif, Variant::BOLD, 64);
const COVER_TITLE: Style = style(Family::Serif, Variant::REGULAR, 88);
const COVER_AUTHOR: Style = style(Family::Serif, Variant::ITALIC, 68);
pub(super) const EMPTY: Style = style(Family::SansSerif, Variant::REGULAR, 82);
/// Under an empty list's message: how to fill it.
const EMPTY_HINT: Style = style(Family::SansSerif, Variant::REGULAR, 66);
const FOLDER_NAME: Style = style(Family::SansSerif, Variant::BOLD, 70);

// ------------------------------------------------------------------ Drawing helpers

// Scaled covers, with when each was last drawn: the home screen is redrawn on every tab
// change, and a full cache lets go of the cover drawn longest ago.
type CoverCache = FxHashMap<(PathBuf, u32, u32, bool), (u64, std::sync::Arc<Pixmap>)>;

lazy_static! {
    static ref COVER_CACHE: Mutex<(u64, CoverCache)> = Mutex::new((0, FxHashMap::default()));
}

const COVER_CACHE_SIZE: usize = 96;

pub(super) fn cover_pixmap(path: &PathBuf, rect: &Rectangle) -> Option<std::sync::Arc<Pixmap>> {
    cover_pixmap_as(path, rect, false)
}

/// A cover whose shape is near the one of `rect` fills it (`fill`): cut evenly on the
/// sides that overflow, so that the covers of a grid line up whatever their shape.
/// Others fit inside it.
const FILL_MAX_CUT: f32 = 0.2;

fn cover_pixmap_as(path: &PathBuf, rect: &Rectangle, fill: bool) -> Option<std::sync::Arc<Pixmap>> {
    let key = (path.clone(), rect.width(), rect.height(), fill);
    {
        let mut guard = COVER_CACHE.lock().unwrap();
        let (clock, cache) = &mut *guard;
        *clock += 1;
        if let Some((used, pixmap)) = cache.get_mut(&key) {
            *used = *clock;
            return Some(pixmap.clone());
        }
    }
    if !path.exists() {
        return None;
    }
    // Decoded without the lock: another view may draw a cached cover meanwhile.
    let pixmap = std::sync::Arc::new(Image::open(path).and_then(|img| {
        let (w, h) = img.dims();
        let (sx, sy) = (rect.width() as f32 / w, rect.height() as f32 / h);
        let cut = 1.0 - sx.min(sy) / sx.max(sy);
        if !fill || cut > FILL_MAX_CUT {
            return img.pixmap(sx.min(sy), CURRENT_DEVICE.color_samples());
        }
        let full = img.pixmap(sx.max(sy), CURRENT_DEVICE.color_samples())?;
        let (cw, ch) = (rect.width().min(full.width), rect.height().min(full.height));
        let (x0, y0) = ((full.width - cw) / 2, (full.height - ch) / 2);
        let n = full.samples;
        let mut out = Pixmap::new(cw, ch, n);
        for y in 0..ch {
            let src = (((y0 + y) * full.width + x0) as usize) * n;
            let dst = ((y * cw) as usize) * n;
            out.data[dst..dst + cw as usize * n].copy_from_slice(&full.data[src..src + cw as usize * n]);
        }
        Some(out)
    })?);
    let mut guard = COVER_CACHE.lock().unwrap();
    let (clock, cache) = &mut *guard;
    if cache.len() >= COVER_CACHE_SIZE {
        if let Some(oldest) = cache.iter().min_by_key(|(_, (used, _))| *used).map(|(k, _)| k.clone()) {
            cache.remove(&oldest);
        }
    }
    cache.insert(key, (*clock, pixmap.clone()));
    Some(pixmap)
}

/// Draws a book cover inside `rect`: the cached preview when available, a typographic
/// placeholder otherwise. The cover is aligned on the bottom edge of `rect`.
/// Returns the rectangle that was actually covered.
pub(crate) fn draw_cover(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle,
              cover: Option<&PathBuf>, info: &Info) -> Rectangle {
    draw_cover_as(fb, fonts, rect, cover, info, false)
}

/// [`draw_cover`], the cover filling `rect` when its shape is near (see [`cover_pixmap_as`]).
pub(super) fn draw_cover_filled(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle,
                                cover: Option<&PathBuf>, info: &Info) -> Rectangle {
    draw_cover_as(fb, fonts, rect, cover, info, true)
}

fn draw_cover_as(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle,
                 cover: Option<&PathBuf>, info: &Info, fill: bool) -> Rectangle {
    let border = px(1.5).max(1);
    if let Some(pixmap) = cover.and_then(|path| cover_pixmap_as(path, rect, fill)) {
        let dx = (rect.width() as i32 - pixmap.width as i32) / 2;
        let dy = rect.height() as i32 - pixmap.height as i32;
        let pt = rect.min + pt!(dx, dy);
        fb.draw_pixmap(&pixmap, pt);
        if fb.inverted() {
            fb.invert_region(&(pixmap.rect() + pt));
        }
        let frame = pixmap.rect() + pt;
        fb.draw_rectangle_outline(&frame, &BorderSpec { thickness: border as u16, color: GRAY10 });
        return frame;
    }

    // Placeholder: a light card with the title and the author.
    fb.draw_rectangle(rect, GRAY14);
    fb.draw_rectangle_outline(rect, &BorderSpec { thickness: border as u16, color: GRAY10 });
    // The lines that fit in it, no more: a small cover keeps its text inside.
    let pad = px(14.0);
    let width = rect.width() as i32 - 2 * pad;
    let bottom = rect.max.y - pad;
    let mut y = rect.min.y + pad;
    {
        let f = font(fonts, &COVER_TITLE);
        let line_height = f.line_height() as i32;
        let fit = ((bottom - y) / line_height).clamp(0, 4) as usize;
        for plan in wrap_text(f, &info.title(), width, fit.max(1)) {
            if y + line_height > bottom {
                break;
            }
            y += line_height;
            f.render(fb, BLACK, &plan, pt!(rect.min.x + pad, y));
        }
    }
    if !info.author.is_empty() {
        let f = font(fonts, &COVER_AUTHOR);
        let line_height = f.line_height() as i32;
        let fit = ((bottom - y) / line_height).clamp(0, 2) as usize;
        if fit > 0 {
            for plan in wrap_text(f, &info.author, width, fit) {
                y += line_height;
                f.render(fb, BLACK, &plan, pt!(rect.min.x + pad, y));
            }
        }
    }
    *rect
}

/// A rounded "72%" badge in the bottom right corner of `cover`.
fn draw_progress_badge(fb: &mut dyn Framebuffer, fonts: &mut Fonts, cover: &Rectangle, info: &Info) {
    let (text, new) = match info.status() {
        Status::Reading(p) => (format!("{}%", (100.0 * p).round().clamp(0.0, 100.0) as i32), false),
        Status::Finished => ("Done".to_string(), false),
        Status::New => ("New".to_string(), true),
    };
    let style = if new { &BADGE_NEW } else { &BADGE };
    let (w, cap) = {
        let f = font(fonts, style);
        (f.plan(&text, None, None).width, f.x_heights.1 as i32)
    };
    let h = cap + px(22.0);
    let pad = px(14.0);
    let margin = px(10.0);
    let badge = rect![cover.max.x - margin - w - 2 * pad, cover.max.y - margin - h,
                      cover.max.x - margin, cover.max.y - margin];
    // New books: white on black, to stand out from the progress badges.
    if new {
        rounded(fb, &badge, h / 2, BLACK, Some((px(1.5).max(1), WHITE)));
    } else {
        rounded(fb, &badge, h / 2, WHITE, Some((px(1.5).max(1), GRAY08)));
    }
    draw_text(fb, fonts, style, &text, badge.min.x + pad,
              badge.min.y + (h + cap) / 2, None, if new { WHITE } else { BLACK });
}

/// A progress bar from `x0` and the percentage on its right, ending at `x1`, centered on
/// `cy`. A book never opened says "New", a finished one "Done".
pub(super) fn draw_progress_line(fb: &mut dyn Framebuffer, fonts: &mut Fonts, info: &Info, x0: i32, x1: i32, cy: i32) {
    let (progress, label) = match info.status() {
        Status::Reading(p) => (p.clamp(0.0, 1.0), format!("{}%", (100.0 * p).round().clamp(0.0, 100.0) as i32)),
        Status::Finished => (1.0, "Done".to_string()),
        Status::New => (0.0, "New".to_string()),
    };
    let style = if matches!(info.status(), Status::New) { &BADGE_NEW } else { &PROGRESS };
    let cap = font(fonts, style).x_heights.1 as i32;
    let w = text_width(fonts, style, &label);
    // "New" on its own, at the start; a percentage at the end of its bar.
    let x = if progress <= 0.0 { x0 } else { x1 - w };
    draw_text(fb, fonts, style, &label, x, cy + cap / 2, None, BLACK);
    let bar_h = px(10.0);
    let track = rect![x0, cy - bar_h / 2, x1 - w - px(18.0), cy + bar_h - bar_h / 2];
    // Nothing read yet: "New" says it all.
    if progress <= 0.0 || track.width() as i32 <= bar_h {
        return;
    }
    rounded(fb, &track, bar_h / 2, GRAY12, None);
    if progress > 0.0 {
        let fill_w = ((track.width() as f32 * progress).round() as i32).max(bar_h);
        rounded(fb, &rect![x0, track.min.y, x0 + fill_w, track.max.y], bar_h / 2, BLACK, None);
    }
}

/// A black heart in a white disk, in the top right corner of `cover`.
pub(super) fn draw_favorite_badge(fb: &mut dyn Framebuffer, cover: &Rectangle) {
    let r = px(30.0);
    let margin = px(10.0);
    let center = pt!(cover.max.x - margin - r, cover.min.y + margin + r);
    disk(fb, center, r, WHITE, Some((px(1.5).max(1), GRAY08)));
    draw_icon(fb, "heart-f", px(36.0), center + pt!(0, px(2.0)), BLACK);
}

/// A heart in a white disk in the top right corner of `cover`: black when the book is
/// hearted, its outline when not (the Wibu look shows it on every cover).
pub(super) fn draw_heart_badge(fb: &mut dyn Framebuffer, cover: &Rectangle, hearted: bool) {
    if hearted {
        draw_favorite_badge(fb, cover);
        return;
    }
    let r = px(26.0).min(cover.width() as i32 / 6);
    let margin = px(10.0).min(r / 2);
    let center = pt!(cover.max.x - margin - r, cover.min.y + margin + r);
    disk(fb, center, r, WHITE, None);
    draw_icon(fb, "heart", r * 13 / 10, center + pt!(0, px(2.0)), BLACK);
}

// ------------------------------------------------------------------ Shared pieces
//
// Every layout draws these the same way: a layout only decides which components it
// shows, and where.

pub(super) const CARD_HEADING: Style = style(Family::SansSerif, Variant::BOLD, 86);
const CARD_HEADING_COUNT: Style = style(Family::SansSerif, Variant::REGULAR, 76);
/// Height of the heading of a card or a row ([`draw_heading`]).
pub(super) const HEADING_HEIGHT: f32 = 104.0;
/// Inside margin of a card.
pub(super) const CARD_PAD: f32 = 28.0;

// ------------------------------------------------------------------ Wibu look

static WIBU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Wibu layout's look (`home.layout = "wibu"`), set by the layout for every screen of
/// Home: rounder cards with a darker border, pill tabs, covers with their badges (progress,
/// heart) in place of the progress line under them. Same components, drawn its way.
pub(super) fn set_wibu(on: bool) {
    WIBU.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn wibu() -> bool {
    WIBU.load(std::sync::atomic::Ordering::Relaxed)
}

/// A card: white, a crisp grey border, rounded corners.
pub(super) fn draw_card(fb: &mut dyn Framebuffer, rect: &Rectangle) {
    if wibu() {
        draw_manga_card(fb, rect);
        return;
    }
    rounded(fb, rect, px(18.0), WHITE, Some((px(2.0), GRAY10)));
}

/// The Wibu card: a rounded panel with one thin, light ink line all around. No shadow.
fn draw_manga_card(fb: &mut dyn Framebuffer, rect: &Rectangle) {
    let radius = px(26.0);
    let ink = px(2.0).max(1);
    rounded(fb, rect, radius, MANGA_INK, None);
    let paper = rect![rect.min.x + ink, rect.min.y + ink, rect.max.x - ink, rect.max.y - ink];
    rounded(fb, &paper, radius - ink, WHITE, None);
}

/// The manga card's ink: as light a gray as still shows on e-ink, so the
/// cards' content stands out rather than their frames.
const MANGA_INK: Color = GRAY12;

/// The part of a card [`draw_card`] draws in `rect` that content goes in: all of it (the
/// Wibu card had a shadow inside its rect).
pub(super) fn card_body(rect: &Rectangle) -> Rectangle {
    *rect
}

/// How far inside a card's rect its frame ends (with room to spare): what's put in a
/// shared card ([`super::cards::Frame`]) stays inside it.
pub(super) fn card_inset() -> i32 {
    px(6.0)
}

/// The heading of a card or a row, in `area`: an icon, a title, a count in grey and,
/// when it opens a screen, a "›" after them (as "Library ›" in the library grid).
/// No icon when `icon` is empty. Returns where it ends.
pub(super) fn draw_heading(fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: &Rectangle, icon: &str,
                           title: &str, count: Option<usize>, chevron: bool) -> i32 {
    let icon_size = px(56.0);
    let chevron_w = if chevron { px(64.0) } else { 0 };
    let baseline = centered_baseline(fonts, &CARD_HEADING, area);
    let cy = baseline - font(fonts, &CARD_HEADING).x_heights.1 as i32 / 2;
    let x = if icon.is_empty() {
        area.min.x
    } else {
        draw_icon(fb, icon, icon_size, pt!(area.min.x + icon_size / 2, cy), BLACK);
        area.min.x + icon_size + px(22.0)
    };
    let right = area.max.x - chevron_w;
    let mut end = x + draw_text(fb, fonts, &CARD_HEADING, title, x, baseline, Some(right - x), BLACK);
    if let Some(count) = count {
        let text = format!("({})", count);
        if end + px(16.0) + text_width(fonts, &CARD_HEADING_COUNT, &text) <= right {
            end += px(16.0) + draw_text(fb, fonts, &CARD_HEADING_COUNT, &text, end + px(16.0), baseline, None, BLACK);
        }
    }
    if chevron {
        draw_icon(fb, "chevron-right", px(48.0), pt!(end + px(34.0), cy), BLACK);
        end += chevron_w;
    }
    end
}

/// The rectangles of tabs labelled `labels`, side by side, centered on `cy`: from `x`
/// to the right, or ending at `x` when `from_right`.
pub(super) fn tab_rects(fonts: &mut Fonts, labels: &[&str], x: i32, cy: i32, from_right: bool) -> Vec<Rectangle> {
    let h = px(58.0);
    let pad = px(20.0);
    let gap = px(6.0);
    let widths: Vec<i32> = labels.iter().map(|l| text_width(fonts, &TAB_ACTIVE, l) + 2 * pad).collect();
    let total: i32 = widths.iter().sum::<i32>() + gap * (labels.len() as i32 - 1).max(0);
    let mut x = if from_right { x - total } else { x };
    widths.iter().map(|w| {
        let r = rect![x, cy - h / 2, x + w, cy + h / 2];
        x += w + gap;
        r
    }).collect()
}

/// Tabs (library filters, periods…): active tab bold with a crisp underline bar; with the
/// Wibu look, white on a black pill.
pub(super) fn draw_tabs(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rects: &[Rectangle], labels: &[&str], active: usize) {
    for (i, (r, label)) in rects.iter().zip(labels).enumerate() {
        let on = i == active;
        let style = if on { &TAB_ACTIVE } else { &TAB };
        let baseline = centered_baseline(fonts, style, r);
        if wibu() {
            if on {
                rounded(fb, r, r.height() as i32 / 2, BLACK, None);
            }
            ui::draw_text_centered(fb, fonts, style, label, r.center().x, baseline, if on { WHITE } else { BLACK });
            continue;
        }
        ui::draw_text_centered(fb, fonts, style, label, r.center().x, baseline, BLACK);
        if on {
            let inset = px(14.0).min(r.width() as i32 / 4);
            let bar_h = px(4.0).max(2);
            fb.draw_rectangle(&rect![r.min.x + inset, r.max.y - bar_h, r.max.x - inset, r.max.y], BLACK);
        }
    }
}

const QUOTE: Style = style(Family::Serif, Variant::ITALIC, 70);
const QUOTE_SOURCE: Style = style(Family::SansSerif, Variant::REGULAR, 64);

/// The height of a line of [`draw_quote`].
pub(super) fn quote_line_height(fonts: &mut Fonts) -> i32 {
    font(fonts, &QUOTE).line_height() as i32
}

/// A passage in italics behind a grey rule, on up to `max_lines` lines below `top`, and
/// where it's from under it. Returns the bottom of what was drawn (`top` when nothing).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_quote(fb: &mut dyn Framebuffer, fonts: &mut Fonts, text: &str, source: Option<&str>,
                         x: i32, top: i32, width: i32, max_lines: usize) -> i32 {
    if max_lines == 0 {
        return top;
    }
    let indent = px(26.0);
    let f = font(fonts, &QUOTE);
    let qh = f.line_height() as i32;
    let plans = wrap_text(f, text, width - indent, max_lines);
    let rule_bottom = top + qh * plans.len() as i32 + qh / 4;
    vline(fb, x, top + qh / 5, rule_bottom, px(4.0), GRAY08);
    let mut y = top;
    for plan in plans {
        y += qh;
        f.render(fb, BLACK, &plan, pt!(x + indent, y));
    }
    match source.filter(|s| !s.is_empty()) {
        Some(source) => {
            let y = rule_bottom + font(fonts, &QUOTE_SOURCE).line_height() as i32;
            draw_text(fb, fonts, &QUOTE_SOURCE, &format!("\u{2014} {}", source), x + indent, y,
                      Some(width - indent), GRAY04);
            y
        },
        None => rule_bottom,
    }
}

/// The lines [`draw_quote`] takes for `text` in `width`, up to `max_lines`.
pub(super) fn quote_lines(fonts: &mut Fonts, text: &str, width: i32, max_lines: usize) -> usize {
    wrap_text(font(fonts, &QUOTE), text, width - px(26.0), max_lines).len()
}

/// The height [`draw_quote`] takes for `lines` lines, with a source or not.
pub(super) fn quote_height(fonts: &mut Fonts, lines: usize, source: bool) -> i32 {
    let qh = quote_line_height(fonts);
    let source_h = if source { font(fonts, &QUOTE_SOURCE).line_height() as i32 } else { 0 };
    qh * lines as i32 + qh / 4 + source_h
}

/// A book of a grid: the cover (hearted or not) above the progress bar and the
/// percentage ("New" for a book never opened), and the menu button when there's one.
pub(super) fn draw_book_tile(fb: &mut dyn Framebuffer, fonts: &mut Fonts, tile: &Rectangle, cover_h: i32,
                             cover: Option<&PathBuf>, info: &Info, menu: Option<&Rectangle>) {
    // Wibu, without a menu: the cover as high as the tile, its heart and its progress on it.
    if wibu() && menu.is_none() {
        let frame = draw_cover_filled(fb, fonts, tile, cover, info);
        draw_heart_badge(fb, &frame, info.favorite);
        draw_progress_badge(fb, fonts, &frame, info);
        return;
    }
    let cover_rect = rect![tile.min.x, tile.min.y, tile.max.x, tile.min.y + cover_h];
    let frame = draw_cover_filled(fb, fonts, &cover_rect, cover, info);
    if info.favorite {
        draw_favorite_badge(fb, &frame);
    }
    let (x0, x1, cy) = match menu {
        Some(menu) => {
            draw_icon(fb, "more-v", px(44.0), menu.center(), BLACK);
            (frame.min.x, menu.min.x - px(4.0), menu.center().y)
        },
        None => (frame.min.x, frame.max.x, (tile.min.y + cover_h + tile.max.y) / 2),
    };
    draw_progress_line(fb, fonts, info, x0, x1, cy);
}

/// Height of the pager under a list or a grid, at 300 DPI.
pub(super) const PAGER_HEIGHT: f32 = 96.0;
/// Size of its round buttons, at 300 DPI: a finger's, on e-ink.
const PAGER_BUTTON: f32 = 84.0;

/// The pager's Previous and Next buttons, round, on each side of "1 / 19", in the middle
/// of `strip`.
fn pager_buttons(fonts: &mut Fonts, strip: &Rectangle, count: usize) -> [Rectangle; 2] {
    let text_w = text_width(fonts, &SIDE_SMALL, &format!("{} / {}", count, count));
    let s = px(PAGER_BUTTON).min(strip.height() as i32);
    let gap = px(36.0);
    let cx = strip.center().x;
    let cy = strip.center().y;
    let x0 = cx - text_w / 2 - gap - s;
    let x1 = cx + text_w / 2 + gap;
    [rect![x0, cy - s / 2, x0 + s, cy + s / 2], rect![x1, cy - s / 2, x1 + s, cy + s / 2]]
}

/// "(‹)  1 / 19  (›)" in `strip`, the buttons big enough for a finger; the one that leads
/// nowhere (first or last page) light.
pub(super) fn draw_pager(fb: &mut dyn Framebuffer, fonts: &mut Fonts, strip: &Rectangle, page: usize, count: usize) {
    let [prev, next] = pager_buttons(fonts, strip, count);
    let thin = px(1.5).max(1);
    for (button, icon, on) in [(prev, "chevron-left", page > 0), (next, "chevron-right", page + 1 < count)] {
        disk(fb, button.center(), button.width() as i32 / 2, WHITE, Some((thin, if on { GRAY08 } else { GRAY12 })));
        draw_icon(fb, icon, px(46.0), button.center(), if on { BLACK } else { GRAY10 });
    }
    let text = format!("{} / {}", page + 1, count);
    let b = centered_baseline(fonts, &SIDE_SMALL, strip);
    ui::draw_text_centered(fb, fonts, &SIDE_SMALL, &text, strip.center().x, b, BLACK);
}

/// Where a tap in the pager's strip leads: its left half back, its right half on (the
/// buttons are only what shows of it).
pub(super) fn pager_dir(strip: &Rectangle, pt: crate::geom::Point) -> Option<CycleDir> {
    if !strip.includes(pt) {
        return None;
    }
    Some(if pt.x < strip.center().x { CycleDir::Previous } else { CycleDir::Next })
}

/// The books as covers or as a list: two buttons in a pill ending at `x1`, centered on
/// `cy` (Home's heading, the Library screen's filters).
pub(super) fn style_pill_rects(x1: i32, cy: i32) -> [Rectangle; 2] {
    let (w, h) = (px(96.0), px(80.0));
    [rect![x1 - 2 * w, cy - h / 2, x1 - w, cy + h / 2], rect![x1 - w, cy - h / 2, x1, cy + h / 2]]
}

/// [`style_pill_rects`], the one shown black.
pub(super) fn draw_style_pill(fb: &mut dyn Framebuffer, [grid, list]: &[Rectangle; 2], listed: bool) {
    let both = rect![grid.min.x, grid.min.y, list.max.x, list.max.y];
    let radius = both.height() as i32 / 2;
    rounded(fb, &both, radius, WHITE, Some((px(1.5).max(1), GRAY08)));
    let on = if listed { list } else { grid };
    rounded(fb, on, radius, BLACK, None);
    draw_icon(fb, "grid", px(46.0), grid.center(), if listed { BLACK } else { WHITE });
    draw_icon(fb, "list", px(46.0), list.center(), if listed { WHITE } else { BLACK });
}

// ------------------------------------------------------------------ Status bar

pub struct StatusBar {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    format: String,
    time: DateTime<Local>,
    capacity: f32,
    charging: bool,
    wifi: Wifi,
}

impl StatusBar {
    pub fn new(rect: Rectangle, context: &mut Context) -> StatusBar {
        let mut bar = StatusBar {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            format: context.settings.time_format.clone(),
            time: Local::now(),
            capacity: 0.0,
            charging: false,
            wifi: Wifi::Disabled,
        };
        bar.refresh(context);
        bar
    }

    /// Redraws the bar with the current state (after a change of the Wi-Fi…).
    pub fn update(&mut self, context: &mut Context, rq: &mut RenderQueue) {
        self.refresh(context);
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn refresh(&mut self, context: &mut Context) {
        self.time = Local::now();
        self.capacity = context.battery.capacity().ok().and_then(|v| v.first().copied()).unwrap_or(0.0);
        self.charging = context.battery.status().ok().and_then(|v| v.first().copied()).is_some_and(|s| s.is_wired());
        self.wifi = if !context.settings.wifi {
            Wifi::Disabled
        } else if context.online {
            Wifi::Online
        } else {
            Wifi::Enabled
        };
    }

}

impl View for StatusBar {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::ClockTick | Event::BatteryTick => {
                self.refresh(context);
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                false
            },
            // Tap (the battery, what plays in the background…), or pull down: the Quick Panel,
            // its Now Playing bar for what plays (a tap on its title opens the player).
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                bus.push_back(Event::Home(Action::QuickPanel));
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start, .. }) if self.rect.includes(start) => {
                bus.push_back(Event::Home(Action::QuickPanel));
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        ui::draw_status_bar(fb, fonts, &self.rect, &ui::Status {
            time: self.time,
            time_format: self.format.as_str().into(),
            capacity: Some(self.capacity),
            charging: self.charging,
            wifi: self.wifi,
            essid: "",
        });
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Quick settings

/// Requests of the quick settings panel that the home view carries out.
#[derive(Debug, Copy, Clone)]
pub enum QuickAction {
    Close,
    Refresh,
    Reading(Rectangle),
    Display(Rectangle),
    System(Rectangle),
}

/// The Quick Panel below the status bar: the one every app has (`ui::quick_panel`), in
/// Titos' view tree. Wi-Fi and the rotation lock go through Titos' own events
/// (its settings keep them); the frontlight is Titos'.
pub struct QuickPanel {
    id: Id,
    children: Vec<Box<dyn View>>,
    panel: ::ui::quick_panel::QuickPanel,
}

impl QuickPanel {
    /// Across `width`, from `top` down (its height depends on what it shows).
    pub fn new(width: &Rectangle, top: i32, context: &mut Context) -> QuickPanel {
        let setup = ::ui::quick_panel::Setup {
            // The radio, not only the setting: power-watch turns it off when idle, and the
            // tile said "on" (two taps to get Wi-Fi back).
            wifi: context.settings.wifi &&
                  (cfg!(feature = "emulator") || std::path::Path::new("/sys/class/net/wlan0").exists()),
            bluetooth: ::ui::quick_panel::bluetooth_state(),
            // No accelerometer to follow (Paperwhite 12): no tile.
            auto_rotate: CURRENT_DEVICE.has_gyroscope().then_some(context.settings.rotation_lock.is_none()),
            can_open_app: true,
            // Unlocked by holding both page buttons: none, no lock (Paperwhite 12).
            touch_lock: CURRENT_DEVICE.has_page_turn_buttons().then(crate::input::touch_locked),
            settings: true,
        };
        let panel = ::ui::quick_panel::QuickPanel::new(width, top, setup, context.frontlight.as_ref());
        QuickPanel { id: ID_FEEDER.next(), children: Vec::new(), panel }
    }

    fn apply(&mut self, resp: ::ui::quick_panel::Response, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue,
             context: &mut Context) -> bool {
        use ::ui::quick_panel::PanelAction;
        for (rect, mode, wait) in resp.redraw {
            if wait {
                rq.add(RenderData::new(self.id, rect, mode));
            } else {
                rq.add(RenderData::no_wait(self.id, rect, mode));
            }
        }
        for action in resp.actions {
            match action {
                PanelAction::Close => bus.push_back(Event::Home(Action::Quick(QuickAction::Close))),
                PanelAction::Wifi(on) => {
                    hub.send(Event::SetWifi(on)).ok();
                },
                PanelAction::Bluetooth(on) => {
                    let hub = hub.clone();
                    ::ui::quick_panel::switch_bluetooth(on, move |msg| { hub.send(Event::Notify(msg)).ok(); });
                },
                // Auto-rotate off: the screen stays as it is, whatever the accelerometer says.
                PanelAction::Rotate(auto) => {
                    let lock = if auto { None } else { Some(RotationLock::Current) };
                    hub.send(Event::Select(EntryId::SetRotationLock(lock))).ok();
                },
                // The slider is the frontlight switch too.
                PanelAction::Light => context.settings.frontlight = self.panel.levels()[0] > 0,
                PanelAction::Notify(msg) => { hub.send(Event::Notify(msg)).ok(); },
                PanelAction::OpenApp(app) => bus.push_back(Event::Select(EntryId::LaunchApp(app))),
                PanelAction::TouchLock(on) => { hub.send(Event::SetTouchLock(on)).ok(); },
                PanelAction::Settings => bus.push_back(Event::Select(EntryId::LaunchApp("settings".to_string()))),
            }
        }
        resp.captured
    }
}

impl View for QuickPanel {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match evt {
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                let resp = self.panel.finger(*status, *position, context.frontlight.as_mut());
                self.apply(resp, hub, bus, rq, context)
            },
            Event::Gesture(gesture) => {
                let resp = self.panel.gesture(gesture, context.frontlight.as_mut());
                self.apply(resp, hub, bus, rq, context)
            },
            // What plays in the background moves on.
            Event::ClockTick => {
                for rect in [self.panel.refresh_now_playing(), self.panel.refresh_clock()].into_iter().flatten() {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    // Drawing is cheap, the e-ink update isn't: only the requested area is updated.
    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        self.panel.render_rect(rect)
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        self.panel.render_area(fb, fonts, &rect);
    }

    fn rect(&self) -> &Rectangle { &self.panel.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.panel.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
    fn view_id(&self) -> Option<ViewId> { Some(ViewId::QuickPanel) }
}

// ------------------------------------------------------------------ Continue reading card

/// The label of the card's button, when there's room for it.
const CTA_LONG: &str = "Continue reading";

pub struct ContinueCard {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    info: Option<Info>,
    cover: Option<PathBuf>,
    // Chapter title and first words of the page at the reading position.
    chapter: Option<(String, String)>,
    stats: crate::reading_stats::Stats,
    /// A heading at the top ("Reading"), with its icon.
    heading: Option<(&'static str, String)>,
    /// The icon pack's drawing on the right ([`super::art`]), when it has one.
    art: Option<&'static str>,
}

impl ContinueCard {
    pub fn new(rect: Rectangle, info: Option<Info>, cover: Option<PathBuf>, chapter: Option<(String, String)>) -> ContinueCard {
        let stats = crate::reading_stats::load();
        ContinueCard { id: ID_FEEDER.next(), rect, children: Vec::new(), info, cover, chapter, stats,
                       heading: None, art: None }
    }

    /// With a heading at the top: `icon`, `title`.
    pub fn with_heading(mut self, icon: &'static str, title: &str) -> ContinueCard {
        self.heading = Some((icon, title.to_string()));
        self
    }

    /// With the drawing of `slot` on the right, if the icon pack has it.
    pub fn with_art(mut self, slot: &'static str) -> ContinueCard {
        self.art = super::art::has(slot).then_some(slot);
        self
    }

    fn heading_rect(&self) -> Option<Rectangle> {
        self.heading.as_ref()?;
        let pad = self.padding();
        Some(rect![self.rect.min.x + pad, self.rect.min.y + px(6.0), self.rect.max.x - pad,
                   self.rect.min.y + px(6.0) + px(HEADING_HEIGHT)])
    }

    /// What the cover and the text fill: under the heading, left of the drawing.
    fn body(&self) -> Rectangle {
        let mut body = card_body(&self.rect);
        if let Some(h) = self.heading_rect() {
            body.min.y = h.max.y - self.padding() + px(4.0);
        }
        if self.art.is_some() {
            body.max.x -= self.rect.width() as i32 * 33 / 100;
        }
        body
    }

    /// The drawing's room: right of the text, under the heading's top.
    fn art_rect(&self) -> Rectangle {
        let pad = self.padding();
        let card = card_body(&self.rect);
        rect![self.body().max.x, card.min.y + pad, card.max.x - pad, card.max.y - pad / 2]
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.info.as_ref().map(|info| &info.file.path)
    }

    pub fn set_chapter(&mut self, chapter: (String, String), rq: &mut RenderQueue) {
        self.chapter = Some(chapter);
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn padding(&self) -> i32 {
        px(28.0)
    }

    fn cover_rect(&self) -> Rectangle {
        let pad = self.padding();
        let body = self.body();
        let h = body.height() as i32 - 2 * pad;
        // A book's 3:4, as in the grids.
        let w = 3 * h / 4;
        rect![body.min.x + pad, body.min.y + pad, body.min.x + pad + w, body.max.y - pad]
    }

    /// Too low for the chapter, the passage and the meta: the title, the author and the
    /// progress only.
    fn compact(&self) -> bool {
        (self.body().height() as i32) < px(300.0)
    }

    /// The title (on two lines at most), the author, and at the bottom the progress bar
    /// with "42% read" on its right.
    fn render_compact(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, info: &Info) {
        let x = self.text_x();
        let pad = self.padding();
        let body = self.body();
        let right = body.max.x - pad - px(6.0);
        let width = right - x;
        let mut y = body.min.y + pad;
        let cy = body.max.y - pad - px(16.0);
        {
            // Two lines of title when the author still fits above the progress bar.
            let author_h = if info.author.is_empty() { 0 } else {
                font(fonts, &CARD_AUTHOR).line_height() as i32 + px(10.0)
            };
            let room = cy - px(7.0) - px(18.0) - author_h;
            let f = font(fonts, &CARD_TITLE_SMALLER[1]);
            let lh = f.line_height() as i32;
            y += f.x_heights.1 as i32 + px(6.0);
            let lines = if y + lh <= room - px(10.0) { 2 } else { 1 };
            for (i, plan) in wrap_text(f, &info.title(), width, lines).into_iter().enumerate() {
                if i > 0 {
                    y += lh;
                }
                f.render(fb, BLACK, &plan, pt!(x, y));
            }
        }
        if !info.author.is_empty() {
            y += font(fonts, &CARD_AUTHOR).line_height() as i32 + px(10.0);
            draw_text(fb, fonts, &CARD_AUTHOR, &info.author, x, y, Some(width), BLACK);
        }
        let (progress, label) = match info.status() {
            Status::Reading(p) => (p.clamp(0.0, 1.0), format!("{}% read", (100.0 * p).floor() as i32)),
            Status::Finished => (1.0, "Finished".to_string()),
            Status::New => (0.0, "Not started".to_string()),
        };
        let w = text_width(fonts, &CARD_META, &label);
        let cap = font(fonts, &CARD_META).x_heights.1 as i32;
        draw_text(fb, fonts, &CARD_META, &label, right - w, cy + cap / 2, None, BLACK);
        let bar_h = px(14.0);
        let track = rect![x, cy - bar_h / 2, (right - w - px(24.0)).min(x + width * 3 / 4), cy + bar_h - bar_h / 2];
        if track.width() as i32 > bar_h {
            rounded(fb, &track, bar_h / 2, GRAY12, Some((px(1.5).max(1), GRAY08)));
            if progress > 0.0 {
                let fill_w = ((track.width() as f32 * progress).round() as i32).max(bar_h);
                rounded(fb, &rect![x, track.min.y, x + fill_w, track.max.y], bar_h / 2, BLACK, None);
            }
        }
    }

    fn text_x(&self) -> i32 {
        self.cover_rect().max.x + px(46.0)
    }

    /// The book was hearted, or not, from its menu: the menu opened from this card
    /// (a hold) shows it.
    pub fn set_favorite(&mut self, path: &Path, favorite: bool) {
        if let Some(info) = self.info.as_mut().filter(|info| info.file.path == path) {
            info.favorite = favorite;
        }
    }
}

impl View for ContinueCard {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(info) = self.info.as_ref() {
                    hub.send(Event::Open(Box::new(info.clone()))).ok();
                } else {
                    bus.push_back(Event::Home(Action::Mode(Mode::Library)));
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(info) = self.info.as_ref() {
                    bus.push_back(Event::Home(Action::BookMenu(Box::new(info.clone()), Rectangle::from_point(center))));
                }
                true
            },
            Event::RefreshBookPreview(ref path, ref preview) if self.path() == Some(path) => {
                self.cover = preview.clone();
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        if wibu() {
            draw_card(fb, &self.rect);
        } else {
            rounded(fb, &self.rect, px(18.0), WHITE, Some((px(2.0), GRAY09)));
        }
        if let (Some(rect), Some((icon, title))) = (self.heading_rect(), self.heading.as_ref()) {
            draw_heading(fb, fonts, &rect, icon, title, None, false);
        }
        if let Some(slot) = self.art {
            super::art::draw(fb, slot, &self.art_rect());
        }

        let info = match self.info.as_ref() {
            Some(info) => info,
            None => {
                let body = self.body();
                let baseline = centered_baseline(fonts, &CARD_TITLE, &body) - px(30.0);
                let cx = body.center().x;
                ui::draw_text_centered(fb, fonts, &CARD_TITLE, "Nothing in progress", cx, baseline, BLACK);
                let width = body.width() as i32 - 2 * self.padding();
                let long = "Open a book from your library to start reading.";
                let msg = if text_width(fonts, &CARD_BODY, long) <= width { long } else { "Open a book from your library." };
                ui::draw_text_centered(fb, fonts, &CARD_BODY, msg, cx, baseline + px(70.0), BLACK);
                return;
            },
        };

        draw_cover(fb, fonts, &self.cover_rect(), self.cover.as_ref(), info);
        if self.compact() {
            self.render_compact(fb, fonts, info);
            return;
        }

        let x = self.text_x();
        let pad = self.padding();
        let body = self.body();
        let right = body.max.x - pad - px(6.0);
        let full_width = right - x;
        let top = body.min.y + pad;
        let bottom = body.max.y - pad;

        // Bottom: the meta on the left and a "Continue reading" pill on the right when
        // wide enough; the progress bar above them, as wide as the text, and above it how
        // far the reading went and the chapter.
        let progress = match info.status() {
            Status::Reading(p) => p.clamp(0.0, 1.0),
            Status::Finished => 1.0,
            Status::New => 0.0,
        };
        let cta_label = if text_width(fonts, &CARD_CTA, CTA_LONG) + px(64.0) <= full_width * 2 / 5 { CTA_LONG } else { "Continue" };
        let show_cta = full_width >= px(500.0);
        let (meta_baseline, meta_max_w, bar_cy) = if show_cta {
            let cta_h = px(64.0);
            let cta_w = text_width(fonts, &CARD_CTA, cta_label) + px(64.0);
            let cta = rect![right - cta_w, bottom - cta_h, right, bottom];
            rounded(fb, &cta, cta_h / 2, BLACK, None);
            let cta_b = centered_baseline(fonts, &CARD_CTA, &cta);
            ui::draw_text_centered(fb, fonts, &CARD_CTA, cta_label, cta.center().x, cta_b, WHITE);
            (centered_baseline(fonts, &CARD_META, &cta), cta.min.x - x - px(20.0), cta.min.y - px(16.0))
        } else {
            let meta_baseline = bottom - px(2.0);
            let meta_h = font(fonts, &CARD_META).line_height() as i32;
            (meta_baseline, full_width, meta_baseline - meta_h - px(22.0))
        };
        let bar_h = px(12.0);
        let track = rect![x, bar_cy - bar_h / 2, right, bar_cy + bar_h - bar_h / 2];
        rounded(fb, &track, bar_h / 2, GRAY11, None);
        if progress > 0.0 {
            let fill_w = ((track.width() as f32 * progress).round() as i32).max(bar_h);
            rounded(fb, &rect![x, track.min.y, x + fill_w, track.max.y], bar_h / 2, BLACK, None);
        }
        // As many parts of the meta as fit, whole.
        let parts = card_meta(info, &self.stats);
        let sep = "  \u{b7}  ";
        let mut meta = String::new();
        for part in &parts {
            let next = if meta.is_empty() { part.clone() } else { format!("{}{}{}", meta, sep, part) };
            if !meta.is_empty() && text_width(fonts, &CARD_META, &next) > meta_max_w {
                break;
            }
            meta = next;
        }
        draw_text(fb, fonts, &CARD_META, &meta, x, meta_baseline, Some(meta_max_w), BLACK);
        // "12% completed · Chapter 3", just above the progress bar.
        let (chapter, excerpt) = self.chapter.clone().unwrap_or_default();
        let done = match info.status() {
            Status::Finished => "Finished".to_string(),
            _ => format!("{}% completed", (100.0 * progress).floor() as i32),
        };
        let line = if chapter.is_empty() { done } else { format!("{}  \u{b7}  {}", done, chapter) };
        let baseline = track.min.y - px(18.0);
        draw_text(fb, fonts, &CARD_CHAPTER, &line, x, baseline, Some(full_width), BLACK);
        let text_bottom = baseline - font(fonts, &CARD_CHAPTER).ascender() - px(8.0);

        // Top: the title on one line (smaller when it's long), else on two (an ellipsis
        // when it's still longer), the author below it.
        let mut y = top;
        let title = info.title();
        let one_line = std::iter::once(&CARD_TITLE).chain(CARD_TITLE_SMALLER.iter())
            .find(|style| text_width(fonts, style, &title) <= full_width);
        let cap_h = font(fonts, &CARD_TITLE).x_heights.1 as i32;
        y += cap_h + px(6.0);
        match one_line {
            Some(style) => { draw_text(fb, fonts, style, &title, x, y, Some(full_width), BLACK); },
            None => {
                let f = font(fonts, &CARD_TITLE_SMALLER[1]);
                let lh = f.line_height() as i32;
                for (i, plan) in wrap_text(f, &title, full_width, 2).into_iter().enumerate() {
                    if i > 0 {
                        y += lh;
                    }
                    f.render(fb, BLACK, &plan, pt!(x, y));
                }
            },
        }
        if !info.author.is_empty() {
            y += font(fonts, &CARD_AUTHOR).line_height() as i32 + px(6.0);
            draw_text(fb, fonts, &CARD_AUTHOR, &info.author, x, y, Some(full_width), BLACK);
        }

        // In italics behind a rule, on the lines left: the last passage highlighted, or
        // else the words the reading stopped at.
        let highlight = info.reader.as_ref()
            .and_then(|r| r.annotations.iter().filter(|a| !a.text.trim().is_empty()).max_by_key(|a| a.modified))
            .map(|a| format!("\u{201C}{}\u{201D}", a.text.split_whitespace().collect::<Vec<_>>().join(" ")));
        let quote = highlight.or_else(|| (!excerpt.is_empty()).then(|| excerpt.clone()));
        if let Some(quote) = quote {
            let top_gap = px(10.0);
            let lines = ((text_bottom - y - top_gap - quote_height(fonts, 0, false)) / quote_line_height(fonts)).clamp(0, 2);
            draw_quote(fb, fonts, &quote, None, x, y + top_gap, full_width, lines as usize);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

/// "Last read 3 days ago".
fn last_read_label(opened: chrono::NaiveDateTime) -> String {
    let minutes = (Local::now().naive_local() - opened).num_minutes().max(0);
    match minutes {
        0 => "Last read just now".to_string(),
        1..=59 => format!("Last read {} min ago", minutes),
        60..=1439 => format!("Last read {} h ago", minutes / 60),
        1440..=2879 => "Last read yesterday".to_string(),
        2880..=10079 => format!("Last read {} days ago", minutes / 1440),
        _ => format!("Last read {}", opened.format("%b %-d, %Y")),
    }
}

/// The pages of a book, when they're known: those of a PDF, a DjVu or a comic, once opened.
/// A reflowable book's positions are bytes, its pages depend on the layout it's read in.
fn known_pages(info: &Info) -> Option<usize> {
    let fixed = matches!(info.file.kind.as_str(), "pdf" | "djvu" | "cbz" | "xps" | "oxps");
    info.reader.as_ref().map(|r| r.pages_count).filter(|&n| fixed && n > 1)
}

/// When the book was read last (or added, never opened) and its pages, when known: under
/// the author in the Library screen's wide cards.
fn book_meta(info: &Info) -> String {
    let when = match info.reader.as_ref() {
        Some(reader) => last_read_label(reader.opened),
        None => format!("Added {}", info.added.format("%b %-d, %Y")),
    };
    match known_pages(info) {
        Some(pages) => format!("{}  \u{b7}  {} pages", when, pages),
        None => when,
    }
}

fn duration_label(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as i64;
    if minutes < 60 {
        format!("{} min", minutes.max(1))
    } else {
        let (h, m) = (minutes / 60, minutes % 60);
        if m == 0 || h >= 10 { format!("{} h", h) } else { format!("{} h {} min", h, m) }
    }
}

/// "About 3 h 20 min left · Today 25 min · 4-day streak". Without a pace for the book yet:
/// when it was last read and its highlights.
fn card_meta(info: &Info, stats: &crate::reading_stats::Stats) -> Vec<String> {
    let mut parts = Vec::new();
    let left = if info.reader.as_ref().is_some_and(|r| !r.finished) {
        stats.time_left(&info.file.path, info.reader.as_ref())
    } else {
        None
    };
    if let Some(left) = left {
        parts.push(format!("About {} left", duration_label(left)));
        let today = stats.today();
        if today >= 60.0 {
            parts.push(format!("Today {}", duration_label(today)));
        }
        let streak = stats.streak();
        if streak >= 2 {
            parts.push(format!("{}-day streak", streak));
        }
        return parts;
    }
    if let Some(reader) = info.reader.as_ref() {
        parts.push(last_read_label(reader.opened));
        let today = stats.today();
        if today >= 60.0 {
            parts.push(format!("Today {}", duration_label(today)));
        }
        let streak = stats.streak();
        if streak >= 2 {
            parts.push(format!("{}-day streak", streak));
        }
        let highlights = reader.annotations.len();
        match highlights {
            0 => (),
            1 => parts.push("1 highlight".to_string()),
            n => parts.push(format!("{} highlights", n)),
        }
    } else {
        parts.push(format!("Added {}", info.added.format("%b %-d, %Y")));
    }
    parts
}

// ------------------------------------------------------------------ Side navigation

/// The rail on the left of Classic Home: an icon for each section with its label under it.
/// Each opens a screen of its own (← comes back to Home): it selects nothing.
pub struct SideNav {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
}

// Insights is the Activity strip at the bottom of Home.
const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::Library, "Library", "book"),
    (Section::Collections, "Collections", "layers"),
    (Section::Highlights, super::HIGHLIGHTS_TITLE, "bookmark"),
    (Section::Annotations, super::ANNOTATIONS_TITLE, "note"),
    (Section::History, "History", "clock"),
];

/// The rail's width, at 300 DPI.
pub(super) const RAIL_WIDTH: f32 = 170.0;
const RAIL_LABEL: Style = style(Family::SansSerif, Variant::REGULAR, 44);

impl SideNav {
    pub fn new(rect: Rectangle) -> SideNav {
        SideNav { id: ID_FEEDER.next(), rect, children: Vec::new() }
    }

    fn item_rect(&self, index: usize) -> Rectangle {
        let h = px(158.0);
        let top = self.rect.min.y + px(16.0) + index as i32 * h;
        rect![self.rect.min.x + px(10.0), top, self.rect.max.x - px(12.0), top + h - px(10.0)]
    }
}

impl View for SideNav {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(index) = (0..SECTIONS.len()).find(|&i| self.item_rect(i).includes(center)) {
                    let action = match SECTIONS[index].0 {
                        Section::Library => Action::Mode(Mode::Library),
                        section => Action::OpenList(section),
                    };
                    bus.push_back(Event::Home(action));
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        // The picture behind the layout shows through the rail.
        super::backdrop::fill(fb, &self.rect);
        let line = px(1.5).max(1);
        // The divider stops above the picture, not to draw over it.
        let divider_x = self.rect.max.x - line;
        let bottom = super::backdrop::top_in(&rect![divider_x - px(40.0), self.rect.min.y, divider_x + px(40.0), self.rect.max.y])
            .map_or(self.rect.max.y, |top| (top - px(24.0)).max(self.rect.min.y));
        vline(fb, divider_x, self.rect.min.y, bottom, line, GRAY11);
        let icon = px(64.0);
        let label_h = px(40.0);
        let gap = px(12.0);
        for (index, (_, label, icon_name)) in SECTIONS.iter().enumerate() {
            let item = self.item_rect(index);
            let style = &RAIL_LABEL;
            // The icon, then its label under it, the two centered in the item.
            let top = item.center().y - (icon + gap + label_h) / 2;
            draw_icon(fb, icon_name, icon, pt!(item.center().x, top + icon / 2), BLACK);
            let width = text_width(fonts, style, label).min(item.width() as i32);
            let label_rect = rect![item.min.x, top + icon + gap, item.max.x, top + icon + gap + label_h];
            let baseline = centered_baseline(fonts, style, &label_rect);
            draw_text(fb, fonts, style, label, item.center().x - width / 2, baseline, Some(item.width() as i32), BLACK);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Library grid

/// How the library panel shows the books.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum PanelStyle {
    /// On the home screen: a heading with the tabs, covers with their title below.
    Home,
    /// The Library screen, as covers: no heading (the screen has its own), a progress
    /// bar and a menu button under each cover.
    Grid,
    /// The Library screen, as a list: a small cover, the title, the author, the progress.
    List,
}

pub struct LibraryPanel {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    style: PanelStyle,
    // The title leads to the Library screen.
    title_link: bool,
    /// On Home: the heading ("Your books ›", grid and list buttons), the books as shelves
    /// of covers (`PanelStyle::Home`) or as a list (`PanelStyle::List`).
    home: bool,
    title: String,
    subtitle: String,
    tab: Tab,
    entries: Vec<Entry>,
    covers: Vec<Option<PathBuf>>,
    page: usize,
    pages_count: usize,
    empty_message: String,
    /// On Home: two shelves, books picked at random then the books added last; the
    /// first this many entries are on the first.
    shelves: Option<usize>,
    /// On Home, the grid and list buttons (not for highlights: a list of passages).
    style_switch: bool,
    /// Classic Home's books, under the greeting and the "continue reading" card: no
    /// heading, the shelves' labels with "See all ›", covers without their title.
    bare: bool,
    /// The grid without its first row of wide cards (see [`LibraryPanel::plain`]).
    plain: bool,
}

/// The Library screen's covers: wide cards on top, then rows of smaller covers.
const FEATURED_WIDE: i32 = 2;
const FEATURED_SMALL: i32 = 5;
/// Heights of the wide cards, at 300 DPI: below the least, the plain grid.
const WIDE_MIN_HEIGHT: f32 = 300.0;
const WIDE_MAX_HEIGHT: f32 = 320.0;
const WIDE_PAD: f32 = 20.0;
const WIDE_TITLE: Style = style(Family::Serif, Variant::BOLD, 82);

/// The left and right margins of Home's shelves, at 300 DPI: Classic Home's other parts
/// keep them too.
pub(super) const HOME_MARGIN: f32 = 34.0;
/// The labels of the shelves on Home.
const SHELF_LABELS: [&str; 2] = ["Recently read", "Recently added"];
const SHELF_TITLE: Style = style(Family::SansSerif, Variant::BOLD, 78);
const SEE_ALL: &str = "See all";
/// Height of a shelf's label in a bare panel, at 300 DPI.
const BARE_LABEL_HEIGHT: f32 = 96.0;
/// Under a cover in a bare panel, at 300 DPI.
const BARE_TILE_TEXT_HEIGHT: f32 = 14.0;
/// Height of a shelf's label, at 300 DPI.
const SHELF_LABEL_HEIGHT: f32 = 66.0;
/// Covers of Classic Home's shelves shorter than this, at 300 DPI: one shelf, not two.
const SHELF_MIN_COVER: f32 = 200.0;
/// Between a shelf's books and the next shelf's label, at 300 DPI.
const SHELF_GAP: f32 = 22.0;
/// Under a cover on Home: two lines of title and the author, at 300 DPI.
const TILE_TEXT_HEIGHT: f32 = 124.0;
/// Under a cover of the Library screen: the title and the menu button, the author.
const GRID_TEXT_HEIGHT: f32 = 106.0;

impl LibraryPanel {
    /// Home's: shelves of covers, or a list when `list`.
    pub fn for_home(rect: Rectangle, tab: Tab, list: bool) -> LibraryPanel {
        let mut panel = LibraryPanel::with_style(rect, tab, if list { PanelStyle::List } else { PanelStyle::Home });
        panel.home = true;
        panel
    }

    pub fn with_style(rect: Rectangle, tab: Tab, style: PanelStyle) -> LibraryPanel {
        LibraryPanel {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            style,
            title_link: false,
            home: false,
            title: String::new(),
            subtitle: String::new(),
            tab,
            entries: Vec::new(),
            covers: Vec::new(),
            page: 0,
            pages_count: 0,
            empty_message: String::new(),
            shelves: None,
            style_switch: true,
            bare: false,
            plain: false,
        }
    }

    /// Classic Home's shelves (see [`LibraryPanel::bare`]).
    /// Without the wide cards of the first row: folders, all of a size.
    pub fn plain(mut self) -> LibraryPanel {
        self.plain = true;
        self
    }

    pub fn bare(mut self) -> LibraryPanel {
        self.bare = true;
        self
    }

    /// Home's shelves (see [`LibraryPanel::shelves`]), or the grid of the filter chosen.
    pub fn set_shelves(&mut self, shelves: Option<usize>) {
        self.shelves = shelves.filter(|_| self.style == PanelStyle::Home);
    }

    /// Books on a shelf of Home.
    pub fn shelf_size(&self) -> usize {
        self.grid_geometry().0
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, title: String, subtitle: String, tab: Tab, entries: Vec<Entry>,
                  covers: Vec<Option<PathBuf>>, page: usize, pages_count: usize,
                  empty_message: String, rq: &mut RenderQueue) {
        self.title = title;
        self.subtitle = subtitle;
        self.tab = tab;
        self.entries = entries;
        self.covers = covers;
        self.page = page;
        self.pages_count = pages_count;
        self.empty_message = empty_message;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Partial));
    }

    pub fn set_title_link(&mut self, link: bool) {
        self.title_link = link;
    }

    /// Whether Home's heading has the grid and list buttons.
    pub fn set_style_switch(&mut self, on: bool) {
        self.style_switch = on;
    }

    fn margin(&self) -> i32 {
        // Home's heading stays put from covers to list.
        if self.home { Self::margin_for(PanelStyle::Home) } else { Self::margin_for(self.style) }
    }

    fn margin_for(style: PanelStyle) -> i32 {
        match style {
            PanelStyle::Home => px(HOME_MARGIN),
            _ => px(40.0),
        }
    }

    fn heading_height(&self) -> i32 {
        if self.bare { 0 } else if self.home { px(110.0) } else { px(24.0) }
    }

    fn shelf_label_height(&self) -> i32 {
        px(if self.bare { BARE_LABEL_HEIGHT } else { SHELF_LABEL_HEIGHT })
    }

    fn tile_text_height(&self) -> i32 {
        px(if self.bare { BARE_TILE_TEXT_HEIGHT } else { TILE_TEXT_HEIGHT })
    }

    fn heading_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x,
              self.rect.min.y + self.heading_height()]
    }

    /// The title and its "›", when it leads to the Library screen.
    fn title_rect(&self, fonts: &mut Fonts) -> Rectangle {
        let heading = self.heading_rect();
        let w = text_width(fonts, &HEADING, &self.title) + px(20.0) + px(64.0);
        rect![heading.min.x, heading.min.y, heading.min.x + self.margin() + w, heading.max.y]
    }

    /// On Home, at the end of the heading: the books as covers, or as a list. The style of
    /// the Library screen too.
    fn style_rects(&self) -> [Rectangle; 2] {
        let heading = self.heading_rect();
        style_pill_rects(self.rect.max.x - self.margin(), heading.center().y + px(6.0))
    }

    /// Columns, rows, tile width, cover height and row height of the grid. A list is a
    /// grid of one column whose rows hold a small cover.
    fn grid_geometry(&self) -> (usize, usize, i32, i32, i32) {
        let style = self.style;
        let margin = self.margin();
        let width = self.rect.width() as i32 - 2 * margin;
        let height = self.grid_height();
        if style == PanelStyle::List {
            // Rows of about 180 px, stretched to fill the panel.
            let rows = (height / px(180.0)).max(1);
            let row_h = height / rows;
            return (1, rows as usize, width, (row_h - px(36.0)).min(px(200.0)), row_h);
        }
        let gap_x = px(28.0);
        let gap_y = px(26.0);
        let (target, below) = match style {
            PanelStyle::Home => (px(190.0), self.tile_text_height()),
            _ => (px(200.0), px(GRID_TEXT_HEIGHT)),
        };
        let geometry = |columns: i32| {
            let tile_w = (width - gap_x * (columns - 1)) / columns;
            let cover_h = tile_w * 4 / 3;
            let row_h = cover_h + below;
            let rows = ((height + gap_y) / (row_h + gap_y)).max(1);
            (columns, rows, tile_w, cover_h, row_h)
        };
        // Classic Home's shelves: four columns, each one row; the covers get shorter
        // rather than more (see `shelf_geometry`).
        if self.bare {
            let (columns, rows, tile_w, cover_h, row_h) = geometry(4);
            return (columns as usize, rows as usize, tile_w, cover_h, row_h);
        }
        let mut g = geometry(((width + gap_x) / (target + gap_x)).max(2));
        // Short panels (landscape): smaller tiles rather than a single row.
        while g.1 < 2 && g.0 < 8 {
            let next = geometry(g.0 + 1);
            if next.1 == g.1 && next.0 >= 8 {
                break;
            }
            g = next;
        }
        let (columns, rows, mut tile_w, mut cover_h, mut row_h) = g;
        // Not even one row fits (a short screen, the Voyage's on its side): shorter covers,
        // narrower too, rather than tiles running into the page indicator and what's below.
        if row_h > height {
            cover_h = (height - below).max(px(120.0));
            tile_w = tile_w.min(cover_h * 3 / 4);
            row_h = cover_h + below;
        }
        (columns as usize, rows as usize, tile_w, cover_h, row_h)
    }

    fn grid_height(&self) -> i32 {
        self.rect.height() as i32 - self.heading_height() - px(PAGER_HEIGHT)
    }

    /// How many books a page holds.
    pub fn capacity(&self) -> usize {
        self.slots().len()
    }

    /// With the wide cards, how far a page turn goes: the two books of the wide cards
    /// make room for the next two, the covers under them move up, and the last books are
    /// followed by the first ones again (see the Home view's paging). None: page by page.
    pub fn page_step(&self) -> Option<usize> {
        (self.wide_count() > 0).then_some(FEATURED_WIDE as usize)
    }

    fn tile_rect(&self, index: usize) -> Rectangle {
        self.slots().get(index).map_or_else(Rectangle::default, |slot| slot.0)
    }

    /// Where each book of the page shown goes, with the height of its cover.
    fn slots(&self) -> Vec<(Rectangle, i32)> {
        if let Some(first) = self.shelves {
            return self.shelf_slots(first);
        }
        if let Some(slots) = self.featured_slots() {
            return slots;
        }
        let (columns, rows, tile_w, cover_h, row_h) = self.grid_geometry();
        let margin = self.margin();
        let width = self.rect.width() as i32 - 2 * margin;
        let gap_x = if columns > 1 { (width - tile_w * columns as i32) / (columns as i32 - 1) } else { 0 };
        let height = self.grid_height();
        let gap_y = if self.style == PanelStyle::List {
            0
        } else if rows > 1 {
            ((height - row_h * rows as i32) / (rows as i32 - 1)).min(px(60.0))
        } else {
            0
        };
        (0..columns * rows).map(|index| {
            let (col, row) = ((index % columns) as i32, (index / columns) as i32);
            let x = self.rect.min.x + margin + col * (tile_w + gap_x);
            let y = self.heading_rect().max.y + row * (row_h + gap_y);
            (rect![x, y, x + tile_w, y + row_h], cover_h)
        }).collect()
    }

    /// Home's two shelves, each under its label: `first` books, then a full row. The
    /// page indicator's room goes to the labels.
    fn shelf_slots(&self, first: usize) -> Vec<(Rectangle, i32)> {
        let (columns, _, tile_w, cover_h, row_h) = self.shelf_geometry();
        let margin = self.margin();
        let width = self.rect.width() as i32 - 2 * margin;
        let gap_x = if columns > 1 { (width - tile_w * columns as i32) / (columns as i32 - 1) } else { 0 };
        let mut slots = Vec::new();
        for (place, (_, count)) in Self::shelves_shown(first.min(columns), columns).into_iter().enumerate() {
            let y = self.shelf_label_rect(place, row_h).max.y;
            for col in 0..count as i32 {
                let x = self.rect.min.x + margin + col * (tile_w + gap_x);
                slots.push((rect![x, y, x + tile_w, y + row_h], cover_h));
            }
        }
        slots
    }

    /// Columns, rows, tile width, cover height and row height of the shelves: two rows
    /// under their labels, the covers shorter when they wouldn't fit.
    fn shelf_geometry(&self) -> (usize, usize, i32, i32, i32) {
        let (columns, rows, tile_w, cover_h, _) = self.grid_geometry();
        let below = self.tile_text_height();
        let room = self.shelf_room(if self.single_shelf() { 1 } else { 2 });
        let cover_h = cover_h.min(room - below).max(px(120.0));
        // Covers made shorter are narrower too: the tiles are as wide as they are, the
        // first against the left margin, the last against the right one.
        let tile_w = tile_w.min(cover_h * 3 / 4);
        (columns, rows, tile_w, cover_h, cover_h + below)
    }

    /// The height of each of `shelves` shelves, its label left out.
    fn shelf_room(&self, shelves: i32) -> i32 {
        let label_h = self.shelf_label_height();
        (self.rect.max.y - self.heading_rect().max.y - shelves * label_h -
         (shelves - 1) * px(SHELF_GAP) - px(8.0)) / shelves
    }

    /// Classic Home's panel holds a single shelf, the books added lately, when two would
    /// make the covers too small to tell apart: under the greeting and the "continue
    /// reading" card of a short screen (the Voyage's, upright).
    pub fn single_shelf(&self) -> bool {
        if !self.bare || self.style != PanelStyle::Home {
            return false;
        }
        let cover_h = self.grid_geometry().3;
        cover_h.min(self.shelf_room(2) - self.tile_text_height()) < px(SHELF_MIN_COVER)
    }

    /// The shelves shown, top to bottom: their label and how many books they hold. Without
    /// books left to pick from (a small library), the books added last are on top.
    fn shelves_shown(first: usize, columns: usize) -> Vec<(usize, usize)> {
        if first > 0 { vec![(0, first), (1, columns)] } else { vec![(1, columns)] }
    }

    fn shelf_label_rect(&self, place: usize, row_h: i32) -> Rectangle {
        let label_h = self.shelf_label_height();
        let y = self.heading_rect().max.y + place as i32 * (label_h + row_h + px(SHELF_GAP));
        rect![self.rect.min.x + self.margin(), y, self.rect.max.x - self.margin(), y + label_h]
    }

    /// The Library screen's pages, as covers, when there's room: a row of two wide
    /// cards (a large cover, the title, the author, the progress), then rows of covers, as
    /// many across as on the other pages (the plain grid). Covers keep the 3:4 of the
    /// books'; the tiles go from margin to margin.
    fn featured_slots(&self) -> Option<Vec<(Rectangle, i32)>> {
        if self.style != PanelStyle::Grid || self.plain {
            return None;
        }
        let margin = self.margin();
        let width = self.rect.width() as i32 - 2 * margin;
        let height = self.grid_height();
        // The title, the author, the menu button under each cover.
        let below = px(GRID_TEXT_HEIGHT);
        let gap_y = px(26.0);
        let gap_x = px(28.0);
        let columns = (self.grid_geometry().0 as i32).max(FEATURED_SMALL);
        let small_w = (width - gap_x * (columns - 1)) / columns;
        let small_h = small_w * 4 / 3;
        let small_row = small_h + below;
        let wide_h = (height - gap_y - small_row).min(px(WIDE_MAX_HEIGHT));
        // Too short for the cards (landscape): the plain grid.
        if wide_h < px(WIDE_MIN_HEIGHT) {
            return None;
        }
        let top = self.heading_rect().max.y;
        let wide_w = (width - gap_x * (FEATURED_WIDE - 1)) / FEATURED_WIDE;
        let mut slots: Vec<_> = (0..FEATURED_WIDE).map(|i| {
            let x = self.rect.min.x + margin + i * (wide_w + gap_x);
            (rect![x, top, x + wide_w, top + wide_h], wide_h)
        }).collect();
        let mut y = top + wide_h + gap_y;
        let left = self.rect.max.y - px(PAGER_HEIGHT) - y;
        let rows = ((left + gap_y) / (small_row + gap_y)).max(1);
        let gap = if rows > 1 { ((left - rows * small_row) / (rows - 1)).min(px(60.0)) } else { 0 };
        // A single row: what's left of the height, up to a point, between it and the cards.
        if rows == 1 {
            y += ((left - small_row) / 2).clamp(0, px(40.0));
        }
        for _ in 0..rows {
            for i in 0..columns {
                let x = self.rect.min.x + margin + i * (small_w + gap_x);
                slots.push((rect![x, y, x + small_w, y + small_row], small_h));
            }
            y += small_row + gap;
        }
        Some(slots)
    }

    /// How many of the first entries are wide cards.
    fn wide_count(&self) -> usize {
        if self.shelves.is_none() && self.featured_slots().is_some() { FEATURED_WIDE as usize } else { 0 }
    }

    /// A wide card's cover, on its left.
    fn wide_cover_rect(card: &Rectangle) -> Rectangle {
        let pad = px(WIDE_PAD);
        let h = card.height() as i32 - 2 * pad;
        rect![card.min.x + pad, card.min.y + pad, card.min.x + pad + h * 3 / 4, card.max.y - pad]
    }

    fn indicator_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.max.y - px(PAGER_HEIGHT), self.rect.max.x, self.rect.max.y]
    }

    fn tile_at(&self, pt: crate::geom::Point) -> Option<usize> {
        (0..self.entries.len()).find(|&i| self.tile_rect(i).includes(pt))
    }

    /// The "⋮" of a book in the Library screen: under the cover (grid), at the end of
    /// the row (list).
    fn tile_menu_rect(&self, index: usize, tile: &Rectangle) -> Option<Rectangle> {
        let s = px(76.0);
        if index < self.wide_count() {
            let pad = px(WIDE_PAD) - px(10.0);
            return Some(rect![tile.max.x - pad - s, tile.max.y - pad - s, tile.max.x - pad, tile.max.y - pad]);
        }
        match self.style {
            PanelStyle::Home => None,
            // On the title's line, under the cover.
            PanelStyle::Grid => {
                let top = tile.max.y - px(GRID_TEXT_HEIGHT) + px(4.0);
                Some(rect![tile.max.x - s + px(18.0), top, tile.max.x + px(18.0), top + s])
            },
            PanelStyle::List => {
                let cy = tile.center().y;
                Some(rect![tile.max.x - s + px(18.0), cy - s / 2, tile.max.x + px(18.0), cy + s / 2])
            },
        }
    }
}

impl View for LibraryPanel {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if self.home && self.heading_rect().includes(center) {
                    let [grid, list] = self.style_rects();
                    if self.style_switch && grid.includes(center) {
                        bus.push_back(Event::Home(Action::LibraryStyle(PanelStyle::Grid)));
                    } else if self.style_switch && list.includes(center) {
                        bus.push_back(Event::Home(Action::LibraryStyle(PanelStyle::List)));
                    } else if self.title_link && self.title_rect(&mut context.fonts).includes(center) {
                        bus.push_back(Event::Home(Action::Mode(Mode::Library)));
                    }
                    return true;
                }
                if let Some(shelf) = self.see_all_at(center, &mut context.fonts) {
                    // The books read lately, or all of them (the books added lately first).
                    let action = if shelf == 0 { Action::OpenList(Section::History) } else { Action::Mode(Mode::Library) };
                    bus.push_back(Event::Home(action));
                    return true;
                }
                if let Some(index) = self.tile_at(center) {
                    match self.entries[index] {
                        Entry::Book(ref info) => {
                            match self.tile_menu_rect(index, &self.tile_rect(index)) {
                                Some(menu) if menu.includes(center) => {
                                    bus.push_back(Event::Home(Action::BookMenu(Box::new(info.clone()), menu)));
                                },
                                _ => { hub.send(Event::Open(Box::new(info.clone()))).ok(); },
                            }
                        },
                        Entry::Dir { ref path, .. } => {
                            bus.push_back(Event::Home(Action::OpenDir(path.clone())));
                        },
                        Entry::Parent(ref path) => {
                            bus.push_back(Event::Home(Action::OpenDir(path.clone())));
                        },
                    }
                } else if let Some(dir) = pager_dir(&self.indicator_rect(), center).filter(|_| self.pages_count > 1) {
                    bus.push_back(Event::Page(dir));
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(index) = self.tile_at(center) {
                    if let Entry::Book(ref info) = self.entries[index] {
                        bus.push_back(Event::Home(Action::BookMenu(Box::new(info.clone()),
                                                                   Rectangle::from_point(center))));
                    }
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.rect.includes(start) => {
                match dir {
                    Dir::West => bus.push_back(Event::Page(CycleDir::Next)),
                    Dir::East => bus.push_back(Event::Page(CycleDir::Previous)),
                    _ => (),
                }
                true
            },
            Event::RefreshBookPreview(ref path, ref preview) => {
                let index = self.entries.iter().position(|e| matches!(e, Entry::Book(info) if info.file.path == *path));
                if let Some(index) = index {
                    self.covers[index] = preview.clone();
                    rq.add(RenderData::new(self.id, self.tile_rect(index), UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    // A new cover only refreshes its own tile. The region is widened to whole items,
    // so that nothing is drawn twice without being cleared first.
    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        let mut area = match rect.intersection(&self.rect) {
            Some(area) => area,
            None => return self.rect,
        };
        if self.entries.is_empty() {
            return self.rect;
        }
        let mut items = vec![self.heading_rect(), self.indicator_rect()];
        items.extend((0..self.entries.len()).map(|i| self.tile_rect(i)));
        for item in &items {
            if area.overlaps(item) {
                area.absorb(item);
            }
        }
        area
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let area = self.render_rect(&rect);
        super::backdrop::fill(fb, &area);
        let margin = self.margin();
        let heading = self.heading_rect();

        if self.home && !self.bare && area.overlaps(&heading) {
            self.render_heading(fb, fonts, &heading);
        }

        if self.entries.is_empty() {
            // The message, and how to get there on the lines below it, smaller.
            let mut lines = self.empty_message.lines();
            let first = lines.next().unwrap_or_default();
            let width = self.rect.width() as i32 - 2 * margin;
            let w = text_width(fonts, &EMPTY, first);
            let mut y = heading.max.y + px(160.0);
            draw_text(fb, fonts, &EMPTY, first, self.rect.center().x - w / 2, y, Some(width), GRAY03);
            y += px(30.0);
            for hint in lines {
                let f = font(fonts, &EMPTY_HINT);
                let lh = f.line_height() as i32;
                for plan in wrap_text(f, hint, width, 3) {
                    y += lh;
                    f.render(fb, GRAY03, &plan, pt!(self.rect.center().x - plan.width / 2, y));
                }
            }
            return;
        }

        let slots = self.slots();
        if let Some(first) = self.shelves {
            let row_h = slots.last().map_or(0, |slot| slot.0.height() as i32);
            for (place, (shelf, _)) in Self::shelves_shown(first, usize::MAX).into_iter().enumerate() {
                let label = self.shelf_label_rect(place, row_h);
                if area.overlaps(&label) && self.bare {
                    self.render_bare_label(fb, fonts, &label, shelf);
                } else if area.overlaps(&label) {
                    let baseline = label.max.y - px(22.0);
                    draw_text(fb, fonts, &TAB_ACTIVE, SHELF_LABELS[shelf], label.min.x, baseline, Some(label.width() as i32), BLACK);
                }
            }
        }
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(&(tile, cover_h)) = slots.get(index) else { break };
            if !area.overlaps(&tile) {
                continue;
            }
            match (self.style, entry) {
                (PanelStyle::Grid, Entry::Book(info)) => self.render_grid_tile(fb, fonts, info, index, &tile, cover_h),
                (PanelStyle::List, Entry::Book(info)) => self.render_list_row(fb, fonts, info, index, &tile, cover_h),
                (PanelStyle::List, _) => Self::render_list_folder_row(fb, fonts, entry, &tile, cover_h),
                _ => self.render_tile(fb, fonts, entry, index, &tile, tile.width() as i32, cover_h),
            }
        }

        if self.pages_count > 1 && area.overlaps(&self.indicator_rect()) {
            draw_pager(fb, fonts, &self.indicator_rect(), self.page, self.pages_count);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

impl LibraryPanel {
    /// A bare panel's "See all ›" of the shelf under `pt`: which shelf (0, the books being
    /// read; 1, the books added lately).
    fn see_all_at(&self, pt: crate::geom::Point, fonts: &mut Fonts) -> Option<usize> {
        let first = self.shelves.filter(|_| self.bare && !self.entries.is_empty())?;
        let row_h = self.shelf_geometry().4;
        Self::shelves_shown(first, usize::MAX).into_iter().enumerate()
            .find(|&(place, _)| self.see_all_rect(&self.shelf_label_rect(place, row_h), fonts).includes(pt))
            .map(|(_, (shelf, _))| shelf)
    }

    /// "See all ›" at the end of a shelf's label, a finger high.
    fn see_all_rect(&self, label: &Rectangle, fonts: &mut Fonts) -> Rectangle {
        let w = text_width(fonts, &TAB, SEE_ALL) + px(70.0);
        let cy = label.center().y;
        rect![label.max.x - w - px(16.0), cy - px(44.0), label.max.x + px(16.0), cy + px(44.0)]
    }

    /// A bare panel's shelf label: its icon, the label, "See all ›" on the right.
    fn render_bare_label(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, label: &Rectangle, shelf: usize) {
        let cy = label.center().y;
        let link = self.see_all_rect(label, fonts);
        let x = label.min.x;
        let baseline = cy + font(fonts, &SHELF_TITLE).x_heights.1 as i32 / 2;
        draw_text(fb, fonts, &SHELF_TITLE, SHELF_LABELS[shelf], x, baseline, Some(link.min.x - x - px(12.0)), BLACK);
        let chevron = px(40.0);
        let end = label.max.x - chevron;
        let w = text_width(fonts, &TAB, SEE_ALL);
        let baseline = cy + font(fonts, &TAB).x_heights.1 as i32 / 2;
        draw_text(fb, fonts, &TAB, SEE_ALL, end - px(10.0) - w, baseline, None, BLACK);
        draw_icon(fb, "chevron-right", chevron, pt!(end + chevron / 2, cy), BLACK);
    }

    fn render_heading(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, heading: &Rectangle) {
        let margin = self.margin();
        let [grid, list] = self.style_rects();

        // Title ("Your books ›" when it opens the Library screen), and a subtitle (the
        // current folder, the results' count).
        let baseline = heading.center().y + px(6.0) + font(fonts, &HEADING).x_heights.1 as i32 / 2;
        let chevron_w = if self.title_link { px(64.0) } else { 0 };
        let end_x = if self.style_switch { grid.min.x } else { heading.max.x - margin };
        let title_max = end_x - heading.min.x - margin - px(16.0) - chevron_w;
        let x = heading.min.x + margin;
        let mut end = x + draw_text(fb, fonts, &HEADING, &self.title, x, baseline, Some(title_max), BLACK);
        if self.title_link {
            let cy = baseline - font(fonts, &HEADING).x_heights.1 as i32 / 2;
            draw_icon(fb, "chevron-right", px(52.0), pt!(end + px(36.0), cy), BLACK);
            end += chevron_w;
        }
        if !self.subtitle.is_empty() {
            let x = end + px(16.0);
            let max = end_x - x - px(16.0);
            if max > px(60.0) {
                draw_text(fb, fonts, &HEADING_SUB, &self.subtitle, x, baseline, Some(max), BLACK);
            }
        }

        // Grid | list, the one shown black.
        if self.style_switch {
            draw_style_pill(fb, &[grid, list], self.style == PanelStyle::List);
        }
    }

    /// Library screen, grid: the cover (hearted or not), then the progress bar, the
    /// percentage ("New" for a book never opened) and the menu button.
    fn render_grid_tile(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, info: &Info, index: usize,
                        tile: &Rectangle, cover_h: i32) {
        if index < self.wide_count() {
            self.render_wide_card(fb, fonts, info, index, tile);
            return;
        }
        // The cover with how far the reading went on it, as on Home; under it the title
        // (dark covers don't show theirs) and the menu button, then the author.
        let cover = rect![tile.min.x, tile.min.y, tile.max.x, tile.min.y + cover_h];
        let frame = draw_cover_filled(fb, fonts, &cover, self.covers[index].as_ref(), info);
        draw_progress_badge(fb, fonts, &frame, info);
        if info.favorite {
            draw_favorite_badge(fb, &frame);
        }
        let menu = self.tile_menu_rect(index, tile).unwrap();
        draw_icon(fb, "more-v", px(44.0), menu.center(), BLACK);
        let x = frame.min.x;
        let title_w = menu.min.x - x;
        let cap = font(fonts, &TILE_TITLE).x_heights.1 as i32;
        let y = menu.center().y + cap / 2;
        draw_text(fb, fonts, &TILE_TITLE, &info.title(), x, y, Some(title_w), BLACK);
        if !info.author.is_empty() {
            let y = y + font(fonts, &TILE_AUTHOR).line_height() as i32 + px(2.0);
            draw_text(fb, fonts, &TILE_AUTHOR, &info.author, x, y, Some(frame.width() as i32), GRAY03);
        }
    }

    /// Library screen, a wide card: the cover on the left; the title, the author, and at the
    /// bottom the progress and the menu button on its right.
    fn render_wide_card(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, info: &Info, index: usize,
                        card: &Rectangle) {
        rounded(fb, card, px(16.0), WHITE, Some((px(1.5).max(1), GRAY11)));
        let cover = Self::wide_cover_rect(card);
        let frame = draw_cover_filled(fb, fonts, &cover, self.covers[index].as_ref(), info);
        if info.favorite {
            draw_favorite_badge(fb, &frame);
        }
        let menu = self.tile_menu_rect(index, card).unwrap();
        draw_icon(fb, "more-v", px(44.0), menu.center(), BLACK);
        let x = frame.max.x + px(26.0);
        let w = card.max.x - px(WIDE_PAD) - x;
        let mut y = cover.min.y;
        let author_h = if info.author.is_empty() { 0 } else { font(fonts, &LIST_AUTHOR).line_height() as i32 + px(6.0) };
        let meta_h = font(fonts, &LIST_PAGES).line_height() as i32 + px(10.0);
        {
            let f = font(fonts, &WIDE_TITLE);
            let lh = f.line_height() as i32;
            // As many lines as fit above the author, the meta and the progress.
            let room = menu.min.y - px(16.0) - author_h - meta_h - y;
            let lines = (room / lh).clamp(1, 4) as usize;
            for (i, plan) in wrap_text(f, &info.title(), w, lines).into_iter().enumerate() {
                y += if i == 0 { f.x_heights.1 as i32 + px(4.0) } else { lh };
                f.render(fb, BLACK, &plan, pt!(x, y));
            }
        }
        if !info.author.is_empty() {
            y += author_h;
            draw_text(fb, fonts, &LIST_AUTHOR, &info.author, x, y, Some(w), BLACK);
        }
        y += meta_h;
        draw_text(fb, fonts, &LIST_PAGES, &book_meta(info), x, y, Some(w), GRAY03);
        draw_progress_line(fb, fonts, info, x, menu.min.x - px(4.0), menu.center().y);
    }

    /// Library screen, list: a small cover, the title and the author, the progress.
    fn render_list_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, info: &Info, index: usize,
                       row: &Rectangle, cover_h: i32) {
        let cy = row.center().y;
        let cover_w = cover_h * 3 / 4;
        let cover = rect![row.min.x, cy - cover_h / 2, row.min.x + cover_w, cy + cover_h / 2];
        let frame = draw_cover(fb, fonts, &cover, self.covers[index].as_ref(), info);
        if info.favorite {
            draw_favorite_badge(fb, &frame);
        }
        let menu = self.tile_menu_rect(index, row).unwrap();
        draw_icon(fb, "more-v", px(44.0), menu.center(), BLACK);
        let x = cover.max.x + px(36.0);
        let max_w = menu.min.x - px(16.0) - x;
        let title_cap = font(fonts, &LIST_TITLE).x_heights.1 as i32;
        let mut y = cover.min.y + px(8.0) + title_cap;
        draw_text(fb, fonts, &LIST_TITLE, &info.title(), x, y, Some(max_w), BLACK);
        if !info.author.is_empty() {
            y += font(fonts, &LIST_AUTHOR).line_height() as i32 + px(6.0);
            draw_text(fb, fonts, &LIST_AUTHOR, &info.author, x, y, Some(max_w), BLACK);
        }
        let bar_x1 = x + (max_w * 3 / 5).min(px(520.0));
        let bar_cy = cover.max.y - px(26.0);
        draw_progress_line(fb, fonts, info, x, bar_x1, bar_cy);
        // How long the book is, when known.
        if let Some(pages) = known_pages(info) {
            let text = format!("{} pages", pages);
            let px0 = bar_x1 + px(36.0);
            let cap = font(fonts, &LIST_PAGES).x_heights.1 as i32;
            if text_width(fonts, &LIST_PAGES, &text) <= menu.min.x - px(16.0) - px0 {
                draw_text(fb, fonts, &LIST_PAGES, &text, px0, bar_cy + cap / 2, None, GRAY03);
            }
        }
        // Thin rule between rows.
        hline(fb, row.min.x, row.max.x, row.max.y - 1, px(1.5).max(1), GRAY13);
    }

    /// List, a collection or the way back: a box as big as a book's cover with the folder
    /// (the arrow), the name and how many books, as a book's row.
    fn render_list_folder_row(fb: &mut dyn Framebuffer, fonts: &mut Fonts, entry: &Entry,
                              row: &Rectangle, cover_h: i32) {
        let cy = row.center().y;
        let cover_w = cover_h * 3 / 4;
        let cover = rect![row.min.x, cy - cover_h / 2, row.min.x + cover_w, cy + cover_h / 2];
        let (icon, title, sub) = match *entry {
            Entry::Dir { ref name, count, .. } => {
                rounded(fb, &cover, px(12.0), GRAY14, Some((px(1.5).max(1), GRAY10)));
                ("folder", name.clone(), format!("{} book{}", count, if count == 1 { "" } else { "s" }))
            },
            Entry::Parent(_) => {
                rounded(fb, &cover, px(12.0), WHITE, Some((px(1.5).max(1), GRAY10)));
                ("arrow-up", "Back".to_string(), String::new())
            },
            Entry::Book(_) => return,
        };
        draw_icon(fb, icon, cover_w * 3 / 5, cover.center(), GRAY04);
        let x = cover.max.x + px(36.0);
        let max_w = row.max.x - px(16.0) - x;
        let mut y = cover.min.y + px(8.0) + font(fonts, &LIST_TITLE).x_heights.1 as i32;
        draw_text(fb, fonts, &LIST_TITLE, &title, x, y, Some(max_w), BLACK);
        if !sub.is_empty() {
            y += font(fonts, &LIST_AUTHOR).line_height() as i32 + px(6.0);
            draw_text(fb, fonts, &LIST_AUTHOR, &sub, x, y, Some(max_w), GRAY03);
        }
        hline(fb, row.min.x, row.max.x, row.max.y - 1, px(1.5).max(1), GRAY13);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tile(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, entry: &Entry, index: usize,
                   tile: &Rectangle, tile_w: i32, cover_h: i32) {
        {
            let cover = rect![tile.min.x, tile.min.y, tile.max.x, tile.min.y + cover_h];
            let label = match *entry {
                Entry::Book(ref info) => {
                    // Home's shelves: the cover fills its column, edge to edge, so the
                    // columns line up with the labels and the card above them.
                    let frame = if self.bare {
                        draw_cover_filled(fb, fonts, &cover, self.covers[index].as_ref(), info)
                    } else {
                        draw_cover(fb, fonts, &cover, self.covers[index].as_ref(), info)
                    };
                    draw_progress_badge(fb, fonts, &frame, info);
                    if info.favorite {
                        draw_favorite_badge(fb, &frame);
                    }
                    if self.bare {
                        return;
                    }
                    info.title()
                },
                // The folder in its box; under it the name, in bold, and how many books, as
                // in the list.
                Entry::Dir { ref name, count, .. } => {
                    rounded(fb, &cover, px(14.0), GRAY14, Some((px(1.5).max(1), GRAY10)));
                    draw_icon(fb, "folder", tile_w / 2, cover.center(), GRAY04);
                    let f = font(fonts, &FOLDER_NAME);
                    let mut y = cover.max.y + px(12.0);
                    for plan in wrap_text(f, name, tile_w, 2) {
                        y += f.line_height() as i32;
                        f.render(fb, BLACK, &plan, pt!(tile.min.x, y));
                    }
                    let text = format!("{} book{}", count, if count == 1 { "" } else { "s" });
                    y += font(fonts, &TILE_AUTHOR).line_height() as i32;
                    draw_text(fb, fonts, &TILE_AUTHOR, &text, tile.min.x, y, Some(tile_w), GRAY03);
                    return;
                },
                Entry::Parent(_) => {
                    rounded(fb, &cover, px(14.0), WHITE, Some((px(1.5).max(1), GRAY10)));
                    draw_icon(fb, "arrow-up", tile_w / 3, cover.center(), GRAY04);
                    "Back".to_string()
                },
            };
            let f = font(fonts, &TILE_TITLE);
            let line_height = f.line_height();
            let mut y = cover.max.y + px(12.0);
            for plan in wrap_text(f, &label, tile_w, 2) {
                y += line_height;
                f.render(fb, BLACK, &plan, pt!(tile.min.x, y));
            }
            if let Entry::Book(info) = entry {
                if !info.author.is_empty() {
                    y += font(fonts, &TILE_AUTHOR).line_height() as i32;
                    draw_text(fb, fonts, &TILE_AUTHOR, &info.author, tile.min.x, y, Some(tile_w), GRAY03);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ Bottom navigation

/// Titos' bottom bar (`ui::BottomNav::titos`), icons without labels: Application · (Home) · Feed. Tools is a
/// folder in Applications, Notes an app of its own. On Home, the round button on its right
/// opens the global search (`Event::OpenSearch`).
pub struct BottomNav {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    active: Option<usize>,
    search: bool,
    /// A drawing in the bottom left corner, left of the bar (Wibu's `corner`).
    art: Option<&'static str>,
}

pub use crate::view::ui::{TITOS_NAV_APPS as NAV_APPS, TITOS_NAV_HOME as NAV_HOME, TITOS_NAV_FEEDS as NAV_FEEDS};

impl BottomNav {
    pub fn new(rect: Rectangle, active: Option<usize>) -> BottomNav {
        BottomNav { id: ID_FEEDER.next(), rect, children: Vec::new(), active, search: false, art: None }
    }

    /// With the drawing of `slot` left of the bar, if the icon pack has it.
    pub fn with_art(mut self, slot: &'static str) -> BottomNav {
        self.art = super::art::has(slot).then_some(slot);
        self
    }

    /// The room left of the bar, for the drawing.
    fn art_room(&self) -> Rectangle {
        let pill = self.bar().pill_rect(&self.rect);
        rect![self.rect.min.x + px(32.0), self.rect.min.y + px(10.0), pill.min.x - px(20.0), self.rect.max.y - px(10.0)]
    }

    /// With the search button.
    pub fn with_search(mut self, search: bool) -> BottomNav {
        self.search = search;
        self
    }

    fn bar(&self) -> ui::BottomNav<'static> {
        ui::BottomNav::titos(self.active).icons_only().action(self.search.then_some("search"))
    }
}

impl View for BottomNav {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if self.bar().hits_action(&self.rect, center) {
                    bus.push_back(Event::OpenSearch(String::new()));
                    return true;
                }
                let index = self.bar().hit(&self.rect, center);
                match index {
                    Some(NAV_APPS) => bus.push_back(Event::Home(Action::AppsMenu(self.bar().item_rect(&self.rect, NAV_APPS)))),
                    Some(NAV_FEEDS) => bus.push_back(Event::Home(Action::Mode(Mode::Feeds))),
                    Some(NAV_HOME) if self.active == Some(NAV_HOME) => bus.push_back(Event::Home(Action::HomeAgain)),
                    Some(NAV_HOME) => bus.push_back(Event::Home(Action::Mode(Mode::Home))),
                    _ => (),
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        if let Some(slot) = self.art {
            super::art::draw_left(fb, slot, &self.art_room());
        }
        self.bar().draw_over(fb, fonts, &self.rect);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Classic Home's panel under the greeting and the card: from 606 to above the Activity strip.
    fn classic_panel(width: i32, bottom: i32) -> LibraryPanel {
        LibraryPanel::for_home(rect![170, 606, width, bottom], Tab::All, false).bare()
    }

    #[test]
    fn classic_shelves_on_a_short_screen() {
        // The Oasis, upright: two shelves.
        let oasis = classic_panel(1264, 1352);
        assert!(!oasis.single_shelf());
        // The Voyage, upright: two shelves would have covers ~130 pixels high; one shelf, the
        // books added lately, with covers as on the Oasis.
        let voyage = classic_panel(1072, 1120);
        assert!(voyage.single_shelf());
        let (_, _, tile_w, cover_h, _) = voyage.shelf_geometry();
        assert!(cover_h >= px(SHELF_MIN_COVER), "{}", cover_h);
        assert!(tile_w * 4 >= cover_h * 3 - 4);
        // Its slots are under one label, in the panel.
        let mut voyage = voyage;
        voyage.set_shelves(Some(0));
        for (r, _) in voyage.slots() {
            assert!(r.max.y <= voyage.rect.max.y, "{:?}", r);
        }
    }

    #[test]
    fn library_grid_fits_short_screens() {
        // The Library screen's books under its header and filters, the Voyage and the Oasis
        // both ways: no tile runs into the page indicator.
        for (w, h) in [(1072, 1448), (1448, 1072), (1264, 1680), (1680, 1264)] {
            let mut panel = LibraryPanel::with_style(rect![0, 322, w, h - 172], Tab::All, PanelStyle::Grid);
            panel.update(String::new(), String::new(), Tab::All, Vec::new(), Vec::new(), 0, 1,
                         String::new(), &mut RenderQueue::new());
            let indicator = panel.indicator_rect();
            let slots = panel.slots();
            assert!(!slots.is_empty());
            for (r, _) in slots {
                assert!(r.max.y <= indicator.min.y, "{}×{}: {:?} over {:?}", w, h, r, indicator);
                assert!(r.max.x <= w);
            }
        }
    }
}
