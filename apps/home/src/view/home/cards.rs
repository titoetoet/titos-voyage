//! Cards of the home screen: the greeting, the shortcuts, a few books of the library
//! and the reading activity. Like every component of the home screen (the "continue
//! reading" card, Recently Added, the side navigation, the library grid…), they belong
//! to no layout: a layout (`[home] layout`) only says which ones are shown, and where.
//! Their "›" opens the full screen: the Library screen, Highlights & Notes or
//! Insights.

use std::path::PathBuf;
use std::sync::Mutex;
use lazy_static::lazy_static;
use chrono::{Local, Timelike, Datelike};
use fxhash::FxHashMap;
use crate::color::{BLACK, WHITE, GRAY08, GRAY11, GRAY12, GRAY14};
use crate::context::Context;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use crate::geom::{Point, Rectangle};
use crate::gesture::GestureEvent;
use crate::metadata::Info;
use crate::reading_stats::{self, Stats};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, EntryId};
use crate::view::ui::{style, font, draw_icon, draw_text, draw_text_centered, centered_baseline,
                      wrap_text, vline, hline, text_width};
use super::widgets::{px, draw_card, card_body, draw_heading, tab_rects, draw_tabs, draw_quote, quote_height,
                     quote_line_height, quote_lines, draw_book_tile, EMPTY, CARD_PAD, HEADING_HEIGHT};
use super::insights::{self, Period, PERIODS};
use super::library::FILTERS;
use super::{Action, Mode, Section, Tab};

const GREETING: Style = style(Family::Serif, Variant::BOLD, 106);
const DATE: Style = style(Family::SansSerif, Variant::REGULAR, 68);
const TILE_LABEL: Style = style(Family::SansSerif, Variant::BOLD, 70);
const TILE_SUB: Style = style(Family::SansSerif, Variant::REGULAR, 54);
/// The label under the icon of a narrow tile.
const TILE_LABEL_SMALL: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const STAT_VALUE: Style = style(Family::SansSerif, Variant::BOLD, 70);
const STAT_LABEL: Style = style(Family::SansSerif, Variant::REGULAR, 56);

/// Books in the library card, at most: fewer when it's narrow ([`LIBRARY_CELL_MIN`]).
const LIBRARY_BOOKS: usize = 5;
/// The library card's rows of books, at most (a tall card in a layout of the user's).
const LIBRARY_ROWS: usize = 3;
/// The narrowest book of the library card, at 300 DPI.
const LIBRARY_CELL_MIN: f32 = 140.0;
/// The library card's filters go under its heading below this width, at 300 DPI.
const LIBRARY_TABS_BESIDE: f32 = 900.0;
/// The height of the row of filters under the heading.
const LIBRARY_TABS_ROW: f32 = 74.0;

// ------------------------------------------------------------------ Greeting

/// The drawing beside the greeting: a tree on the right, someone reading under it, the moon,
/// mountains in mist on the left (grayscale, its background made white).
const GREETING_PICTURE: &str = "icons/greeting-picture.png";

lazy_static! {
    /// The drawing at the height it was loaded for (`None` if it can't be).
    static ref GREETING_PIXMAP: Mutex<Option<(i32, Option<Pixmap>)>> = Mutex::new(None);
}

/// Draws the drawing as high as `rect`, against its right edge, cut on the left if wider.
/// Returns where the text may go up to: the middle of the drawing, faded white on the left.
fn draw_greeting_picture(fb: &mut dyn Framebuffer, rect: &Rectangle) -> Option<i32> {
    let height = rect.height() as i32;
    let mut picture = GREETING_PIXMAP.lock().unwrap_or_else(|e| e.into_inner());
    if picture.as_ref().is_none_or(|(h, _)| *h != height) {
        *picture = Some((height, super::backdrop::load(GREETING_PICTURE, |_, h| height as f32 / h)));
    }
    let Some((_, Some(pixmap))) = picture.as_ref() else { return None };
    let full = pixmap.rect();
    let width = full.width().min(rect.width()) as i32;
    let src = rect![full.max.x - width, full.min.y, full.max.x, full.max.y.min(height)];
    let dest = pt!(rect.max.x - width, rect.min.y);
    fb.draw_framed_pixmap(pixmap, &src, dest);
    if fb.inverted() {
        fb.invert_region(&rect![dest.x, dest.y, rect.max.x, dest.y + src.height() as i32]);
    }
    Some(rect.max.x - full.width() as i32 / 2)
}

/// The misty mountains of the drawing, without the tree: beside the short greeting.
/// Their part of the picture, as fractions of its width and height.
const MOUNTAINS: [f32; 4] = [0.05, 0.45, 0.64, 0.77];

lazy_static! {
    static ref MOUNTAINS_PIXMAP: Mutex<Option<(i32, Option<Pixmap>)>> = Mutex::new(None);
}

/// Draws the mountains as high as `rect`, against its bottom right corner.
fn draw_mountains(fb: &mut dyn Framebuffer, rect: &Rectangle) {
    let height = rect.height() as i32;
    let band = MOUNTAINS[3] - MOUNTAINS[1];
    let mut picture = MOUNTAINS_PIXMAP.lock().unwrap_or_else(|e| e.into_inner());
    if picture.as_ref().is_none_or(|(h, _)| *h != height) {
        *picture = Some((height, super::backdrop::load(GREETING_PICTURE, |_, h| height as f32 / (h * band))));
    }
    let Some((_, Some(pixmap))) = picture.as_ref() else { return };
    let full = pixmap.rect();
    let (w, h) = (full.width() as f32, full.height() as f32);
    let src = rect![(w * MOUNTAINS[0]) as i32, (h * MOUNTAINS[1]) as i32,
                    (w * MOUNTAINS[2]) as i32, ((h * MOUNTAINS[1]) as i32 + height).min(full.max.y)];
    let width = (src.width() as i32).min(rect.width() as i32);
    let src = rect![src.max.x - width, src.min.y, src.max.x, src.max.y];
    let dest = pt!(rect.max.x - width, rect.max.y - src.height() as i32);
    fb.draw_framed_pixmap(pixmap, &src, dest);
    if fb.inverted() {
        fb.invert_region(&rect![dest.x, dest.y, rect.max.x, rect.max.y]);
    }
}

/// The classic layout's greeting, above the "continue reading" card: "Good evening," and a
/// line under it, the mountains of the drawing on the right.
pub struct ShortGreeting {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    greeting: String,
    line: &'static str,
}

impl ShortGreeting {
    pub fn new(rect: Rectangle) -> ShortGreeting {
        let stats = reading_stats::load();
        let line = if stats.today() >= stats.daily_goal.max(1) as f64 * 60.0 {
            "Today's goal is reached. Well done!"
        } else {
            "Read a little more today!"
        };
        ShortGreeting { id: ID_FEEDER.next(), rect, children: Vec::new(),
                        greeting: format!("{},", greeting_now()), line }
    }
}

impl View for ShortGreeting {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        let r = &self.rect;
        draw_mountains(fb, &rect![r.center().x, r.min.y + r.height() as i32 / 4, r.max.x, r.max.y - px(22.0)]);
        let x = r.min.x;
        let width = r.width() as i32;
        let mut y = r.min.y + font(fonts, &GREETING).x_heights.1 as i32 + px(14.0);
        draw_text(fb, fonts, &GREETING, &self.greeting, x, y, Some(width), BLACK);
        y += font(fonts, &DATE).line_height() as i32 + px(14.0);
        draw_text(fb, fonts, &DATE, self.line, x, y, Some(width), BLACK);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

/// Classic Home's last line: "Activity", the last seven days' bars, the time read in
/// them. It opens Insights.
pub struct ActivityStrip {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    /// Seconds read each of the last seven days, today last.
    days: [f64; 7],
}

impl ActivityStrip {
    /// Height, at 300 DPI.
    pub const HEIGHT: f32 = 120.0;

    pub fn new(rect: Rectangle) -> ActivityStrip {
        let stats = reading_stats::load();
        let today = Local::now().date_naive();
        let days = std::array::from_fn(|i| stats.seconds_on(today - chrono::Duration::days(6 - i as i64)));
        ActivityStrip { id: ID_FEEDER.next(), rect, children: Vec::new(), days }
    }
}

impl View for ActivityStrip {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                bus.push_back(Event::Home(Action::OpenList(Section::Insights)));
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        // The picture behind the layout around its rounded corners only: through the strip,
        // its drawings (the Titos picture's moon) came out as a stray circle among the bars.
        super::backdrop::fill(fb, &self.rect);
        let r = self.rect;
        blend_rounded(fb, &r, px(18.0), GRAY14, STRIP_ALPHA);
        let cy = r.center().y;
        let pad = px(32.0);
        let baseline = cy + font(fonts, &STRIP_LABEL).x_heights.1 as i32 / 2;
        draw_text(fb, fonts, &STRIP_LABEL, "Activity", r.min.x + pad, baseline, None, BLACK);
        // The bars: today's black, the days without reading a dash.
        let bars_x = r.min.x + pad + text_width(fonts, &STRIP_LABEL, "Activity") + px(56.0);
        let (bar_w, gap, bar_h) = (px(16.0), px(9.0), px(56.0));
        let max = self.days.iter().copied().fold(60.0, f64::max);
        let bottom = cy + bar_h / 2;
        // A week without reading: no bars, rather than a row of dashes ("0m · 7 days" says it).
        let read = self.days.iter().any(|&secs| secs >= 30.0);
        for (i, &secs) in self.days.iter().enumerate().filter(|_| read) {
            let x = bars_x + i as i32 * (bar_w + gap);
            if secs < 30.0 {
                fb.draw_rectangle(&rect![x, bottom - px(3.0).max(2), x + bar_w, bottom], GRAY08);
                continue;
            }
            let h = ((secs / max) * bar_h as f64).round().max(px(6.0) as f64) as i32;
            let color = if i == 6 { BLACK } else { GRAY08 };
            fb.draw_rectangle(&rect![x, bottom - h, x + bar_w, bottom], color);
        }
        // On the right: the time read in the seven days, then "›".
        let total: f64 = self.days.iter().sum();
        let text = format!("{} \u{b7} 7 days", insights::long_duration(total));
        let chevron = px(40.0);
        let end = r.max.x - pad + px(8.0) - chevron;
        let w = text_width(fonts, &STRIP_VALUE, &text);
        let baseline = cy + font(fonts, &STRIP_VALUE).x_heights.1 as i32 / 2;
        draw_text(fb, fonts, &STRIP_VALUE, &text, end - px(6.0) - w, baseline, None, BLACK);
        draw_icon(fb, "chevron-right", chevron, pt!(end + chevron / 2, cy), BLACK);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

/// How much of the strip's gray covers the picture behind it: all of it.
const STRIP_ALPHA: f32 = 1.0;

/// A rounded rectangle of `color` laid over what's drawn, at `alpha`.
fn blend_rounded(fb: &mut dyn Framebuffer, rect: &Rectangle, radius: i32, color: crate::color::Color, alpha: f32) {
    let r = radius.min(rect.height() as i32 / 2).max(0);
    for y in rect.min.y..rect.max.y {
        // How far in the row starts, in a corner.
        let dy = if y < rect.min.y + r {
            rect.min.y + r - y
        } else if y >= rect.max.y - r {
            y - (rect.max.y - r - 1)
        } else {
            0
        };
        let inset = if dy > 0 { r - ((r * r - dy * dy).max(0) as f32).sqrt() as i32 } else { 0 };
        fb.draw_blended_rectangle(&rect![rect.min.x + inset, y, rect.max.x - inset, y + 1], color, alpha);
    }
}

const STRIP_LABEL: Style = style(Family::SansSerif, Variant::BOLD, 70);
const STRIP_VALUE: Style = style(Family::SansSerif, Variant::REGULAR, 66);

/// "Good morning"… by the hour.
fn greeting_now() -> &'static str {
    match Local::now().hour() {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        17..=21 => "Good evening",
        _ => "Good night",
    }
}

/// "Good evening", today's date and a passage the reader highlighted (another one each
/// day), or a line about reading when there's none yet.
pub struct Greeting {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    greeting: &'static str,
    date: String,
    quote: String,
    source: String,
    /// Titos' drawing beside the greeting (`home.picture = "titos:"`).
    drawing: bool,
}

impl Greeting {
    pub fn new(rect: Rectangle, books: &[&Info], drawing: bool) -> Greeting {
        let now = Local::now();
        let greeting = greeting_now();
        let date = now.format("%A, %B %-d").to_string();
        let mut passages: Vec<(String, String)> = books.iter().flat_map(|info| {
            info.reader.iter().flat_map(|r| r.annotations.iter()).filter_map(|a| {
                let text = a.text.split_whitespace().collect::<Vec<_>>().join(" ");
                let len = text.chars().count();
                (20..=200).contains(&len).then(|| (text, info.title()))
            }).collect::<Vec<_>>()
        }).collect();
        passages.sort();
        let (quote, source) = if passages.is_empty() {
            ("A few pages a day add up to a lot of books.".to_string(), String::new())
        } else {
            passages.swap_remove(now.ordinal() as usize % passages.len())
        };
        Greeting { id: ID_FEEDER.next(), rect, children: Vec::new(), greeting, date, quote, source, drawing }
    }
}

impl View for Greeting {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        let picture = if self.drawing { draw_greeting_picture(fb, &self.rect) } else { None };
        let x = self.rect.min.x + px(8.0);
        // The greeting and the date over the faded part of the drawing; the passage before
        // the tree, above the mountains.
        let full_width = self.rect.width() as i32 - px(30.0);
        let width = picture.map_or(full_width, |end| (end - x - px(30.0)).max(full_width / 2));
        let mut y = self.rect.min.y + px(8.0);
        {
            let f = font(fonts, &GREETING);
            let lh = f.line_height() as i32;
            for plan in wrap_text(f, self.greeting, full_width, 2) {
                y += lh * 4 / 5;
                f.render(fb, BLACK, &plan, pt!(x, y));
            }
        }
        y += font(fonts, &DATE).line_height() as i32 + px(8.0);
        draw_text(fb, fonts, &DATE, &self.date, x, y, Some(full_width), BLACK);

        // The passage on the lines left: below the date with the drawing, in the middle of
        // the room, a little above, without.
        let source = (!self.source.is_empty()).then_some(self.source.as_str());
        let bottom = if picture.is_some() {
            self.rect.min.y + self.rect.height() as i32 * 62 / 100
        } else {
            self.rect.max.y - px(30.0)
        };
        let room = bottom - y;
        let qh = quote_line_height(fonts);
        let lines = ((room - quote_height(fonts, 0, source.is_some())) / qh).clamp(0, 5) as usize;
        if lines == 0 {
            return;
        }
        let quote = format!("\u{201C}{}\u{201D}", self.quote);
        let shown = quote_lines(fonts, &quote, width, lines);
        let block = quote_height(fonts, shown, source.is_some());
        let top = if picture.is_some() { y + px(28.0) } else { y + px(28.0) + (room - block).max(0) * 2 / 5 };
        draw_quote(fb, fonts, &quote, source, x, top, width, lines);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Banner

const WORDMARK: Style = style(Family::Serif, Variant::BOLD, 120);
// A long name of the Kindle's, when it doesn't fit at the wordmark's size.
const WORDMARK_SMALL: Style = style(Family::Serif, Variant::BOLD, 80);
const BANNER_SIDE: Style = style(Family::SansSerif, Variant::REGULAR, 66);
const BANNER_GREETING: Style = style(Family::Serif, Variant::BOLD, 96);

/// The Wibu layout's top: Titos' logo and name (or the Kindle's, `home.name`) on the left;
/// on the right, the icon pack's drawing ([`super::art::BANNER`]), or else the greeting and
/// the date.
pub struct Banner {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    name: String,
}

impl Banner {
    /// `name`: the Kindle's name, "Titos" when empty.
    pub fn new(rect: Rectangle, name: &str) -> Banner {
        let name = if name.trim().is_empty() { "Titos" } else { name.trim() };
        Banner { id: ID_FEEDER.next(), rect, children: Vec::new(), name: name.to_string() }
    }
}

impl View for Banner {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        let r = self.rect;
        let cy = r.center().y;

        // The logo (the icon pack's mascot) and the name: smaller when long, at most half
        // the banner, the drawing keeping the rest.
        let logo = px(120.0).min(r.height() as i32 - px(20.0));
        draw_icon(fb, "logo", logo, pt!(r.min.x + logo / 2, cy), BLACK);
        let x = r.min.x + logo + px(24.0);
        let max = (r.min.x + r.width() as i32 / 2 - x).max(px(200.0));
        let style = if text_width(fonts, &WORDMARK, &self.name) <= max { &WORDMARK } else { &WORDMARK_SMALL };
        let cap = font(fonts, style).x_heights.1 as i32;
        let end = x + draw_text(fb, fonts, style, &self.name, x, cy + cap / 2, Some(max), BLACK);

        // The drawing, or the greeting and the date, on the right.
        let room = rect![end + px(40.0), r.min.y, r.max.x, r.max.y];
        if super::art::draw(fb, super::art::BANNER, &room).is_some() || room.width() as i32 <= px(240.0) {
            return;
        }
        let w = room.width() as i32;
        let greeting = format!("{}!", greeting_now());
        let gw = text_width(fonts, &BANNER_GREETING, &greeting).min(w);
        draw_text(fb, fonts, &BANNER_GREETING, &greeting, room.max.x - gw, cy - px(8.0), Some(w), BLACK);
        let date = Local::now().format("%A, %B %-d").to_string();
        let dw = text_width(fonts, &BANNER_SIDE, &date).min(w);
        let db = cy + px(22.0) + font(fonts, &BANNER_SIDE).x_heights.1 as i32;
        draw_text(fb, fonts, &BANNER_SIDE, &date, room.max.x - dw, db, Some(w), BLACK);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Frame

/// One card for several components laid in it (Wibu: the library above the suggestions),
/// a thin line between them at `dividers`. The components are frameless, inside the card's
/// ink ([`super::widgets::card_inset`]).
pub struct Frame {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    dividers: Vec<i32>,
}

impl Frame {
    pub fn new(rect: Rectangle, dividers: Vec<i32>) -> Frame {
        Frame { id: ID_FEEDER.next(), rect, children: Vec::new(), dividers }
    }
}

impl View for Frame {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, _fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        draw_card(fb, &self.rect);
        let pad = px(CARD_PAD);
        for &y in &self.dividers {
            fb.draw_rectangle(&rect![self.rect.min.x + pad, y, self.rect.max.x - pad, y + px(2.0).max(1)], GRAY12);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Shortcuts

/// Where a shortcut leads.
#[derive(Debug, Clone, Copy)]
pub enum Shortcut {
    Files,
    /// A list of the side navigation, in its own screen.
    List(Section),
    /// One of the apps.
    App(&'static str),
}

/// A shortcut's tile: icon, label, a line under the label (wide tiles only), where it leads.
pub struct Tile {
    pub icon: &'static str,
    pub label: &'static str,
    pub sub: Option<String>,
    pub to: Shortcut,
}

/// A row of tiles. Wide ones (the dashboard's three) put the icon left of the label and a
/// line under it; narrow ones (the Wibu layout's five) the icon above the label, centered.
pub struct Shortcuts {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    tiles: Vec<Tile>,
    icons_only: bool,
}

impl Shortcuts {
    /// The dashboard's: the folders, the highlights and notes, and the Flashcards app.
    pub fn new(rect: Rectangle, highlights: usize, notes: usize) -> Shortcuts {
        let count = |n: usize, one: &str, many: &str| match n {
            0 => format!("No {} yet", many),
            1 => format!("1 {}", one),
            n => format!("{} {}", n, many),
        };
        let marks = if notes == 0 {
            count(highlights, "highlight", "highlights")
        } else {
            format!("{} \u{b7} {}", count(highlights, "highlight", "highlights"), count(notes, "note", "notes"))
        };
        Shortcuts::with_tiles(rect, vec![
            Tile { icon: "folder", label: "Files", sub: Some("Browse folders".to_string()), to: Shortcut::Files },
            Tile { icon: "pencil", label: "Highlights", sub: Some(marks), to: Shortcut::List(Section::Highlights) },
            Tile { icon: "flashcards", label: "Flashcards", sub: Some("Review your cards".to_string()),
                   to: Shortcut::App("flashcards") },
        ])
    }

    pub fn with_tiles(rect: Rectangle, tiles: Vec<Tile>) -> Shortcuts {
        Shortcuts { id: ID_FEEDER.next(), rect, children: Vec::new(), tiles, icons_only: false }
    }

    /// The icons alone, larger, without their labels (Wibu).
    pub fn icons_only(mut self) -> Shortcuts {
        self.icons_only = true;
        self
    }

    fn tile_rect(&self, i: usize) -> Rectangle {
        let gap = px(20.0);
        let n = self.tiles.len().max(1) as i32;
        let w = (self.rect.width() as i32 - gap * (n - 1)) / n;
        let x = self.rect.min.x + i as i32 * (w + gap);
        rect![x, self.rect.min.y, x + w, self.rect.max.y]
    }

    /// Too narrow for the icon beside the label.
    fn stacked(&self) -> bool {
        (self.tile_rect(0).width() as i32) < px(330.0)
    }
}

impl View for Shortcuts {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                let Some(i) = (0..self.tiles.len()).find(|&i| self.tile_rect(i).includes(center)) else { return true };
                let evt = match self.tiles[i].to {
                    Shortcut::Files => Event::Home(Action::Mode(Mode::Files)),
                    Shortcut::List(section) => Event::Home(Action::OpenList(section)),
                    Shortcut::App(name) => Event::Select(EntryId::LaunchApp(name.to_string())),
                };
                bus.push_back(evt);
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        let stacked = self.stacked();
        for (i, tile) in self.tiles.iter().enumerate() {
            let tile_r = self.tile_rect(i);
            draw_card(fb, &tile_r);
            let r = card_body(&tile_r);
            if self.icons_only {
                let size = px(84.0).min(r.height() as i32 * 65 / 100);
                draw_icon(fb, tile.icon, size, r.center(), BLACK);
                continue;
            }
            if stacked {
                // The icon in the upper part, the label under it (its descenders below).
                let size = px(72.0).min(r.height() as i32 * 45 / 100);
                let label_h = font(fonts, &TILE_LABEL_SMALL).x_heights.1 as i32 + px(14.0);
                let gap = px(18.0);
                let top = r.min.y + (r.height() as i32 - size - gap - label_h) / 2;
                draw_icon(fb, tile.icon, size, pt!(r.center().x, top + size / 2), BLACK);
                let baseline = top + size + gap + label_h - px(14.0);
                let label = if text_width(fonts, &TILE_LABEL_SMALL, tile.label) <= r.width() as i32 - px(16.0) {
                    tile.label
                } else {
                    tile.label.split_whitespace().next().unwrap_or(tile.label)
                };
                draw_text_centered(fb, fonts, &TILE_LABEL_SMALL, label, r.center().x, baseline, BLACK);
                continue;
            }
            let pad = px(14.0);
            let size = px(46.0);
            draw_icon(fb, tile.icon, size, pt!(r.min.x + pad + size / 2, r.center().y), BLACK);
            let x = r.min.x + pad + size + px(12.0);
            let w = r.max.x - px(10.0) - x;
            let cy = r.center().y;
            match tile.sub.as_ref() {
                Some(sub) => {
                    draw_text(fb, fonts, &TILE_LABEL, tile.label, x, cy - px(6.0), Some(w), BLACK);
                    let sub_h = font(fonts, &TILE_SUB).x_heights.1 as i32;
                    draw_text(fb, fonts, &TILE_SUB, sub, x, cy + px(16.0) + sub_h, Some(w), BLACK);
                },
                None => {
                    let cap = font(fonts, &TILE_LABEL).x_heights.1 as i32;
                    draw_text(fb, fonts, &TILE_LABEL, tile.label, x, cy + cap / 2, Some(w), BLACK);
                },
            }
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Library

/// The filters of the library card: those of the library grid that fit in it.
const CARD_FILTERS: [Tab; 3] = [Tab::All, Tab::Reading, Tab::Favorites];

/// "Library (248) ›": the first books of the library grid, with its filters (the same
/// ones: choosing one here chooses it there). The heading opens the Library screen.
/// Without its filters (Wibu), the first books of the whole library.
pub struct LibraryCard {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    books: Vec<Info>,
    /// How many books the library has.
    total: usize,
    covers: FxHashMap<PathBuf, PathBuf>,
    tab: Tab,
    filters: bool,
    /// Inside a card shared with another component ([`Frame`]): no card of its own.
    frameless: bool,
}

impl LibraryCard {
    /// `books`: the ones the card can show ([`Self::candidates`], which keeps the library's
    /// order under each filter), of the `total` the library has; `covers` holds theirs.
    pub fn new(rect: Rectangle, books: Vec<Info>, total: usize, covers: FxHashMap<PathBuf, PathBuf>, tab: Tab) -> LibraryCard {
        LibraryCard { id: ID_FEEDER.next(), rect, children: Vec::new(), books, total, covers, tab, filters: true, frameless: false }
    }

    /// Inside a [`Frame`], without a card of its own.
    pub fn frameless(mut self) -> LibraryCard {
        self.frameless = true;
        self
    }

    /// Without the filters: every book, the heading alone above them.
    pub fn without_filters(mut self) -> LibraryCard {
        self.filters = false;
        self
    }

    /// The books the card can show, whatever the filter (those `covers` are needed for), in
    /// the library's order: the first ones each filter keeps. The card filters this list
    /// (`shown`), so the order is the library's under every filter.
    pub fn candidates<'a>(books: &[&'a Info]) -> Vec<&'a Info> {
        let mut picked = vec![false; books.len()];
        for tab in CARD_FILTERS {
            for (index, _) in books.iter().enumerate().filter(|(_, i)| tab.keeps(i)).take(LIBRARY_BOOKS * LIBRARY_ROWS) {
                picked[index] = true;
            }
        }
        books.iter().zip(picked).filter(|(_, picked)| *picked).map(|(info, _)| *info).collect()
    }

    /// The filter shown: the one of the library grid, when the card has it.
    fn shown_tab(&self) -> Tab {
        if self.filters && CARD_FILTERS.contains(&self.tab) { self.tab } else { Tab::All }
    }

    pub fn set_tab(&mut self, tab: Tab, rq: &mut RenderQueue) {
        self.tab = tab;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn shown(&self) -> Vec<&Info> {
        let tab = self.shown_tab();
        self.books.iter().filter(|i| tab.keeps(i)).take(self.count()).collect()
    }

    /// How many books fit side by side.
    fn per_row(&self) -> usize {
        let (pad, gap) = (px(CARD_PAD), px(22.0));
        let room = self.rect.width() as i32 - 2 * pad + gap;
        (room / (px(LIBRARY_CELL_MIN) + gap)).clamp(1, LIBRARY_BOOKS as i32) as usize
    }

    /// Where the books start, under the heading (and the filters below it).
    fn books_top(&self) -> i32 {
        let below = if self.tabs_below() { px(LIBRARY_TABS_ROW) } else { 0 };
        self.heading_rect().max.y + below + px(10.0)
    }

    fn tile_width(&self) -> i32 {
        let (pad, gap) = (px(CARD_PAD), px(22.0));
        let n = self.per_row() as i32;
        (self.rect.width() as i32 - 2 * pad - gap * (n - 1)) / n
    }

    /// The rows of books: as many as covers of the tile's width fit, rounded (a card taller
    /// than a row by half a cover gets a second row of smaller covers), at most `LIBRARY_ROWS`.
    fn rows(&self) -> usize {
        let gap = px(22.0);
        let room = self.rect.max.y - px(CARD_PAD) - self.books_top();
        // A cover is half again as high as it's wide; the progress line goes under it.
        let row = self.tile_width() * 3 / 2 + if super::widgets::wibu() { 0 } else { px(64.0) };
        ((room + gap) as f32 / (row + gap).max(1) as f32).round().clamp(1.0, LIBRARY_ROWS as f32) as usize
    }

    fn count(&self) -> usize {
        self.per_row() * self.rows()
    }

    /// The filters under the heading rather than on its right.
    fn tabs_below(&self) -> bool {
        self.filters && (self.rect.width() as i32) < px(LIBRARY_TABS_BESIDE)
    }

    fn heading_rect(&self) -> Rectangle {
        let pad = px(CARD_PAD);
        rect![self.rect.min.x + pad, self.rect.min.y + px(8.0), self.rect.max.x - pad,
              self.rect.min.y + px(8.0) + px(HEADING_HEIGHT)]
    }

    fn labels() -> Vec<&'static str> {
        CARD_FILTERS.iter().filter_map(|t| FILTERS.iter().find(|f| f.0 == *t)).map(|f| f.1).collect()
    }

    fn tab_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        if !self.filters {
            return Vec::new();
        }
        let h = self.heading_rect();
        if self.tabs_below() {
            return tab_rects(fonts, &Self::labels(), h.min.x, h.max.y + px(LIBRARY_TABS_ROW) / 2, false);
        }
        tab_rects(fonts, &Self::labels(), h.max.x, h.center().y, true)
    }

    fn cell_rect(&self, i: usize) -> Rectangle {
        let pad = px(CARD_PAD);
        let gap = px(22.0);
        let top = self.books_top();
        let per_row = self.per_row();
        let rows = self.rows() as i32;
        let w = self.tile_width();
        let h = (self.rect.max.y - pad - top - gap * (rows - 1)) / rows;
        let (row, col) = ((i / per_row) as i32, (i % per_row) as i32);
        let x = self.rect.min.x + pad + col * (w + gap);
        let y = top + row * (h + gap);
        let bottom = if row == rows - 1 { self.rect.max.y - pad } else { y + h };
        rect![x, y, x + w, bottom]
    }

    /// Room for the progress bar under the cover.
    fn cover_height(&self) -> i32 {
        self.cell_rect(0).height() as i32 - px(64.0)
    }

    fn book_at(&self, pt: Point) -> Option<Info> {
        let shown = self.shown();
        (0..shown.len()).find(|&i| self.cell_rect(i).includes(pt)).map(|i| shown[i].clone())
    }
}

impl View for LibraryCard {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(i) = self.tab_rects(&mut context.fonts).iter().position(|r| r.includes(center)) {
                    bus.push_back(Event::Home(Action::Tab(CARD_FILTERS[i])));
                } else if let Some(info) = self.book_at(center) {
                    hub.send(Event::Open(Box::new(info))).ok();
                } else {
                    bus.push_back(Event::Home(Action::Mode(Mode::Library)));
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(info) = self.book_at(center) {
                    bus.push_back(Event::Home(Action::BookMenu(Box::new(info), Rectangle::from_point(center))));
                }
                true
            },
            Event::RefreshBookPreview(ref path, Some(ref preview)) => {
                if let Some(i) = self.shown().iter().position(|info| info.file.path == *path) {
                    self.covers.insert(path.clone(), preview.clone());
                    rq.add(RenderData::new(self.id, self.cell_rect(i), UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        if self.frameless {
            fb.draw_rectangle(&self.rect, WHITE);
        } else {
            super::backdrop::fill(fb, &self.rect);
            draw_card(fb, &self.rect);
        }
        let heading = self.heading_rect();
        let tabs = self.tab_rects(fonts);
        let left = if self.tabs_below() || tabs.is_empty() { heading } else {
            rect![heading.min.x, heading.min.y, tabs[0].min.x - px(24.0), heading.max.y]
        };
        draw_heading(fb, fonts, &left, "library", "Library", Some(self.total), true);
        let tab = self.shown_tab();
        if !tabs.is_empty() {
            draw_tabs(fb, fonts, &tabs, &Self::labels(), CARD_FILTERS.iter().position(|t| *t == tab).unwrap_or(0));
        }

        let shown = self.shown();
        if shown.is_empty() {
            let area = rect![self.rect.min.x, self.cell_rect(0).min.y, self.rect.max.x, self.rect.max.y];
            let msg = match tab {
                Tab::Reading => "No book in progress.",
                Tab::Favorites => "No favorites yet. Tap the heart on a book to add it.",
                _ => "No books. Copy EPUB files to the library folder.",
            };
            let b = centered_baseline(fonts, &EMPTY, &area);
            draw_text_centered(fb, fonts, &EMPTY, msg, area.center().x, b, BLACK);
            return;
        }
        let cover_h = self.cover_height();
        for (i, info) in shown.iter().enumerate() {
            draw_book_tile(fb, fonts, &self.cell_rect(i), cover_h, self.covers.get(&info.file.path), info, None);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Insights

/// "Insights ›": the reading of the period chosen in Insights (the week, by default). The
/// heading, like the rest of the card, opens Insights.
///
/// Wide (the dashboard): the chart on the left, the figures on the right. Narrow (below
/// the side navigation of the classic layout), top to bottom: the chart, then the time
/// read, the streak and today against the goal, each a row with its icon. The rows that
/// don't fit are left out, from the bottom up.
pub struct Activity {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    stats: Stats,
    period: Period,
    /// The icon pack's drawing in the top right corner ([`super::art`]), when it has one.
    art: Option<&'static str>,
}

const CARD_TITLE: &str = "Insights";

impl Activity {
    pub fn new(rect: Rectangle, _books: &[&Info]) -> Activity {
        let stats = reading_stats::load();
        Activity { id: ID_FEEDER.next(), rect, children: Vec::new(), stats,
                   period: insights::current_period(), art: None }
    }

    /// With the drawing of `slot` in the top right corner, if the icon pack has it.
    pub fn with_art(mut self, slot: &'static str) -> Activity {
        self.art = super::art::has(slot).then_some(slot);
        self
    }

    /// Too narrow for the chart and the figures side by side.
    fn narrow(&self) -> bool {
        (self.rect.width() as i32) < px(600.0)
    }

    fn heading_rect(&self) -> Rectangle {
        let pad = px(CARD_PAD);
        let h = if self.narrow() { px(80.0) } else { px(HEADING_HEIGHT) };
        rect![self.rect.min.x + pad, self.rect.min.y, self.rect.max.x - pad, self.rect.min.y + h]
    }

    /// The chart on the left, the figures on the right.
    fn split(&self) -> i32 {
        self.rect.min.x + self.rect.width() as i32 * 58 / 100
    }

    /// Under the heading, when wide.
    fn tab_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        if self.narrow() {
            return Vec::new();
        }
        let top = self.heading_rect().max.y;
        tab_rects(fonts, &PERIODS.map(|p| p.1), self.rect.min.x + px(CARD_PAD) - px(12.0), top + px(29.0), false)
    }

    fn goal_seconds(&self) -> f64 {
        if self.period == Period::Year { 0.0 } else { self.stats.daily_goal as f64 * 60.0 }
    }

    fn render_wide(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        draw_heading(fb, fonts, &self.heading_rect(), "chart", CARD_TITLE, None, true);
        let active = PERIODS.iter().position(|p| p.0 == self.period).unwrap_or(0);
        let tabs = self.tab_rects(fonts);
        draw_tabs(fb, fonts, &tabs, &PERIODS.map(|p| p.1), active);

        let today = Local::now().date_naive();
        let top = self.heading_rect().max.y;
        let chart = rect![self.rect.min.x + px(CARD_PAD), top + px(70.0), self.split() - px(30.0), self.rect.max.y - px(12.0)];
        insights::draw_chart(fb, fonts, &chart, &insights::chart_buckets(&self.stats, self.period, today),
                             self.goal_seconds(), false);

        let (total, change) = insights::period_change(&self.stats, self.period, today);
        let noun = insights::period_noun(self.period);
        let streak = self.stats.streak();
        let split = self.split();
        vline(fb, split, top, self.rect.max.y - px(24.0), px(1.5).max(1), GRAY11);
        let rows: [(&str, String, String); 3] = [
            ("clock", insights::long_duration(total), format!("This {}", noun)),
            ("chart", change.map_or("\u{2014}".to_string(), |c| format!("{:+}%", c)), format!("vs. last {}", noun)),
            ("bolt", format!("{} day{}", streak, if streak == 1 { "" } else { "s" }), "Reading streak".to_string()),
        ];
        let x = split + px(22.0);
        let top = top - px(6.0);
        let row_h = (self.rect.max.y - px(12.0) - top) / rows.len() as i32;
        let icon = px(52.0);
        for (i, (name, value, label)) in rows.iter().enumerate() {
            let cy = top + row_h * i as i32 + row_h / 2;
            draw_icon(fb, name, icon, pt!(x + icon / 2, cy), BLACK);
            let tx = x + icon + px(14.0);
            let w = self.rect.max.x - px(12.0) - tx;
            let value_cap = font(fonts, &STAT_VALUE).x_heights.1 as i32;
            let label_cap = font(fonts, &STAT_LABEL).x_heights.1 as i32;
            let gap = px(14.0);
            let top = cy - (value_cap + gap + label_cap) / 2;
            draw_text(fb, fonts, &STAT_VALUE, value, tx, top + value_cap, Some(w), BLACK);
            draw_text(fb, fonts, &STAT_LABEL, label, tx, top + value_cap + gap + label_cap, Some(w), BLACK);
        }
    }

    fn render_narrow(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let today = Local::now().date_naive();
        let heading = self.heading_rect();
        let (x0, x1) = (heading.min.x, heading.max.x);
        let line = px(1.5).max(1);
        draw_heading(fb, fonts, &heading, "", CARD_TITLE, None, true);

        // From the bottom: three rows (the time read in the period, the streak, today
        // against the goal) while the chart keeps its room, then the chart.
        let (total, _) = insights::period_change(&self.stats, self.period, today);
        let streak = self.stats.streak();
        let goal_s = self.stats.daily_goal.max(1) as f64 * 60.0;
        let read = self.stats.today();
        let rows: [(&str, String, String); 3] = [
            ("clock", insights::long_duration(total), format!("This {}", insights::period_noun(self.period))),
            ("bolt", format!("{} day{}", streak, if streak == 1 { "" } else { "s" }), "Reading streak".to_string()),
            (if read >= goal_s { "circle-check" } else { "target" },
             format!("{} / {}", insights::long_duration(read), insights::long_duration(goal_s)), "Today's goal".to_string()),
        ];
        let chart_top = heading.max.y + px(6.0);
        let chart_min = px(170.0);
        let row_h = px(96.0);
        let bottom = self.rect.max.y - px(12.0);
        let shown = (0..=rows.len()).rev()
            .find(|&n| bottom - n as i32 * row_h - px(20.0) - chart_top >= chart_min)
            .unwrap_or(0);
        let rows_top = bottom - shown as i32 * row_h;
        if shown > 0 {
            hline(fb, x0, x1, rows_top - px(10.0), line, GRAY12);
        }
        let icon = px(50.0);
        let value_cap = font(fonts, &STAT_VALUE).x_heights.1 as i32;
        let label_cap = font(fonts, &STAT_LABEL).x_heights.1 as i32;
        let gap = px(16.0);
        for (i, (name, value, label)) in rows.iter().take(shown).enumerate() {
            let cy = rows_top + row_h * i as i32 + row_h / 2;
            draw_icon(fb, name, icon, pt!(x0 + icon / 2, cy), BLACK);
            let tx = x0 + icon + px(22.0);
            let w = x1 - tx;
            let top = cy - (value_cap + gap + label_cap) / 2;
            draw_text(fb, fonts, &STAT_VALUE, value, tx, top + value_cap, Some(w), BLACK);
            draw_text(fb, fonts, &STAT_LABEL, label, tx, top + value_cap + gap + label_cap, Some(w), BLACK);
        }

        let chart_bottom = if shown > 0 { rows_top - px(26.0) } else { bottom };
        let chart = rect![x0, chart_top, x1, chart_bottom];
        insights::draw_chart(fb, fonts, &chart, &insights::chart_buckets(&self.stats, self.period, today),
                             self.goal_seconds(), false);
    }

}

impl View for Activity {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(i) = self.tab_rects(&mut context.fonts).iter().position(|r| r.includes(center)) {
                    if PERIODS[i].0 != self.period {
                        self.period = PERIODS[i].0;
                        insights::set_current_period(self.period);
                        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                    }
                } else {
                    bus.push_back(Event::Home(Action::OpenList(Section::Insights)));
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        draw_card(fb, &self.rect);
        if let Some(slot) = self.art {
            let h = self.heading_rect();
            let pad = px(CARD_PAD);
            super::art::draw(fb, slot, &rect![h.max.x - px(170.0), self.rect.min.y + pad / 2,
                                              self.rect.max.x - pad / 2, h.max.y - px(10.0)]);
        }
        if self.narrow() {
            self.render_narrow(fb, fonts);
        } else {
            self.render_wide(fb, fonts);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}
