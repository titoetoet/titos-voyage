//! The "Feeds" tab of the home screen: RSS / Atom articles (see `crate::feeds`).
//!
//! Layout, top to bottom: a header (RSS icon, "Feeds", refresh, search and more buttons),
//! the tabs (Today, Unread, Saved, Categories), then a list of articles grouped by day:
//! unread dot, source, age, title, summary and a thumbnail on the right.

use std::path::PathBuf;
use chrono::{Datelike, Local, TimeZone, Utc};
use crate::color::{BLACK, WHITE, GRAY04, GRAY06, GRAY10, GRAY11, GRAY12, GRAY13};
use crate::context::Context;
use crate::feeds::{FeedStore, Item, relative_time};
use crate::font::{Family, Fonts, Style, Variant};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{Rectangle, BorderSpec, CycleDir, Dir, Point};
use crate::gesture::GestureEvent;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use super::Action;
use crate::view::ui::{px, style, font, draw_icon, draw_text, draw_text_right, text_width, centered_baseline, wrap_text, rounded, hline};
use crate::helpers::fold;
use super::widgets::{cover_pixmap, draw_pager, pager_dir, HEADING, HEADING_SUB, TAB, TAB_ACTIVE, EMPTY,
                     PAGER_HEIGHT};

const SOURCE: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const AGE: Style = style(Family::SansSerif, Variant::REGULAR, 58);
const TAG: Style = style(Family::SansSerif, Variant::REGULAR, 46);
const ITEM_TITLE: Style = style(Family::SansSerif, Variant::BOLD, 80);
const SUMMARY: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const DAY: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const CATEGORY: Style = style(Family::SansSerif, Variant::BOLD, 76);

// Heights, at 300 DPI.
const HEADER_HEIGHT: f32 = 150.0;
const TABS_HEIGHT: f32 = 118.0;
const DAY_HEIGHT: f32 = 84.0;
const ITEM_HEIGHT: f32 = 236.0;
const CATEGORY_HEIGHT: f32 = 150.0;
const THUMB_WIDTH: f32 = crate::feeds::THUMB_WIDTH as f32;
const THUMB_HEIGHT: f32 = crate::feeds::THUMB_HEIGHT as f32;

#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeedTab {
    Today,
    Unread,
    Saved,
    Categories,
}

const TABS: [(FeedTab, &str); 4] = [
    (FeedTab::Today, "newspaper"),
    (FeedTab::Unread, ""),
    (FeedTab::Saved, "bookmark"),
    (FeedTab::Categories, "tag"),
];

/// Requests of the feeds panel, carried out by the home view.
#[derive(Debug, Clone)]
pub enum FeedsAction {
    Tab(FeedTab),
    Category(Option<String>),
    Open(String),
    /// From the reader, past the end of an article: open the one after it.
    Next(String),
    ItemMenu(String, Rectangle),
    Refresh,
    Search,
    More(Rectangle),
}

/// A line of the list.
#[derive(Debug, Clone)]
pub enum Row {
    Day(String),
    Item(ItemRow),
    Category { name: String, feeds: String, unread: usize, total: usize },
}

#[derive(Debug, Clone)]
pub struct ItemRow {
    pub id: String,
    pub source: String,
    pub age: String,
    pub title: String,
    pub summary: String,
    pub read: bool,
    pub saved: bool,
    pub thumb: Option<PathBuf>,
    pub text: TextTag,
}

/// What reading an item takes: its whole text is here (feed or downloaded), or it's a summary
/// whose article loads when opened.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum TextTag {
    Offline,
    Short,
    None,
}

impl Row {
    fn height(&self) -> i32 {
        match self {
            Row::Day(..) => px(DAY_HEIGHT),
            Row::Item(..) => px(ITEM_HEIGHT),
            Row::Category { .. } => px(CATEGORY_HEIGHT),
        }
    }
}

// ------------------------------------------------------------------ Building the rows

fn day_label(item: &Item) -> String {
    let date = item.published_local();
    let today = Local::now().date_naive();
    let label = if date.year() == today.year() {
        date.format("%A, %B %-d").to_string()
    } else {
        date.format("%A, %B %-d, %Y").to_string()
    };
    label.to_uppercase()
}

fn item_row(store: &FeedStore, item: &Item, now: i64) -> ItemRow {
    ItemRow {
        id: item.id.clone(),
        source: store.source(item).to_uppercase(),
        age: relative_time(item.published, now),
        title: item.title.clone(),
        summary: item.summary.clone(),
        read: item.read,
        saved: item.saved,
        thumb: item.image.as_ref().map(|_| item.thumb_path()),
        text: if item.has_full_text() {
            TextTag::Offline
        } else if item.link.starts_with("http") {
            TextTag::Short
        } else {
            TextTag::None
        },
    }
}

/// The rows of a tab, before pagination. `query` is already folded.
pub fn build_rows(store: &FeedStore, tab: FeedTab, category: Option<&str>, query: Option<&str>) -> Vec<Row> {
    let now = Utc::now().timestamp();
    if tab == FeedTab::Categories && category.is_none() && query.is_none() {
        return store.categories().into_iter().map(|name| {
            let urls: Vec<&str> = store.feeds.iter().filter(|f| f.category == name).map(|f| f.url.as_str()).collect();
            let feeds = store.feeds.iter().filter(|f| f.category == name)
                             .map(|f| f.title.as_str()).collect::<Vec<_>>().join(" · ");
            let items = store.items.iter().filter(|i| urls.contains(&i.feed.as_str()));
            let (unread, total) = items.fold((0, 0), |(u, t), i| (u + !i.read as usize, t + 1));
            Row::Category { name, feeds, unread, total }
        }).collect();
    }
    let mut items: Vec<&Item> = store.items.iter().filter(|item| {
        if let Some(query) = query {
            let source = store.source(item);
            return [item.title.as_str(), item.summary.as_str(), source.as_str()]
                .iter().any(|text| fold(text).contains(query));
        }
        match tab {
            FeedTab::Today => now - item.published < 24 * 3600,
            FeedTab::Unread => !item.read,
            FeedTab::Saved => item.saved,
            FeedTab::Categories => category.is_some_and(|c| store.feed(&item.feed).is_some_and(|f| f.category == c)),
        }
    }).collect();
    items.sort_by(|a, b| b.published.cmp(&a.published));
    let mut rows = Vec::new();
    let mut last_day = String::new();
    for item in items {
        let day = day_label(item);
        if day != last_day {
            rows.push(Row::Day(day.clone()));
            last_day = day;
        }
        rows.push(Row::Item(item_row(store, item, now)));
    }
    rows
}

/// Cuts `rows` in pages that fit in a panel of the given rectangle. A day heading never ends
/// a page, and is repeated at the top of the next page when its items continue there.
pub fn paginate(rect: &Rectangle, rows: Vec<Row>) -> Vec<Vec<Row>> {
    let available = FeedsPanel::list_rect(rect).height() as i32 - px(PAGER_HEIGHT);
    let mut pages: Vec<Vec<Row>> = Vec::new();
    let mut page: Vec<Row> = Vec::new();
    let mut used = 0;
    let mut day: Option<Row> = None;
    for row in rows {
        let h = row.height();
        if used + h > available && !page.is_empty() {
            let mut carried = None;
            if matches!(page.last(), Some(Row::Day(..))) {
                carried = page.pop();
            }
            pages.push(std::mem::take(&mut page));
            used = 0;
            if let Some(heading) = carried {
                used += heading.height();
                page.push(heading);
            } else if let (Row::Item(..), Some(heading)) = (&row, day.as_ref()) {
                used += heading.height();
                page.push(heading.clone());
            }
        }
        if let Row::Day(..) = row {
            day = Some(row.clone());
        }
        used += h;
        page.push(row);
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

// ------------------------------------------------------------------ Panel

pub struct FeedsPanel {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    tab: FeedTab,
    title: String,
    subtitle: String,
    unread: usize,
    rows: Vec<Row>,
    page: usize,
    pages_count: usize,
    empty_message: String,
    /// The list shows a category's articles: the title goes back to the categories.
    in_category: bool,
}

impl FeedsPanel {
    pub fn new(rect: Rectangle, tab: FeedTab) -> FeedsPanel {
        FeedsPanel {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            tab,
            title: "Feeds".to_string(),
            subtitle: String::new(),
            unread: 0,
            rows: Vec::new(),
            page: 0,
            pages_count: 0,
            empty_message: String::new(),
            in_category: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, tab: FeedTab, title: String, subtitle: String, in_category: bool, unread: usize,
                  rows: Vec<Row>, page: usize, pages_count: usize, empty_message: String, rq: &mut RenderQueue) {
        self.tab = tab;
        self.title = title;
        self.subtitle = subtitle;
        self.in_category = in_category;
        self.unread = unread;
        self.rows = rows;
        self.page = page;
        self.pages_count = pages_count;
        self.empty_message = empty_message;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Partial));
    }

    /// Only the header's subtitle changed ("Updating…" → "Updated 10:24").
    pub fn set_subtitle(&mut self, subtitle: String, rq: &mut RenderQueue) {
        if self.subtitle != subtitle {
            self.subtitle = subtitle;
            rq.add(RenderData::new(self.id, self.header_rect(), UpdateMode::Gui));
        }
    }

    /// Redraws the thumbnails (new ones were downloaded).
    pub fn refresh_thumbs(&self, rq: &mut RenderQueue) {
        for (index, row) in self.rows.iter().enumerate() {
            if let Row::Item(ItemRow { thumb: Some(..), .. }) = row {
                rq.add(RenderData::new(self.id, self.thumb_rect(index), UpdateMode::Gui));
            }
        }
    }

    fn margin(&self) -> i32 {
        px(44.0)
    }

    fn header_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(HEADER_HEIGHT)]
    }

    fn tabs_rect(&self) -> Rectangle {
        let top = self.header_rect().max.y;
        rect![self.rect.min.x, top, self.rect.max.x, top + px(TABS_HEIGHT)]
    }

    pub fn list_rect(rect: &Rectangle) -> Rectangle {
        let top = rect.min.y + px(HEADER_HEIGHT) + px(TABS_HEIGHT);
        rect![rect.min.x, top, rect.max.x, rect.max.y]
    }

    fn indicator_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.max.y - px(PAGER_HEIGHT), self.rect.max.x, self.rect.max.y]
    }

    /// Refresh, search and more buttons, right to left.
    fn header_buttons(&self) -> [Rectangle; 3] {
        let header = self.header_rect();
        let size = px(110.0);
        let cy = header.center().y;
        let right = header.max.x - self.margin() + px(22.0);
        let button = |i: i32| rect![right - (3 - i) * size, cy - size / 2, right - (2 - i) * size, cy + size / 2];
        [button(0), button(1), button(2)]
    }

    fn tab_label(&self, tab: FeedTab) -> String {
        match tab {
            FeedTab::Today => "Today".to_string(),
            FeedTab::Unread => format!("Unread ({})", self.unread),
            FeedTab::Saved => "Saved".to_string(),
            FeedTab::Categories => "Categories".to_string(),
        }
    }

    /// The tabs share the width, each one centered in its quarter.
    fn tab_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        let bar = self.tabs_rect();
        let margin = self.margin();
        let width = bar.width() as i32 - 2 * margin;
        let h = px(72.0);
        let cy = bar.center().y;
        let icon = px(46.0);
        let gap = px(16.0);
        let pad = px(30.0);
        let labels: Vec<i32> = TABS.iter().map(|(tab, _)| text_width(fonts, &TAB_ACTIVE, &self.tab_label(*tab))).collect();
        let contents: Vec<i32> = labels.iter().map(|w| w + icon + gap + 2 * pad).collect();
        let free = (width - contents.iter().sum::<i32>()).max(0) / (TABS.len() as i32 - 1);
        let mut x = bar.min.x + margin;
        contents.iter().map(|w| {
            let r = rect![x, cy - h / 2, x + w, cy + h / 2];
            x += w + free;
            r
        }).collect()
    }

    fn row_rects(&self) -> Vec<Rectangle> {
        let list = Self::list_rect(&self.rect);
        let mut y = list.min.y;
        self.rows.iter().map(|row| {
            let h = row.height();
            let r = rect![list.min.x, y, list.max.x, y + h];
            y += h;
            r
        }).collect()
    }

    fn thumb_rect(&self, index: usize) -> Rectangle {
        let row = self.row_rects()[index];
        let (w, h) = (px(THUMB_WIDTH), px(THUMB_HEIGHT));
        let right = row.max.x - self.margin();
        let top = row.min.y + (row.height() as i32 - h) / 2;
        rect![right - w, top, right, top + h]
    }

    fn row_at(&self, pt: Point) -> Option<usize> {
        self.row_rects().iter().position(|r| r.includes(pt))
    }
}

impl View for FeedsPanel {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                let push = |bus: &mut Bus, action| bus.push_back(Event::Home(Action::Feeds(action)));
                if self.header_rect().includes(center) {
                    let buttons = self.header_buttons();
                    if buttons[0].includes(center) {
                        push(bus, FeedsAction::Refresh);
                    } else if buttons[1].includes(center) {
                        push(bus, FeedsAction::Search);
                    } else if buttons[2].includes(center) {
                        push(bus, FeedsAction::More(buttons[2]));
                    } else if self.in_category && center.x < buttons[0].min.x {
                        push(bus, FeedsAction::Category(None));
                    }
                    return true;
                }
                if self.tabs_rect().includes(center) {
                    let rects = self.tab_rects(&mut context.fonts);
                    // The nearest tab: the gaps between them count too.
                    let index = rects.iter().enumerate()
                                     .min_by_key(|(_, r)| (r.center().x - center.x).abs())
                                     .map(|(i, _)| i);
                    if let Some(i) = index {
                        push(bus, FeedsAction::Tab(TABS[i].0));
                    }
                    return true;
                }
                if let Some(index) = self.row_at(center) {
                    match self.rows[index] {
                        Row::Item(ref item) => push(bus, FeedsAction::Open(item.id.clone())),
                        Row::Category { ref name, .. } => push(bus, FeedsAction::Category(Some(name.clone()))),
                        Row::Day(..) => (),
                    }
                } else if let Some(dir) = pager_dir(&self.indicator_rect(), center).filter(|_| self.pages_count > 1) {
                    bus.push_back(Event::Page(dir));
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(index) = self.row_at(center) {
                    if let Row::Item(ref item) = self.rows[index] {
                        bus.push_back(Event::Home(Action::Feeds(FeedsAction::ItemMenu(item.id.clone(),
                                                                                       Rectangle::from_point(center)))));
                    }
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.rect.includes(start) => {
                match dir {
                    Dir::West | Dir::North => bus.push_back(Event::Page(CycleDir::Next)),
                    // Pulling the first page down looks for new articles.
                    Dir::South if self.page == 0 && !self.in_category && self.tab != FeedTab::Categories => {
                        bus.push_back(Event::Home(Action::Feeds(FeedsAction::Refresh)));
                    },
                    Dir::East | Dir::South => bus.push_back(Event::Page(CycleDir::Previous)),
                }
                true
            },
            _ => false,
        }
    }

    // A thumbnail only refreshes its own row; anything else redraws the whole panel.
    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        let mut area = match rect.intersection(&self.rect) {
            Some(area) => area,
            None => return self.rect,
        };
        let mut parts = vec![self.header_rect(), self.tabs_rect(), self.indicator_rect()];
        parts.extend(self.row_rects());
        for part in &parts {
            if area.overlaps(part) {
                area.absorb(part);
            }
        }
        area
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let area = self.render_rect(&rect);
        fb.draw_rectangle(&area, WHITE);

        if area.overlaps(&self.header_rect()) {
            self.render_header(fb, fonts);
        }
        if area.overlaps(&self.tabs_rect()) {
            self.render_tabs(fb, fonts);
        }

        let list = Self::list_rect(&self.rect);
        if self.rows.is_empty() {
            let max = self.rect.width() as i32 - 2 * self.margin();
            let f = font(fonts, &EMPTY);
            let line_height = f.line_height();
            let mut y = list.min.y + px(150.0);
            for plan in wrap_text(f, &self.empty_message, max, 3) {
                f.render(fb, GRAY06, &plan, pt!(self.rect.center().x - plan.width / 2, y));
                y += line_height;
            }
            return;
        }

        for (index, row_rect) in self.row_rects().iter().enumerate() {
            if !area.overlaps(row_rect) {
                continue;
            }
            match self.rows[index] {
                Row::Day(ref label) => self.render_day(fb, fonts, row_rect, label),
                Row::Item(ref item) => self.render_item(fb, fonts, index, row_rect, item),
                Row::Category { ref name, ref feeds, unread, total } =>
                    self.render_category(fb, fonts, row_rect, name, feeds, unread, total),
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

impl FeedsPanel {
    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let header = self.header_rect();
        let margin = self.margin();
        let buttons = self.header_buttons();
        let baseline = centered_baseline(fonts, &HEADING, &header);
        let mut x = header.min.x + margin;
        if self.in_category {
            // "‹ Tech": back to the categories.
            let w = draw_text(fb, fonts, &HEADING, "‹", x, baseline, None, BLACK);
            x += w + px(24.0);
        } else {
            let icon = px(84.0);
            draw_icon(fb, "rss-bold", icon, pt!(x + icon / 2, header.center().y), BLACK);
            x += icon + px(34.0);
        }
        let max = buttons[0].min.x - x - px(20.0);
        let w = draw_text(fb, fonts, &HEADING, &self.title, x, baseline, Some(max), BLACK);
        if !self.subtitle.is_empty() {
            let sx = x + w + px(24.0);
            let max = buttons[0].min.x - sx - px(20.0);
            if max > px(80.0) {
                draw_text(fb, fonts, &HEADING_SUB, &self.subtitle, sx, baseline, Some(max), GRAY06);
            }
        }
        let icon = px(64.0);
        for (button, name) in buttons.iter().zip(["refresh", "search", "more-v"]) {
            draw_icon(fb, name, icon, button.center(), BLACK);
        }
        let line = px(2.0).max(1);
        hline(fb, header.min.x + margin, header.max.x - margin, header.max.y - line, line, GRAY10);
    }

    fn render_tabs(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let bar = self.tabs_rect();
        let rects = self.tab_rects(fonts);
        let icon = px(46.0);
        let gap = px(16.0);
        for (i, (tab, icon_name)) in TABS.iter().enumerate() {
            let r = rects[i];
            let active = *tab == self.tab;
            if active {
                rounded(fb, &r, px(14.0), GRAY13, None);
            }
            let label = self.tab_label(*tab);
            let style = if active { &TAB_ACTIVE } else { &TAB };
            let w = text_width(fonts, style, &label);
            let content = icon + gap + w;
            let x = r.center().x - content / 2;
            let cy = r.center().y;
            if icon_name.is_empty() {
                // Unread: a dot.
                fb.draw_disk(pt!(x + icon / 2, cy), px(11.0), BLACK);
            } else {
                draw_icon(fb, icon_name, icon, pt!(x + icon / 2, cy), BLACK);
            }
            let baseline = centered_baseline(fonts, style, &r);
            draw_text(fb, fonts, style, &label, x + icon + gap, baseline, None, if active { BLACK } else { GRAY04 });
        }
        let line = px(2.0).max(1);
        let margin = self.margin();
        hline(fb, bar.min.x + margin, bar.max.x - margin, bar.max.y - line, line, BLACK);
    }

    fn render_day(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: &Rectangle, label: &str) {
        let baseline = row.max.y - px(26.0);
        draw_text(fb, fonts, &DAY, label, row.min.x + self.margin(), baseline, None, BLACK);
    }

    fn render_item(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize, row: &Rectangle, item: &ItemRow) {
        let margin = self.margin();
        let line = px(1.5).max(1);
        let thumb = self.thumb_rect(index);
        let text_x = row.min.x + margin + px(52.0);
        let text_right = if item.thumb.is_some() { thumb.min.x - px(36.0) } else { row.max.x - margin };
        let width = text_right - text_x;

        // Source and age.
        let top = row.min.y + px(24.0);
        let cap = font(fonts, &SOURCE).x_heights.1 as i32;
        let baseline = top + cap + px(4.0);
        let dot = pt!(row.min.x + margin + px(12.0), baseline - cap / 2);
        if item.read {
            let r = px(11.0);
            rounded(fb, &rect![dot.x - r, dot.y - r, dot.x + r, dot.y + r], r, WHITE, Some((px(2.5).max(1), BLACK)));
        } else {
            fb.draw_disk(dot, px(12.0), BLACK);
        }
        let age_w = draw_text_right(fb, fonts, &AGE, &item.age, text_right, baseline, GRAY04);
        let mut source_max = width - age_w - px(30.0);
        if item.saved {
            let icon = px(38.0);
            draw_icon(fb, "bookmark", icon, pt!(text_right - age_w - px(18.0) - icon / 2, baseline - cap / 2), BLACK);
            source_max -= icon + px(18.0);
        }
        // The tag after the source: Offline (gray, filled) or Short (outlined).
        let tag = match item.text {
            TextTag::Offline => Some("Offline"),
            TextTag::Short => Some("Short"),
            TextTag::None => None,
        };
        let tag_w = tag.map_or(0, |t| text_width(fonts, &TAG, t) + px(32.0));
        let source_max = if tag_w > 0 { source_max - tag_w - px(20.0) } else { source_max };
        let source_w = draw_text(fb, fonts, &SOURCE, &item.source, text_x, baseline, Some(source_max.max(px(40.0))), BLACK);
        if let Some(t) = tag {
            let x = text_x + source_w + px(20.0);
            let h = px(46.0);
            let mid = baseline - cap / 2;
            let pill = rect![x, mid - h / 2, x + tag_w, mid + h / 2];
            let (fill, border, color) = if item.text == TextTag::Offline {
                (GRAY12, None, BLACK)
            } else {
                (WHITE, Some((px(2.0).max(1), GRAY06)), GRAY04)
            };
            rounded(fb, &pill, h / 2, fill, border);
            let tag_cap = font(fonts, &TAG).x_heights.1 as i32;
            draw_text(fb, fonts, &TAG, t, x + px(16.0), mid + tag_cap / 2, None, color);
        }

        // Title (two lines at most), then the summary in what's left of three lines.
        let mut y = baseline + px(62.0);
        let title_lines = {
            let f = font(fonts, &ITEM_TITLE);
            let line_height = f.line_height();
            let plans = wrap_text(f, &item.title, width, 2);
            let n = plans.len();
            for (i, plan) in plans.into_iter().enumerate() {
                f.render(fb, BLACK, &plan, pt!(text_x, y));
                if i + 1 < n {
                    y += line_height;
                }
            }
            n
        };
        if !item.summary.is_empty() {
            y += px(52.0);
            let f = font(fonts, &SUMMARY);
            let line_height = f.line_height();
            let max_lines = if title_lines > 1 { 1 } else { 2 };
            for plan in wrap_text(f, &item.summary, width, max_lines) {
                f.render(fb, GRAY04, &plan, pt!(text_x, y));
                y += line_height;
            }
        }

        if item.thumb.is_some() {
            self.render_thumb(fb, &thumb, item.thumb.as_ref());
        }
        hline(fb, row.min.x + margin, row.max.x - margin, row.max.y - line, line, GRAY11);
    }

    fn render_thumb(&self, fb: &mut dyn Framebuffer, rect: &Rectangle, path: Option<&PathBuf>) {
        let border = px(1.5).max(1);
        match path.and_then(|path| cover_pixmap(path, rect)) {
            Some(pixmap) => {
                let pt = rect.min + pt!((rect.width() as i32 - pixmap.width as i32) / 2,
                                        (rect.height() as i32 - pixmap.height as i32) / 2);
                fb.draw_pixmap(&pixmap, pt);
                if fb.inverted() {
                    fb.invert_region(&(pixmap.rect() + pt));
                }
                fb.draw_rectangle_outline(&(pixmap.rect() + pt), &BorderSpec { thickness: border as u16, color: GRAY10 });
            },
            None => {
                // Not downloaded yet.
                rounded(fb, rect, px(12.0), GRAY13, Some((border, GRAY12)));
                draw_icon(fb, "rss", px(56.0), rect.center(), GRAY10);
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_category(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: &Rectangle,
                       name: &str, feeds: &str, unread: usize, total: usize) {
        let margin = self.margin();
        let line = px(1.5).max(1);
        let icon = px(56.0);
        let cy = row.center().y;
        draw_icon(fb, "tag", icon, pt!(row.min.x + margin + icon / 2, cy), BLACK);
        let x = row.min.x + margin + icon + px(36.0);
        let counts = if unread > 0 { format!("{} unread · {}", unread, total) } else { format!("{}", total) };
        let counts_w = draw_text_right(fb, fonts, &AGE, &counts, row.max.x - margin, cy + px(12.0), GRAY04);
        let max = row.max.x - margin - counts_w - px(40.0) - x;
        draw_text(fb, fonts, &CATEGORY, name, x, cy - px(8.0), Some(max), BLACK);
        draw_text(fb, fonts, &SUMMARY, feeds, x, cy + px(52.0), Some(max), GRAY06);
        hline(fb, row.min.x + margin, row.max.x - margin, row.max.y - line, line, GRAY11);
    }
}

/// Local time of the last update, for the header: "Updated 10:24".
pub fn updated_label(time: i64, format: &str) -> String {
    Local.timestamp_opt(time, 0).single()
         .map(|d| format!("Updated {}", d.format(format)))
         .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn folding() {
        assert_eq!(fold("Đà Nẵng mưa LỚN"), "da nang mua lon");
        assert!(fold("Tin mới nhất - VnExpress").contains(&fold("moi nhat")));
    }
}
