//! The sleep screen (and the "powered off" one), drawn when `powerd` is about to suspend.
//!
//! What it shows is `rest.sleep-screen` (or `power-off-screen`) in `titos.toml`, picked in
//! Settings → Resting → Sleep screen:
//! - `logo:` "Sleeping" and Titos' logo,
//! - `cover:` the cover of the book being read,
//! - `cover-banner:` the same, with a thin strip at its bottom: % read, time left, streak,
//! - `highlight:` a passage highlighted somewhere in the library, picked at random, with
//!   its book's title,
//! - `clock:` a desk clock, without the time: the day, large, the date, "Asleep since 22:07",
//!   a month calendar, today's reading goal and the notes pinned in Notes. A time kept up to
//!   date woke the Kindle at every minute (its battery went in a day or two, Oasis 2,
//!   2026-12-18), and one that was not read as wrong: nothing on it goes stale but the day,
//!   and `app.rs` asks `powerd` to wake the device at midnight for that
//!   ([`Intermission::wakes_at_midnight`]).
//! - anything else: the path of a picture.

use std::fs;
use std::path::{Path, PathBuf};
use chrono::{Datelike, Local, NaiveDate};
use crate::device::CURRENT_DEVICE;
use crate::document::book;
use crate::document::image::Image;
use crate::geom::{Point, Rectangle};
use crate::font::{Fonts, Family, Variant, font_from_style, DISPLAY_STYLE};
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::settings::{IntermKind, LOGO_SPECIAL_PATH, COVER_SPECIAL_PATH, COVER_BANNER_SPECIAL_PATH,
                      HIGHLIGHT_SPECIAL_PATH, CLOCK_SPECIAL_PATH};
use crate::metadata::{SortMethod, BookQuery, Info, sort};
use crate::color::{Color, TEXT_NORMAL, TEXT_INVERTED_HARD, BLACK, WHITE, GRAY05, GRAY07, GRAY08, GRAY12, GRAY13};
use crate::context::Context;
use crate::reading_stats;
use crate::view::ui::{px, style, metrics, draw_text, draw_text_centered, draw_text_right,
                      wrap_words, hline, rounded, disk};

// ------------------------------------------------------------------ Styles

const BANNER_TEXT: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 60);
const QUOTE_LABEL: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 56);
const QUOTE_MARK: crate::font::Style = style(Family::Serif, Variant::BOLD, 400);
/// The passage: the largest of these that fits.
const QUOTE_SIZES: [u32; 7] = [120, 108, 96, 86, 76, 68, 60];
const QUOTE_TITLE: crate::font::Style = style(Family::Serif, Variant::BOLD, 80);
const QUOTE_AUTHOR: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 62);
/// The day, as large as the band is wide but no larger than this.
const CLOCK_DAY: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 600);
const CLOCK_DATE: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 90);
const CLOCK_SMALL: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 56);
const CAL_MONTH: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 72);
const CAL_DAY: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 64);
const CAL_DAY_BOLD: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 64);
const CAL_WEEKDAY: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 52);
const GOAL_NUMBER: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 140);
const GOAL_UNIT: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 60);
const SECTION: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 60);
const NOTE_TITLE: crate::font::Style = style(Family::SansSerif, Variant::BOLD, 66);
const NOTE_BODY: crate::font::Style = style(Family::SansSerif, Variant::REGULAR, 60);

/// The desk clock's pinned notes, at most.
const MAX_NOTES: usize = 2;
/// The desk clock's bands, from the top: the clock, the calendar and goal, the notes.
const CLOCK_HEIGHT: f32 = 560.0;
const MIDDLE_HEIGHT: f32 = 580.0;
/// The least room the day's goal (its ring, the minutes to go) is drawn in.
const GOAL_MIN_WIDTH: f32 = 320.0;
const GOAL_MIN_HEIGHT: f32 = 480.0;
/// The least room the pinned notes are drawn in.
const NOTES_MIN_HEIGHT: f32 = 200.0;

pub struct Intermission {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    message: Message,
    halt: bool,
}

pub enum Message {
    Text(String),
    Image(PathBuf),
    Cover(PathBuf, Option<Banner>),
    Highlight(Highlight),
    Clock(Box<Desk>),
}

/// The strip at the bottom of the cover.
pub struct Banner {
    pub progress: f32,
    pub text: String,
}

pub struct Highlight {
    pub text: String,
    pub title: String,
    pub author: String,
}

/// What the desk clock shows, read when it goes up and again at midnight.
pub struct Desk {
    pub day: NaiveDate,
    /// When the Kindle went to sleep ("Asleep since 22:07").
    pub since: chrono::DateTime<Local>,
    pub time_format: String,
    pub battery: Option<u8>,
    /// Seconds read today, and the goal in minutes.
    pub today: f64,
    pub goal: u32,
    pub streak: u32,
    /// The days of this month with some reading.
    pub read_days: Vec<u32>,
    /// Pinned notes: title and their first lines.
    pub notes: Vec<(String, String)>,
}

impl Intermission {
    pub fn new(rect: Rectangle, kind: IntermKind, context: &Context) -> Intermission {
        let path = &context.settings.intermissions[kind];
        let text = || Message::Text(kind.text().to_string());
        let message = match path.to_str() {
            Some(LOGO_SPECIAL_PATH) => text(),
            Some(COVER_SPECIAL_PATH) => current_book(context).map_or_else(text, |info| {
                Message::Cover(context.library.home.join(&info.file.path), None)
            }),
            Some(COVER_BANNER_SPECIAL_PATH) => current_book(context).map_or_else(text, |info| {
                Message::Cover(context.library.home.join(&info.file.path), Some(banner(&info)))
            }),
            // Powered off: a random passage or a clock that stops make little sense.
            Some(HIGHLIGHT_SPECIAL_PATH) if kind == IntermKind::Suspend => {
                random_highlight(context).map_or_else(text, Message::Highlight)
            },
            Some(CLOCK_SPECIAL_PATH) if kind == IntermKind::Suspend => Message::Clock(Box::new(desk(context))),
            Some(HIGHLIGHT_SPECIAL_PATH | CLOCK_SPECIAL_PATH) => text(),
            _ => Message::Image(path.clone()),
        };
        Intermission {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            message,
            halt: kind == IntermKind::PowerOff,
        }
    }

    /// Reads what needs the context mutably (the battery level of the desk clock): called
    /// once made, before it's drawn.
    pub fn prepare(&mut self, context: &mut Context) {
        if let Message::Clock(ref mut desk) = self.message {
            desk.battery = battery_level(context);
        }
    }

    /// The desk clock: the device should wake up at midnight, to show the new day.
    pub fn wakes_at_midnight(&self) -> bool {
        matches!(self.message, Message::Clock(_))
    }

    /// The desk clock's time and battery, a band at the top.
    fn clock_rect(&self) -> Rectangle {
        DeskLayout::new(&self.rect).clock
    }
}

/// The book being read: the last one opened.
fn current_book(context: &Context) -> Option<Info> {
    let query = BookQuery {
        reading: Some(true),
        .. Default::default()
    };
    let (mut files, _) = context.library.list(&context.library.home, Some(&query), false);
    sort(&mut files, SortMethod::Opened, true);
    files.into_iter().next()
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

/// "42% read · 3 h 20 min left · 5-day streak".
fn banner(info: &Info) -> Banner {
    let stats = reading_stats::load();
    let reader = info.reader.as_ref();
    let progress = match reader {
        Some(r) if r.finished => 1.0,
        Some(r) if r.pages_count > 0 => (r.current_page as f32 / r.pages_count as f32).clamp(0.0, 1.0),
        _ => 0.0,
    };
    let mut parts = vec![format!("{}% read", (progress * 100.0).floor() as u32)];
    if reader.is_some_and(|r| !r.finished) {
        if let Some(left) = stats.time_left(&info.file.path, reader) {
            parts.push(format!("{} left", duration_label(left)));
        }
    }
    match stats.streak() {
        0 => (),
        1 => parts.push("1-day streak".to_string()),
        n => parts.push(format!("{}-day streak", n)),
    }
    Banner { progress, text: parts.join("  ·  ") }
}

/// A random highlighted passage of the library.
fn random_highlight(context: &Context) -> Option<Highlight> {
    let query = BookQuery {
        annotations: Some(true),
        .. Default::default()
    };
    let (files, _) = context.library.list(&context.library.home, Some(&query), false);
    let all: Vec<(&Info, &str)> = files.iter()
        .flat_map(|info| info.reader.iter().flat_map(|r| r.annotations.iter())
                             .map(move |a| (info, a.text.trim())))
        .filter(|(_, text)| text.chars().count() >= 12)
        .collect();
    if all.is_empty() {
        return None;
    }
    let (info, text) = all[random_index(all.len())];
    Some(Highlight {
        text: text.split_whitespace().collect::<Vec<_>>().join(" "),
        title: info.title(),
        author: info.author.clone(),
    })
}

/// Good enough for picking a passage: the clock's nanoseconds, mixed.
fn random_index(len: usize) -> usize {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    (x % len as u64) as usize
}

fn desk(context: &Context) -> Desk {
    let now = Local::now();
    let day = now.date_naive();
    let stats = reading_stats::load();
    let first = day.with_day(1).unwrap_or(day);
    let read_days = (1..=day.day())
        .filter(|&d| first.with_day(d).is_some_and(|date| stats.seconds_on(date) >= reading_stats::STREAK_SECONDS))
        .collect();
    Desk {
        day,
        since: now,
        time_format: context.settings.time_format.clone(),
        battery: None,
        today: stats.today(),
        goal: stats.daily_goal,
        streak: stats.streak(),
        read_days,
        notes: pinned_notes(&crate::crossapp::notes_dir()),
    }
}

/// The notes pinned in Notes (`.pinned` lists their file names), most recently changed
/// first: their title and what follows it, Markdown marks left out.
pub fn pinned_notes(dir: &Path) -> Vec<(String, String)> {
    let Ok(list) = fs::read_to_string(dir.join(".pinned")) else { return Vec::new() };
    let mut notes: Vec<(std::time::SystemTime, String, String)> = list.lines()
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.contains('/'))
        .filter_map(|name| {
            let path = dir.join(name);
            let text = fs::read_to_string(&path).ok()?;
            let modified = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
            let mut lines = text.lines().map(clean_line).filter(|l| !l.is_empty());
            let title = lines.next().unwrap_or_default();
            let body = lines.take(12).collect::<Vec<_>>().join("\n");
            Some((modified, title, body))
        })
        .collect();
    notes.sort_by(|a, b| b.0.cmp(&a.0));
    notes.into_iter().take(MAX_NOTES).map(|(_, t, b)| (t, b)).collect()
}

/// A Markdown line as plain text: headings, list marks and tasks (☐ ☑ •, drawn as shapes
/// by `render_notes`).
fn clean_line(line: &str) -> String {
    let line = line.trim().trim_start_matches('#').trim();
    let (mark, rest) = if let Some(rest) = line.strip_prefix("- [ ] ").or_else(|| line.strip_prefix("* [ ] ")) {
        ("☐ ", rest)
    } else if let Some(rest) = line.strip_prefix("- [x] ").or_else(|| line.strip_prefix("- [X] "))
                                   .or_else(|| line.strip_prefix("* [x] ")) {
        ("☑ ", rest)
    } else if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        ("• ", rest)
    } else {
        ("", line)
    };
    let rest = rest.replace("**", "").replace('`', "");
    format!("{}{}", mark, rest.trim())
}

impl View for Intermission {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        // The desk clock follows the days (woken at midnight, see `app.rs`): the day, the
        // calendar, today's reading and the notes. Still asleep since the same time.
        if let (Event::ClockTick, Message::Clock(desk)) = (evt, &mut self.message) {
            if Local::now().date_naive() != desk.day {
                let since = desk.since;
                **desk = desk_with_battery(context);
                desk.since = since;
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
            }
        }
        true
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let scheme = if self.halt {
            TEXT_INVERTED_HARD
        } else {
            TEXT_NORMAL
        };

        // The desk clock's top band alone.
        if let Message::Clock(ref desk) = self.message {
            let clock = self.clock_rect();
            if rect.min.x >= clock.min.x && rect.max.x <= clock.max.x &&
               rect.min.y >= clock.min.y && rect.max.y <= clock.max.y {
                fb.draw_rectangle(&clock, WHITE);
                render_clock(fb, fonts, &clock, desk);
                return;
            }
        }

        fb.draw_rectangle(&self.rect, scheme[0]);

        match self.message {
            Message::Text(ref text) => {
                let dpi = CURRENT_DEVICE.dpi;

                let font = font_from_style(fonts, &DISPLAY_STYLE, dpi);
                let padding = font.em() as i32;
                let max_width = self.rect.width() as i32 - 3 * padding;
                let mut plan = font.plan(text, None, None);

                if plan.width > max_width {
                    let scale = max_width as f32 / plan.width as f32;
                    let size = (scale * DISPLAY_STYLE.size as f32) as u32;
                    font.set_size(size, dpi);
                    plan = font.plan(text, None, None);
                }

                let x_height = font.x_heights.0 as i32;

                let dx = (self.rect.width() as i32 - plan.width) / 2;
                let dy = (self.rect.height() as i32) / 3;

                font.render(fb, scheme[1], &plan, pt!(dx, dy));

                // Since MuPDF is gone, `open` only knows books: icons go through `Image`.
                let Some(pixmap) = Image::open("icons/dodecahedron.svg").and_then(|icon| {
                    let (width, height) = icon.dims();
                    let scale = (plan.width as f32 / width.max(height)) / 4.0;
                    icon.pixmap(scale, 1)
                }) else {
                    return;
                };
                let dx = (self.rect.width() as i32 - pixmap.width as i32) / 2;
                let dy = dy + 2 * x_height;
                let pt = self.rect.min + pt!(dx, dy);

                fb.draw_blended_pixmap(&pixmap, pt, scheme[1]);
            },
            Message::Image(ref path) => {
                if let Some(image) = Image::open(path) {
                    let (width, height) = image.dims();
                    let w_ratio = self.rect.width() as f32 / width;
                    let h_ratio = self.rect.height() as f32 / height;
                    let scale = w_ratio.min(h_ratio);
                    if let Some(pixmap) = image.pixmap(scale, CURRENT_DEVICE.color_samples()) {
                        let dx = (self.rect.width() as i32 - pixmap.width as i32) / 2;
                        let dy = (self.rect.height() as i32 - pixmap.height as i32) / 2;
                        let pt = self.rect.min + pt!(dx, dy);
                        fb.draw_pixmap(&pixmap, pt);
                        if fb.inverted() {
                            let rect = pixmap.rect() + pt;
                            fb.invert_region(&rect);
                        }
                    }
                }
            },
            Message::Cover(ref path, ref banner) => {
                let mut cover = None;
                if let Some(mut doc) = book::open(path) {
                    if let Some(pixmap) = doc.thumbnail(self.rect.width(),
                                                    self.rect.height(),
                                                    CURRENT_DEVICE.color_samples()) {
                        let dx = (self.rect.width() as i32 - pixmap.width as i32) / 2;
                        let dy = (self.rect.height() as i32 - pixmap.height as i32) / 2;
                        let pt = self.rect.min + pt!(dx, dy);
                        fb.draw_pixmap(&pixmap, pt);
                        cover = Some(pixmap.rect() + pt);
                    }
                }
                if let Some(banner) = banner {
                    // Along the bottom of the cover, or of the screen without one.
                    let base = cover.unwrap_or(self.rect);
                    render_banner(fb, fonts, &base, banner);
                }
                if fb.inverted() {
                    if let Some(rect) = cover {
                        fb.invert_region(&rect);
                    }
                }
            },
            Message::Highlight(ref highlight) => render_highlight(fb, fonts, &self.rect, highlight),
            Message::Clock(ref desk) => render_desk(fb, fonts, &self.rect, desk),
        }
    }

    fn might_rotate(&self) -> bool {
        false
    }

    fn rect(&self) -> &Rectangle {
        &self.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.rect
    }

    fn children(&self) -> &Vec<Box<dyn View>> {
        &self.children
    }

    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> {
        &mut self.children
    }

    fn id(&self) -> Id {
        self.id
    }
}

fn battery_level(context: &mut Context) -> Option<u8> {
    context.battery.capacity().ok().and_then(|c| c.first().copied()).map(|c| c.round().clamp(0.0, 100.0) as u8)
}

fn desk_with_battery(context: &mut Context) -> Desk {
    let mut desk = desk(context);
    desk.battery = battery_level(context);
    desk
}

// ------------------------------------------------------------------ Cover banner

fn render_banner(fb: &mut dyn Framebuffer, fonts: &mut Fonts, base: &Rectangle, banner: &Banner) {
    let height = px(120.0);
    let strip = rect![base.min.x, base.max.y - height, base.max.x, base.max.y];
    fb.draw_rectangle(&strip, BLACK);
    // The progress: a thin bar near its top, white as far as the book was read.
    let (inset, top, bar) = (px(48.0), strip.min.y + px(18.0), px(6.0));
    let (x0, x1) = (strip.min.x + inset, strip.max.x - inset);
    let read = x0 + ((x1 - x0) as f32 * banner.progress).round() as i32;
    fb.draw_rectangle(&rect![x0, top, x1, top + bar], GRAY05);
    fb.draw_rectangle(&rect![x0, top, read, top + bar], WHITE);
    let m = metrics(fonts, &BANNER_TEXT);
    let below = top + bar;
    let baseline = below + (strip.max.y - below + m.x_height) / 2;
    draw_text_centered(fb, fonts, &BANNER_TEXT, &banner.text, strip.center().x, baseline, WHITE);
}

// ------------------------------------------------------------------ Random highlight

fn render_highlight(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, highlight: &Highlight) {
    let margin = px(130.0);
    let width = rect.width() as i32 - 2 * margin;
    let x = rect.min.x + margin;
    // The tallest the passage may be.
    let max_height = rect.height() as i32 - px(760.0);

    let mut chosen = None;
    for (i, &size) in QUOTE_SIZES.iter().enumerate() {
        let st = style(Family::Serif, Variant::REGULAR, size);
        let lines = wrap_words(fonts, &st, &highlight.text, width);
        let lh = metrics(fonts, &st).line_height * 115 / 100;
        if lines.len() as i32 * lh <= max_height || i == QUOTE_SIZES.len() - 1 {
            chosen = Some((st, lines, lh));
            break;
        }
    }
    let Some((st, mut lines, lh)) = chosen else { return };
    let max_lines = (max_height / lh).max(1) as usize;
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }

    let label_h = px(110.0);
    let mark_h = px(150.0);
    let text_h = lines.len() as i32 * lh;
    let source_h = px(220.0);
    let total = label_h + mark_h + text_h + source_h;
    let mut y = rect.min.y + (rect.height() as i32 - total) / 2;

    draw_text(fb, fonts, &QUOTE_LABEL, "FROM YOUR HIGHLIGHTS", x, y + px(40.0), None, GRAY07);
    y += label_h;
    // A large opening quote, in light gray.
    let mark_m = metrics(fonts, &QUOTE_MARK);
    draw_text(fb, fonts, &QUOTE_MARK, "“", x - px(12.0), y + mark_m.cap_height, None, GRAY12);
    y += mark_h;
    let ascender = metrics(fonts, &st).ascender;
    for line in &lines {
        draw_text(fb, fonts, &st, line, x, y + ascender, None, BLACK);
        y += lh;
    }
    y += px(60.0);
    hline(fb, x, x + px(120.0), y, px(5.0), BLACK);
    y += px(80.0);
    draw_text(fb, fonts, &QUOTE_TITLE, &highlight.title, x, y, Some(width), BLACK);
    if !highlight.author.is_empty() {
        y += px(70.0);
        draw_text(fb, fonts, &QUOTE_AUTHOR, &highlight.author, x, y, Some(width), GRAY07);
    }
}

// ------------------------------------------------------------------ Desk clock

/// The time as `time_format` would show it ("22:07", "10:07 PM").
fn clock_time(format: &str, at: &chrono::DateTime<Local>) -> String {
    if format.contains("%p") || format.contains("%P") {
        at.format("%-I:%M %p").to_string()
    } else {
        at.format("%H:%M").to_string()
    }
}

fn render_clock(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, desk: &Desk) {
    let margin = px(96.0);
    let day = desk.day.format("%A").to_string();
    // As large as the band is wide.
    let full_w = crate::view::ui::text_width(fonts, &CLOCK_DAY, &day);
    let avail = rect.width() as i32 - 2 * px(48.0);
    let scale = if full_w > avail && full_w > 0 { avail as f32 / full_w as f32 } else { 1.0 };
    let day_style = style(Family::SansSerif, Variant::REGULAR, (CLOCK_DAY.size as f32 * 10.0 / 64.0 * scale) as u32);
    let dm = metrics(fonts, &day_style);
    let baseline = rect.min.y + px(110.0) + dm.cap_height;
    draw_text_centered(fb, fonts, &day_style, &day, rect.center().x, baseline, BLACK);
    let date = desk.day.format("%B %-d, %Y").to_string();
    draw_text_centered(fb, fonts, &CLOCK_DATE, &date, rect.center().x, baseline + px(140.0), BLACK);
    let since = format!("Asleep since {}", clock_time(&desk.time_format, &desk.since));
    draw_text_centered(fb, fonts, &CLOCK_SMALL, &since, rect.center().x, baseline + px(230.0), GRAY08);
    if let Some(level) = desk.battery {
        draw_text_right(fb, fonts, &CLOCK_SMALL, &format!("{}%", level), rect.max.x - margin, rect.min.y + px(70.0), GRAY08);
    }
}

/// Where the desk clock's parts go. Portrait: the clock on top, the calendar and today's goal
/// side by side, the notes at the bottom. Landscape: the clock over the notes on the left, the
/// calendar over today's goal on the right. A part that gets no room is left out.
struct DeskLayout {
    clock: Rectangle,
    calendar: Rectangle,
    goal: Rectangle,
    notes: Rectangle,
    /// Thin separators: horizontal ones (x0, x1, y), and vertical ones (x, y0, y1).
    hrules: Vec<(i32, i32, i32)>,
    vrules: Vec<(i32, i32, i32)>,
}

impl DeskLayout {
    fn new(rect: &Rectangle) -> DeskLayout {
        let margin = px(96.0);
        let (w, h) = (rect.max.x - rect.min.x, rect.max.y - rect.min.y);
        if w > h {
            let split = rect.min.x + w * 52 / 100;
            let clock = rect![rect.min.x, rect.min.y, split, rect.min.y + px(CLOCK_HEIGHT)];
            let notes = rect![rect.min.x + margin, clock.max.y + px(40.0), split - px(48.0), rect.max.y - px(50.0)];
            let right = rect.max.x - margin;
            // The calendar shorter on a short screen (the Voyage's, 1072 pixels), for the goal
            // under it to keep its room.
            let cal_h = px(MIDDLE_HEIGHT).min(h - px(70.0 + 10.0 + 30.0) - px(GOAL_MIN_HEIGHT));
            let calendar = rect![split + px(64.0), rect.min.y + px(70.0), right, rect.min.y + px(70.0) + cal_h];
            let goal = rect![split + px(64.0), calendar.max.y + px(10.0), right, rect.max.y - px(30.0)];
            DeskLayout {
                clock, calendar, goal, notes,
                hrules: vec![(rect.min.x + margin, split - px(48.0), clock.max.y)],
                vrules: vec![(split, rect.min.y + px(70.0), rect.max.y - px(70.0))],
            }
        } else {
            let clock = rect![rect.min.x, rect.min.y, rect.max.x, rect.min.y + px(CLOCK_HEIGHT)];
            let top = clock.max.y + px(10.0);
            // The calendar and the goal shorter on a short screen (the Voyage's, 1448 pixels),
            // for the notes under them to keep their room.
            let middle_h = px(MIDDLE_HEIGHT).min(rect.max.y - top - px(50.0 + 20.0 + 40.0 + 50.0) - px(NOTES_MIN_HEIGHT));
            let middle = rect![rect.min.x + margin, top + px(50.0), rect.max.x - margin, top + px(50.0) + middle_h];
            // The goal beside the calendar keeps its room on a narrow screen (the Voyage's).
            let middle_w = middle.max.x - middle.min.x;
            let cal_w = px(640.0).min(middle_w * 6 / 10).min(middle_w - px(40.0) - px(GOAL_MIN_WIDTH));
            let calendar = rect![middle.min.x, middle.min.y, middle.min.x + cal_w, middle.max.y];
            let goal = rect![calendar.max.x + px(40.0), middle.min.y, middle.max.x, middle.max.y];
            let notes_top = middle.max.y + px(20.0);
            let notes = rect![rect.min.x + margin, notes_top + px(40.0), rect.max.x - margin, rect.max.y - px(50.0)];
            DeskLayout {
                clock, calendar, goal, notes,
                hrules: vec![(rect.min.x + margin, rect.max.x - margin, top),
                             (rect.min.x + margin, rect.max.x - margin, notes_top)],
                vrules: Vec::new(),
            }
        }
    }
}

/// At least `min_w` × `min_h`, and not inverted.
fn fits(r: &Rectangle, min_w: i32, min_h: i32) -> bool {
    r.max.x - r.min.x >= min_w && r.max.y - r.min.y >= min_h
}

fn render_desk(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, desk: &Desk) {
    let layout = DeskLayout::new(rect);
    if fits(&layout.clock, px(200.0), px(200.0)) {
        render_clock(fb, fonts, &layout.clock, desk);
    }
    for &(x0, x1, y) in &layout.hrules {
        if x1 > x0 && y >= rect.min.y && y < rect.max.y {
            hline(fb, x0, x1, y, px(3.0), GRAY12);
        }
    }
    for &(x, y0, y1) in &layout.vrules {
        if y1 > y0 && x >= rect.min.x && x < rect.max.x {
            crate::view::ui::vline(fb, x, y0, y1, px(3.0), GRAY12);
        }
    }
    if fits(&layout.calendar, px(350.0), px(400.0)) {
        render_calendar(fb, fonts, &layout.calendar, desk);
    }
    if fits(&layout.goal, px(GOAL_MIN_WIDTH), px(GOAL_MIN_HEIGHT)) {
        render_goal(fb, fonts, &layout.goal, desk);
    }
    if fits(&layout.notes, px(300.0), px(NOTES_MIN_HEIGHT)) {
        render_notes(fb, fonts, &layout.notes, desk);
    }
}

fn render_calendar(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, desk: &Desk) {
    let day = desk.day;
    let x = rect.min.x;
    let month = day.format("%B %Y").to_string();
    draw_text(fb, fonts, &CAL_MONTH, &month, x, rect.min.y + px(50.0), None, BLACK);
    let cell = rect.width() as i32 / 7;
    let head_y = rect.min.y + px(125.0);
    // Weeks start on Monday.
    for (i, name) in ["M", "T", "W", "T", "F", "S", "S"].iter().enumerate() {
        let cx = x + i as i32 * cell + cell / 2;
        draw_text_centered(fb, fonts, &CAL_WEEKDAY, name, cx, head_y, if i >= 5 { GRAY08 } else { GRAY05 });
    }
    let first = day.with_day(1).unwrap_or(day);
    let offset = first.weekday().num_days_from_monday() as i32;
    let days_in_month = (28..=31).rev().find(|&d| first.with_day(d).is_some()).unwrap_or(28);
    let row_h = (rect.max.y - head_y - px(20.0)) / 6;
    let m = metrics(fonts, &CAL_DAY);
    for d in 1..=days_in_month {
        let index = offset + d as i32 - 1;
        let (col, row) = (index % 7, index / 7);
        let cx = x + col * cell + cell / 2;
        let cy = head_y + px(20.0) + row * row_h + row_h / 2;
        let label = d.to_string();
        let baseline = cy + m.cap_height / 2;
        if d == day.day() {
            disk(fb, pt!(cx, cy), row_h.min(cell) / 2 - px(4.0), BLACK, None);
            draw_text_centered(fb, fonts, &CAL_DAY_BOLD, &label, cx, baseline, WHITE);
        } else {
            let color = if d > day.day() { GRAY08 } else { BLACK };
            draw_text_centered(fb, fonts, &CAL_DAY, &label, cx, baseline, color);
            // A dot under the days with some reading.
            if desk.read_days.contains(&d) {
                disk(fb, pt!(cx, cy + m.cap_height / 2 + px(16.0)), px(5.0), BLACK, None);
            }
        }
    }
}

/// A ring: `fraction` of it black from the top, clockwise, the rest light gray.
fn ring(fb: &mut dyn Framebuffer, center: Point, radius: i32, thickness: i32, fraction: f32) {
    let (r_out, r_in) = (radius as f32, (radius - thickness) as f32);
    let limit = fraction.clamp(0.0, 1.0) * std::f32::consts::TAU;
    for y in -radius..=radius {
        for x in -radius..=radius {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = (fx * fx + fy * fy).sqrt();
            // Antialiased edges.
            let alpha = (r_out - d + 0.5).clamp(0.0, 1.0).min((d - r_in + 0.5).clamp(0.0, 1.0));
            if alpha <= 0.0 {
                continue;
            }
            // Angle from the top, clockwise.
            let mut angle = fx.atan2(-fy);
            if angle < 0.0 {
                angle += std::f32::consts::TAU;
            }
            let color: Color = if angle <= limit { BLACK } else { GRAY13 };
            let (px_, py_) = (center.x + x, center.y + y);
            if px_ >= 0 && py_ >= 0 {
                fb.set_blended_pixel(px_ as u32, py_ as u32, color, alpha);
            }
        }
    }
}

fn render_goal(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, desk: &Desk) {
    let cx = rect.center().x;
    draw_text_centered(fb, fonts, &CAL_MONTH, "Today's reading", cx, rect.min.y + px(50.0), BLACK);
    let minutes = (desk.today / 60.0).floor() as u32;
    let goal = desk.goal.max(1);
    let radius = px(150.0);
    let center = pt!(cx, rect.min.y + px(100.0) + radius);
    ring(fb, center, radius, px(22.0), minutes as f32 / goal as f32);
    let nm = metrics(fonts, &GOAL_NUMBER);
    draw_text_centered(fb, fonts, &GOAL_NUMBER, &minutes.to_string(), cx, center.y + nm.cap_height / 2 - px(20.0), BLACK);
    draw_text_centered(fb, fonts, &GOAL_UNIT, &format!("of {} min", goal), cx, center.y + nm.cap_height / 2 + px(56.0), GRAY07);
    let below = center.y + radius + px(80.0);
    let line = if minutes >= goal {
        "Goal reached".to_string()
    } else {
        format!("{} min to go", goal - minutes)
    };
    draw_text_centered(fb, fonts, &GOAL_UNIT, &line, cx, below, BLACK);
    if desk.streak > 0 {
        let streak = if desk.streak == 1 { "1-day streak".to_string() } else { format!("{}-day streak", desk.streak) };
        draw_text_centered(fb, fonts, &GOAL_UNIT, &streak, cx, below + px(66.0), GRAY07);
    }
}

fn render_notes(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, desk: &Desk) {
    draw_text(fb, fonts, &SECTION, "Pinned notes", rect.min.x, rect.min.y + px(40.0), None, BLACK);
    let top = rect.min.y + px(80.0);
    if desk.notes.is_empty() {
        draw_text(fb, fonts, &NOTE_BODY, "Pin a note in Notes to keep it here.", rect.min.x, top + px(60.0), None, GRAY08);
        return;
    }
    // Room for a card: its title and a line.
    if rect.max.y - top < px(150.0) {
        return;
    }
    let gap = px(32.0);
    let n = desk.notes.len() as i32;
    let card_w = (rect.width() as i32 - gap * (n - 1)) / n;
    let lh = metrics(fonts, &NOTE_BODY).line_height;
    for (i, (title, body)) in desk.notes.iter().enumerate() {
        let x0 = rect.min.x + i as i32 * (card_w + gap);
        let card = rect![x0, top, x0 + card_w, rect.max.y];
        rounded(fb, &card, px(24.0), WHITE, Some((px(3.0), GRAY12)));
        let pad = px(32.0);
        let inner_w = card_w - 2 * pad;
        let mut y = card.min.y + pad + px(44.0);
        draw_text(fb, fonts, &NOTE_TITLE, title, card.min.x + pad, y, Some(inner_w), BLACK);
        y += px(28.0);
        let xh = metrics(fonts, &NOTE_BODY).x_height;
        'lines: for para in body.lines() {
            // Tasks and list items: their mark drawn (the symbol fonts may be missing).
            let (mark, text) = ["☐ ", "☑ ", "• "].iter()
                .find_map(|m| para.strip_prefix(m).map(|rest| (Some(*m), rest)))
                .unwrap_or((None, para));
            let indent = if mark.is_some() { px(48.0) } else { 0 };
            let x = card.min.x + pad + indent;
            let color = if mark == Some("☑ ") { GRAY08 } else { GRAY05 };
            for (j, line) in wrap_words(fonts, &NOTE_BODY, text, inner_w - indent).into_iter().enumerate() {
                if y + lh > card.max.y - pad {
                    break 'lines;
                }
                y += lh;
                if j == 0 {
                    let (bx, cy) = (card.min.x + pad, y - xh / 2);
                    let side = px(28.0);
                    let square = rect![bx, cy - side / 2, bx + side, cy + side / 2];
                    match mark {
                        Some("☐ ") => rounded(fb, &square, px(5.0), WHITE, Some((px(3.0), GRAY05))),
                        Some("☑ ") => rounded(fb, &square, px(5.0), GRAY08, None),
                        Some(_) => disk(fb, pt!(bx + side / 2, cy), px(6.0), GRAY05, None),
                        None => (),
                    }
                }
                draw_text(fb, fonts, &NOTE_BODY, &line, x, y, Some(inner_w - indent), color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_lines() {
        assert_eq!(clean_line("## Groceries"), "Groceries");
        assert_eq!(clean_line("- [ ] milk"), "☐ milk");
        assert_eq!(clean_line("- [x] eggs"), "☑ eggs");
        assert_eq!(clean_line("* **bold** `code`"), "• bold code");
    }

    #[test]
    fn desk_layout_fits_both_orientations() {
        // The Oasis' screen and the Voyage's, both ways.
        for screen in [rect![0, 0, 1264, 1680], rect![0, 0, 1680, 1264], rect![0, 0, 1072, 1448], rect![0, 0, 1448, 1072]] {
            let l = DeskLayout::new(&screen);
            for r in [l.clock, l.calendar, l.goal, l.notes] {
                assert!(r.min.x >= screen.min.x && r.max.x <= screen.max.x, "{:?} in {:?}", r, screen);
                assert!(r.min.y >= screen.min.y && r.max.y <= screen.max.y, "{:?} in {:?}", r, screen);
            }
            assert!(fits(&l.clock, px(200.0), px(200.0)));
            assert!(fits(&l.calendar, px(350.0), px(400.0)));
            assert!(fits(&l.goal, px(GOAL_MIN_WIDTH), px(GOAL_MIN_HEIGHT)), "{:?} in {:?}", l.goal, screen);
            assert!(fits(&l.notes, px(300.0), px(200.0)));
        }
        // Too small: inverted parts are left out, not drawn.
        let tiny = DeskLayout::new(&rect![0, 0, 600, 500]);
        assert!(!fits(&tiny.notes, px(300.0), px(200.0)));
    }

    #[test]
    fn twelve_hour_clock() {
        let now = Local::now();
        assert!(clock_time("%-I:%M %p", &now).ends_with('M'));
        assert_eq!(clock_time("%H:%M", &now).len(), 5);
    }

    #[test]
    fn pinned_notes_order() {
        let dir = std::env::temp_dir().join(format!("titos-pinned-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), "# A\n\nfirst\n").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(dir.join("b.md"), "# B\n- [ ] task\n").unwrap();
        fs::write(dir.join("c.md"), "# C\n").unwrap();
        fs::write(dir.join(".pinned"), "a.md\nb.md\nmissing.md\n").unwrap();
        let notes = pinned_notes(&dir);
        assert_eq!(notes, vec![("B".to_string(), "☐ task".to_string()), ("A".to_string(), "first".to_string())]);
        fs::remove_dir_all(&dir).ok();
    }
}
