//! Titos' reader chrome, as docs/reader-ui-prototype.html draws it: the header (the status
//! row, then back, the book's title over the chapter's, search and bookmark), the toolbar at
//! the bottom (a scrubber over Contents, Aa, Light and More) and the sheets the toolbar opens,
//! cards floating above it: the text settings ("Aa": Font, Layout, Theme) and the light.
//!
//! The header and the toolbar keep the bars' old names (`TopBar`, `BottomBar`): the
//! reader finds and lays out its bars by type. Each one is a leaf view that draws itself
//! and reports what was tapped to the reader through `Event::Reading`.

use chrono::{DateTime, Local};
use crate::color::{Color, BLACK, WHITE, GRAY03, GRAY04, GRAY06, GRAY09, GRAY10, GRAY13};

// Titos: the chrome's inks. Outlines thin, and what isn't chosen still easy to read on e-ink
// (light grays came out washed out, next to heavy black outlines).
/// Secondary text: values, hints.
const MUTED: Color = GRAY04;
/// What isn't chosen: icons and labels of segments, of the toolbar.
const QUIET: Color = GRAY03;
/// Tracks and quiet buttons.
const FILL: Color = GRAY13;
/// Rules and hairlines.
const LINE: Color = GRAY10;
/// The outline of what's chosen, and of the sheets' card.
const OUTLINE: f32 = 2.0;
use crate::context::Context;
use crate::device::CURRENT_DEVICE;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{Rectangle, Point, CycleDir, Dir};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, FingerStatus};
use crate::metadata::{TextAlign, ContrastTheme, TEXT_WEIGHTS};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId, EntryId, WebMode};
use crate::view::ui::{self, style, px, metrics, draw_icon, draw_text, draw_text_centered, draw_text_right,
                      text_width, rounded, outline, hline, disk, Wifi};
use crate::frontlight::{percent_to_level, level_to_percent, LEVEL_MAX};
use crate::settings::BUNDLED_FONT_FAMILIES;
use super::contents::Tab as ContentsTab;

/// What the chrome asks the reader to do.
#[derive(Debug, Clone, Copy)]
pub enum Action {
    /// Opens a sheet on a tab, closes it with `None`.
    Settings(Option<Tab>),
    FontSize(f32),
    /// Lays the book out at the font size chosen, if no other size came after (the
    /// number the change got).
    ApplyFontSize(usize),
    /// The reading position is due to be saved (`Reader::position_seen`), and the reader has
    /// had a quiet moment since.
    SavePosition,
    Weight(usize),
    LineHeight(f32),
    Theme(ContrastTheme),
    MarginWidth(i32),
    TextAlign(TextAlign),
    PublisherStyles(bool),
    /// Dark pages (the screen inverted) or light ones.
    DarkMode(bool),
    ResetBook,
    /// This book's settings, every book's from now on.
    SaveDefaults,
    ToggleBookmark,
    /// The toolbar's "Aa": opens the text settings, or closes them.
    Display,
    /// Opens the contents drawer on a tab, switches to it, or closes the drawer (`None`, or
    /// the tab that's already shown).
    Contents(Option<ContentsTab>),
    RemoveBookmark(usize),
    /// The status row was tapped, or pulled down: the Quick Panel, as on Home.
    QuickPanel,
    /// The thin progress line at the bottom of the page, shown or not.
    ProgressLine(bool),
    /// The words looked up in the book go to Flashcards (those not there yet).
    WordsToFlashcards,
    /// The word at this index of the book's words is no longer listed.
    RemoveWord(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Font,
    Layout,
    Theme,
    /// Brightness and warmth: a sheet of its own, opened by the toolbar's "Light".
    Light,
    /// What else there is (go to a page, refresh, rotate…): the toolbar's "More", a sheet as
    /// the others are (it was a drop-down menu of its own style).
    More,
}

/// The tabs of the text settings ("Aa").
const TABS: [(Tab, &str); 3] = [(Tab::Font, "Font"), (Tab::Layout, "Layout"), (Tab::Theme, "Theme")];

// ------------------------------------------------------------------ Styles

const TITLE: Style = style(Family::SansSerif, Variant::BOLD, 74);
const CHAPTER: Style = style(Family::SansSerif, Variant::REGULAR, 62);
const NAV_LABEL: Style = style(Family::SansSerif, Variant::REGULAR, 54);
const NAV_LABEL_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 54);
const NAV_AA: Style = style(Family::Serif, Variant::BOLD, 68);
const SCRUB_PAGE: Style = style(Family::SansSerif, Variant::BOLD, 62);
const SCRUB_MUTED: Style = style(Family::SansSerif, Variant::REGULAR, 60);
pub(super) const SHEET_TAB: Style = style(Family::SansSerif, Variant::REGULAR, 70);
pub(super) const SHEET_TAB_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 70);
const LABEL: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const LABEL_BOLD: Style = style(Family::SansSerif, Variant::BOLD, 64);
const VALUE: Style = style(Family::SansSerif, Variant::REGULAR, 58);
const SEG: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const SEG_BOLD: Style = style(Family::SansSerif, Variant::BOLD, 60);
const PILL: Style = style(Family::SansSerif, Variant::BOLD, 54);
const KIND: Style = style(Family::SansSerif, Variant::REGULAR, 50);
const AA_SMALL: Style = style(Family::Serif, Variant::BOLD, 64);
const AA_LARGE: Style = style(Family::Serif, Variant::BOLD, 78);

/// The header's row below the status row.
const HEADER_ROW: f32 = 120.0;
/// The toolbar: the scrubber, then the four items.
const SCRUBBER_HEIGHT: f32 = 88.0;
/// The toolbar's items: an icon over its label, as tight as the header.
const TOOLBAR_HEIGHT: f32 = 132.0;
const BAR_HEIGHT: f32 = 150.0;

/// Height of the header, the status row included.
pub fn top_height() -> i32 {
    px(ui::STATUS_BAR_HEIGHT) + px(HEADER_ROW)
}

/// Height of the toolbar at the bottom, the scrubber included.
pub fn nav_height() -> i32 {
    px(SCRUBBER_HEIGHT) + px(TOOLBAR_HEIGHT)
}

/// Height of the toolbar's items: the sheets sit on them, over the scrubber.
pub fn bar_height() -> i32 {
    px(TOOLBAR_HEIGHT)
}

// ------------------------------------------------------------------ Drawing helpers

/// Baseline that vertically centers capital letters on `cy`.
fn baseline_for(fonts: &mut Fonts, style: &Style, cy: i32) -> i32 {
    cy + metrics(fonts, style).cap_height / 2
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

/// `text` in `r`, centered vertically.
fn label(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str, r: &Rectangle, align: Align, color: Color) {
    let baseline = baseline_for(fonts, style, r.center().y);
    match align {
        Align::Left => { draw_text(fb, fonts, style, text, r.min.x, baseline, Some(r.width() as i32), color); },
        Align::Center => { draw_text_centered(fb, fonts, style, text, r.center().x, baseline, color); },
        Align::Right => { draw_text_right(fb, fonts, style, text, r.max.x, baseline, color); },
    }
}

/// The track of a segmented control, or of a quiet button.
fn track(fb: &mut dyn Framebuffer, r: &Rectangle) {
    rounded(fb, r, px(30.0), FILL, None);
}

/// The `n` segments of a track.
fn segments(r: &Rectangle, n: usize) -> Vec<Rectangle> {
    let (pad, gap) = (px(9.0), px(6.0));
    let inner = rect![r.min.x + pad, r.min.y + pad, r.max.x - pad, r.max.y - pad];
    let n = n as i32;
    let w = (inner.width() as i32 - (n - 1) * gap) / n;
    (0..n).map(|i| {
        let x = inner.min.x + i * (w + gap);
        rect![x, inner.min.y, if i == n - 1 { inner.max.x } else { x + w }, inner.max.y]
    }).collect()
}

/// A segment: the chosen one is white, thinly outlined in black, on the gray track.
fn segment(fb: &mut dyn Framebuffer, r: &Rectangle, active: bool) {
    if active {
        rounded(fb, r, px(22.0), WHITE, Some((px(OUTLINE), BLACK)));
    }
}

/// A button on a track (A– and A+, the More sheet's actions): white, not outlined, so that it
/// doesn't read as chosen.
fn button(fb: &mut dyn Framebuffer, r: &Rectangle) {
    rounded(fb, r, px(22.0), WHITE, None);
}

fn ink(active: bool) -> Color {
    if active { BLACK } else { QUIET }
}

/// The reader's views eat the gestures that land on them, so the page underneath
/// doesn't turn or select text.
fn swallows(evt: &Event, rect: &Rectangle) -> bool {
    match *evt {
        Event::Gesture(GestureEvent::Tap(pt)) |
        Event::Gesture(GestureEvent::HoldFingerShort(pt, ..)) |
        Event::Gesture(GestureEvent::HoldFingerLong(pt, ..)) => rect.includes(pt),
        Event::Gesture(GestureEvent::Swipe { start, .. }) => rect.includes(start),
        Event::Device(DeviceEvent::Finger { position, .. }) => rect.includes(position),
        _ => false,
    }
}

// ------------------------------------------------------------------ Progress

/// Where the reader stands in the book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub current_page: usize,
    pub pages_count: usize,
    /// Positions per page (`Book::bytes_per_page`): positions are bytes, not pages.
    pub bytes_per_page: usize,
}

impl Progress {
    /// The number of the page that holds `pos`, from 1.
    pub fn page_number(&self, pos: usize) -> usize {
        pos / self.bytes_per_page.max(1) + 1
    }

    /// How far into the book `pos` is, in percent.
    pub fn percent(&self, pos: usize) -> usize {
        if self.pages_count == 0 { 0 } else { (100 * pos / self.pages_count).min(100) }
    }

    /// The number of pages shown.
    fn count(&self) -> usize {
        self.pages_count.div_ceil(self.bytes_per_page.max(1)).max(1)
    }

    /// How far into the book `pos` is, from 0 to 1.
    pub(super) fn fraction(&self, pos: usize) -> f32 {
        let last = self.pages_count.saturating_sub(1);
        if last == 0 { 0.0 } else { (pos as f32 / last as f32).clamp(0.0, 1.0) }
    }

    /// The position `t` of the way into the book.
    fn location_at(&self, t: f32) -> usize {
        let last = self.pages_count.saturating_sub(1);
        (t.clamp(0.0, 1.0) * last as f32).round() as usize
    }

    /// "p. 2/18" and "12%", for `pos`.
    fn texts_at(&self, pos: usize) -> (String, String) {
        if self.pages_count == 0 {
            return (String::new(), String::new());
        }
        let count = self.count();
        (format!("p. {}/{}", self.page_number(pos).min(count), count), format!("{}%", self.percent(pos)))
    }
}

// ------------------------------------------------------------------ Header

pub struct TopBar {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    title: String,
    chapter: String,
    bookmarked: bool,
    // A web page or a feed article: the icon showing it the other way (Full page / Reader view).
    web: Option<WebMode>,
    // The status row: the reader hides the status bar.
    format: String,
    time: DateTime<Local>,
    capacity: Option<f32>,
    charging: bool,
    wifi: Wifi,
}

impl TopBar {
    pub fn new(rect: Rectangle, title: String, chapter: String, bookmarked: bool, web: Option<WebMode>, context: &mut Context) -> TopBar {
        let mut bar = TopBar {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            title,
            chapter,
            bookmarked,
            web,
            format: context.settings.time_format.clone(),
            time: Local::now(),
            capacity: None,
            charging: false,
            wifi: Wifi::Disabled,
        };
        bar.refresh(context);
        bar
    }

    fn refresh(&mut self, context: &mut Context) {
        self.time = Local::now();
        self.capacity = context.battery.capacity().ok().and_then(|v| v.first().copied());
        self.charging = context.battery.status().ok().and_then(|v| v.first().copied()).is_some_and(|s| s.is_wired());
        self.wifi = if !context.settings.wifi {
            Wifi::Disabled
        } else if context.online {
            Wifi::Online
        } else {
            Wifi::Enabled
        };
    }

    pub fn update(&mut self, chapter: String, bookmarked: bool, rq: &mut RenderQueue) {
        if chapter != self.chapter || bookmarked != self.bookmarked {
            self.chapter = chapter;
            self.bookmarked = bookmarked;
            rq.add(RenderData::new(self.id, self.header_rect(), UpdateMode::Gui));
        }
    }

    pub fn reseed(&mut self, rq: &mut RenderQueue, context: &mut Context) {
        self.refresh(context);
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn status_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(ui::STATUS_BAR_HEIGHT)]
    }

    fn header_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.status_rect().max.y, self.rect.max.x, self.rect.max.y]
    }

    fn back_rect(&self) -> Rectangle {
        let h = self.header_rect();
        rect![h.min.x, h.min.y, h.min.x + px(124.0), h.max.y]
    }

    // From the right: bookmark, search, and Full page / Reader view for web pages.
    fn icon_rect(&self, index: i32) -> Rectangle {
        let h = self.header_rect();
        let w = px(116.0);
        let x = h.max.x - px(12.0) - (index + 1) * w;
        rect![x, h.min.y, x + w, h.max.y]
    }

    fn title_rect(&self) -> Rectangle {
        let h = self.header_rect();
        let last = if self.web.is_some() { 2 } else { 1 };
        rect![self.back_rect().max.x, h.min.y, self.icon_rect(last).min.x, h.max.y]
    }
}

impl View for TopBar {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        if let Event::ClockTick | Event::BatteryTick = *evt {
            self.refresh(context);
            rq.add(RenderData::new(self.id, self.status_rect(), UpdateMode::Gui));
            return false;
        }
        // A pull down from the status row: the Quick Panel.
        if let Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start, .. }) = *evt {
            if self.status_rect().includes(start) {
                bus.push_back(Event::Reading(Action::QuickPanel));
                return true;
            }
        }
        if let Event::Gesture(GestureEvent::Tap(pt)) = *evt {
            if !self.rect.includes(pt) {
                return false;
            }
            if self.status_rect().includes(pt) {
                bus.push_back(Event::Reading(Action::QuickPanel));
            } else if self.back_rect().includes(pt) {
                bus.push_back(Event::Back);
            } else if self.icon_rect(0).includes(pt) {
                bus.push_back(Event::Reading(Action::ToggleBookmark));
            } else if self.icon_rect(1).includes(pt) {
                bus.push_back(Event::Show(ViewId::SearchBar));
            } else if let Some(mode) = self.web.filter(|_| self.icon_rect(2).includes(pt)) {
                bus.push_back(Event::Select(EntryId::WebMode(mode)));
            } else if self.title_rect().includes(pt) {
                bus.push_back(Event::Reading(Action::Contents(Some(ContentsTab::Chapters))));
            }
            return true;
        }
        swallows(evt, &self.rect)
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        ui::draw_status_bar(fb, fonts, &self.status_rect(), &ui::Status {
            time: self.time,
            time_format: self.format.as_str().into(),
            capacity: self.capacity,
            charging: self.charging,
            wifi: self.wifi,
            essid: "",
        });

        let h = self.header_rect();
        fb.draw_rectangle(&h, WHITE);
        let cy = h.center().y;
        draw_icon(fb, "arrow-left", px(56.0), pt!(self.back_rect().center().x, cy), BLACK);

        let t = self.title_rect();
        let x = t.min.x + px(8.0);
        let width = Some(t.width() as i32 - px(16.0));
        if self.chapter.is_empty() || self.chapter == self.title {
            let baseline = baseline_for(fonts, &TITLE, cy);
            draw_text(fb, fonts, &TITLE, &self.title, x, baseline, width, BLACK);
        } else {
            draw_text(fb, fonts, &TITLE, &self.title, x, cy - px(4.0), width, BLACK);
            draw_text(fb, fonts, &CHAPTER, &self.chapter, x, cy + px(38.0), width, MUTED);
        }

        let icon = px(54.0);
        draw_icon(fb, "search", icon, pt!(self.icon_rect(1).center().x, cy), BLACK);
        draw_icon(fb, if self.bookmarked { "bookmark-f" } else { "bookmark" }, icon,
                  pt!(self.icon_rect(0).center().x, cy), BLACK);
        if let Some(mode) = self.web {
            let name = if mode == WebMode::FullPage { "globe" } else { "reader" };
            draw_icon(fb, name, icon, pt!(self.icon_rect(2).center().x, cy), BLACK);
        }
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Toolbar

pub const NAV_CONTENTS: usize = 0;
pub const NAV_DISPLAY: usize = 1;
pub const NAV_LIGHT: usize = 2;
pub const NAV_MORE: usize = 3;

// Display shows the letters "Aa" instead of an icon.
const NAV_ITEMS: [(&str, &str); 4] = [
    ("Contents", "list"),
    ("Display", ""),
    ("Light", "sun"),
    ("More", "more-h"),
];

pub struct BottomBar {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    active: Option<usize>,
    progress: Progress,
    /// Where the scrubber's knob is being dragged, from 0 to 1.
    scrub: Option<f32>,
}

impl BottomBar {
    pub fn new(rect: Rectangle, progress: Progress, active: Option<usize>) -> BottomBar {
        BottomBar { id: ID_FEEDER.next(), rect, children: Vec::new(), active, progress, scrub: None }
    }

    pub fn set_active(&mut self, active: Option<usize>, rq: &mut RenderQueue) {
        if self.active != active {
            self.active = active;
            rq.add(RenderData::new(self.id, self.bar_rect(), UpdateMode::Gui));
        }
    }

    pub fn update(&mut self, progress: Progress, rq: &mut RenderQueue) {
        if progress != self.progress {
            self.progress = progress;
            rq.add(RenderData::new(self.id, self.scrubber_rect(), UpdateMode::Gui));
        }
    }

    fn scrubber_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(SCRUBBER_HEIGHT)]
    }

    fn bar_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.scrubber_rect().max.y, self.rect.max.x, self.rect.max.y]
    }

    fn item_rect(&self, index: usize) -> Rectangle {
        let bar = self.bar_rect();
        let (x0, x1) = (bar.min.x + px(16.0), bar.max.x - px(16.0));
        let n = NAV_ITEMS.len() as i32;
        let w = x1 - x0;
        rect![x0 + index as i32 * w / n, bar.min.y, x0 + (index as i32 + 1) * w / n, bar.max.y]
    }

    // The scrubber, from the left: previous chapter, page, track, percent, next chapter.
    fn prev_rect(&self) -> Rectangle {
        let s = self.scrubber_rect();
        let x = s.min.x + px(24.0);
        rect![x, s.min.y, x + px(84.0), s.max.y]
    }

    fn page_rect(&self) -> Rectangle {
        let s = self.scrubber_rect();
        let x = self.prev_rect().max.x + px(4.0);
        rect![x, s.min.y, x + px(270.0), s.max.y]
    }

    fn next_rect(&self) -> Rectangle {
        let s = self.scrubber_rect();
        let x = s.max.x - px(24.0);
        rect![x - px(84.0), s.min.y, x, s.max.y]
    }

    fn percent_rect(&self) -> Rectangle {
        let s = self.scrubber_rect();
        let x = self.next_rect().min.x - px(8.0);
        rect![x - px(120.0), s.min.y, x, s.max.y]
    }

    fn track_rect(&self) -> Rectangle {
        let s = self.scrubber_rect();
        rect![self.page_rect().max.x + px(8.0), s.min.y, self.percent_rect().min.x - px(16.0), s.max.y]
    }

    // Where the track runs, the knob's radius in from its ends.
    fn track_span(&self) -> (i32, i32) {
        let t = self.track_rect();
        (t.min.x + px(22.0), t.max.x - px(22.0))
    }

    fn fraction_at(&self, x: i32) -> f32 {
        let (x0, x1) = self.track_span();
        ((x - x0) as f32 / (x1 - x0).max(1) as f32).clamp(0.0, 1.0)
    }

    fn knob_x(&self, t: f32) -> i32 {
        let (x0, x1) = self.track_span();
        x0 + ((x1 - x0) as f32 * t).round() as i32
    }

    fn render_scrubber(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let s = self.scrubber_rect();
        fb.draw_rectangle(&s, WHITE);
        let cy = s.center().y;
        draw_icon(fb, "chevron-left", px(46.0), pt!(self.prev_rect().center().x, cy), MUTED);
        draw_icon(fb, "chevron-right", px(46.0), pt!(self.next_rect().center().x, cy), MUTED);

        let p = &self.progress;
        let (pos, t) = match self.scrub {
            Some(t) => (p.location_at(t), t),
            None => (p.current_page, p.fraction(p.current_page)),
        };
        let (page, percent) = p.texts_at(pos);
        let r = self.page_rect();
        label(fb, fonts, &SCRUB_PAGE, &page, &rect![r.min.x + px(8.0), r.min.y, r.max.x, r.max.y], Align::Left, BLACK);
        label(fb, fonts, &SCRUB_MUTED, &percent, &self.percent_rect(), Align::Right, MUTED);

        let (x0, x1) = self.track_span();
        let th = px(6.0);
        let kx = self.knob_x(t);
        rounded(fb, &rect![x0, cy - th / 2, x1, cy + th - th / 2], th / 2, LINE, None);
        rounded(fb, &rect![x0, cy - th / 2, kx.max(x0 + th), cy + th - th / 2], th / 2, BLACK, None);
        disk(fb, pt!(kx, cy), px(20.0), if self.scrub.is_some() { BLACK } else { WHITE }, Some((px(3.0), BLACK)));

        hline(fb, s.min.x, s.max.x, s.max.y - px(2.0), px(2.0), LINE);
    }

    fn render_items(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.bar_rect(), WHITE);
        for (index, (name, icon)) in NAV_ITEMS.iter().enumerate() {
            let r = self.item_rect(index);
            let active = self.active == Some(index);
            let color = ink(active);
            let cx = r.center().x;
            if active {
                let w = px(84.0);
                rounded(fb, &rect![cx - w / 2, r.min.y + px(6.0), cx + w / 2, r.min.y + px(12.0)], px(3.0), BLACK, None);
            }
            let icon_cy = r.min.y + px(50.0);
            if icon.is_empty() {
                let baseline = baseline_for(fonts, &NAV_AA, icon_cy);
                draw_text_centered(fb, fonts, &NAV_AA, "Aa", cx, baseline, color);
            } else {
                draw_icon(fb, icon, px(44.0), pt!(cx, icon_cy), color);
            }
            let style = if active { &NAV_LABEL_ACTIVE } else { &NAV_LABEL };
            draw_text_centered(fb, fonts, style, name, cx, r.max.y - px(22.0), color);
        }
    }
}

impl View for BottomBar {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            // The knob follows the finger; the page is turned when it's lifted.
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down if self.track_rect().includes(position) && self.progress.pages_count > 1 => {
                        self.scrub = Some(self.fraction_at(position.x));
                        rq.add(RenderData::no_wait(self.id, self.scrubber_rect(), UpdateMode::FastMono));
                        true
                    },
                    FingerStatus::Motion if self.scrub.is_some() => {
                        let t = self.fraction_at(position.x);
                        if (self.knob_x(t) - self.knob_x(self.scrub.unwrap())).abs() >= px(6.0) {
                            self.scrub = Some(t);
                            // Waited for (`view::next_event`): not one draw per report, queued behind each other.
                            rq.add(RenderData::new(self.id, self.scrubber_rect(), UpdateMode::FastMono));
                        }
                        true
                    },
                    FingerStatus::Up if self.scrub.is_some() => {
                        self.scrub = None;
                        let location = self.progress.location_at(self.fraction_at(position.x));
                        // The drag drew in A2 (black and white, fast): the strip is cleaned when the finger lifts.
                        rq.add(RenderData::new(self.id, self.scrubber_rect(), UpdateMode::Full));
                        if location != self.progress.current_page {
                            bus.push_back(Event::GoTo(location));
                        }
                        true
                    },
                    _ => self.rect.includes(position),
                }
            },
            Event::Gesture(GestureEvent::Tap(pt)) => {
                if !self.rect.includes(pt) {
                    return false;
                }
                if self.prev_rect().includes(pt) {
                    bus.push_back(Event::Chapter(CycleDir::Previous));
                } else if self.next_rect().includes(pt) {
                    bus.push_back(Event::Chapter(CycleDir::Next));
                } else if self.page_rect().includes(pt) {
                    bus.push_back(Event::Toggle(ViewId::GoToPage));
                } else {
                    match (0..NAV_ITEMS.len()).find(|&i| self.item_rect(i).includes(pt)) {
                        Some(NAV_CONTENTS) => bus.push_back(Event::Reading(Action::Contents(Some(ContentsTab::Chapters)))),
                        Some(NAV_DISPLAY) => bus.push_back(Event::Reading(Action::Display)),
                        Some(NAV_LIGHT) => bus.push_back(Event::Reading(Action::Settings(Some(Tab::Light)))),
                        Some(NAV_MORE) => bus.push_back(Event::Reading(Action::Settings(Some(Tab::More)))),
                        _ => (),
                    }
                }
                true
            },
            _ => swallows(evt, &self.rect),
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        if rect.overlaps(&self.scrubber_rect()) {
            self.render_scrubber(fb, fonts);
        }
        if rect.overlaps(&self.bar_rect()) {
            self.render_items(fb, fonts);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Selection bar

/// What a selection can be used for: the entries of the selection menu it replaced,
/// handled by the reader as they were (`Event::Select`), in a floating pill like Home's
/// bottom bar (`ui::BottomNav`), the page showing around it.
pub struct SelectionBar {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    items: Vec<ui::NavItem<'static>>,
    ids: Vec<EntryId>,
}

impl SelectionBar {
    /// `word`: a single word is selected (Look Up, its dictionary entry, comes first).
    /// `page_names`: the book has page names (Go To, the page the selection names).
    pub fn new(rect: Rectangle, word: bool, page_names: bool) -> SelectionBar {
        let mut entries = Vec::new();
        if word {
            entries.push(("Look Up", "dictionary", EntryId::LookUpSelection));
        }
        entries.extend([
            ("Explain", "sparkle", EntryId::ExplainSelection),
            ("Highlight", "brush", EntryId::HighlightSelection),
            // A note on the book's page (a speech bubble), apart from the Notes app's notebook.
            ("Note", "message-square-text", EntryId::AnnotateSelection),
            ("To Notes", "notebook-pen", EntryId::SendSelectionToNotes),
            ("Copy", "copy", EntryId::CopySelection),
            ("Search", "search", EntryId::SearchForSelection),
        ]);
        if page_names {
            entries.push(("Go To", "forward", EntryId::GoToSelectedPageName));
        }
        let items = entries.iter().map(|&(label, icon, _)| ui::NavItem { label, icon, active_icon: None }).collect();
        let ids = entries.into_iter().map(|(_, _, id)| id).collect();
        SelectionBar { id: ID_FEEDER.next(), rect, children: Vec::new(), items, ids }
    }

    /// Its height: the pill and the room around it.
    pub fn height() -> i32 {
        px(BAR_HEIGHT)
    }

    fn bar(&self) -> ui::BottomNav<'_> {
        ui::BottomNav::new(&self.items)
    }

    /// The pill alone: around it, the page takes the taps (a word to add to the selection).
    fn pill(&self) -> Rectangle {
        let bar = self.bar();
        let mut r = bar.item_rect(&self.rect, 0);
        r.absorb(&bar.item_rect(&self.rect, self.items.len() - 1));
        r
    }
}

impl View for SelectionBar {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(pt)) if self.pill().includes(pt) => {
                if let Some(index) = self.bar().hit(&self.rect, pt) {
                    bus.push_back(Event::Select(self.ids[index].clone()));
                }
                true
            },
            _ => swallows(evt, &self.pill()),
        }
    }

    // Over the page: only the pill (and its shadow) is drawn.
    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        self.bar().draw_over(fb, fonts, &self.rect);
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
    fn view_id(&self) -> Option<ViewId> { Some(ViewId::SelectionMenu) }
}

// ------------------------------------------------------------------ Sheets

/// The book's reading settings, as the sheets show them.
#[derive(Debug, Clone)]
pub struct ReadingState {
    pub font_family: String,
    pub font_size: f32,
    pub min_font_size: f32,
    pub max_font_size: f32,
    pub weight: usize,
    pub line_height: f32,
    pub theme: ContrastTheme,
    pub margin_width: i32,
    pub text_align: TextAlign,
    pub publisher_styles: bool,
    /// The screen is inverted.
    pub dark: bool,
    /// The thin progress line at the bottom of the page.
    pub progress_line: bool,
    // Titos: the More sheet's.
    /// Pages between full refreshes (0: never).
    pub refresh_rate: u8,
    /// Pictures dithered.
    pub dithered: bool,
    /// The Vietnamese translation beside the page.
    pub bilingual: bool,
    /// The rotation a quarter turn away (portrait ↔ landscape).
    pub rotate_to: i8,
    /// An article or a page opened from the web, not in the library yet: it can be saved.
    pub can_save: bool,
}

/// The More sheet's actions: name, icon, what they do. They close the sheet.
fn more_actions(state: &ReadingState) -> Vec<(&'static str, &'static str, EntryId)> {
    let mut actions = vec![("Go to page", "page-turn", EntryId::GoToPage),
                           ("Full refresh", "refresh", EntryId::Refresh),
                           ("Rotate", "rotate", EntryId::Rotate(state.rotate_to))];
    // Unlocked by holding both page buttons: none, no lock (Paperwhite 12).
    if CURRENT_DEVICE.has_page_turn_buttons() {
        actions.push(("Lock screen", "lock", EntryId::LockTouch));
    }
    if state.can_save {
        actions.push(("Save", "download", EntryId::Save));
    }
    actions
}

/// How often the page is refreshed in full by itself (was in Settings → Display).
const REFRESH_RATES: [(&str, u8); 6] = [("4", 4), ("6", 6), ("8", 8), ("12", 12), ("16", 16), ("Never", 0)];
const ON_OFF: [(&str, bool); 2] = [("Off", false), ("On", true)];

pub const FONT_SIZE_STEP: f32 = 1.0;
const LINE_HEIGHTS: [(&str, f32); 4] = [("Tight", 1.0), ("Normal", 1.2), ("Relaxed", 1.4), ("Wide", 1.7)];
const MARGINS: [(&str, i32); 4] = [("Narrow", 3), ("Medium", 5), ("Normal", 8), ("Wide", 10)];
const ALIGNS: [(&str, TextAlign); 2] = [("Left", TextAlign::Left), ("Justify", TextAlign::Justify)];
const THEMES: [(&str, ContrastTheme); 3] = [("Soft", ContrastTheme::Low),
                                            ("Standard", ContrastTheme::Default),
                                            ("High", ContrastTheme::High)];
const STYLES: [(&str, bool); 2] = [("Publisher", true), ("Reader", false)];
const PROGRESS_LINE: [(&str, bool); 2] = [("Off", false), ("Line", true)];

// The sheet: a band across the reader, above the toolbar's items, holding a card.
pub(super) const BAND_TOP: f32 = 26.0;
pub(super) const BAND_BOTTOM: f32 = 24.0;
pub(super) const CARD_SIDE: f32 = 34.0;
pub(super) const CARD_RADIUS: f32 = 44.0;
pub(super) const CARD_PAD: f32 = 40.0;
pub(super) const CARD_HEAD: f32 = 84.0;
pub(super) const HEAD_GAP: f32 = 30.0;
// In the card.
const LABEL_ROW: f32 = 40.0;
const LABEL_GAP: f32 = 14.0;
const TRACK: f32 = 104.0;
const TRACK_SMALL: f32 = 92.0;
const COL_GAP: f32 = 36.0;
const ROW_GAP: f32 = 32.0;
const TYPEFACE: f32 = 114.0;
const THEME_CARD: f32 = 126.0;
const RULE_GAP: f32 = 18.0;
const FOOTER: f32 = 64.0;
// Under each tab of the text settings: a rule, then "Reset this book" and "Save as default",
// which are about all three tabs.
const FOOTER_BLOCK: f32 = 2.0 * RULE_GAP + FOOTER;
const LIGHT_BUTTON: f32 = 84.0;
const FAMILY: f32 = 88.0;
const FAMILY_GAP: f32 = 12.0;
// The More sheet's actions: an icon over its name.
const ACTION: f32 = 136.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Brightness,
    Warmth,
}

impl SliderKind {
    fn index(self) -> usize {
        match self {
            SliderKind::Brightness => 0,
            SliderKind::Warmth => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Control {
    Close,
    Tab(Tab),
    Typeface,
    Smaller,
    Larger,
    Weight(usize),
    LineHeight(usize),
    Margin(usize),
    Align(usize),
    Styles(usize),
    ProgressLine(usize),
    Dark(bool),
    Theme(usize),
    Reset,
    SaveDefaults,
    // The typefaces.
    BackToTabs,
    Family(usize),
    FontsPage(isize),
    // The light.
    Auto,
    EdgeSwipe,
    Step(SliderKind, i32),
    Slider(SliderKind),
    // More.
    MoreAction(usize),
    RefreshRate(usize),
    Bilingual(usize),
    Dither(usize),
}

/// What a sheet is made of: labels, tracks, rules and controls, in drawing order.
enum Item {
    Text(&'static Style, String, Rectangle, Align, Color),
    Track(Rectangle),
    Rule(Rectangle),
    Control(Control, Rectangle),
}

/// The typefaces to choose from, a page of them at a time: the families on the Kindle, then
/// the catalog's fonts not downloaded yet (`offered`), after them in the grid.
struct FontList {
    families: Vec<String>,
    offered: Vec<::ui::extras::Pack>,
    page: usize,
}

impl FontList {
    fn len(&self) -> usize {
        self.families.len() + self.offered.len()
    }
}

/// The sheets: a card above the toolbar's items, over the scrubber, as low as it can be so
/// that most of the page shows how the text changes. The same height for each tab of the
/// text settings, so that switching tabs doesn't uncover the page.
pub struct ReadingSettings {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    tab: Tab,
    state: ReadingState,
    // Intensity and warmth: powerd's levels, from 0 to LEVEL_MAX.
    levels: [u32; 2],
    has_warmth: bool,
    // The automatic brightness, when the light has one.
    auto: Option<bool>,
    // Light from the page's edges (`settings.reader.edge_light`).
    edge_swipe: bool,
    // The slider being dragged and its current step.
    active_slider: Option<(SliderKind, u32)>,
    // The typefaces, in place of the tab.
    fonts: Option<FontList>,
    // The reader's rectangle: the sheet's height follows the tab.
    reader: Rectangle,
}

impl ReadingSettings {
    fn landscape(reader: &Rectangle) -> bool {
        reader.width() > reader.height()
    }

    /// The sheet's place in the reader: across it, on the toolbar's items.
    fn frame(reader: Rectangle, tab: Tab, has_warmth: bool) -> Rectangle {
        let body = Self::body_height(tab, has_warmth, Self::landscape(&reader));
        let card = px(2.0 * CARD_PAD + CARD_HEAD + HEAD_GAP + body);
        let bottom = reader.max.y - bar_height();
        let height = px(BAND_TOP) + card + px(BAND_BOTTOM);
        rect![reader.min.x, (bottom - height).max(reader.min.y + top_height()), reader.max.x, bottom]
    }

    // The tallest tab of the text settings, or the light's.
    fn body_height(tab: Tab, has_warmth: bool, landscape: bool) -> f32 {
        if tab == Tab::Light {
            let block = LABEL_ROW + LABEL_GAP + LIGHT_BUTTON;
            return if has_warmth && !landscape { 2.0 * block + ROW_GAP } else { block };
        }
        if tab == Tab::More {
            return ACTION + 2.0 * (ROW_GAP + LABEL_ROW + LABEL_GAP + TRACK_SMALL);
        }
        let font = TYPEFACE + ROW_GAP + LABEL_ROW + LABEL_GAP + TRACK;
        font.max(Self::layout_height(landscape)).max(Self::theme_height(landscape)) + FOOTER_BLOCK
    }

    // Spacing and margins, then alignment and the book's CSS; then the progress line, in a
    // row of its own when upright, in a third column on its side.
    fn layout_height(landscape: bool) -> f32 {
        let grid = 2.0 * (LABEL_ROW + LABEL_GAP) + TRACK + ROW_GAP + TRACK_SMALL;
        if landscape { grid } else { grid + ROW_GAP + TRACK_SMALL }
    }

    fn theme_height(landscape: bool) -> f32 {
        if landscape { THEME_CARD.max(TRACK_SMALL) } else { THEME_CARD + ROW_GAP + TRACK_SMALL }
    }

    pub fn new(reader: Rectangle, tab: Tab, state: ReadingState, context: &mut Context) -> ReadingSettings {
        let levels = context.frontlight.levels();
        let has_warmth = CURRENT_DEVICE.has_natural_light();
        ReadingSettings {
            id: ID_FEEDER.next(),
            rect: Self::frame(reader, tab, has_warmth),
            children: Vec::new(),
            tab,
            state,
            levels: [percent_to_level(levels.intensity), percent_to_level(levels.warmth)],
            has_warmth,
            auto: context.frontlight.auto(),
            edge_swipe: context.settings.reader.edge_light,
            active_slider: None,
            fonts: None,
            reader,
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: Tab, rq: &mut RenderQueue) {
        if self.tab != tab {
            let old = self.rect;
            self.tab = tab;
            self.fonts = None;
            self.rect = Self::frame(self.reader, tab, self.has_warmth);
            if self.rect.min.y > old.min.y {
                // What the taller sheet covered shows again.
                rq.add(RenderData::expose(rect![old.min.x, old.min.y, old.max.x, self.rect.min.y], UpdateMode::Gui));
            }
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
        }
    }

    pub fn update(&mut self, state: ReadingState, rq: &mut RenderQueue) {
        self.state = state;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn redraw(&self, rq: &mut RenderQueue) {
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn card(&self) -> Rectangle {
        let r = self.rect;
        rect![r.min.x + px(CARD_SIDE), r.min.y + px(BAND_TOP), r.max.x - px(CARD_SIDE), r.max.y - px(BAND_BOTTOM)]
    }

    fn header(&self) -> Rectangle {
        let c = self.card();
        let pad = px(CARD_PAD);
        rect![c.min.x + pad, c.min.y + pad, c.max.x - pad, c.min.y + pad + px(CARD_HEAD)]
    }

    fn body(&self) -> Rectangle {
        let c = self.card();
        let pad = px(CARD_PAD);
        rect![c.min.x + pad, self.header().max.y + px(HEAD_GAP), c.max.x - pad, c.max.y - pad]
    }

    // The body's two columns.
    fn columns(&self) -> ((i32, i32), (i32, i32)) {
        let b = self.body();
        let half = (b.width() as i32 - px(COL_GAP)) / 2;
        ((b.min.x, b.min.x + half), (b.max.x - half, b.max.x))
    }

    fn family_kind(family: &str) -> &'static str {
        if BUNDLED_FONT_FAMILIES.iter().any(|f| *f == family) { "Built-in" } else { "Fonts folder" }
    }

    // The families offered: those of the fonts folder and the bundled ones, the current
    // one first.
    fn families(context: &Context, current: &str) -> Vec<String> {
        let mut families: Vec<String> = crate::document::family_names(std::path::Path::new(&context.settings.reader.font_path));
        families.extend(BUNDLED_FONT_FAMILIES.iter().map(|f| f.to_string()));
        families.sort_by_key(|f| f.to_lowercase());
        families.dedup();
        if let Some(i) = families.iter().position(|f| f == current) {
            let f = families.remove(i);
            families.insert(0, f);
        }
        families
    }

    // The typefaces' grid: its columns, and how many a page holds.
    fn fonts_grid(&self) -> (usize, usize) {
        let inner = self.body().height() as i32 - 2 * px(16.0);
        let rows = ((inner + px(FAMILY_GAP)) / (px(FAMILY) + px(FAMILY_GAP))).max(1) as usize;
        let cols = if Self::landscape(&self.reader) { 3 } else { 2 };
        (cols, rows * cols)
    }

    // A labeled control in [x0, x1] from `y`: its label and value, then a track of
    // segments. Returns the bottom of the track.
    fn cell(items: &mut Vec<Item>, x0: i32, x1: i32, y: i32, title: &str, value: String, strong: bool,
            height: f32, controls: Vec<Control>) -> i32 {
        let row = rect![x0, y, x1, y + px(LABEL_ROW)];
        items.push(Item::Text(&LABEL, title.to_string(), row, Align::Left, BLACK));
        if !value.is_empty() {
            let (style, color) = if strong { (&LABEL_BOLD, BLACK) } else { (&VALUE, MUTED) };
            items.push(Item::Text(style, value, row, Align::Right, color));
        }
        let y = row.max.y + px(LABEL_GAP);
        let t = rect![x0, y, x1, y + px(height)];
        items.push(Item::Track(t));
        let n = controls.len();
        items.extend(controls.into_iter().zip(segments(&t, n)).map(|(c, r)| Item::Control(c, r)));
        t.max.y
    }

    fn items(&self, fonts: &mut Fonts) -> Vec<Item> {
        let mut items = Vec::new();
        let header = self.header();
        let close = rect![header.max.x - px(90.0), header.min.y - px(20.0), header.max.x + px(24.0), header.max.y];
        items.push(Item::Rule(rect![header.min.x, header.max.y - px(2.0), header.max.x, header.max.y]));
        items.push(Item::Control(Control::Close, close));
        let b = self.body();
        let landscape = Self::landscape(&self.reader);
        let state = &self.state;

        if let Some(list) = &self.fonts {
            items.push(Item::Control(Control::BackToTabs, rect![header.min.x - px(16.0), header.min.y, header.min.x + px(380.0), header.max.y]));
            let (cols, per_page) = self.fonts_grid();
            let pages = list.len().div_ceil(per_page).max(1);
            if pages > 1 {
                let x1 = close.min.x - px(16.0);
                let p = rect![x1 - px(300.0), header.min.y, x1, header.max.y];
                items.push(Item::Control(Control::FontsPage(-1), rect![p.min.x, p.min.y, p.min.x + px(90.0), p.max.y]));
                items.push(Item::Text(&VALUE, format!("{} / {}", list.page + 1, pages), p, Align::Center, MUTED));
                items.push(Item::Control(Control::FontsPage(1), rect![p.max.x - px(90.0), p.min.y, p.max.x, p.max.y]));
            }
            items.push(Item::Track(b));
            let pad = px(16.0);
            let gap = px(FAMILY_GAP);
            let inner = rect![b.min.x + pad, b.min.y + pad, b.max.x - pad, b.max.y - pad];
            let w = (inner.width() as i32 - (cols as i32 - 1) * gap) / cols as i32;
            let start = list.page * per_page;
            for (k, i) in (start..list.len().min(start + per_page)).enumerate() {
                let (row, col) = ((k / cols) as i32, (k % cols) as i32);
                let x = inner.min.x + col * (w + gap);
                let y = inner.min.y + row * (px(FAMILY) + gap);
                items.push(Item::Control(Control::Family(i), rect![x, y, x + w, y + px(FAMILY)]));
            }
            return items;
        }

        if self.tab == Tab::More {
            // The actions, then how often the page is refreshed, then the translation beside
            // the page and the pictures' dithering, side by side.
            let actions = more_actions(state);
            let t = rect![b.min.x, b.min.y, b.max.x, b.min.y + px(ACTION)];
            items.push(Item::Track(t));
            items.extend(segments(&t, actions.len()).into_iter().enumerate().map(|(i, r)| Item::Control(Control::MoreAction(i), r)));
            let y = t.max.y + px(ROW_GAP);
            let rate = match state.refresh_rate {
                0 => "Never".to_string(),
                n => format!("Every {} pages", n),
            };
            Self::cell(&mut items, b.min.x, b.max.x, y, "Auto refresh", rate, false, TRACK_SMALL,
                       (0..REFRESH_RATES.len()).map(Control::RefreshRate).collect());
            let y = y + px(LABEL_ROW + LABEL_GAP + TRACK_SMALL + ROW_GAP);
            let ((l0, l1), (r0, r1)) = self.columns();
            Self::cell(&mut items, l0, l1, y, "Bilingual", "Vietnamese".to_string(), false, TRACK_SMALL,
                       (0..ON_OFF.len()).map(Control::Bilingual).collect());
            // The Voyage's EPDC doesn't dither (`has_hw_dithering`): no switch that does nothing.
            if CURRENT_DEVICE.has_hw_dithering() {
                Self::cell(&mut items, r0, r1, y, "Image dithering", String::new(), false, TRACK_SMALL,
                           (0..ON_OFF.len()).map(Control::Dither).collect());
            }
            return items;
        }

        if self.tab == Tab::Light {
            if self.auto.is_some() {
                let x1 = close.min.x - px(16.0);
                let cy = header.center().y - px(8.0);
                items.push(Item::Control(Control::Auto, rect![x1 - px(210.0), cy - px(30.0), x1, cy + px(30.0)]));
            }
            // Light from the page's edges, left of Auto.
            let x1 = close.min.x - px(16.0) - if self.auto.is_some() { px(226.0) } else { 0 };
            let cy = header.center().y - px(8.0);
            let w = ui::text_width(fonts, &PILL, "Edge swipe OFF") + px(48.0);
            items.push(Item::Control(Control::EdgeSwipe, rect![x1 - w, cy - px(30.0), x1, cy + px(30.0)]));
            let mut kinds = vec![SliderKind::Brightness];
            if self.has_warmth {
                kinds.push(SliderKind::Warmth);
            }
            let block = px(LABEL_ROW + LABEL_GAP + LIGHT_BUTTON);
            let ((l0, l1), (r0, r1)) = self.columns();
            for (i, kind) in kinds.into_iter().enumerate() {
                let (x0, x1, y) = if landscape && self.has_warmth {
                    let (x0, x1) = if i == 0 { (l0, l1) } else { (r0, r1) };
                    (x0, x1, b.min.y)
                } else {
                    (b.min.x, b.max.x, b.min.y + i as i32 * (block + px(ROW_GAP)))
                };
                let level = self.slider_value(kind);
                let (title, value) = match kind {
                    // The names and levels the Quick Panel shows.
                    SliderKind::Brightness => ("Frontlight", format!("{} / {}", level, LEVEL_MAX)),
                    SliderKind::Warmth => ("Warmth", format!("{} / {}", level, LEVEL_MAX)),
                };
                let row = rect![x0, y, x1, y + px(LABEL_ROW)];
                items.push(Item::Text(&LABEL, title.to_string(), row, Align::Left, BLACK));
                items.push(Item::Text(&VALUE, value, row, Align::Right, MUTED));
                let y = row.max.y + px(LABEL_GAP);
                let s = px(LIGHT_BUTTON);
                items.push(Item::Control(Control::Step(kind, -1), rect![x0, y, x0 + s, y + s]));
                items.push(Item::Control(Control::Slider(kind), rect![x0 + s + px(16.0), y, x1 - s - px(16.0), y + s]));
                items.push(Item::Control(Control::Step(kind, 1), rect![x1 - s, y, x1, y + s]));
            }
            return items;
        }

        // The tabs.
        let mut x = header.min.x;
        for (tab, name) in TABS.iter() {
            let w = ui::text_width(fonts, &SHEET_TAB_ACTIVE, name);
            items.push(Item::Control(Control::Tab(*tab), rect![x, header.min.y, x + w, header.max.y]));
            x += w + px(56.0);
        }

        // The book's settings, at the bottom, whatever the tab.
        let footer = b.max.y - px(FOOTER);
        items.push(Item::Rule(rect![b.min.x, footer - px(RULE_GAP + 1.0), b.max.x, footer - px(RULE_GAP - 1.0)]));
        let half = b.width() as i32 / 2;
        items.push(Item::Control(Control::Reset, rect![b.min.x, footer, b.min.x + half, b.max.y]));
        items.push(Item::Control(Control::SaveDefaults, rect![b.max.x - half, footer, b.max.x, b.max.y]));
        let b = rect![b.min.x, b.min.y, b.max.x, b.max.y - px(FOOTER_BLOCK)];

        let content = match self.tab {
            Tab::Font => TYPEFACE + ROW_GAP + LABEL_ROW + LABEL_GAP + TRACK,
            Tab::Layout => Self::layout_height(landscape),
            _ => Self::theme_height(landscape),
        };
        let y0 = b.min.y + (b.height() as i32 - px(content)) / 2;
        let ((l0, l1), (r0, r1)) = self.columns();

        match self.tab {
            Tab::Font => {
                items.push(Item::Control(Control::Typeface, rect![b.min.x, y0, b.max.x, y0 + px(TYPEFACE)]));
                let y = y0 + px(TYPEFACE + ROW_GAP);
                let size = if state.font_size.fract().abs() < 0.05 {
                    format!("{:.0} pt", state.font_size)
                } else {
                    format!("{:.1} pt", state.font_size)
                };
                Self::cell(&mut items, l0, l1, y, "Size", size, true, TRACK, vec![Control::Smaller, Control::Larger]);
                let weight = TEXT_WEIGHTS[state.weight.min(TEXT_WEIGHTS.len() - 1)].0.to_string();
                Self::cell(&mut items, r0, r1, y, "Weight", weight, false, TRACK,
                           (0..TEXT_WEIGHTS.len()).map(Control::Weight).collect());
            },
            Tab::Layout => {
                let spacing = match LINE_HEIGHTS.iter().find(|(_, lh)| (lh - state.line_height).abs() < 0.05) {
                    Some((name, lh)) => format!("{} · {}×", name, lh),
                    None => format!("{:.1}×", state.line_height),
                };
                let y = Self::cell(&mut items, l0, l1, y0, "Spacing", spacing, false, TRACK,
                                   (0..LINE_HEIGHTS.len()).map(Control::LineHeight).collect());
                Self::cell(&mut items, r0, r1, y0, "Margins", format!("{} mm", state.margin_width), false, TRACK,
                           (0..MARGINS.len()).map(Control::Margin).collect());
                let y = y + px(ROW_GAP);
                let progress: Vec<Control> = (0..PROGRESS_LINE.len()).map(Control::ProgressLine).collect();
                if landscape {
                    // Three columns.
                    let w = (b.width() as i32 - 2 * px(COL_GAP)) / 3;
                    let (m0, m1) = (b.min.x + w + px(COL_GAP), b.max.x - w - px(COL_GAP));
                    Self::cell(&mut items, b.min.x, b.min.x + w, y, "Alignment", String::new(), false, TRACK_SMALL,
                               (0..ALIGNS.len()).map(Control::Align).collect());
                    Self::cell(&mut items, m0, m1, y, "Book CSS", String::new(), false, TRACK_SMALL,
                               (0..STYLES.len()).map(Control::Styles).collect());
                    Self::cell(&mut items, b.max.x - w, b.max.x, y, "Progress", String::new(), false, TRACK_SMALL, progress);
                } else {
                    Self::cell(&mut items, r0, r1, y, "Book CSS", String::new(), false, TRACK_SMALL,
                               (0..STYLES.len()).map(Control::Styles).collect());
                    let y = Self::cell(&mut items, l0, l1, y, "Alignment", String::new(), false, TRACK_SMALL,
                                       (0..ALIGNS.len()).map(Control::Align).collect());
                    // As the contrast's row: its name, then the choices.
                    let y = y + px(ROW_GAP);
                    let row = rect![b.min.x, y, b.max.x, y + px(TRACK_SMALL)];
                    items.push(Item::Text(&LABEL, "Progress".to_string(), rect![row.min.x, row.min.y, r0, row.max.y], Align::Left, BLACK));
                    let t = rect![r0, row.min.y, row.max.x, row.max.y];
                    items.push(Item::Track(t));
                    items.extend(progress.into_iter().zip(segments(&t, PROGRESS_LINE.len())).map(|(c, r)| Item::Control(c, r)));
                }
            },
            Tab::Theme | Tab::Light | Tab::More => {
                // Light and dark, then the contrast.
                let (cards, (x0, x1), y) = if landscape {
                    let cy = b.center().y;
                    let h = px(THEME_CARD);
                    ((l0, l1, cy - h / 2), (r0, r1), cy - px(TRACK_SMALL) / 2)
                } else {
                    ((b.min.x, b.max.x, y0), (b.min.x, b.max.x), y0 + px(THEME_CARD + ROW_GAP))
                };
                let (c0, c1, cy) = cards;
                let half = (c1 - c0 - px(28.0)) / 2;
                items.push(Item::Control(Control::Dark(false), rect![c0, cy, c0 + half, cy + px(THEME_CARD)]));
                items.push(Item::Control(Control::Dark(true), rect![c1 - half, cy, c1, cy + px(THEME_CARD)]));

                let row = rect![x0, y, x1, y + px(TRACK_SMALL)];
                items.push(Item::Text(&LABEL, "Contrast".to_string(), rect![x0, row.min.y, x0 + px(220.0), row.max.y], Align::Left, BLACK));
                let t = rect![x0 + px(230.0), row.min.y, x1, row.max.y];
                items.push(Item::Track(t));
                items.extend(segments(&t, THEMES.len()).into_iter().enumerate().map(|(i, r)| Item::Control(Control::Theme(i), r)));
            },
        }
        items
    }

    fn control_rect(&self, control: Control, fonts: &mut Fonts) -> Option<Rectangle> {
        self.items(fonts).into_iter().find_map(|i| match i {
            Item::Control(c, r) if c == control => Some(r),
            _ => None,
        })
    }

    // ---------------------------------------------------------- The light

    fn slider_value(&self, kind: SliderKind) -> u32 {
        match self.active_slider {
            Some((k, v)) if k == kind => v,
            _ => self.levels[kind.index()],
        }
    }

    // Where a slider's track runs, in its control.
    fn track_span(r: &Rectangle) -> (i32, i32) {
        (r.min.x + px(24.0), r.max.x - px(24.0))
    }

    fn step_at(r: &Rectangle, x: i32) -> u32 {
        let (x0, x1) = Self::track_span(r);
        let t = (x - x0) as f32 / (x1 - x0).max(1) as f32;
        (t * LEVEL_MAX as f32).round().clamp(0.0, LEVEL_MAX as f32) as u32
    }

    // What to draw again when a slider moves: its block, the value above it included.
    fn slider_block(r: &Rectangle) -> Rectangle {
        let s = px(LIGHT_BUTTON) + px(16.0);
        rect![r.min.x - s, r.min.y - px(LABEL_ROW + LABEL_GAP), r.max.x + s, r.max.y]
    }

    // Sets a level through powerd, only when it changes. Returns whether it changed.
    fn set_level(&mut self, kind: SliderKind, level: u32, context: &mut Context) -> bool {
        let index = kind.index();
        let level = level.min(LEVEL_MAX);
        if level == self.levels[index] {
            return false;
        }
        self.levels[index] = level;
        let percent = level_to_percent(level);
        if kind == SliderKind::Brightness {
            // A brightness chosen by hand turns the automatic one off.
            if self.auto == Some(true) {
                context.frontlight.set_auto(false);
                self.auto = Some(false);
            }
            let was_on = context.settings.frontlight;
            context.set_brightness(percent);
            // Turning the light on or off brings the warmth back or puts it out.
            if was_on != context.settings.frontlight {
                let warmth = if was_on { 0 } else { percent_to_level(context.settings.frontlight_levels.warmth) };
                self.levels[SliderKind::Warmth.index()] = warmth;
            }
        } else {
            context.frontlight.set_warmth(percent);
        }
        true
    }

    // Moves the slider being dragged to `x`. Returns whether it moved.
    fn drag(&mut self, x: i32, context: &mut Context) -> bool {
        let Some((kind, value)) = self.active_slider else { return false };
        let Some(r) = self.control_rect(Control::Slider(kind), &mut context.fonts) else { return false };
        let step = Self::step_at(&r, x);
        if step == value {
            return false;
        }
        self.active_slider = Some((kind, step));
        self.set_level(kind, step, context);
        true
    }

    // ---------------------------------------------------------- Taps

    fn tap(&mut self, pt: Point, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) {
        let hit = self.items(&mut context.fonts).into_iter().find_map(|i| match i {
            Item::Control(c, r) if r.includes(pt) => Some(c),
            _ => None,
        });
        let Some(control) = hit else { return };
        let state = &self.state;
        let action = match control {
            Control::Close => Action::Settings(None),
            Control::Tab(tab) => {
                if tab == self.tab {
                    return;
                }
                Action::Settings(Some(tab))
            },
            Control::Typeface => {
                let families = Self::families(context, &state.font_family);
                let offered = super::font_extras::offered(context, &families);
                self.fonts = Some(FontList { families, offered, page: 0 });
                self.redraw(rq);
                return;
            },
            Control::BackToTabs => {
                self.fonts = None;
                self.redraw(rq);
                return;
            },
            Control::FontsPage(dir) => {
                let per_page = self.fonts_grid().1;
                if let Some(list) = self.fonts.as_mut() {
                    let pages = list.len().div_ceil(per_page).max(1);
                    let page = (list.page as isize + dir).rem_euclid(pages as isize) as usize;
                    if page != list.page {
                        list.page = page;
                        self.redraw(rq);
                    }
                }
                return;
            },
            Control::Family(i) => {
                if let Some(list) = self.fonts.take() {
                    self.redraw(rq);
                    if let Some(family) = list.families.get(i) {
                        if *family != state.font_family {
                            bus.push_back(Event::Select(EntryId::SetFontFamily(family.clone())));
                        }
                    } else if let Some(pack) = list.offered.get(i - list.families.len()) {
                        // Downloaded, then used: the reader says when it's ready.
                        bus.push_back(Event::Select(EntryId::DownloadFont(pack.id.clone())));
                    }
                }
                return;
            },
            Control::Smaller => Action::FontSize((state.font_size - FONT_SIZE_STEP).max(state.min_font_size)),
            Control::Larger => Action::FontSize((state.font_size + FONT_SIZE_STEP).min(state.max_font_size)),
            Control::Weight(i) => {
                if i == state.weight {
                    return;
                }
                Action::Weight(i)
            },
            Control::LineHeight(i) => Action::LineHeight(LINE_HEIGHTS[i].1),
            Control::Margin(i) => Action::MarginWidth(MARGINS[i].1),
            Control::Align(i) => Action::TextAlign(ALIGNS[i].1),
            Control::Styles(i) => Action::PublisherStyles(STYLES[i].1),
            Control::ProgressLine(i) => {
                if PROGRESS_LINE[i].1 == state.progress_line {
                    return;
                }
                self.state.progress_line = PROGRESS_LINE[i].1;
                self.redraw(rq);
                Action::ProgressLine(PROGRESS_LINE[i].1)
            },
            Control::Theme(i) => Action::Theme(THEMES[i].1),
            Control::Dark(dark) => {
                if dark == state.dark {
                    return;
                }
                self.state.dark = dark;
                Action::DarkMode(dark)
            },
            Control::Reset => Action::ResetBook,
            Control::SaveDefaults => Action::SaveDefaults,
            Control::Auto => {
                let on = !self.auto.unwrap_or(false);
                context.frontlight.set_auto(on);
                self.auto = Some(on);
                self.redraw(rq);
                return;
            },
            Control::EdgeSwipe => {
                self.edge_swipe = !self.edge_swipe;
                context.settings.reader.edge_light = self.edge_swipe;
                self.redraw(rq);
                return;
            },
            Control::Step(kind, dir) => {
                let level = (self.levels[kind.index()] as i32 + dir).clamp(0, LEVEL_MAX as i32) as u32;
                if self.set_level(kind, level, context) {
                    self.redraw(rq);
                }
                return;
            },
            // Sliders are handled with the finger events.
            Control::Slider(_) => return,
            Control::MoreAction(i) => {
                if let Some((.., entry)) = more_actions(state).into_iter().nth(i) {
                    bus.push_back(Event::Reading(Action::Settings(None)));
                    bus.push_back(Event::Select(entry));
                }
                return;
            },
            Control::RefreshRate(i) => {
                let n = REFRESH_RATES[i].1;
                if n != state.refresh_rate {
                    self.state.refresh_rate = n;
                    self.redraw(rq);
                    bus.push_back(Event::Select(EntryId::SetRefreshRate(n)));
                }
                return;
            },
            Control::Dither(i) => {
                if ON_OFF[i].1 != state.dithered {
                    self.state.dithered = ON_OFF[i].1;
                    self.redraw(rq);
                    bus.push_back(Event::Select(EntryId::ToggleDithered));
                }
                return;
            },
            Control::Bilingual(i) => {
                // The page is laid out again, maybe turned: the sheet goes.
                if ON_OFF[i].1 != state.bilingual {
                    bus.push_back(Event::Reading(Action::Settings(None)));
                    bus.push_back(Event::Select(EntryId::ToggleBilingual));
                }
                return;
            },
        };
        bus.push_back(Event::Reading(action));
    }

    // ---------------------------------------------------------- Drawing

    fn render_control(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, control: Control, r: &Rectangle) {
        let state = &self.state;
        let header = self.header();
        match control {
            Control::Close => draw_icon(fb, "close", px(46.0), pt!(r.center().x, header.center().y - px(8.0)), BLACK),
            Control::Tab(tab) => {
                let active = tab == self.tab;
                let name = TABS.iter().find(|(t, _)| *t == tab).map_or("", |(_, n)| n);
                let style = if active { &SHEET_TAB_ACTIVE } else { &SHEET_TAB };
                let text = rect![r.min.x, r.min.y, r.max.x, r.max.y - px(16.0)];
                label(fb, fonts, style, name, &text, Align::Center, ink(active));
                if active {
                    rounded(fb, &rect![r.min.x, r.max.y - px(6.0), r.max.x, r.max.y], px(3.0), BLACK, None);
                }
            },
            Control::Typeface => {
                track(fb, r);
                label(fb, fonts, &VALUE, "Typeface", &rect![r.min.x + px(34.0), r.min.y, r.max.x, r.max.y], Align::Left, MUTED);
                let cy = r.center().y;
                draw_icon(fb, "chevron-right", px(40.0), pt!(r.max.x - px(44.0), cy), BLACK);
                let kind = format!("({})", Self::family_kind(&state.font_family));
                let x = r.max.x - px(84.0);
                let baseline = baseline_for(fonts, &LABEL_BOLD, cy);
                draw_text_right(fb, fonts, &VALUE, &kind, x, baseline, MUTED);
                let x = x - text_width(fonts, &VALUE, &kind) - px(16.0);
                draw_text_right(fb, fonts, &LABEL_BOLD, &state.font_family, x, baseline, BLACK);
            },
            Control::Smaller | Control::Larger => {
                button(fb, r);
                let smaller = control == Control::Smaller;
                let enabled = if smaller {
                    state.font_size > state.min_font_size + f32::EPSILON
                } else {
                    state.font_size < state.max_font_size - f32::EPSILON
                };
                let (style, text) = if smaller { (&AA_SMALL, "A–") } else { (&AA_LARGE, "A+") };
                label(fb, fonts, style, text, r, Align::Center, if enabled { BLACK } else { GRAY10 });
            },
            Control::Weight(i) => {
                let active = i == state.weight;
                segment(fb, r, active);
                disk(fb, r.center(), px(6.0 + 2.6 * i as f32), ink(active), None);
            },
            Control::LineHeight(i) => {
                let active = LINE_HEIGHTS.iter().position(|(_, lh)| (lh - state.line_height).abs() < 0.05) == Some(i);
                segment(fb, r, active);
                // Lines of text, as far apart as the spacing they stand for.
                let gap = px(8.0 + 3.0 * i as f32);
                let c = r.center();
                let w = px(54.0);
                for k in -1..=1 {
                    hline(fb, c.x - w / 2, c.x + w / 2, c.y + k * gap - px(1.5), px(3.0), ink(active));
                }
            },
            Control::Margin(i) => {
                let active = MARGINS[i].1 == state.margin_width;
                segment(fb, r, active);
                // A page, its text as far in as the margin.
                let c = r.center();
                let (w, h) = (px(56.0), px(44.0));
                let page = rect![c.x - w / 2, c.y - h / 2, c.x + w / 2, c.y + h / 2];
                outline(fb, &page, px(6.0), px(3.0), ink(active));
                let inset = px(6.0 + 4.0 * i as f32);
                for k in -1..=1 {
                    hline(fb, page.min.x + inset, page.max.x - inset, c.y + k * px(10.0) - px(1.0), px(3.0), ink(active));
                }
            },
            Control::Align(i) => {
                let active = ALIGNS[i].1 == state.text_align;
                segment(fb, r, active);
                let style = if active { &SEG_BOLD } else { &SEG };
                let (name, align) = ALIGNS[i];
                let icon_w = px(40.0);
                let total = icon_w + px(16.0) + text_width(fonts, style, name);
                let x = r.center().x - total / 2;
                let cy = r.center().y;
                let lengths: [f32; 3] = if align == TextAlign::Justify { [40.0, 40.0, 40.0] } else { [40.0, 26.0, 34.0] };
                for (k, len) in lengths.iter().enumerate() {
                    hline(fb, x, x + px(*len), cy + (k as i32 - 1) * px(10.0) - px(1.0), px(3.0), ink(active));
                }
                let baseline = baseline_for(fonts, style, cy);
                draw_text(fb, fonts, style, name, x + icon_w + px(16.0), baseline, None, ink(active));
            },
            Control::Styles(i) => {
                let active = STYLES[i].1 == state.publisher_styles;
                segment(fb, r, active);
                label(fb, fonts, if active { &SEG_BOLD } else { &SEG }, STYLES[i].0, r, Align::Center, ink(active));
            },
            Control::ProgressLine(i) => {
                let active = PROGRESS_LINE[i].1 == state.progress_line;
                segment(fb, r, active);
                label(fb, fonts, if active { &SEG_BOLD } else { &SEG }, PROGRESS_LINE[i].0, r, Align::Center, ink(active));
            },
            Control::Theme(i) => {
                let active = THEMES[i].1 == state.theme;
                segment(fb, r, active);
                label(fb, fonts, if active { &SEG_BOLD } else { &SEG }, THEMES[i].0, r, Align::Center, ink(active));
            },
            Control::Dark(dark) => {
                let selected = dark == state.dark;
                // As the pages look: drawn inverted when the screen is.
                let (paper, text) = if dark != state.dark { (BLACK, WHITE) } else { (WHITE, BLACK) };
                let radius = px(30.0);
                if selected {
                    rounded(fb, r, radius, paper, Some((px(3.0), BLACK)));
                } else {
                    rounded(fb, r, radius, paper, Some((px(OUTLINE), GRAY09)));
                }
                let cy = r.center().y;
                let x = r.min.x + px(34.0);
                let baseline = baseline_for(fonts, &AA_LARGE, cy);
                let w = draw_text(fb, fonts, &AA_LARGE, "Aa", x, baseline, None, text);
                let baseline = baseline_for(fonts, &LABEL_BOLD, cy);
                draw_text(fb, fonts, &LABEL_BOLD, if dark { "Dark" } else { "Light" }, x + w + px(22.0), baseline, None, text);
                if selected {
                    draw_icon(fb, "check", px(44.0), pt!(r.max.x - px(48.0), cy), text);
                }
            },
            Control::Reset => label(fb, fonts, &VALUE, "Reset this book", r, Align::Left, MUTED),
            Control::SaveDefaults => label(fb, fonts, &LABEL_BOLD, "Save as default", r, Align::Right, BLACK),
            Control::BackToTabs => {
                let cy = header.center().y - px(8.0);
                draw_icon(fb, "chevron-left", px(44.0), pt!(r.min.x + px(30.0), cy), BLACK);
                let baseline = baseline_for(fonts, &SHEET_TAB_ACTIVE, cy);
                draw_text(fb, fonts, &SHEET_TAB_ACTIVE, "Typeface", r.min.x + px(66.0), baseline, None, BLACK);
            },
            Control::Family(i) => {
                let Some(list) = &self.fonts else { return };
                // The catalog's, not downloaded: in gray, with its size.
                if i >= list.families.len() {
                    let Some(pack) = list.offered.get(i - list.families.len()) else { return };
                    let x = r.min.x + px(24.0);
                    let width = Some(r.width() as i32 - px(96.0));
                    draw_text(fb, fonts, &LABEL, &pack.name, x, r.min.y + px(44.0), width, MUTED);
                    let size = ::ui::extras::size_label(pack.size);
                    draw_text(fb, fonts, &KIND, &format!("Download · {}", size), x, r.min.y + px(76.0), width, MUTED);
                    draw_icon(fb, "download", px(40.0), pt!(r.max.x - px(40.0), r.center().y), MUTED);
                    return;
                }
                let family = &list.families[i];
                let active = *family == state.font_family;
                if active {
                    rounded(fb, r, px(22.0), WHITE, Some((px(OUTLINE), BLACK)));
                }
                let x = r.min.x + px(24.0);
                let width = Some(r.width() as i32 - px(if active { 96.0 } else { 40.0 }));
                let style = if active { &LABEL_BOLD } else { &LABEL };
                draw_text(fb, fonts, style, family, x, r.min.y + px(44.0), width, ink(active));
                draw_text(fb, fonts, &KIND, Self::family_kind(family), x, r.min.y + px(76.0), width, MUTED);
                if active {
                    draw_icon(fb, "check", px(40.0), pt!(r.max.x - px(40.0), r.center().y), BLACK);
                }
            },
            Control::FontsPage(dir) => {
                let icon = if dir < 0 { "chevron-left" } else { "chevron-right" };
                draw_icon(fb, icon, px(44.0), pt!(r.center().x, header.center().y - px(8.0)), BLACK);
            },
            Control::Auto => {
                let on = self.auto == Some(true);
                let radius = r.height() as i32 / 2;
                if on {
                    rounded(fb, r, radius, BLACK, None);
                } else {
                    rounded(fb, r, radius, FILL, None);
                }
                label(fb, fonts, &PILL, if on { "Auto ON" } else { "Auto OFF" }, r, Align::Center, if on { WHITE } else { BLACK });
            },
            Control::EdgeSwipe => {
                let on = self.edge_swipe;
                rounded(fb, r, r.height() as i32 / 2, if on { BLACK } else { FILL }, None);
                label(fb, fonts, &PILL, if on { "Edge swipe ON" } else { "Edge swipe OFF" }, r, Align::Center, if on { WHITE } else { BLACK });
            },
            Control::Step(kind, dir) => {
                track(fb, r);
                let level = self.slider_value(kind);
                let enabled = if dir < 0 { level > 0 } else { level < LEVEL_MAX };
                draw_icon(fb, if dir < 0 { "minus" } else { "plus" }, px(40.0), r.center(), if enabled { BLACK } else { GRAY10 });
            },
            Control::MoreAction(i) => {
                let Some((name, icon, _)) = more_actions(state).into_iter().nth(i) else { return };
                button(fb, r);
                let c = r.center();
                draw_icon(fb, icon, px(48.0), pt!(c.x, c.y - px(22.0)), BLACK);
                let baseline = baseline_for(fonts, &KIND, c.y + px(36.0));
                draw_text_centered(fb, fonts, &KIND, name, c.x, baseline, BLACK);
            },
            Control::RefreshRate(i) => {
                let active = REFRESH_RATES[i].1 == state.refresh_rate;
                segment(fb, r, active);
                label(fb, fonts, if active { &SEG_BOLD } else { &SEG }, REFRESH_RATES[i].0, r, Align::Center, ink(active));
            },
            Control::Bilingual(i) | Control::Dither(i) => {
                let on = if matches!(control, Control::Bilingual(_)) { state.bilingual } else { state.dithered };
                let active = ON_OFF[i].1 == on;
                segment(fb, r, active);
                label(fb, fonts, if active { &SEG_BOLD } else { &SEG }, ON_OFF[i].0, r, Align::Center, ink(active));
            },
            Control::Slider(kind) => {
                let (x0, x1) = Self::track_span(r);
                let cy = r.center().y;
                let value = self.slider_value(kind);
                let kx = x0 + (x1 - x0) * value as i32 / LEVEL_MAX as i32;
                let t = px(8.0);
                rounded(fb, &rect![x0, cy - t / 2, x1, cy + t - t / 2], t / 2, LINE, None);
                rounded(fb, &rect![x0, cy - t / 2, kx.max(x0 + t), cy + t - t / 2], t / 2, BLACK, None);
                let active = self.active_slider.map(|(k, _)| k) == Some(kind);
                disk(fb, pt!(kx, cy), px(23.0), if active { BLACK } else { WHITE }, Some((px(3.0), BLACK)));
            },
        }
    }
}

impl View for ReadingSettings {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                if self.tab != Tab::Light || self.fonts.is_some() {
                    return self.rect.includes(position);
                }
                match status {
                    FingerStatus::Down => {
                        let hit = self.items(&mut context.fonts).into_iter().find_map(|i| match i {
                            Item::Control(Control::Slider(kind), r) if r.includes(position) => Some((kind, r)),
                            _ => None,
                        });
                        if let Some((kind, r)) = hit {
                            self.active_slider = Some((kind, self.slider_value(kind)));
                            self.drag(position.x, context);
                            rq.add(RenderData::no_wait(self.id, Self::slider_block(&r), UpdateMode::FastMono));
                        }
                        self.rect.includes(position)
                    },
                    FingerStatus::Motion => {
                        if let Some((kind, _)) = self.active_slider {
                            if self.drag(position.x, context) {
                                if let Some(r) = self.control_rect(Control::Slider(kind), &mut context.fonts) {
                                    // Waited for (`view::next_event`): not one draw per report, queued behind each other.
                                    rq.add(RenderData::new(self.id, Self::slider_block(&r), UpdateMode::FastMono));
                                }
                            }
                            true
                        } else {
                            self.rect.includes(position)
                        }
                    },
                    FingerStatus::Up => {
                        if let Some((kind, _)) = self.active_slider {
                            self.drag(position.x, context);
                            self.active_slider = None;
                            if let Some(r) = self.control_rect(Control::Slider(kind), &mut context.fonts) {
                                // The drag drew in A2 (black and white, fast): the strip is cleaned when the finger lifts.
                                rq.add(RenderData::new(self.id, Self::slider_block(&r), UpdateMode::Full));
                            }
                            // The Auto pill, when the drag turned it off.
                            self.redraw(rq);
                            true
                        } else {
                            self.rect.includes(position)
                        }
                    },
                }
            },
            Event::Gesture(GestureEvent::Tap(pt)) => {
                if self.rect.includes(pt) {
                    self.tap(pt, bus, rq, context);
                    true
                } else if pt.y >= self.reader.max.y - bar_height() {
                    // The toolbar opens, switches or closes the sheet itself.
                    false
                } else {
                    bus.push_back(Event::Reading(Action::Settings(None)));
                    true
                }
            },
            Event::Gesture(GestureEvent::Swipe { start, .. }) if self.rect.includes(start) => true,
            Event::Gesture(GestureEvent::HoldFingerShort(pt, ..)) |
            Event::Gesture(GestureEvent::HoldFingerLong(pt, ..)) if self.rect.includes(pt) => true,
            _ => false,
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        // A band of the toolbar's white, and on it a card with a shadow, as on paper.
        fb.draw_rectangle(&self.rect, WHITE);
        hline(fb, self.rect.min.x, self.rect.max.x, self.rect.min.y, px(2.0), LINE);
        let card = self.card();
        let radius = px(CARD_RADIUS);
        rounded(fb, &rect![card.min.x, card.min.y + px(12.0), card.max.x, card.max.y + px(12.0)], radius, GRAY13, None);
        rounded(fb, &card, radius, WHITE, Some((px(OUTLINE), GRAY06)));

        let title = match self.tab {
            Tab::Light => Some(("sun", "Screen Light")),
            Tab::More => Some(("more-h", "More")),
            _ => None,
        };
        if let Some((icon, name)) = title.filter(|_| self.fonts.is_none()) {
            let header = self.header();
            let cy = header.center().y - px(8.0);
            draw_icon(fb, icon, px(48.0), pt!(header.min.x + px(24.0), cy), BLACK);
            let baseline = baseline_for(fonts, &SHEET_TAB_ACTIVE, cy);
            draw_text(fb, fonts, &SHEET_TAB_ACTIVE, name, header.min.x + px(66.0), baseline, None, BLACK);
        }

        for item in self.items(fonts) {
            match item {
                Item::Text(style, text, r, align, color) => label(fb, fonts, style, &text, &r, align, color),
                Item::Track(r) => track(fb, &r),
                Item::Rule(r) => fb.draw_rectangle(&r, LINE),
                Item::Control(control, r) => self.render_control(fb, fonts, control, &r),
            }
        }
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        self.reader = rect;
        self.rect = Self::frame(rect, self.tab, self.has_warmth);
        if let Some(list) = self.fonts.as_mut() {
            list.page = 0;
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
    fn view_id(&self) -> Option<ViewId> { Some(ViewId::ReadingSettings) }
}

// ------------------------------------------------------------------ Tone

/// Maps the page's grays for a contrast theme and the contrast curve (`exponent`, `gray`). `None` when
/// nothing changes. (The text's weight is the glyphs', `LayoutConfig::embolden`.)
pub fn tone_curve(theme: ContrastTheme, exponent: f32, gray: f32) -> Option<Box<[u8; 256]>> {
    let curve = (exponent - 1.0).abs() > f32::EPSILON;
    if theme == ContrastTheme::Default && !curve {
        return None;
    }
    let g = gray / 255.0;
    let mut lut = Box::new([0u8; 256]);
    for (c, out) in lut.iter_mut().enumerate() {
        let mut v = c as f32 / 255.0;
        if curve && g > 0.0 && g < 1.0 {
            v = if v < g {
                g * (v / g).powf(exponent)
            } else if v > g {
                g + (1.0 - g) * ((v - g) / (1.0 - g)).powf(1.0 / exponent)
            } else {
                v
            };
        }
        v = match theme {
            ContrastTheme::Default => v,
            // Light grays turn white, dark grays black.
            ContrastTheme::High => ((v - 0.12) / 0.70).clamp(0.0, 1.0),
            // Black turns dark gray.
            ContrastTheme::Low => 0.30 + 0.70 * v,
        };
        *out = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    Some(lut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tone_is_identity() {
        assert!(tone_curve(ContrastTheme::Default, 1.0, 224.0).is_none());
    }

    #[test]
    fn low_contrast_lifts_black() {
        let lut = tone_curve(ContrastTheme::Low, 1.0, 224.0).unwrap();
        assert!(lut[0] > 60);
        assert_eq!(lut[255], 255);
    }

    #[test]
    fn progress_texts() {
        let p = Progress { current_page: 0, pages_count: 10, bytes_per_page: 1 };
        assert_eq!(p.texts_at(0), ("p. 1/10".to_string(), "0%".to_string()));
        assert_eq!(p.location_at(1.0), 9);
        // Positions: 2 500 a page, in a book of 10 000.
        let p = Progress { current_page: 5_000, pages_count: 10_000, bytes_per_page: 2_500 };
        assert_eq!(p.texts_at(5_000), ("p. 3/4".to_string(), "50%".to_string()));
    }
}
