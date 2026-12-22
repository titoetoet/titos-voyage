//! The Library screen (bottom bar mode `Mode::Library`), for every home layout: a
//! header with the way back and the search, the books added lately, the filters, then
//! the books as covers or as a list (`LibraryPanel` in `PanelStyle::Grid` or `List`).

use std::path::PathBuf;
use chrono::{Duration, Local};
use crate::color::{BLACK, WHITE, GRAY08, GRAY13};
use crate::context::Context;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::Rectangle;
use crate::gesture::GestureEvent;
use crate::metadata::{Info, SortMethod, SimpleStatus};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId};
use crate::view::ui::{self, Header, HeaderHit, HeaderItem, style, font, draw_icon, draw_text,
                      text_width, centered_baseline, rounded, wrap_text};
use super::widgets::{px, draw_cover, draw_cover_filled, draw_book_tile, wibu, draw_favorite_badge, draw_card, draw_heading, PanelStyle,
                     style_pill_rects, draw_style_pill, EMPTY, CARD_PAD, HEADING_HEIGHT};
use super::{Action, Mode, Tab};

const CHIP: Style = style(Family::SansSerif, Variant::REGULAR, 72);
const CHIP_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 72);
/// The chips when the counts are long: smaller.
const CHIP_SMALL: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const CHIP_SMALL_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 64);
const SORT: Style = style(Family::SansSerif, Variant::REGULAR, 72);
const RECENT_TITLE: Style = style(Family::Serif, Variant::BOLD, 80);
const RECENT_AUTHOR: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const PILL: Style = style(Family::SansSerif, Variant::REGULAR, 60);

/// Height of the Recently Added row.
pub const RECENT_HEIGHT: f32 = 330.0;
/// Height of the filter bar.
pub const FILTER_HEIGHT: f32 = 120.0;
/// Books added in the last this many days count as recently added.
const RECENT_DAYS: i64 = 30;
/// At most this many in the row.
const RECENT_MAX: usize = 3;
/// The Library screen only shows the row in a library with more books than this: in a
/// small one, every book is on the first page anyway.
pub const RECENT_MIN_LIBRARY: usize = 8;

/// The filters of the Library screen, with their labels.
pub const FILTERS: [(Tab, &str); 4] = [
    (Tab::All, "All"),
    (Tab::Reading, "Reading"),
    (Tab::Finished, "Finished"),
    (Tab::Favorites, "Favorites"),
];

/// How many books each filter keeps, in [`FILTERS`] order.
pub fn filter_counts(books: &[&Info]) -> [usize; 4] {
    FILTERS.map(|(tab, _)| books.iter().filter(|i| tab.keeps(i)).count())
}

/// The books added lately, newest first: the Recently Added row.
pub fn recently_added(books: &[&Info]) -> Vec<Info> {
    let since = Local::now().naive_local() - Duration::days(RECENT_DAYS);
    let mut recent: Vec<&Info> = books.iter().copied().filter(|i| i.added >= since).collect();
    recent.sort_by(|a, b| b.added.cmp(&a.added));
    recent.truncate(RECENT_MAX);
    recent.into_iter().cloned().collect()
}

/// Short name of a sort method, for the "Sort: …" button.
pub fn sort_label(method: SortMethod) -> &'static str {
    match method {
        SortMethod::Opened => "Recent",
        SortMethod::Added => "Added",
        SortMethod::Status => "Status",
        SortMethod::Progress => "Progress",
        SortMethod::Title => "Title",
        SortMethod::Year => "Year",
        SortMethod::Author => "Author",
        SortMethod::Series => "Series",
        SortMethod::Pages => "Pages",
        SortMethod::Size => "Size",
        SortMethod::Kind => "Kind",
        SortMethod::FileName => "File Name",
        SortMethod::FilePath => "File Path",
    }
}

// ------------------------------------------------------------------ Header

/// "← Library · 248 books", then the search and the library menu (import, trash…).
/// The lists opened from the dashboard have their own title ("Highlights"…); Insights
/// has neither a count nor the buttons.
pub struct LibraryHeader {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    title: &'static str,
    subtitle: Option<String>,
}

impl LibraryHeader {
    pub fn new(rect: Rectangle, title: &'static str, count: Option<usize>) -> LibraryHeader {
        LibraryHeader::with_subtitle(rect, title, count.map(books_label))
    }

    /// With its own words after the title ("3 collections").
    pub fn with_subtitle(rect: Rectangle, title: &'static str, subtitle: Option<String>) -> LibraryHeader {
        LibraryHeader { id: ID_FEEDER.next(), rect, children: Vec::new(), title, subtitle }
    }

    fn header(&self) -> Header<'_> {
        let header = Header::new(self.title).lead("arrow-left");
        match self.subtitle.as_ref() {
            Some(subtitle) => header.subtitle(subtitle)
                                    .item(HeaderItem::Icon("search"))
                                    .item(HeaderItem::Icon("more-v")),
            None => header,
        }
    }
}

fn books_label(count: usize) -> String {
    format!("{} book{}", count, if count == 1 { "" } else { "s" })
}

impl View for LibraryHeader {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                let header = self.header();
                match header.hit(&mut context.fonts, &self.rect, center) {
                    Some(HeaderHit::Lead) => bus.push_back(Event::Home(Action::Mode(Mode::Home))),
                    Some(HeaderHit::Item(0)) => bus.push_back(Event::Home(Action::Search)),
                    Some(hit @ HeaderHit::Item(1)) => {
                        let rect = header.hit_rect(&mut context.fonts, &self.rect, hit);
                        bus.push_back(Event::ToggleNear(ViewId::LibraryMenu, rect));
                    },
                    _ => (),
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.rect, WHITE);
        self.header().draw(fb, fonts, &self.rect);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Recently added

/// "✧ Recently Added (3)": the newest books. On a wide row, each with its title, its
/// author and a "New" pill; on a narrow one, the covers alone. In a card, the heading
/// opens the Library screen.
pub struct RecentRow {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    books: Vec<Info>,
    covers: Vec<Option<PathBuf>>,
    card: bool,
    /// Its heading's icon and title, what it says when empty, books per row.
    icon: &'static str,
    title: &'static str,
    empty: &'static str,
    per_row: usize,
    /// Inside a card shared with another component ([`super::cards::Frame`]).
    frameless: bool,
}

impl RecentRow {
    pub fn new(rect: Rectangle, books: Vec<Info>, covers: Vec<Option<PathBuf>>) -> RecentRow {
        RecentRow { id: ID_FEEDER.next(), rect, children: Vec::new(), books, covers, card: false,
                    icon: "sparkle", title: "Recently Added", empty: "Nothing added lately.",
                    per_row: RECENT_MAX, frameless: false }
    }

    /// The same row of other books: `per_row` covers under `icon` `title`, `empty` without.
    pub fn titled(mut self, icon: &'static str, title: &'static str, empty: &'static str, per_row: usize) -> RecentRow {
        self.icon = icon;
        self.title = title;
        self.empty = empty;
        self.per_row = per_row.max(1);
        self.books.truncate(self.per_row);
        self.covers.truncate(self.per_row);
        self
    }


    /// Laid out as in a card, inside a [`super::cards::Frame`]: no card of its own.
    pub fn frameless(mut self) -> RecentRow {
        self.card = true;
        self.frameless = true;
        self
    }

    /// In a card of its own, whose heading leads to the Library screen.
    pub fn card(mut self) -> RecentRow {
        self.card = true;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.books.is_empty()
    }

    fn margin(&self) -> i32 {
        if self.card { px(CARD_PAD) } else { px(40.0) }
    }

    fn heading_rect(&self) -> Rectangle {
        let m = self.margin();
        rect![self.rect.min.x + m, self.rect.min.y, self.rect.max.x - m, self.rect.min.y + px(HEADING_HEIGHT)]
    }

    fn item_rect(&self, index: usize) -> Rectangle {
        let m = self.margin();
        let top = self.heading_rect().max.y + if self.card { px(6.0) } else { 0 };
        let width = self.rect.width() as i32 - 2 * m;
        let w = width / self.per_row as i32;
        let x = self.rect.min.x + m + index as i32 * w;
        rect![x, top, x + w, self.rect.max.y - if self.card { m } else { px(30.0) }]
    }

    /// The cover in an item, and whether the title goes on its right.
    fn cover_rect(&self, item: &Rectangle) -> (Rectangle, bool) {
        let h = item.height() as i32;
        let w = h * 3 / 4;
        if item.width() as i32 >= w + px(240.0) {
            (rect![item.min.x, item.min.y, item.min.x + w, item.max.y], true)
        } else {
            // Covers alone, side by side, all of one size (2:3), each centered in its item.
            let gap = px(16.0);
            let w = (item.width() as i32 - gap).min(h * 2 / 3);
            let h = (w * 3 / 2).min(h);
            let x = item.min.x + (item.width() as i32 - w) / 2;
            let y = item.min.y + (item.height() as i32 - h) / 2;
            (rect![x, y, x + w, y + h], false)
        }
    }

    fn item_at(&self, pt: crate::geom::Point) -> Option<usize> {
        (0..self.books.len()).find(|&i| self.item_rect(i).includes(pt))
    }
}

impl View for RecentRow {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                match self.item_at(center) {
                    Some(i) => {
                        // Never opened: not the book kept laid out (`crate::prepared`), so
                        // its first chapter is laid out before the reader shows. Said first.
                        if self.books[i].reader.is_none() {
                            hub.send(Event::Notify("Opening…".to_string())).ok();
                        }
                        hub.send(Event::Open(Box::new(self.books[i].clone()))).ok();
                    },
                    None if self.card => bus.push_back(Event::Home(Action::Mode(Mode::Library))),
                    None => (),
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(i) = self.item_at(center) {
                    bus.push_back(Event::Home(Action::BookMenu(Box::new(self.books[i].clone()),
                                                               Rectangle::from_point(center))));
                }
                true
            },
            Event::RefreshBookPreview(ref path, ref preview) => {
                if let Some(i) = self.books.iter().position(|info| info.file.path == *path) {
                    self.covers[i] = preview.clone();
                    rq.add(RenderData::new(self.id, self.item_rect(i), UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        if self.card && !self.frameless {
            super::backdrop::fill(fb, &self.rect);
            draw_card(fb, &self.rect);
        } else {
            fb.draw_rectangle(&self.rect, WHITE);
        }
        let m = self.margin();
        draw_heading(fb, fonts, &self.heading_rect(), self.icon, self.title, Some(self.books.len()), self.card);

        if self.books.is_empty() {
            let area = rect![self.rect.min.x, self.heading_rect().max.y, self.rect.max.x, self.rect.max.y];
            let b = centered_baseline(fonts, &EMPTY, &area);
            ui::draw_text_centered(fb, fonts, &EMPTY, self.empty, area.center().x, b, BLACK);
            return;
        }

        for (i, info) in self.books.iter().enumerate() {
            let item = self.item_rect(i);
            let (cover, beside) = self.cover_rect(&item);
            if !beside {
                // As in the library card: the cover filling its frame (Wibu: its heart and
                // its progress on it).
                if wibu() {
                    draw_book_tile(fb, fonts, &cover, cover.height() as i32, self.covers[i].as_ref(), info, None);
                } else {
                    let frame = draw_cover_filled(fb, fonts, &cover, self.covers[i].as_ref(), info);
                    if info.favorite {
                        draw_favorite_badge(fb, &frame);
                    }
                }
                continue;
            }
            let frame = draw_cover(fb, fonts, &cover, self.covers[i].as_ref(), info);
            if info.favorite {
                draw_favorite_badge(fb, &frame);
            }
            let tx = cover.max.x + px(26.0);
            let tw = item.max.x - tx - px(24.0);
            let mut y = item.min.y;
            {
                let f = font(fonts, &RECENT_TITLE);
                let lh = f.line_height() as i32;
                for plan in wrap_text(f, &info.title(), tw, 2) {
                    y += lh;
                    f.render(fb, BLACK, &plan, pt!(tx, y));
                }
            }
            if !info.author.is_empty() {
                y += font(fonts, &RECENT_AUTHOR).line_height() as i32 + px(6.0);
                draw_text(fb, fonts, &RECENT_AUTHOR, &info.author, tx, y, Some(tw), BLACK);
            }
            // "New" (or how far it got, once opened) in a grey pill at the bottom.
            let label = match info.simple_status() {
                SimpleStatus::New => "New".to_string(),
                SimpleStatus::Finished => "Done".to_string(),
                SimpleStatus::Reading => match info.status() {
                    crate::metadata::Status::Reading(p) => format!("{}%", (100.0 * p).round() as i32),
                    _ => "Reading".to_string(),
                },
            };
            let lw = text_width(fonts, &PILL, &label);
            let ph = px(58.0);
            let pill = rect![tx, item.max.y - ph, tx + lw + px(44.0), item.max.y];
            rounded(fb, &pill, ph / 2, GRAY13, None);
            let pb = centered_baseline(fonts, &PILL, &pill);
            draw_text(fb, fonts, &PILL, &label, pill.min.x + px(22.0), pb, None, BLACK);
            // A thin separator between items.
            if i + 1 < self.books.len() {
                ui::vline(fb, item.max.x - px(12.0), item.min.y, item.max.y, px(1.5).max(1), GRAY13);
            }
        }
        if !self.card {
            ui::hline(fb, self.rect.min.x + m, self.rect.max.x - m, self.rect.max.y - 1, px(1.5).max(1), GRAY13);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

// ------------------------------------------------------------------ Filters

/// Filter chips with their counts on the left; on the right the sort ("Recent ▾") and
/// the grid and list buttons, as on Home.
pub struct FilterBar {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    tab: Tab,
    counts: [usize; 4],
    sort: &'static str,
    style: PanelStyle,
}

impl FilterBar {
    pub fn new(rect: Rectangle, tab: Tab, counts: [usize; 4], sort: &'static str, style: PanelStyle) -> FilterBar {
        FilterBar { id: ID_FEEDER.next(), rect, children: Vec::new(), tab, counts, sort, style }
    }

    pub fn update(&mut self, tab: Tab, counts: [usize; 4], sort: &'static str, rq: &mut RenderQueue) {
        if (tab, counts, sort) != (self.tab, self.counts, self.sort) {
            self.tab = tab;
            self.counts = counts;
            self.sort = sort;
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
        }
    }

    fn cy(&self) -> i32 {
        self.rect.center().y
    }

    /// A chip's label: its filter and how many books it keeps; squeezed (see
    /// [`FilterBar::squeeze`]), the count of the selected filter alone.
    fn chip_label(&self, i: usize, squeeze: u8) -> String {
        if squeeze >= 2 && FILTERS[i].0 != self.tab {
            FILTERS[i].1.to_string()
        } else {
            format!("{}  {}", FILTERS[i].1, self.counts[i])
        }
    }

    /// How much the bar is squeezed to fit its width (the Voyage's, upright): 0, as it is;
    /// 1, the sort an icon without its label; 2, also the counts of the filters not selected
    /// left out.
    fn squeeze(&self, fonts: &mut Fonts) -> u8 {
        for squeeze in 0..2 {
            let room = self.chips_room(fonts, squeeze);
            let texts: i32 = (0..FILTERS.len()).map(|i| text_width(fonts, &CHIP_SMALL_ACTIVE, &self.chip_label(i, squeeze))).sum();
            let n = FILTERS.len() as i32;
            if texts + px(12.0) * (n - 1) + px(24.0) * n <= room {
                return squeeze;
            }
        }
        2
    }

    /// The width of the chips, up to the sort.
    fn chips_room(&self, fonts: &mut Fonts, squeeze: u8) -> i32 {
        self.sort_rect_at(fonts, squeeze).min.x - px(10.0) - (self.rect.min.x + px(40.0))
    }

    /// The chips' style (regular, active), and their rectangles: up to the sort, their
    /// padding narrower, then their text smaller, when they wouldn't fit (then the bar
    /// squeezed).
    fn chips(&self, fonts: &mut Fonts) -> ((&'static Style, &'static Style), Vec<Rectangle>) {
        let h = px(80.0);
        let cy = self.cy();
        let x0 = self.rect.min.x + px(40.0);
        let squeeze = self.squeeze(fonts);
        let room = self.chips_room(fonts, squeeze);
        let gap = px(12.0);
        let n = FILTERS.len() as i32;
        let mut choice = None;
        for styles in [(&CHIP, &CHIP_ACTIVE), (&CHIP_SMALL, &CHIP_SMALL_ACTIVE)] {
            let texts: Vec<i32> = (0..FILTERS.len()).map(|i| text_width(fonts, styles.1, &self.chip_label(i, squeeze))).collect();
            let pad = (room - texts.iter().sum::<i32>() - gap * (n - 1)) / n;
            choice = Some((styles, texts, pad.clamp(px(24.0), px(60.0))));
            if pad >= px(24.0) {
                break;
            }
        }
        let (styles, texts, pad) = choice.unwrap();
        let mut x = x0;
        let rects = texts.iter().map(|tw| {
            let r = rect![x, cy - h / 2, x + tw + pad, cy + h / 2];
            x += tw + pad + gap;
            r
        }).collect();
        (styles, rects)
    }

    fn style_rects(&self) -> [Rectangle; 2] {
        style_pill_rects(self.rect.max.x - px(40.0), self.cy())
    }

    fn sort_rect(&self, fonts: &mut Fonts) -> Rectangle {
        let squeeze = self.squeeze(fonts);
        self.sort_rect_at(fonts, squeeze)
    }

    /// "Recent ▾", or, squeezed, an icon alone.
    fn sort_rect_at(&self, fonts: &mut Fonts, squeeze: u8) -> Rectangle {
        let w = if squeeze >= 1 { px(80.0) } else { text_width(fonts, &SORT, self.sort) + px(84.0) };
        let x1 = self.style_rects()[0].min.x - px(16.0);
        let h = px(80.0);
        let cy = self.cy();
        rect![x1 - w, cy - h / 2, x1, cy + h / 2]
    }
}

impl View for FilterBar {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                let fonts = &mut context.fonts;
                let [grid, list] = self.style_rects();
                if grid.includes(center) || list.includes(center) {
                    let style = if list.includes(center) { PanelStyle::List } else { PanelStyle::Grid };
                    if style != self.style {
                        self.style = style;
                        rq.add(RenderData::new(self.id, rect![grid.min, list.max], UpdateMode::Gui));
                        bus.push_back(Event::Home(Action::LibraryStyle(style)));
                    }
                } else if self.sort_rect(fonts).includes(center) {
                    bus.push_back(Event::ToggleNear(ViewId::SortMenu, self.sort_rect(fonts)));
                } else if let Some(i) = self.chips(fonts).1.iter().position(|r| r.includes(center)) {
                    bus.push_back(Event::Home(Action::Tab(FILTERS[i].0)));
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.rect, WHITE);
        let thin = px(1.5).max(1);
        let squeeze = self.squeeze(fonts);
        let ((regular, bold), rects) = self.chips(fonts);
        for (i, r) in rects.iter().enumerate() {
            let active = FILTERS[i].0 == self.tab;
            let (fill, border, color, style) = if active {
                (BLACK, None, WHITE, bold)
            } else {
                (WHITE, Some((thin, GRAY08)), BLACK, regular)
            };
            rounded(fb, r, r.height() as i32 / 2, fill, border);
            let label = self.chip_label(i, squeeze);
            let w = text_width(fonts, style, &label);
            let b = centered_baseline(fonts, style, r);
            draw_text(fb, fonts, style, &label, r.center().x - w / 2, b, None, color);
        }
        // "Recent ▾", or its icon.
        let sort = self.sort_rect(fonts);
        if squeeze >= 1 {
            draw_icon(fb, "arrow-up-down", px(52.0), sort.center(), BLACK);
        } else {
            let b = centered_baseline(fonts, &SORT, &sort);
            let w = draw_text(fb, fonts, &SORT, self.sort, sort.min.x + px(8.0), b, None, BLACK);
            draw_icon(fb, "chevron-down", px(40.0), pt!(sort.min.x + px(8.0) + w + px(28.0), sort.center().y), BLACK);
        }
        // Grid | list, the one shown black.
        draw_style_pill(fb, &self.style_rects(), self.style == PanelStyle::List);
        ui::hline(fb, self.rect.min.x + px(40.0), self.rect.max.x - px(40.0), self.rect.max.y - 1, thin, GRAY13);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}
