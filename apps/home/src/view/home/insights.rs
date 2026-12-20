//! "Insights": reading statistics, a screen of its own opened from the Insights card of
//! the home screen. Everything comes from `reading_stats` (kept on the device) and the
//! library (highlights, finished books, genres).
//!
//! Three views, for a week, month or year (the current one, or one before it with ‹ ›):
//! an overview (time, pages, streak, daily goal, a bar chart and the books finished this
//! year), the books read with their pace and the genres, and the reading sessions with
//! the activity of the last months (in the overview instead when the panel is tall
//! enough). Swipes left and right and the page buttons go from one view to the next,
//! swipes up and down (and the arrows beside "1–8 of 95") through the books or sessions.

use std::collections::BTreeMap;
use std::sync::Mutex;
use chrono::{Local, NaiveDate, NaiveDateTime, Datelike, Duration};
use lazy_static::lazy_static;
use crate::color::{Color, BLACK, WHITE, GRAY03, GRAY04, GRAY05, GRAY06, GRAY08, GRAY10, GRAY11, GRAY12, GRAY13, GRAY14};
use crate::context::Context;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{Rectangle, Dir, CycleDir};
use crate::gesture::GestureEvent;
use crate::metadata::{Info, Status};
use crate::reading_stats::{self, Stats, DAILY_GOALS, YEARLY_GOALS};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use crate::view::ui::{style, font, px, draw_text, draw_text_right, draw_text_centered, text_width,
                      centered_baseline, rounded, hline, draw_icon, Header, HeaderHit, HEADER_HEIGHT};
use super::widgets::{HEADING, EMPTY, tab_rects, draw_tabs, draw_card};
use super::{Action, Mode};

// The sizes of the other screens: tabs as the library's filters, titles as the cards' rows.
const VIEW_TAB: Style = style(Family::SansSerif, Variant::REGULAR, 70);
const VIEW_TAB_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 70);
const RANGE: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const KPI_VALUE: Style = style(Family::SansSerif, Variant::BOLD, 124);
const KPI_LABEL: Style = style(Family::SansSerif, Variant::BOLD, 66);
const SECTION: Style = style(Family::SansSerif, Variant::BOLD, 70);
const VALUE: Style = style(Family::SansSerif, Variant::BOLD, 70);
const SMALL: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const SMALL_BOLD: Style = style(Family::SansSerif, Variant::BOLD, 60);
// The Reading Activity card's little chart.
const AXIS: Style = style(Family::SansSerif, Variant::REGULAR, 56);
const AXIS_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 56);
// The values over the bars of the Insights card's narrow chart.
const TINY: Style = style(Family::SansSerif, Variant::REGULAR, 42);
const TINY_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 42);
// Insights' own.
const CHART_AXIS: Style = style(Family::SansSerif, Variant::REGULAR, 64);
const CHART_AXIS_ACTIVE: Style = style(Family::SansSerif, Variant::BOLD, 64);
const ROW_TITLE: Style = style(Family::SansSerif, Variant::BOLD, 68);
const ROW_META: Style = style(Family::SansSerif, Variant::REGULAR, 60);
/// Inside margin of the cards.
const PAD: f32 = 34.0;
/// The big numbers: value, icon and label, the line below.
const KPI_BLOCK: f32 = 200.0;
const KPIS_HEIGHT: f32 = KPI_BLOCK + 2.0 * PAD;
/// Today's goal, under the big numbers in the same card.
const GOAL_ROW: f32 = 128.0;
const YEAR_CARD: f32 = 300.0;
const GAP: f32 = 28.0;
const CHART_MAX: f32 = 560.0;
const ACTIVITY_HEIGHT: f32 = 356.0;
const BOOK_ROW: f32 = 128.0;
const GENRE_ROW: f32 = 74.0;
const SESSION_ROW: f32 = 126.0;

/// The period's arrows and its name, in the views' tabs.
struct PeriodNav {
    previous: Rectangle,
    next: Rectangle,
    label: String,
    label_x: i32,
}

/// The rectangles of the overview, the same in `render` and in `handle_event`.
struct OverviewRows {
    /// The card of the big numbers and today's goal.
    summary: Rectangle,
    /// Today's goal, in it: a tap changes the goal.
    goal: Rectangle,
    chart: Rectangle,
    activity: Option<Rectangle>,
    /// Books finished this year: a tap changes the goal.
    year: Rectangle,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Period {
    Week,
    Month,
    Year,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Page {
    Overview,
    Books,
    Sessions,
}

pub const PERIODS: [(Period, &str); 3] = [(Period::Week, "Week"), (Period::Month, "Month"), (Period::Year, "Year")];
const PAGES: [(Page, &str); 3] = [(Page::Overview, "Overview"), (Page::Books, "Books"), (Page::Sessions, "Sessions")];

/// What Insights shows, kept while Titos runs: the panel is made again whenever Home is
/// rebuilt (a book opened from the Books view, back to Home).
#[derive(Copy, Clone)]
struct State {
    /// The same wherever it's chosen (Insights, the Insights card).
    period: Period,
    page: Page,
    /// A day of the period shown, when it's an earlier one (‹ ›): none for the current one.
    anchor: Option<NaiveDate>,
    /// The page of the list of books or sessions.
    list_page: usize,
}

lazy_static! {
    static ref STATE: Mutex<State> = Mutex::new(State { period: Period::Week, page: Page::Overview,
                                                         anchor: None, list_page: 0 });
}

/// The period last chosen.
pub fn current_period() -> Period {
    STATE.lock().unwrap().period
}

pub fn set_current_period(period: Period) {
    STATE.lock().unwrap().period = period;
}

fn period_labels() -> [&'static str; 3] {
    PERIODS.map(|p| p.1)
}

/// One of the big numbers.
struct Kpi {
    value: String,
    /// After the value, in grey ("+12%").
    change: String,
    icon: &'static str,
    label: &'static str,
    sub: String,
}

impl Kpi {
    fn new(value: String, icon: &'static str, label: &'static str, sub: String) -> Kpi {
        Kpi { value, change: String::new(), icon, label, sub }
    }
}

/// Time read in a period, per book.
struct BookTime {
    path: String,
    seconds: f64,
    pages: u32,
}

pub struct InsightsPanel {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    stats: Stats,
    books: Vec<Info>,
    today: NaiveDate,
    period: Period,
    page: Page,
    /// A day of the period shown: today, or one of an earlier period.
    anchor: NaiveDate,
    /// The page of the list of books (Books) or of sessions (Sessions).
    list_page: usize,
    /// "Insights" on the left of the period tabs, in the side navigation's panel.
    titled: bool,
    /// The Library screen's: the screen header ("← Reading Insights") with the period tabs.
    screen: bool,
}

impl InsightsPanel {
    pub fn new(rect: Rectangle, books: Vec<Info>) -> InsightsPanel {
        let state = *STATE.lock().unwrap();
        let today = Local::now().date_naive();
        InsightsPanel {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            stats: reading_stats::load(),
            books,
            today,
            period: state.period,
            page: state.page,
            anchor: state.anchor.filter(|d| *d < today).unwrap_or(today),
            list_page: state.list_page,
            titled: true,
            screen: false,
        }
    }

    /// A screen of its own: the back arrow and "Reading Insights" in a screen header,
    /// the period tabs on its right.
    pub fn screen(mut self) -> InsightsPanel {
        self.titled = false;
        self.screen = true;
        self
    }

    fn header(&self) -> Header<'static> {
        Header::new("Reading Insights").lead("arrow-left")
    }

    fn set(&mut self, period: Period, page: Page, rq: &mut RenderQueue) {
        if (period, page) == (self.period, self.page) {
            return;
        }
        self.period = period;
        self.page = page;
        self.list_page = 0;
        if self.is_current() {
            self.anchor = self.today;
        }
        self.save_state();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn save_state(&self) {
        *STATE.lock().unwrap() = State {
            period: self.period,
            page: self.page,
            anchor: (self.anchor < self.today).then_some(self.anchor),
            list_page: self.list_page,
        };
    }

    /// The period before or after the one shown (‹ ›), up to the current one.
    fn step_period(&mut self, dir: CycleDir, rq: &mut RenderQueue) {
        let (first, last) = self.range();
        let anchor = match dir {
            CycleDir::Previous if self.has_previous() => first - Duration::days(1),
            CycleDir::Next if last < self.today => (last + Duration::days(1)).min(self.today),
            _ => return,
        };
        self.anchor = anchor;
        if self.is_current() {
            self.anchor = self.today;
        }
        self.list_page = 0;
        self.save_state();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    /// Something was read before the period shown.
    fn has_previous(&self) -> bool {
        let first = reading_stats::day_key(self.range().0);
        self.stats.days.keys().next().is_some_and(|d| *d < first) ||
            self.stats.sessions.first().is_some_and(|s| s.day() < first.as_str())
    }

    /// The current period is shown, not an earlier one.
    fn is_current(&self) -> bool {
        self.range().1 >= self.today
    }

    /// The next or previous page of the list of books or sessions (swipes up and down,
    /// the arrows beside "1–8 of 95").
    fn step_list(&mut self, dir: CycleDir, pages: usize, rq: &mut RenderQueue) {
        let page = match dir {
            CycleDir::Next if self.list_page + 1 < pages => self.list_page + 1,
            CycleDir::Previous if self.list_page > 0 => self.list_page - 1,
            _ => return,
        };
        self.list_page = page;
        self.save_state();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    /// The next or previous view (page buttons, swipes).
    pub fn cycle(&mut self, dir: CycleDir, rq: &mut RenderQueue) {
        let index = PAGES.iter().position(|(p, _)| *p == self.page).unwrap_or(0);
        let index = match dir {
            CycleDir::Next => (index + 1) % PAGES.len(),
            CycleDir::Previous => (index + PAGES.len() - 1) % PAGES.len(),
        };
        self.set(self.period, PAGES[index].0, rq);
    }

    // ------------------------------------------------------------ Geometry

    fn margin(&self) -> i32 {
        px(40.0)
    }

    fn heading_rect(&self) -> Rectangle {
        let h = if self.screen { px(HEADER_HEIGHT) } else { px(110.0) };
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + h]
    }

    fn period_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        let heading = self.heading_rect();
        let cy = if self.screen { heading.center().y } else { heading.center().y + px(6.0) };
        tab_rects(fonts, &period_labels(), heading.max.x - self.margin() + px(20.0), cy, true)
    }

    fn page_tabs_rect(&self) -> Rectangle {
        let top = self.heading_rect().max.y;
        rect![self.rect.min.x, top, self.rect.max.x, top + px(96.0)]
    }

    fn page_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        let bar = self.page_tabs_rect();
        let mut x = bar.min.x + self.margin();
        PAGES.iter().map(|(_, label)| {
            let w = text_width(fonts, &VIEW_TAB_ACTIVE, label);
            let r = rect![x - px(10.0), bar.min.y, x + w + px(10.0), bar.max.y];
            x += w + px(56.0);
            r
        }).collect()
    }

    fn content_top(&self) -> i32 {
        self.page_tabs_rect().max.y + px(GAP)
    }

    fn bottom(&self) -> i32 {
        self.rect.max.y - px(24.0)
    }

    /// The card of the big numbers (Books, Sessions).
    fn kpis_rect(&self) -> Rectangle {
        let top = self.content_top();
        rect![self.rect.min.x + self.margin(), top, self.rect.max.x - self.margin(), top + px(KPIS_HEIGHT)]
    }

    /// Overview: a card with the big numbers and today's goal, the chart in a card that
    /// takes the room left, the activity of the last months below it when there's room
    /// for both, and the books finished this year at the bottom.
    fn overview_rows(&self) -> OverviewRows {
        let (x0, x1) = (self.rect.min.x + self.margin(), self.rect.max.x - self.margin());
        let top = self.content_top();
        let summary = rect![x0, top, x1, top + px(KPIS_HEIGHT + GOAL_ROW)];
        let goal = rect![x0, summary.max.y - px(GOAL_ROW) - px(PAD) / 2, x1, summary.max.y];
        let bottom = self.bottom();
        let year = rect![x0, bottom - px(YEAR_CARD), x1, bottom];
        let top = summary.max.y + px(GAP);
        let room = year.min.y - px(GAP) - top;
        let activity_h = px(ACTIVITY_HEIGHT + 2.0 * PAD);
        if room >= px(CHART_MAX) + px(GAP) + activity_h {
            // Both take the room left, the chart what the activity doesn't need.
            let chart = rect![x0, top, x1, year.min.y - 2 * px(GAP) - activity_h];
            let a = chart.max.y + px(GAP);
            OverviewRows { summary, goal, chart, activity: Some(rect![x0, a, x1, a + activity_h]), year }
        } else {
            OverviewRows { summary, goal, chart: rect![x0, top, x1, top + room], activity: None, year }
        }
    }

    /// "By book", and the pages of the list on its right.
    fn book_header_rect(&self) -> Rectangle {
        let top = self.kpis_rect().max.y + px(30.0);
        rect![self.rect.min.x + self.margin(), top - px(14.0), self.rect.max.x - self.margin(), top + px(62.0)]
    }

    fn book_rows_top(&self) -> i32 {
        self.kpis_rect().max.y + px(30.0) + px(76.0)
    }

    fn book_row_height(&self) -> i32 {
        px(BOOK_ROW)
    }

    /// How many books a page of the "Books" view lists: at least three, the genres below
    /// get what's left.
    fn book_rows(&self) -> usize {
        let room = ((self.bottom() - self.book_rows_top()) / self.book_row_height()).max(1) as usize;
        let genres = self.genres(&self.book_times()).len();
        if genres == 0 {
            return room;
        }
        let genres_h = px(90.0) + genres.clamp(2, 3) as i32 * px(GENRE_ROW);
        let with_genres = ((self.rect.max.y - genres_h - self.book_rows_top()) / self.book_row_height()).max(0) as usize;
        room.min(with_genres.max(3))
    }

    // ------------------------------------------------------------ Data

    fn range(&self) -> (NaiveDate, NaiveDate) {
        period_range(self.period, self.anchor)
    }

    /// "this week", or "that week" for an earlier one.
    fn this_period(&self) -> String {
        format!("{} {}", if self.is_current() { "this" } else { "that" }, period_noun(self.period))
    }

    fn info(&self, path: &str) -> Option<&Info> {
        self.books.iter().find(|info| info.file.path.to_string_lossy() == path)
    }

    fn sessions_in(&self, first: NaiveDate, last: NaiveDate) -> impl Iterator<Item=&reading_stats::SessionLog> {
        let (first, last) = (reading_stats::day_key(first), reading_stats::day_key(last));
        self.stats.sessions.iter().filter(move |s| s.day() >= first.as_str() && s.day() <= last.as_str())
    }

    /// Books read in the period, most time first.
    fn book_times(&self) -> Vec<BookTime> {
        let (first, last) = self.range();
        let mut map: BTreeMap<&str, (f64, u32)> = BTreeMap::new();
        for s in self.sessions_in(first, last) {
            let e = map.entry(s.path.as_str()).or_default();
            e.0 += s.seconds;
            e.1 += s.pages;
        }
        let mut list: Vec<BookTime> = map.into_iter()
            .map(|(path, (seconds, pages))| BookTime { path: path.to_string(), seconds, pages })
            .collect();
        list.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
        list
    }

    /// The genres of the books read in the period, most time first: the time of a book is
    /// shared between its categories. Those with hardly any time are left out, the books
    /// without one ("Uncategorized", true) come last.
    fn genres(&self, times: &[BookTime]) -> Vec<(String, f64, bool)> {
        let mut genres: BTreeMap<String, f64> = BTreeMap::new();
        let mut uncategorized = 0.0;
        for book in times {
            let cats: Vec<String> = self.info(&book.path)
                .map(|info| info.categories.iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect())
                .unwrap_or_default();
            if cats.is_empty() {
                uncategorized += book.seconds;
            } else {
                for cat in &cats {
                    *genres.entry(cat.clone()).or_default() += book.seconds / cats.len() as f64;
                }
            }
        }
        sorted_genres(genres, uncategorized)
    }

    /// Books finished between `first` and `last`. Books finished before the statistics
    /// existed count on the day they were last opened.
    fn finished_between(&self, first: NaiveDate, last: NaiveDate) -> usize {
        finished_between(&self.stats, &self.books, first, last)
    }

    fn highlights_between(&self, first: NaiveDate, last: NaiveDate) -> usize {
        self.books.iter()
            .filter_map(|info| info.reader.as_ref())
            .flat_map(|r| r.annotations.iter())
            .filter(|a| (first..=last).contains(&a.modified.date()))
            .count()
    }

    // ------------------------------------------------------------ Drawing

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let heading = self.heading_rect();
        let margin = self.margin();
        if self.screen {
            self.header().draw(fb, fonts, &heading);
        } else if self.titled {
            let baseline = heading.center().y + px(6.0) + font(fonts, &HEADING).x_heights.1 as i32 / 2;
            draw_text(fb, fonts, &HEADING, "Insights", heading.min.x + margin, baseline, None, BLACK);
        }

        let rects = self.period_rects(fonts);
        let active = PERIODS.iter().position(|p| p.0 == self.period).unwrap_or(0);
        draw_tabs(fb, fonts, &rects, &period_labels(), active);

        let bar = self.page_tabs_rect();
        let line = px(2.0).max(1);
        let (lx0, lx1) = if self.screen { (bar.min.x, bar.max.x) } else { (bar.min.x + margin, bar.max.x - margin) };
        hline(fb, lx0, lx1, bar.max.y - line, line, GRAY11);
        let rects = self.page_rects(fonts);
        for (i, (page, label)) in PAGES.iter().enumerate() {
            let active = *page == self.page;
            let style = if active { &VIEW_TAB_ACTIVE } else { &VIEW_TAB };
            let baseline = centered_baseline(fonts, style, &bar);
            let x = rects[i].min.x + px(10.0);
            let w = draw_text(fb, fonts, style, label, x, baseline, None, if active { BLACK } else { GRAY04 });
            if active {
                fb.draw_rectangle(&rect![x, bar.max.y - px(7.0), x + w, bar.max.y], BLACK);
            }
        }
        let nav = self.nav(fonts);
        let baseline = centered_baseline(fonts, &RANGE, &bar);
        draw_text(fb, fonts, &RANGE, &nav.label, nav.label_x, baseline, None, GRAY03);
        let icon = px(40.0);
        let color = |on: bool| if on { BLACK } else { GRAY10 };
        draw_icon(fb, "chevron-left", icon, nav.previous.center(), color(self.has_previous()));
        draw_icon(fb, "chevron-right", icon, nav.next.center(), color(!self.is_current()));
    }

    /// "‹ Dec 7 – 13 ›" at the right end of the views' tabs: the period shown, the one
    /// before and the one after. Shorter ("Dec 2026") when the long one meets the tabs.
    fn nav(&self, fonts: &mut Fonts) -> PeriodNav {
        let bar = self.page_tabs_rect();
        let (first, last) = self.range();
        let tabs_end = self.page_rects(fonts).last().map_or(bar.min.x, |r| r.max.x);
        let labels = match self.period {
            Period::Week if first.month() == last.month() =>
                [format!("{} – {}", first.format("%b %-d"), last.format("%-d")),
                 format!("{}–{}", first.format("%b %-d"), last.format("%-d"))],
            Period::Week if first.year() == last.year() =>
                [format!("{} – {}", first.format("%b %-d"), last.format("%b %-d")),
                 format!("{}–{}", first.format("%-d/%-m"), last.format("%-d/%-m"))],
            Period::Week => [format!("{} – {}", first.format("%b %-d"), last.format("%b %-d, %Y")),
                             format!("{}–{}", first.format("%-d/%-m"), last.format("%-d/%-m"))],
            Period::Month => [first.format("%B %Y").to_string(), first.format("%b %Y").to_string()],
            Period::Year => [first.format("%Y").to_string(), first.format("%Y").to_string()],
        };
        let arrow = px(76.0);
        let next = rect![bar.max.x - self.margin() + px(16.0) - arrow, bar.min.y, bar.max.x - self.margin() + px(16.0), bar.max.y];
        let fit = |label: &String, fonts: &mut Fonts| next.min.x - text_width(fonts, &RANGE, label) - arrow - px(16.0) > tabs_end;
        let label = if fit(&labels[0], fonts) { labels[0].clone() } else { labels[1].clone() };
        let label_x = next.min.x - text_width(fonts, &RANGE, &label);
        let previous = rect![label_x - arrow, bar.min.y, label_x, bar.max.y];
        PeriodNav { previous, next, label, label_x }
    }

    /// Three big numbers in columns, grey lines between them: the value (and a change
    /// after it), an icon and a label, a line in grey below. In `area`, the card's inside.
    fn render_kpis(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: &Rectangle, kpis: &[Kpi]) {
        let width = area.width() as i32;
        // The first column, the time, has the longest line below it.
        let widths = [width * 40 / 100, width * 30 / 100, width - width * 70 / 100];
        let value_baseline = area.min.y + font(fonts, &KPI_VALUE).x_heights.1 as i32 + px(4.0);
        let label_baseline = value_baseline + px(76.0);
        let sub_baseline = label_baseline + px(66.0);
        let icon = px(48.0);
        let line = px(2.0).max(1);
        let mut x0 = area.min.x;
        for (i, kpi) in kpis.iter().enumerate() {
            let w = widths[i.min(2)];
            let x = if i == 0 { x0 } else { x0 + px(36.0) };
            if i > 0 {
                fb.draw_rectangle(&rect![x0, area.min.y + px(4.0), x0 + line, sub_baseline + px(16.0)], GRAY12);
            }
            let room = x0 + w - x - px(20.0);
            let vw = draw_text(fb, fonts, &KPI_VALUE, &kpi.value, x, value_baseline, Some(room), BLACK);
            if !kpi.change.is_empty() && vw + px(20.0) + text_width(fonts, &SMALL, &kpi.change) <= room {
                draw_text(fb, fonts, &SMALL, &kpi.change, x + vw + px(20.0), value_baseline, None, GRAY03);
            }
            let cy = label_baseline - font(fonts, &KPI_LABEL).x_heights.1 as i32 / 2;
            draw_icon(fb, kpi.icon, icon, pt!(x + icon / 2, cy), BLACK);
            let lx = x + icon + px(16.0);
            draw_text(fb, fonts, &KPI_LABEL, kpi.label, lx, label_baseline, Some(x0 + w - lx - px(12.0)), BLACK);
            if !kpi.sub.is_empty() {
                draw_text(fb, fonts, &SMALL, &kpi.sub, x, sub_baseline, Some(room), GRAY03);
            }
            x0 += w;
        }
    }

    /// The big numbers in a card of their own, at the top (Books, Sessions).
    fn render_kpi_card(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, kpis: &[Kpi]) {
        let card = self.kpis_rect();
        draw_card(fb, &card);
        let inner = rect![card.min.x + px(PAD), card.min.y + px(PAD), card.max.x - px(PAD), card.max.y - px(PAD)];
        self.render_kpis(fb, fonts, &inner, kpis);
    }

    /// A bar of `fraction`, black on light grey, round ends.
    fn render_bar(&self, fb: &mut dyn Framebuffer, track: &Rectangle, fraction: f64) {
        let h = track.height() as i32;
        rounded(fb, track, h / 2, GRAY13, None);
        let fraction = fraction.clamp(0.0, 1.0);
        if fraction > 0.0 {
            let fill = ((track.width() as f64 * fraction).round() as i32).max(h);
            rounded(fb, &rect![track.min.x, track.min.y, track.min.x + fill, track.max.y], h / 2, BLACK, None);
        }
    }

    /// "Today's goal: 51m / 30m (170%)  ✓ Goal achieved!", the bar below.
    fn render_goal(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: &Rectangle) {
        let today = self.stats.today();
        let goal_s = self.stats.daily_goal.max(1) as f64 * 60.0;
        let pct = (today / goal_s * 100.0).round() as i64;
        let text = format!("Today's goal: {} / {} ({}%)", short_duration(today), short_duration(goal_s), pct);
        let baseline = area.min.y + px(PAD) / 2 + px(28.0) + font(fonts, &SECTION).x_heights.1 as i32;
        let mut x = area.min.x + px(PAD);
        let right = area.max.x - px(PAD);
        x += draw_text(fb, fonts, &SECTION, &text, x, baseline, Some(right - x), BLACK) + px(26.0);
        if today >= goal_s {
            let icon = px(46.0);
            let cy = baseline - font(fonts, &SMALL_BOLD).x_heights.1 as i32 / 2;
            if x + icon + px(12.0) + text_width(fonts, &SMALL_BOLD, "Goal achieved!") <= right {
                draw_icon(fb, "circle-check", icon, pt!(x + icon / 2, cy), BLACK);
                draw_text(fb, fonts, &SMALL_BOLD, "Goal achieved!", x + icon + px(12.0), baseline, None, BLACK);
            }
        } else if x + text_width(fonts, &SMALL, "Tap to change") <= right {
            draw_text(fb, fonts, &SMALL, "Tap to change", x, baseline, None, GRAY04);
        }
        let bar_h = px(22.0);
        let y = area.max.y - px(PAD) - bar_h;
        self.render_bar(fb, &rect![area.min.x + px(PAD), y, right, y + bar_h], today / goal_s);
    }

    /// Books finished this year, against the yearly goal: a dot per book on the bar, the
    /// pace it takes, and the streak below.
    fn render_year(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, card: &Rectangle) {
        draw_card(fb, card);
        let (x0, x1) = (card.min.x + px(PAD), card.max.x - px(PAD));
        let year = self.today.year();
        let done = self.finished_between(NaiveDate::from_ymd_opt(year, 1, 1).unwrap(),
                                         NaiveDate::from_ymd_opt(year, 12, 31).unwrap());
        let goal = self.stats.yearly_goal.max(1);

        let baseline = card.min.y + px(PAD) + font(fonts, &SECTION).x_heights.1 as i32;
        let value = format!("{} / {} books", done, goal);
        let vw = draw_text_right(fb, fonts, &VALUE, &value, x1, baseline, BLACK);
        draw_text(fb, fonts, &SECTION, "Books Finished This Year", x0, baseline, Some(x1 - x0 - vw - px(30.0)), BLACK);
        let baseline = baseline + px(60.0);
        let pace = format!("Target pace: {}", yearly_pace(goal));
        let pw = draw_text_right(fb, fonts, &SMALL, &pace, x1, baseline, GRAY03);
        // As today's goal: a tap changes the yearly goal.
        if x0 + text_width(fonts, &SMALL, "Tap to change") + px(30.0) <= x1 - pw {
            draw_text(fb, fonts, &SMALL, "Tap to change", x0, baseline, None, GRAY04);
        }

        let bar_h = px(24.0);
        let y = baseline + px(30.0);
        let track = rect![x0, y, x1, y + bar_h];
        let fraction = done as f64 / goal as f64;
        self.render_bar(fb, &track, fraction);
        if goal <= 52 {
            let filled = track.min.x + (track.width() as f64 * fraction.min(1.0)).round() as i32;
            let r = px(5.0);
            for i in 1..goal {
                let x = track.min.x + (track.width() as f64 * i as f64 / goal as f64).round() as i32;
                let color = if x < filled { WHITE } else { GRAY08 };
                rounded(fb, &rect![x - r, track.center().y - r, x + r, track.center().y + r], r, color, None);
            }
        }
        let baseline = track.max.y + px(14.0) + font(fonts, &SMALL).x_heights.1 as i32;
        draw_text(fb, fonts, &SMALL, "0", x0, baseline, None, GRAY04);
        draw_text_right(fb, fonts, &SMALL, &goal.to_string(), x1, baseline, GRAY04);

        let baseline = card.max.y - px(PAD);
        let icon = px(46.0);
        let cy = baseline - font(fonts, &SMALL).x_heights.1 as i32 / 2;
        draw_icon(fb, "bolt", icon, pt!(x0 + icon / 2, cy), BLACK);
        draw_text(fb, fonts, &SMALL, &self.streak_message(), x0 + icon + px(14.0), baseline,
                  Some(x1 - x0 - icon - px(14.0)), BLACK);
    }

    fn streak_message(&self) -> String {
        let streak = self.stats.streak();
        let read_today = self.stats.today() >= reading_stats::STREAK_SECONDS;
        match streak {
            0 => format!("Read {} today to start a reading streak.", short_duration(self.stats.daily_goal as f64 * 60.0)),
            1 if read_today => "You started a reading streak today!".to_string(),
            n if read_today => format!("You are on {} {}-day reading streak!", a_or_an(n), n),
            n => format!("Read today to keep your {}-day streak going.", n),
        }
    }

    /// The bars of the period in a card, with its title.
    fn render_chart(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, card: &Rectangle) {
        draw_card(fb, card);
        let title = if self.period == Period::Year { "Monthly Reading Time" } else { "Daily Reading Time" };
        let baseline = card.min.y + px(PAD) + font(fonts, &SECTION).x_heights.1 as i32;
        draw_text(fb, fonts, &SECTION, title, card.min.x + px(PAD), baseline, None, BLACK);
        let area = rect![card.min.x + px(PAD), baseline + px(20.0), card.max.x - px(PAD), card.max.y - px(PAD) / 2];
        let goal = if self.period == Period::Year { 0.0 } else { self.stats.daily_goal as f64 * 60.0 };
        draw_chart(fb, fonts, &area, &period_buckets(&self.stats, self.period, self.anchor, self.today), goal, true);
    }

    /// The last weeks, a column per week, a square per day: darker is more reading.
    fn render_activity(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: &Rectangle) {
        let baseline = area.min.y + font(fonts, &SECTION).x_heights.1 as i32 + px(6.0);
        draw_text(fb, fonts, &SECTION, "Reading activity", area.min.x, baseline, None, BLACK);

        let cell = px(26.0);
        let gap = px(6.0);
        let step = cell + gap;
        // Legend.
        let mut x = area.max.x;
        x -= draw_text_right(fb, fonts, &SMALL, "More", x, baseline, GRAY03) + px(12.0);
        for level in (0..5).rev() {
            let r = rect![x - cell, baseline - cell + px(2.0), x, baseline + px(2.0)];
            rounded(fb, &r, px(5.0), level_color(level), None);
            x -= step;
        }
        draw_text_right(fb, fonts, &SMALL, "Less", x - px(6.0), baseline, GRAY03);

        let months_y = baseline + px(58.0);
        let grid_top = months_y + px(16.0);
        // The days on the left: M, W, F.
        let days_w = text_width(fonts, &SMALL, "M") + px(16.0);
        let weeks = ((area.width() as i32 - days_w + gap) / step).max(1);
        let grid_w = weeks * step - gap;
        let x0 = area.max.x - grid_w;
        for (d, name) in [(0, "M"), (2, "W"), (4, "F")] {
            let row = rect![area.min.x, grid_top + d * step, x0, grid_top + d * step + cell];
            let baseline = centered_baseline(fonts, &SMALL, &row);
            draw_text(fb, fonts, &SMALL, name, area.min.x, baseline, None, GRAY03);
        }
        let this_monday = self.today - Duration::days(self.today.weekday().num_days_from_monday() as i64);
        let first_monday = this_monday - Duration::weeks(weeks as i64 - 1);
        let mut last_month = None;
        // Where the last month's name ended.
        let mut free_x = x0;
        for w in 0..weeks {
            let monday = first_monday + Duration::weeks(w as i64);
            let x = x0 + w * step;
            // The month, above its first column: pushed left at the right end so that it
            // fits, left out when it would meet the one before.
            let month = monday.month();
            if last_month.is_some_and(|m| m != month) || (last_month.is_none() && monday.day() <= 7) {
                let name = monday.format("%b").to_string();
                let lx = x.min(x0 + grid_w - text_width(fonts, &SMALL, &name));
                if lx >= free_x {
                    free_x = lx + draw_text(fb, fonts, &SMALL, &name, lx, months_y, None, GRAY03) + px(16.0);
                }
            }
            last_month = Some(month);
            for d in 0..7 {
                let day = monday + Duration::days(d);
                if day > self.today {
                    continue;
                }
                let y = grid_top + d as i32 * step;
                let r = rect![x, y, x + cell, y + cell];
                let level = activity_level(self.stats.seconds_on(day), self.stats.daily_goal);
                rounded(fb, &r, px(5.0), level_color(level), None);
                if day == self.today {
                    crate::view::ui::outline(fb, &rect![x - px(3.0), y - px(3.0), x + cell + px(3.0), y + cell + px(3.0)],
                                             px(7.0), px(2.0), BLACK);
                }
            }
        }
    }

    fn render_overview(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let rows = self.overview_rows();
        let (first, last) = self.range();
        let (seconds, change) = change_from_before(&self.stats, self.period, self.anchor, self.today);
        let pages = self.stats.pages_between(first, last);
        let streak = self.stats.streak();
        let best = self.stats.best_streak().max(streak);
        let change = change.map_or(String::new(), |pct| {
            let sign = if pct >= 0 { "+" } else { "\u{2212}" };
            format!("{}{}%", sign, pct.abs())
        });
        let goal_s = self.stats.daily_goal.max(1) as f64 * 60.0;
        let mut goal_days = 0;
        let mut d = first;
        while d <= last.min(self.today) {
            if self.stats.seconds_on(d) >= goal_s {
                goal_days += 1;
            }
            d += Duration::days(1);
        }
        let elapsed = ((last.min(self.today) - first).num_days() + 1).max(1) as f64;
        let time_sub = format!("Avg. {} a day · goal met {} {}", short_duration(seconds / elapsed), goal_days,
                               if goal_days == 1 { "day" } else { "days" });
        let per_day = (pages as f64 / elapsed).round() as i64;
        let pages_sub = format!("Avg. {} {} a day", per_day, if per_day == 1 { "page" } else { "pages" });

        draw_card(fb, &rows.summary);
        let inner = rect![rows.summary.min.x + px(PAD), rows.summary.min.y + px(PAD),
                          rows.summary.max.x - px(PAD), rows.summary.min.y + px(PAD) + px(KPI_BLOCK)];
        self.render_kpis(fb, fonts, &inner, &[
            Kpi { value: long_duration(seconds), change, icon: "clock", label: "Reading Time", sub: time_sub },
            Kpi { value: pages.to_string(), change: String::new(), icon: "book-open", label: "Pages Read", sub: pages_sub },
            Kpi { value: streak.to_string(), change: String::new(), icon: "bolt", label: "Day Streak",
                  sub: format!("Best streak: {} {}", best, if best == 1 { "day" } else { "days" }) },
        ]);
        let line = px(2.0).max(1);
        hline(fb, inner.min.x, inner.max.x, rows.goal.min.y, line, GRAY12);
        self.render_goal(fb, fonts, &rows.goal);

        self.render_chart(fb, fonts, &rows.chart);
        if let Some(activity) = rows.activity {
            draw_card(fb, &activity);
            let inner = rect![activity.min.x + px(PAD), activity.min.y + px(PAD),
                              activity.max.x - px(PAD), activity.max.y - px(PAD)];
            self.render_activity(fb, fonts, &inner);
        }
        self.render_year(fb, fonts, &rows.year);
    }

    fn render_books(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let kpis = self.kpis_rect();
        let (x0, x1) = (kpis.min.x, kpis.max.x);
        let (first, last) = self.range();
        let times = self.book_times();
        let total: f64 = times.iter().map(|b| b.seconds).sum();
        // Of the books read in the period (a pace here would mix the books and count the
        // pages leafed through).
        let finished_sub = match times.len() {
            0 => String::new(),
            1 => "of 1 book read".to_string(),
            n => format!("of {} books read", n),
        };
        let words = self.stats.words_between(first, last);
        self.render_kpi_card(fb, fonts, &[
            Kpi::new(self.finished_between(first, last).to_string(), "book", "Finished", finished_sub),
            Kpi::new(self.highlights_between(first, last).to_string(), "pencil", "Highlights", String::new()),
            Kpi::new(words.to_string(), "dictionary", "Looked Up", format!("{} words in all", self.stats.words.len())),
        ]);

        let header = self.book_header_rect();
        let baseline = centered_baseline(fonts, &SECTION, &header);
        draw_text(fb, fonts, &SECTION, "By book", x0, baseline, None, BLACK);
        let mut y = self.book_rows_top();
        if times.is_empty() {
            let msg = format!("Nothing read {}{}.", self.this_period(), if self.is_current() { " yet" } else { "" });
            draw_text(fb, fonts, &EMPTY, &msg, x0, y + px(70.0), None, GRAY03);
            return;
        }
        let per_page = self.book_rows();
        let pages = times.len().div_ceil(per_page);
        let page = self.list_page.min(pages - 1);
        if pages > 1 {
            let shown = (page * per_page, ((page + 1) * per_page).min(times.len()));
            let pager = pager(fonts, &header, x1, shown, times.len());
            draw_pager(fb, fonts, &pager, &header, page > 0, page + 1 < pages);
        } else {
            draw_text_right(fb, fonts, &SMALL, "Time · pace · left", x1, baseline, GRAY04);
        }

        let row_h = self.book_row_height();
        for book in times.iter().skip(page * per_page).take(per_page) {
            self.render_book_row(fb, fonts, &rect![x0, y, x1, y + row_h], book);
            y += row_h;
        }
        // The same place on every page.
        let y = self.book_rows_top() + per_page.min(times.len()) as i32 * row_h;

        let mut genres = self.genres(&times);
        // At least two genres, or none.
        if genres.is_empty() || y + px(90.0) + 2 * px(GENRE_ROW) > self.rect.max.y {
            return;
        }
        let mut y = y + px(24.0);
        let baseline = y + font(fonts, &SECTION).x_heights.1 as i32 + px(6.0);
        draw_text(fb, fonts, &SECTION, "By genre", x0, baseline, None, BLACK);
        y = baseline + px(20.0);
        let label_w = (x1 - x0) * 2 / 5;
        let value_w = px(260.0);
        // When there are room for fewer rows than genres, "Uncategorized" keeps its own.
        let room = ((self.rect.max.y - y) / px(GENRE_ROW)).max(0) as usize;
        if genres.len() > room && genres.last().is_some_and(|g| g.2) {
            genres.remove(genres.len() - 2);
        }
        for (name, seconds, other) in genres.iter().take(room) {
            let row = rect![x0, y, x1, y + px(GENRE_ROW)];
            let baseline = centered_baseline(fonts, &ROW_META, &row);
            draw_text(fb, fonts, &ROW_META, name, x0, baseline, Some(label_w - px(20.0)), if *other { GRAY04 } else { BLACK });
            let bar_h = px(26.0);
            let bx = x0 + label_w;
            let bw = x1 - value_w - bx;
            // A bar as long as the genre's share of the time.
            let share = seconds / total.max(1.0);
            let fill = ((bw as f64 * share).round() as i32).max(bar_h / 2);
            let cy = row.center().y;
            rounded(fb, &rect![bx, cy - bar_h / 2, bx + bw, cy + bar_h / 2], px(6.0), GRAY14, None);
            rounded(fb, &rect![bx, cy - bar_h / 2, bx + fill, cy + bar_h / 2], px(6.0), if *other { GRAY11 } else { GRAY08 }, None);
            let text = format!("{} · {}%", long_duration(*seconds), (100.0 * share).round());
            draw_text_right(fb, fonts, &ROW_META, &text, x1, baseline, GRAY04);
            y += px(GENRE_ROW);
        }
    }

    fn render_book_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: &Rectangle, book: &BookTime) {
        let info = self.info(&book.path);
        let title = info.map(|i| i.title()).unwrap_or_else(|| {
            std::path::Path::new(&book.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        });
        let progress = info.map_or(0.0, |i| match i.status() {
            Status::Reading(p) => p.clamp(0.0, 1.0) as f64,
            Status::Finished => 1.0,
            Status::New => 0.0,
        });
        let percent = format!("{}%", (progress * 100.0).round() as i32);
        let percent_w = text_width(fonts, &ROW_TITLE, &percent);
        let title_baseline = row.min.y + px(12.0) + font(fonts, &ROW_TITLE).x_heights.1 as i32;
        draw_text(fb, fonts, &ROW_TITLE, &title, row.min.x, title_baseline,
                  Some(row.width() as i32 - percent_w - px(30.0)), BLACK);
        draw_text_right(fb, fonts, &ROW_TITLE, &percent, row.max.x, title_baseline, BLACK);

        let mut parts = vec![long_duration(book.seconds)];
        if let Some(pace) = self.stats.pages_per_hour(&book.path) {
            parts.push(format!("{:.0} pages/h", pace));
        } else if book.pages > 0 {
            parts.push(format!("{} pages", book.pages));
        }
        if let Some(info) = info {
            if progress < 1.0 {
                if let Some(left) = self.stats.time_left(&info.file.path, info.reader.as_ref()) {
                    parts.push(format!("about {} left", long_duration(left)));
                }
            } else {
                parts.push("finished".to_string());
            }
        }
        let meta_baseline = title_baseline + px(58.0);
        draw_text(fb, fonts, &ROW_META, &parts.join("  ·  "), row.min.x, meta_baseline,
                  Some(row.width() as i32), GRAY03);
        let bar_y = row.max.y - px(18.0);
        rounded(fb, &rect![row.min.x, bar_y, row.max.x, bar_y + px(6.0)], px(3.0), GRAY13, None);
        if progress > 0.0 {
            let w = ((row.width() as f64 * progress).round() as i32).max(px(6.0));
            rounded(fb, &rect![row.min.x, bar_y, row.min.x + w, bar_y + px(6.0)], px(3.0), GRAY06, None);
        }
    }

    /// The sessions of the period worth listing (not the books opened for a few seconds),
    /// newest first, and how many were left out.
    fn listed_sessions(&self) -> (Vec<&reading_stats::SessionLog>, usize) {
        let (first, last) = self.range();
        let all: Vec<_> = self.sessions_in(first, last).collect();
        let count = all.len();
        let listed: Vec<_> = all.into_iter().rev().filter(|s| s.seconds >= reading_stats::SHORT_SESSION).collect();
        let short = count - listed.len();
        (listed, short)
    }

    /// Where the list of sessions starts: under the activity of the last months and the
    /// line of numbers (a short panel), or under the card of numbers.
    fn session_rows_top(&self) -> i32 {
        let kpis = self.kpis_rect();
        if self.overview_rows().activity.is_none() {
            kpis.min.y + px(ACTIVITY_HEIGHT) + px(4.0) + px(86.0)
        } else {
            kpis.max.y + px(30.0)
        }
    }

    /// The line under the sessions: the ones left out, and the pages of the list.
    fn session_footer(&self) -> Rectangle {
        rect![self.rect.min.x + self.margin(), self.rect.max.y - px(84.0),
              self.rect.max.x - self.margin(), self.rect.max.y - px(4.0)]
    }

    fn session_rows(&self) -> usize {
        ((self.session_footer().min.y - self.session_rows_top()) / px(SESSION_ROW)).max(1) as usize
    }

    fn render_sessions(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let kpis = self.kpis_rect();
        let (x0, x1) = (kpis.min.x, kpis.max.x);
        let (sessions, short) = self.listed_sessions();
        let total: f64 = sessions.iter().map(|s| s.seconds).sum();
        let longest = sessions.iter().map(|s| s.seconds).fold(0.0, f64::max);
        let avg = if sessions.is_empty() { 0.0 } else { total / sessions.len() as f64 };
        let line = px(1.5).max(1);

        if self.overview_rows().activity.is_none() {
            // A short panel: the activity of the last months is here rather than in the
            // overview, and the numbers go on one line.
            let activity = rect![x0, kpis.min.y, x1, kpis.min.y + px(ACTIVITY_HEIGHT)];
            self.render_activity(fb, fonts, &activity);
            let y = activity.max.y + px(4.0);
            hline(fb, x0, x1, y, line, GRAY12);
            let header = rect![x0, y + px(16.0), x1, y + px(86.0)];
            let baseline = centered_baseline(fonts, &SECTION, &header);
            draw_text(fb, fonts, &SECTION, "Sessions", x0, baseline, None, BLACK);
            if !sessions.is_empty() {
                let text = format!("{} {}  ·  {} average  ·  {} longest", sessions.len(),
                                   if sessions.len() == 1 { "session" } else { "sessions" },
                                   long_duration(avg), long_duration(longest));
                draw_text_right(fb, fonts, &SMALL, &text, x1, baseline, GRAY04);
            }
        } else {
            self.render_kpi_card(fb, fonts, &[
                Kpi::new(sessions.len().to_string(), "list", "Sessions", String::new()),
                Kpi::new(long_duration(avg), "clock", "Average", String::new()),
                Kpi::new(long_duration(longest), "bolt", "Longest", String::new()),
            ]);
        }
        let mut y = self.session_rows_top();
        let footer = self.session_footer();
        let baseline = centered_baseline(fonts, &SMALL, &footer);
        if short > 0 {
            let text = format!("{} under 30 s not listed", short);
            draw_text(fb, fonts, &SMALL, &text, x0, baseline, Some(x1 - x0 - px(420.0)), GRAY04);
        }
        if sessions.is_empty() {
            let msg = format!("No reading session {}{}.", self.this_period(), if self.is_current() { " yet" } else { "" });
            draw_text(fb, fonts, &EMPTY, &msg, x0, y + px(90.0), None, GRAY03);
            return;
        }
        let row_h = px(SESSION_ROW);
        let per_page = self.session_rows();
        let pages = sessions.len().div_ceil(per_page);
        let page = self.list_page.min(pages - 1);
        if pages > 1 {
            let shown = (page * per_page, ((page + 1) * per_page).min(sessions.len()));
            let pager = pager(fonts, &footer, x1, shown, sessions.len());
            draw_pager(fb, fonts, &pager, &footer, page > 0, page + 1 < pages);
        }
        for s in sessions.iter().skip(page * per_page).take(per_page) {
            let row = rect![x0, y, x1, y + row_h];
            let title = self.info(&s.path).map(|i| i.title()).unwrap_or_else(|| s.path.clone());
            let duration = long_duration(s.seconds);
            let dw = text_width(fonts, &ROW_TITLE, &duration);
            let title_baseline = row.min.y + px(14.0) + font(fonts, &ROW_TITLE).x_heights.1 as i32;
            draw_text(fb, fonts, &ROW_TITLE, &title, x0, title_baseline, Some(row.width() as i32 - dw - px(30.0)), BLACK);
            draw_text_right(fb, fonts, &ROW_TITLE, &duration, x1, title_baseline, BLACK);
            let when = NaiveDateTime::parse_from_str(&s.start, "%Y-%m-%d %H:%M")
                .map(|t| {
                    let day = t.date();
                    let name = if day == self.today {
                        "Today".to_string()
                    } else if day == self.today - Duration::days(1) {
                        "Yesterday".to_string()
                    } else {
                        t.format("%a, %b %-d").to_string()
                    };
                    format!("{} · {}", name, t.format("%H:%M"))
                })
                .unwrap_or_else(|_| s.start.clone());
            let meta = if s.pages > 0 { format!("{}  ·  {} pages", when, s.pages) } else { when };
            draw_text(fb, fonts, &ROW_META, &meta, x0, title_baseline + px(58.0), Some(row.width() as i32), GRAY03);
            hline(fb, x0, x1, row.max.y - line, line, GRAY13);
            y += row_h;
        }
    }

    /// How many pages the list of the view has (Books, Sessions).
    fn list_pages(&self) -> usize {
        match self.page {
            Page::Overview => 1,
            Page::Books => self.book_times().len().div_ceil(self.book_rows()).max(1),
            Page::Sessions => self.listed_sessions().0.len().div_ceil(self.session_rows()).max(1),
        }
    }
}

impl View for InsightsPanel {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if self.heading_rect().includes(center) {
                    let rects = self.period_rects(&mut context.fonts);
                    if let Some(i) = rects.iter().position(|r| r.includes(center)) {
                        self.set(PERIODS[i].0, self.page, rq);
                    } else if self.screen && self.header().hit(&mut context.fonts, &self.heading_rect(), center) == Some(HeaderHit::Lead) {
                        bus.push_back(Event::Home(Action::Mode(Mode::Home)));
                    }
                    return true;
                }
                if self.page_tabs_rect().includes(center) {
                    let rects = self.page_rects(&mut context.fonts);
                    let nav = self.nav(&mut context.fonts);
                    if let Some(i) = rects.iter().position(|r| r.includes(center)) {
                        self.set(self.period, PAGES[i].0, rq);
                    } else if nav.previous.includes(center) {
                        self.step_period(CycleDir::Previous, rq);
                    } else if nav.next.includes(center) {
                        self.step_period(CycleDir::Next, rq);
                    }
                    return true;
                }
                match self.page {
                    Page::Overview => {
                        let rows = self.overview_rows();
                        if rows.goal.includes(center) {
                            self.stats.daily_goal = Stats::next_goal(&DAILY_GOALS, self.stats.daily_goal);
                            self.save_goals();
                            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                        } else if rows.year.includes(center) {
                            self.stats.yearly_goal = Stats::next_goal(&YEARLY_GOALS, self.stats.yearly_goal);
                            self.save_goals();
                            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                        }
                    },
                    Page::Books => {
                        let top = self.book_rows_top();
                        let times = self.book_times();
                        let per_page = self.book_rows();
                        let header = self.book_header_rect();
                        if header.includes(center) && times.len() > per_page {
                            let page = self.list_page.min(self.list_pages() - 1);
                            let shown = (page * per_page, ((page + 1) * per_page).min(times.len()));
                            let pager = pager(&mut context.fonts, &header, header.max.x, shown, times.len());
                            if pager.previous.includes(center) {
                                self.step_list(CycleDir::Previous, self.list_pages(), rq);
                            } else if pager.next.includes(center) {
                                self.step_list(CycleDir::Next, self.list_pages(), rq);
                            }
                        } else if center.y >= top {
                            let index = ((center.y - top) / self.book_row_height()) as usize;
                            if index >= per_page {
                                return true;
                            }
                            let index = index + self.list_page.min(self.list_pages() - 1) * per_page;
                            if let Some(info) = times.get(index).and_then(|b| self.info(&b.path)) {
                                hub.send(Event::Open(Box::new(info.clone()))).ok();
                            }
                        }
                    },
                    Page::Sessions => {
                        let footer = self.session_footer();
                        let count = self.listed_sessions().0.len();
                        let per_page = self.session_rows();
                        if footer.includes(center) && count > per_page {
                            let page = self.list_page.min(self.list_pages() - 1);
                            let shown = (page * per_page, ((page + 1) * per_page).min(count));
                            let pager = pager(&mut context.fonts, &footer, footer.max.x, shown, count);
                            if pager.previous.includes(center) {
                                self.step_list(CycleDir::Previous, self.list_pages(), rq);
                            } else if pager.next.includes(center) {
                                self.step_list(CycleDir::Next, self.list_pages(), rq);
                            }
                        }
                    },
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.rect.includes(start) => {
                match dir {
                    Dir::West => self.cycle(CycleDir::Next, rq),
                    Dir::East => self.cycle(CycleDir::Previous, rq),
                    // Up and down: the pages of the list of books or sessions.
                    Dir::North => self.step_list(CycleDir::Next, self.list_pages(), rq),
                    Dir::South => self.step_list(CycleDir::Previous, self.list_pages(), rq),
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.rect, WHITE);
        self.render_header(fb, fonts);
        match self.page {
            Page::Overview => self.render_overview(fb, fonts),
            Page::Books => self.render_books(fb, fonts),
            Page::Sessions => self.render_sessions(fb, fonts),
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

impl InsightsPanel {
    /// The goals go into the file as it is now: a book may have been read since the panel
    /// was made.
    fn save_goals(&self) {
        let mut stats = reading_stats::load();
        stats.daily_goal = self.stats.daily_goal;
        stats.yearly_goal = self.stats.yearly_goal;
        stats.save();
    }
}

/// Five genres at most, most time first, those under a minute left out (they'd read
/// "0m · 0%"), "Uncategorized" last.
fn sorted_genres(genres: BTreeMap<String, f64>, uncategorized: f64) -> Vec<(String, f64, bool)> {
    let mut list: Vec<(String, f64, bool)> = genres.into_iter()
        .filter(|g| g.1 >= 60.0)
        .map(|(name, s)| (name, s, false))
        .collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    list.truncate(if uncategorized >= 60.0 { 4 } else { 5 });
    if uncategorized >= 60.0 {
        list.push(("Uncategorized".to_string(), uncategorized, true));
    }
    list
}

/// "‹ 1–8 of 95 ›": the arrows and the text between them.
struct Pager {
    previous: Rectangle,
    next: Rectangle,
    text: String,
    text_x: i32,
}

/// The pages of a list, right-aligned at `right` in `row`: `shown` is the range of items
/// on the page, of `total`.
fn pager(fonts: &mut Fonts, row: &Rectangle, right: i32, shown: (usize, usize), total: usize) -> Pager {
    let text = format!("{}–{} of {}", shown.0 + 1, shown.1, total);
    let arrow = px(76.0);
    let next = rect![right + px(16.0) - arrow, row.min.y, right + px(16.0), row.max.y];
    let text_x = next.min.x - text_width(fonts, &SMALL, &text);
    let previous = rect![text_x - arrow, row.min.y, text_x, row.max.y];
    Pager { previous, next, text, text_x }
}

fn draw_pager(fb: &mut dyn Framebuffer, fonts: &mut Fonts, pager: &Pager, row: &Rectangle, previous: bool, next: bool) {
    let baseline = centered_baseline(fonts, &SMALL, row);
    draw_text(fb, fonts, &SMALL, &pager.text, pager.text_x, baseline, None, GRAY03);
    let icon = px(36.0);
    let color = |on: bool| if on { BLACK } else { GRAY10 };
    let cy = baseline - font(fonts, &SMALL).x_heights.1 as i32 / 2;
    draw_icon(fb, "chevron-left", icon, pt!(pager.previous.center().x, cy), color(previous));
    draw_icon(fb, "chevron-right", icon, pt!(pager.next.center().x, cy), color(next));
}

/// The books finished from `first` to `last`: those the statistics saw finished, and the
/// books marked finished before there were statistics (by when they were last opened).
pub fn finished_between(stats: &Stats, books: &[Info], first: NaiveDate, last: NaiveDate) -> usize {
    let (first_key, last_key) = (reading_stats::day_key(first), reading_stats::day_key(last));
    let mut count = stats.finished.values().filter(|d| **d >= first_key && **d <= last_key).count();
    for info in books {
        let Some(reader) = info.reader.as_ref().filter(|r| r.finished) else { continue };
        if stats.finished.contains_key(info.file.path.to_string_lossy().as_ref()) {
            continue;
        }
        let day = reader.opened.date();
        if day >= first && day <= last {
            count += 1;
        }
    }
    count
}

/// Bars of the time read, the current one black, the labels below, the goal dashed;
/// the values above the bars and the goal's own when `values`, and the days to come of
/// a week as dashed outlines. The Insights card and Insights.
pub fn draw_chart(fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: &Rectangle,
              buckets: &[(String, f64, bool, bool)], goal: f64, values: bool) {
    let max = buckets.iter().map(|b| b.1).fold(goal, f64::max).max(60.0);
    // Insights' own (`values`, wide) as big as its other labels, the cards' smaller.
    let wide = values && area.width() as i32 >= px(500.0);
    let (axis, axis_active) = if wide { (&CHART_AXIS, &CHART_AXIS_ACTIVE) } else { (&AXIS, &AXIS_ACTIVE) };
    let label_h = if wide { px(76.0) } else { px(64.0) };
    let slot = area.width() as f64 / buckets.len() as f64;
    let layout = values.then(|| value_layout(fonts, buckets, slot, axis_active)).flatten();
    let value_h = match layout {
        Some(ValueLayout::Staggered(style)) => {
            let cap = font(fonts, style.0).x_heights.1 as i32;
            2 * (cap + px(12.0)) + px(8.0)
        },
        _ if values => px(62.0),
        _ => px(10.0),
    };
    let base_y = area.max.y - label_h;
    let top = area.min.y + value_h;
    let height = (base_y - top) as f64;
    let bar_w = ((slot * if buckets.len() > 12 { 0.66 } else { 0.56 }).round() as i32).max(px(4.0));

    // The daily goal, dashed.
    let goal_y = (goal > 0.0).then(|| base_y - (height * goal / max).round() as i32);
    if let Some(y) = goal_y {
        let (dash, gap) = (px(14.0), px(10.0));
        let mut x = area.min.x;
        while x < area.max.x {
            fb.draw_rectangle(&rect![x, y, (x + dash).min(area.max.x), y + px(2.0)], GRAY05);
            x += dash + gap;
        }
    }
    // The values drawn: one that would overlap them is left out, but the current one.
    let mut drawn: Vec<Rectangle> = Vec::new();
    // The bars and the outlines, for the goal's label to go beside them.
    let mut marks: Vec<Rectangle> = Vec::new();

    // "M T W…" when "Mon Tue Wed…" doesn't fit (every bar has its label: not the days of
    // a month).
    let short = buckets.iter().all(|b| !b.0.is_empty()) &&
                buckets.iter().any(|b| text_width(fonts, axis_active, &b.0) + px(8.0) > slot as i32);
    for (i, (label, seconds, current, future)) in buckets.iter().enumerate() {
        let label = if short { label.chars().take(1).collect() } else { label.clone() };
        let cx = area.min.x + (slot * (i as f64 + 0.5)).round() as i32;
        if *seconds > 0.0 {
            let h = ((height * seconds / max).round() as i32).max(px(6.0));
            let bar = rect![cx - bar_w / 2, base_y - h, cx + bar_w - bar_w / 2, base_y];
            let color = if *current { BLACK } else { GRAY08 };
            rounded(fb, &bar, px(8.0).min(bar_w / 3), color, None);
            marks.push(bar);
            // The value: over the bar, or by turns in two rows at the top (a narrow chart),
            // never on the goal's line.
            let shown = match layout {
                Some(ValueLayout::Over(_)) | Some(ValueLayout::Staggered(_)) => true,
                Some(ValueLayout::Current(_)) => *current,
                None => false,
            };
            if let (true, Some(layout)) = (shown, layout) {
                let text = short_duration(*seconds);
                let (bold, regular) = layout.styles();
                let style = if *current { bold } else { regular };
                let w = text_width(fonts, style, &text);
                let cap = font(fonts, style).x_heights.1 as i32;
                let pad = px(6.0);
                let baseline = match layout {
                    ValueLayout::Staggered(_) => {
                        let row = if i % 2 == 0 { 1 } else { 0 };
                        area.min.y + cap + px(4.0) + row * (cap + px(12.0))
                    },
                    _ => {
                        let mut baseline = bar.min.y - px(14.0);
                        if let Some(y) = goal_y.filter(|&y| baseline - cap - pad <= y + px(2.0) && y <= baseline + pad) {
                            // Under the line when there's room down to the bar, else above it.
                            baseline = if bar.min.y - y - px(2.0) >= cap + 3 * pad { bar.min.y - px(10.0) } else { y - pad - px(2.0) };
                        }
                        baseline.max(area.min.y + cap + pad)
                    },
                };
                let back = rect![cx - w / 2 - pad, baseline - cap - pad, cx + w / 2 + pad, baseline + pad];
                fb.draw_rectangle(&back, WHITE);
                draw_text_centered(fb, fonts, style, &text, cx, baseline, if *current { BLACK } else { GRAY03 });
                drawn.push(back);
            }
        } else if !future {
            fb.draw_rectangle(&rect![cx - bar_w / 2, base_y - px(4.0), cx + bar_w - bar_w / 2, base_y], GRAY10);
        } else if values && buckets.len() <= 7 {
            let r = rect![cx - bar_w / 2, top + px(12.0), cx + bar_w - bar_w / 2, base_y];
            dashed_outline(fb, &r, GRAY08);
            marks.push(r);
        }
        if !label.is_empty() {
            let style = if *current { axis_active } else { axis };
            let baseline = base_y + px(16.0) + font(fonts, style).x_heights.1 as i32;
            draw_text_centered(fb, fonts, style, &label, cx, baseline, if *current { BLACK } else { GRAY03 });
        }
    }
    // The goal's own label, where it covers nothing: on the line at its right end (above,
    // then below it), at its left end, else at the top right of the chart after a dash, as
    // a legend (a week whose every day has its bar or its outline).
    if let Some(y) = goal_y.filter(|_| wide) {
        let text = format!("Goal: {}", short_duration(goal));
        let w = text_width(fonts, &SMALL, &text);
        let cap = font(fonts, &SMALL).x_heights.1 as i32;
        let pad = px(8.0);
        let free = |r: &Rectangle| r.min.y >= area.min.y &&
                                   !marks.iter().chain(drawn.iter()).any(|m| m.overlaps(r));
        let at = |x: i32, baseline: i32| rect![x - pad, baseline - cap - pad, x + w + pad, baseline + pad];
        let (left, right) = (area.min.x, area.max.x - w);
        let (above, below) = (y - px(14.0), y + px(16.0) + cap);
        let place = [(right, above), (right, below), (left, above), (left, below)].into_iter()
            .map(|(x, b)| (x, b, at(x, b)))
            .find(|(_, b, r)| free(r) && (*b < y || r.max.y < base_y));
        match place {
            Some((x, baseline, _)) => {
                draw_text(fb, fonts, &SMALL, &text, x, baseline, None, GRAY04);
            },
            None => {
                let (dash, gap) = (px(14.0), px(10.0));
                let legend_w = 2 * dash + gap + px(16.0) + w;
                let baseline = area.min.y + cap + pad;
                let spot = [area.max.x - legend_w, area.min.x].into_iter()
                    .find(|&x| free(&rect![x - pad, baseline - cap - pad, x + legend_w + pad, baseline + pad]));
                if let Some(x) = spot {
                    let cy = baseline - cap / 2;
                    let mut dx = x;
                    for _ in 0..2 {
                        fb.draw_rectangle(&rect![dx, cy, dx + dash, cy + px(2.0)], GRAY05);
                        dx += dash + gap;
                    }
                    draw_text(fb, fonts, &SMALL, &text, x + legend_w - w, baseline, None, GRAY04);
                } else {
                    // Crowded everywhere: on the line, over what's there.
                    fb.draw_rectangle(&at(right, above), WHITE);
                    draw_text(fb, fonts, &SMALL, &text, right, above, None, GRAY04);
                }
            },
        }
    }
    let line = px(2.0);
    hline(fb, area.min.x, area.max.x, base_y, line, GRAY08);
}

/// Where the values of a chart go, and their styles (the current one's, the others').
#[derive(Copy, Clone)]
enum ValueLayout {
    /// Each over its bar.
    Over((&'static Style, &'static Style)),
    /// Two rows at the top, by turns: each value has two bars' room.
    Staggered((&'static Style, &'static Style)),
    /// Only the current one's (the days of a month).
    Current((&'static Style, &'static Style)),
}

impl ValueLayout {
    fn styles(&self) -> (&'static Style, &'static Style) {
        match *self {
            ValueLayout::Over(s) | ValueLayout::Staggered(s) | ValueLayout::Current(s) => s,
        }
    }
}

/// The biggest values that fit: over the bars, else by turns in two rows (a narrow
/// chart, the Insights card), else only the current one.
fn value_layout(fonts: &mut Fonts, buckets: &[(String, f64, bool, bool)], slot: f64,
                axis_active: &'static Style) -> Option<ValueLayout> {
    let styles: [(&'static Style, &'static Style); 2] = [(axis_active, &SMALL), (&TINY_ACTIVE, &TINY)];
    let widest = |fonts: &mut Fonts, style: &Style| buckets.iter()
        .filter(|b| b.1 > 0.0)
        .map(|b| text_width(fonts, style, &short_duration(b.1)))
        .max();
    let slot = slot as i32;
    if buckets.len() <= 12 {
        for s in styles {
            match widest(fonts, s.0) {
                None => return None,
                Some(w) if w + px(12.0) <= slot => return Some(ValueLayout::Over(s)),
                _ => (),
            }
        }
        if widest(fonts, styles[1].0).is_some_and(|w| w + px(12.0) <= 2 * slot) {
            return Some(ValueLayout::Staggered(styles[1]));
        }
    }
    let current = buckets.iter().find(|b| b.2 && b.1 > 0.0)?;
    let text = short_duration(current.1);
    styles.into_iter().find(|s| text_width(fonts, s.0, &text) < slot * 6).map(ValueLayout::Current)
}

/// The outline of `r` in dashes: a day still to come.
fn dashed_outline(fb: &mut dyn Framebuffer, r: &Rectangle, color: Color) {
    // Short dashes on a narrow bar, so that its top reads as dashed too.
    let dash = (r.width() as i32 / 4).clamp(px(4.0), px(10.0));
    let (gap, t) = (dash * 3 / 4, px(2.0).max(1));
    let mut x = r.min.x;
    while x < r.max.x {
        let x1 = (x + dash).min(r.max.x);
        fb.draw_rectangle(&rect![x, r.min.y, x1, r.min.y + t], color);
        x += dash + gap;
    }
    let mut y = r.min.y;
    while y < r.max.y {
        let y1 = (y + dash).min(r.max.y);
        fb.draw_rectangle(&rect![r.min.x, y, r.min.x + t, y1], color);
        fb.draw_rectangle(&rect![r.max.x - t, y, r.max.x, y1], color);
        y += dash + gap;
    }
}

/// (label, seconds, is now, is to come) per bar of `period`: the days of the week or
/// the month, the months of the year.
pub fn chart_buckets(stats: &Stats, period: Period, today: NaiveDate) -> Vec<(String, f64, bool, bool)> {
    period_buckets(stats, period, today, today)
}

/// The bars of the period of `anchor`, today's black.
fn period_buckets(stats: &Stats, period: Period, anchor: NaiveDate, today: NaiveDate) -> Vec<(String, f64, bool, bool)> {
    let (first, last) = period_range(period, anchor);
    match period {
        Period::Week | Period::Month => {
            let mut day = first;
            let mut out = Vec::new();
            while day <= last {
                let label = if period == Period::Week {
                    day.format("%a").to_string()
                } else if day.day() % 7 == 1 {
                    day.day().to_string()
                } else {
                    String::new()
                };
                out.push((label, stats.seconds_on(day), day == today, day > today));
                day += Duration::days(1);
            }
            out
        },
        Period::Year => (1..=12u32).map(|m| {
            let start = NaiveDate::from_ymd_opt(anchor.year(), m, 1).unwrap();
            let (_, end) = period_range(Period::Month, start);
            let label = start.format("%b").to_string().chars().next().unwrap_or(' ').to_string();
            (label, stats.seconds_between(start, end), start <= today && today <= end, start > today)
        }).collect(),
    }
}

/// The same days of the period before the one of `anchor`: the current one isn't over yet.
fn previous_range(period: Period, anchor: NaiveDate, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let (first, last) = period_range(period, anchor);
    let elapsed = last.min(today) - first;
    let (pfirst, plast) = period_range(period, first - Duration::days(1));
    (pfirst, (pfirst + elapsed).min(plast))
}

/// The time read in the period so far, and the change from the same days of the period
/// before, in percent: none when there was hardly any reading then.
pub fn period_change(stats: &Stats, period: Period, today: NaiveDate) -> (f64, Option<i64>) {
    change_from_before(stats, period, today, today)
}

/// The same, for the period of `anchor`.
fn change_from_before(stats: &Stats, period: Period, anchor: NaiveDate, today: NaiveDate) -> (f64, Option<i64>) {
    let (first, last) = period_range(period, anchor);
    let (pfirst, plast) = previous_range(period, anchor, today);
    let now = stats.seconds_between(first, last);
    let before = stats.seconds_between(pfirst, plast);
    (now, (before >= 60.0).then(|| ((now - before) / before * 100.0).round() as i64))
}

pub fn period_noun(period: Period) -> &'static str {
    match period {
        Period::Week => "week",
        Period::Month => "month",
        Period::Year => "year",
    }
}

pub fn period_range(period: Period, day: NaiveDate) -> (NaiveDate, NaiveDate) {
    match period {
        Period::Week => {
            let first = day - Duration::days(day.weekday().num_days_from_monday() as i64);
            (first, first + Duration::days(6))
        },
        Period::Month => {
            let first = day.with_day(1).unwrap();
            let next = if day.month() == 12 {
                NaiveDate::from_ymd_opt(day.year() + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(day.year(), day.month() + 1, 1)
            }.unwrap();
            (first, next - Duration::days(1))
        },
        Period::Year => (NaiveDate::from_ymd_opt(day.year(), 1, 1).unwrap(),
                         NaiveDate::from_ymd_opt(day.year(), 12, 31).unwrap()),
    }
}

/// 0 (nothing) to 4 (the daily goal reached).
fn activity_level(seconds: f64, goal_minutes: u32) -> usize {
    if seconds < reading_stats::STREAK_SECONDS {
        return 0;
    }
    let goal = goal_minutes.max(1) as f64 * 60.0;
    match seconds / goal {
        r if r < 0.34 => 1,
        r if r < 0.67 => 2,
        r if r < 1.0 => 3,
        _ => 4,
    }
}

fn level_color(level: usize) -> Color {
    [GRAY13, GRAY11, GRAY08, GRAY05, BLACK][level.min(4)]
}

/// "an" before the numbers said with a vowel first (8, 11, 18, 80…), "a" before the others.
fn a_or_an(n: u32) -> &'static str {
    let digits = n.to_string();
    // 11 and 18, eleven and eighteen thousand…: by groups of three digits.
    let lead = digits.len() % 3 == 2 && (digits.starts_with("11") || digits.starts_with("18"));
    if digits.starts_with('8') || lead { "an" } else { "a" }
}

/// "2 books per month", "1 book every 2 months", "1 book per week".
fn yearly_pace(goal: u32) -> String {
    let plural = |n: u32| if n == 1 { "book" } else { "books" };
    if goal >= 52 {
        let n = (goal as f64 / 52.0).round().max(1.0) as u32;
        format!("{} {} per week", n, plural(n))
    } else if goal >= 12 {
        let n = (goal as f64 / 12.0).round() as u32;
        format!("{} {} per month", n, plural(n))
    } else {
        format!("1 book every {} months", (12.0 / goal.max(1) as f64).round() as u32)
    }
}

/// "8h 24m", "45m".
pub fn long_duration(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as i64;
    if minutes < 60 {
        format!("{}m", minutes)
    } else if minutes % 60 == 0 || minutes >= 6000 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}h {}m", minutes / 60, minutes % 60)
    }
}

/// "45m", "1.5h": for the small labels.
fn short_duration(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as i64;
    if minutes < 60 {
        format!("{}m", minutes)
    } else if minutes < 600 && minutes % 60 != 0 {
        format!("{:.1}h", minutes as f64 / 60.0)
    } else {
        format!("{}h", (minutes as f64 / 60.0).round() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_or_an_by_sound() {
        for n in [8, 11, 18, 80, 86, 800, 8000, 11000, 18500] {
            assert_eq!(a_or_an(n), "an", "{}", n);
        }
        for n in [1, 2, 7, 10, 12, 19, 100, 110, 180, 1100, 1800] {
            assert_eq!(a_or_an(n), "a", "{}", n);
        }
    }

    #[test]
    fn genres_without_time_go_and_uncategorized_is_last() {
        let genres: BTreeMap<String, f64> = [("History", 600.0), ("Poetry", 20.0), ("Fiction", 1800.0)]
            .into_iter().map(|(n, s)| (n.to_string(), s)).collect();
        let list = sorted_genres(genres, 36000.0);
        let names: Vec<&str> = list.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, ["Fiction", "History", "Uncategorized"]);
        assert!(list[2].2);
        assert!(sorted_genres(BTreeMap::new(), 10.0).is_empty());
    }

    #[test]
    fn earlier_periods() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let anchor = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        // A whole week before against the whole week before it.
        assert_eq!(previous_range(Period::Week, anchor, today),
                   (NaiveDate::from_ymd_opt(2026, 11, 23).unwrap(), NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()));
        // This week so far (Monday to Friday) against the same days of the last one.
        assert_eq!(previous_range(Period::Week, today, today),
                   (NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(), NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()));
        let stats = Stats::default();
        let year = period_buckets(&stats, Period::Year, NaiveDate::from_ymd_opt(2025, 5, 1).unwrap(), today);
        assert!(year.iter().all(|b| !b.2 && !b.3));
        let week = period_buckets(&stats, Period::Week, anchor, today);
        assert!(week.iter().all(|b| !b.2 && !b.3));
    }
}
