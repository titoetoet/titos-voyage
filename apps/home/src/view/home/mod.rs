//! Home screen: status bar, header, "continue reading" card, side navigation,
//! library grid and bottom navigation.

mod widgets;
mod backdrop;
pub(crate) use self::widgets::draw_cover;
pub mod feeds;
mod apps;
mod insights;
mod library;
mod cards;
mod art;
mod greetings;

use crate::document::prepared::layout_settings;
use std::fs;
use std::thread;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use std::path::{Path, PathBuf};
use fxhash::{FxHashMap, FxHashSet};
use lazy_static::lazy_static;
use anyhow::Error;
use crate::library::Library;
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::metadata::{Info, SortMethod, BookQuery, SimpleStatus, sort};
use crate::view::{View, Event, Hub, Bus, RenderQueue, RenderData};
use crate::view::{Id, ID_FEEDER, ViewId, EntryId, EntryKind, WebMode};
use crate::settings::LibraryMode;
use ::ui::home_layout::{self, Layout, Style, Block, BlockKind, Metrics};
use crate::view::common::{toggle_main_menu, toggle_battery_menu, toggle_clock_menu};
use crate::settings::{ButtonScheme, RotationLock};
use crate::view::common::{rlocate, locate_by_id};
use crate::view::keyboard::Keyboard;
use ::ui::kbd::Mode as KbdMode;
use crate::view::named_input::NamedInput;
use crate::view::menu::{Menu, MenuKind};
use crate::view::menu_entry::MenuEntry;
use crate::view::search_bar::SearchBar;
use crate::view::notification::Notification;
use crate::view::dialog::Dialog;
use crate::view::filler::Filler;
use crate::gesture::GestureEvent;
use crate::geom::{Rectangle, CycleDir};
use crate::input::{DeviceEvent, ButtonCode, ButtonStatus};
use crate::device::CURRENT_DEVICE;
use crate::document::book::{self, Book};
use crate::color::WHITE;
use crate::font::Fonts;
use crate::context::Context;
use self::widgets::{px, StatusBar, QuickPanel, ContinueCard, SideNav, LibraryPanel, PanelStyle, BottomNav};
use self::library::{LibraryHeader, RecentRow, FilterBar, RECENT_HEIGHT, FILTER_HEIGHT};
use self::widgets::{NAV_APPS, NAV_HOME, NAV_FEEDS};
use self::apps::{LauncherPanel, LauncherKind};
use self::insights::InsightsPanel;
use self::cards::{Greeting, ShortGreeting, ActivityStrip, Shortcuts, Shortcut, Tile, LibraryCard, Activity, Banner, Frame};
use self::feeds::{FeedsPanel, FeedTab, FeedsAction, build_rows, paginate, updated_label};
use crate::helpers::fold;
use rand_core::{RngCore, SeedableRng};
use rand_xoshiro::Xoroshiro128Plus;
use crate::feeds::{FeedStore, FetchResult, Item, article_html, feed_catalog, fetch as fetch_feed, fetch_article, make_thumb, prefetch_articles};
pub use self::widgets::QuickAction;
pub(crate) use self::widgets::QuickPanel as HomeQuickPanel;

pub const TRASH_DIRNAME: &str = ".trash";

// Heights of the status bar and of the bottom navigation, at 300 DPI.
const STATUS_HEIGHT: f32 = crate::view::ui::STATUS_BAR_HEIGHT;
const NAV_HEIGHT: f32 = 172.0;

// Size of the cached cover images, in pixels.
const COVER_WIDTH: f32 = 300.0;
const COVER_HEIGHT: f32 = 400.0;

lazy_static! {
    // Decoding several documents at once is slow on the device: one at a time.
    static ref EXCLUSIVE_ACCESS: Mutex<u8> = Mutex::new(0);
    // Covers being generated.
    static ref PENDING_COVERS: Mutex<FxHashSet<PathBuf>> = Mutex::new(FxHashSet::default());
}

/// What the bottom navigation selects.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Continue reading card + library.
    Home,
    /// The Library screen: every book, as covers or as a list, with filters.
    Library,
    /// Folder browser, full width.
    Files,
    /// RSS / Atom articles.
    Feeds,
}

/// What the side navigation selects.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Section {
    Library,
    Collections,
    /// Books with highlights (without a note).
    Highlights,
    /// Books with notes: the highlights a note was written on.
    Annotations,
    /// Reading statistics.
    Insights,
    History,
}

/// Status filter of the library grid.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Tab {
    All,
    Reading,
    New,
    Finished,
    /// Books with a heart.
    Favorites,
}

impl Tab {
    /// Whether the filter keeps the book.
    pub fn keeps(self, info: &Info) -> bool {
        match self {
            Tab::All => true,
            Tab::Reading => info.simple_status() == SimpleStatus::Reading,
            Tab::New => info.simple_status() == SimpleStatus::New,
            Tab::Finished => info.simple_status() == SimpleStatus::Finished,
            Tab::Favorites => info.favorite,
        }
    }
}

/// Requests sent by the home screen panels to the home view.
#[derive(Debug, Clone)]
pub enum Action {
    Mode(Mode),
    /// The bottom bar's Home, tapped on Home: back to its start, or a greeting when there.
    HomeAgain,
    Section(Section),
    /// A list of the side navigation in a screen of its own, like the Library screen:
    /// from the dashboard layout, which has no side navigation.
    OpenList(Section),
    Tab(Tab),
    /// Covers or list, in the Library screen.
    LibraryStyle(PanelStyle),
    OpenDir(PathBuf),
    Search,
    BookMenu(Box<Info>, Rectangle),
    AppsMenu(Rectangle),
    ToolsMenu(Rectangle),
    /// Shows or hides the quick settings.
    QuickPanel,
    Quick(QuickAction),
    /// Chapter title and the opening words of the page at a reading position.
    Chapter(PathBuf, usize, String, String),
    Feeds(FeedsAction),
    /// From the fetching thread: one feed was downloaded.
    FeedFetched(Box<FetchResult>),
    /// From the fetching thread: every feed was tried.
    FeedsDone { failed: usize, total: usize, error: Option<String> },
    /// From the fetching thread: new thumbnails are on disk.
    FeedThumbs,
    /// From the article thread: the full text of an article was downloaded, or not.
    ArticleFetched(String),
    /// Articles were downloaded in the background: their rows now say Offline.
    ArticlesPrefetched,
    /// An article opened elsewhere (Search): read, in Home's store (one store, not two that
    /// save over each other).
    ArticleRead(String),
    /// Wi-Fi is on (the Kindle was started or woken): the feeds, if the last fetch is old.
    FeedsCheck,
}

/// Feeds are fetched again when the tab is opened after this long, in seconds.
const FEEDS_MAX_AGE: i64 = 30 * 60;
/// The feed thread makes at most this many thumbnails per update.
const MAX_THUMBS: usize = 60;
/// Threads making the thumbnails.
const THUMB_WORKERS: usize = 3;

/// Feed items waiting for their thumbnail.
#[derive(Default)]
struct ThumbQueue {
    heap: std::collections::BinaryHeap<ByDate>,
    seen: FxHashSet<String>,
    /// Thumbnails taken off the queue.
    taken: usize,
    /// No more items will come.
    closed: bool,
}

/// Orders items by publication date.
struct ByDate(Item);

impl PartialEq for ByDate {
    fn eq(&self, other: &Self) -> bool { self.0.published == other.0.published }
}
impl Eq for ByDate {}
impl PartialOrd for ByDate {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for ByDate {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.0.published.cmp(&other.0.published) }
}

/// Newest item waiting for a thumbnail; waits for the feeds still downloading.
/// `None` once `MAX_THUMBS` were taken, or when everything is done.
/// Marks an article read in the store on disk, when no Home holds one (`Action::ArticleRead`).
pub fn mark_article_read(id: &str) {
    let mut store = FeedStore::load();
    if let Some(item) = store.item_mut(id).filter(|item| !item.read) {
        item.read = true;
        store.save_items();
    }
}

fn queue_pop(queue: &(Mutex<ThumbQueue>, Condvar)) -> Option<Item> {
    let (lock, cvar) = queue;
    let mut queue = lock.lock().unwrap();
    loop {
        if queue.taken >= MAX_THUMBS {
            return None;
        }
        if let Some(ByDate(item)) = queue.heap.pop() {
            queue.taken += 1;
            return Some(item);
        }
        if queue.closed {
            return None;
        }
        queue = cvar.wait(queue).unwrap();
    }
}

/// An item of the library grid.
#[derive(Debug, Clone)]
pub enum Entry {
    Book(Info),
    Dir { path: PathBuf, name: String, count: usize },
    Parent(PathBuf),
}

#[derive(Debug)]
pub struct Home {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    // Number of children that make up the screen (the others are overlays).
    base_len: usize,
    mode: Mode,
    /// Read when Titos starts (the Settings app restarts it): `None` for the classic layout,
    /// else the cards' layout (`ui::home_layout`), Titos' or a downloaded one.
    layout: Option<Layout>,
    section: Section,
    /// What the Library screen lists: every book, or a list opened from the dashboard.
    library_section: Section,
    tab: Tab,
    search_visible: bool,
    query: Option<BookQuery>,
    query_text: String,
    sort_method: SortMethod,
    reverse_order: bool,
    // Covers or list, in the Library screen.
    library_style: PanelStyle,
    current_directory: PathBuf,
    entries: Vec<Entry>,
    current_page: usize,
    pages_count: usize,
    focus: Option<ViewId>,
    target_document: Option<PathBuf>,
    // Chapter titles, by book and reading position.
    chapters: FxHashMap<(PathBuf, usize), (String, String)>,
    chapter_requests: FxHashSet<(PathBuf, usize)>,
    // Set by `set_mode` for the next rebuild: the status bar and the header stay as
    // they are on screen, only what's below them is redrawn. Every other rebuild
    // (coming back from the reader…) redraws everything.
    keep_header: bool,
    // Feeds, loaded when the tab is first opened.
    feeds: Option<FeedStore>,
    feed_tab: FeedTab,
    feed_category: Option<String>,
    // Folded search query, when searching the feeds.
    feed_query: Option<String>,
    feed_pages: Vec<Vec<feeds::Row>>,
    feed_page: usize,
    feeds_fetching: bool,
    // The update was asked for (refresh button): failures are reported.
    feeds_manual: bool,
    feeds_last_fetch: Option<i64>,
    feeds_status: String,
    /// The article whose page is being downloaded, to be opened when it's in.
    article_loading: Option<String>,
    /// `article_loading` comes from the reader's Next: it replaces the article shown.
    article_replace: bool,
    /// The next article in `article_queue`, downloading while the one before is read.
    article_prefetch: Option<String>,
    /// The articles of the list an article was opened from, in order: turning the page past
    /// the end of one opens the next (the list itself may lose it, e.g. Unread).
    article_queue: Vec<String>,
    /// Picks the books of Home's first shelf: a new one each time Home is come back to.
    shelf_seed: u64,
}

impl Home {
    pub fn new(rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Result<Home, Error> {
        let selected_library = context.settings.selected_library;
        let sort_method = context.settings.libraries[selected_library].sort_method;
        let reverse_order = sort_method.reverse_order();
        context.library.sort(sort_method, reverse_order);

        let mut home = Home {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            base_len: 0,
            mode: Mode::Home,
            layout: ::ui::home_layout::load(&context.settings.home.layout),
            section: Section::Library,
            library_section: Section::Library,
            tab: Tab::All,
            search_visible: false,
            query: None,
            query_text: String::new(),
            sort_method,
            reverse_order,
            library_style: PanelStyle::Grid,
            current_directory: context.library.home.clone(),
            entries: Vec::new(),
            current_page: 0,
            pages_count: 0,
            focus: None,
            target_document: None,
            chapters: FxHashMap::default(),
            chapter_requests: FxHashSet::default(),
            keep_header: false,
            feeds: None,
            feed_tab: FeedTab::Today,
            feed_category: None,
            feed_query: None,
            feed_pages: Vec::new(),
            feed_page: 0,
            feeds_fetching: false,
            feeds_manual: false,
            feeds_last_fetch: remembered_feeds_fetch(),
            feeds_status: String::new(),
            article_loading: None,
            article_replace: false,
            article_prefetch: None,
            article_queue: Vec::new(),
            shelf_seed: context.rng.next_u64(),
        };

        home.rebuild(hub, &mut RenderQueue::new(), context);
        rq.add(RenderData::new(home.id, rect, UpdateMode::Full));
        // An app's bottom bar asked for a tab before quitting (`ui::open_titos`).
        match crate::view::ui::take_titos_open_mode() {
            Some(NAV_FEEDS) => { hub.send(Event::Home(Action::Mode(Mode::Feeds))).ok(); },
            Some(NAV_APPS) => {
                let nav = rect![rect.min.x, rect.max.y - px(NAV_HEIGHT), rect.max.x, rect.max.y];
                let anchor = crate::view::ui::BottomNav::titos(None).item_rect(&nav, NAV_APPS);
                hub.send(Event::Home(Action::AppsMenu(anchor))).ok();
            },
            _ => (),
        }
        Ok(home)
    }

    // ---------------------------------------------------------------- Layout

    /// Recreates the screen views from the current state, keeping the overlays.
    ///
    /// Every component is made by one function, whatever the layout: the layouts
    /// (`[home] layout`, and the Library and Feed screens) only choose which ones are
    /// shown, and where.
    fn rebuild(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let overlays = self.children.split_off(self.base_len.min(self.children.len()));
        self.children.clear();
        widgets::set_wibu(self.layout.as_ref().is_some_and(|l| l.style == Style::Wibu));

        // The dashboard has no list: searching happens in the Library screen.
        if self.dashboard_layout() && self.mode == Mode::Home && self.search_visible {
            self.mode = Mode::Library;
            self.library_section = Section::Library;
        }

        let rect = self.rect;
        let (books, _) = context.library.list(&context.library.home, None, false);
        let status_h = px(STATUS_HEIGHT);
        let search_h = px(136.0);

        let mut y = rect.min.y;
        let status_bar = StatusBar::new(rect![rect.min.x, y, rect.max.x, y + status_h], context);
        self.children.push(Box::new(status_bar) as Box<dyn View>);
        y += status_h;

        if self.search_visible {
            let margin = px(40.0);
            let bar_rect = rect![rect.min.x + margin, y + px(26.0), rect.max.x - margin, y + search_h];
            let placeholder = if self.mode == Mode::Feeds { "Search articles" } else { "Title, author, series" };
            let search_bar = SearchBar::new(bar_rect, ViewId::HomeSearchInput,
                                            placeholder, &self.query_text, context);
            // White margins around the search bar.
            self.children.push(Box::new(Filler::new(rect![rect.min.x, y, rect.max.x, y + search_h], WHITE)) as Box<dyn View>);
            self.children.push(Box::new(search_bar) as Box<dyn View>);
            y += search_h;
        }

        let nav_top = rect.max.y - px(NAV_HEIGHT);
        let area = rect![rect.min.x, y, rect.max.x, nav_top];
        // The picture behind the panels: Titos' on the classic home screen (the dashboard has
        // its own drawing, beside the greeting), one of the user's on both.
        let picture = &context.settings.home.picture;
        backdrop::set(self.mode == Mode::Home && !self.search_visible
                      && (!self.dashboard_layout() || backdrop::is_users(picture)), &rect, picture);
        match self.mode {
            Mode::Library => self.place_library_screen(area, books, hub, context),
            Mode::Feeds => {
                self.children.push(Box::new(FeedsPanel::new(area, self.feed_tab)) as Box<dyn View>);
            },
            Mode::Home if self.shows_dashboard() => self.place_cards(area, books, hub, context),
            _ => self.place_classic(area, books, hub, context),
        }

        // The global search (books, highlights, notes, saved articles) is the bar's round
        // button on Home: the Library and Feed screens have their own search.
        let nav = BottomNav::new(rect![rect.min.x, nav_top, rect.max.x, rect.max.y], self.nav_index())
            .with_search(self.mode == Mode::Home && !self.search_visible);
        // Wibu's Home: the icon pack's drawing in the bottom left corner, left of the bar.
        let nav = if self.shows_dashboard() && self.layout.as_ref().is_some_and(|l| l.corner_art) {
            nav.with_art(art::CORNER)
        } else {
            nav
        };
        self.children.push(Box::new(nav) as Box<dyn View>);
        self.base_len = self.children.len();
        self.children.extend(overlays);

        // The whole area gets redrawn below: a separate panel update would make that
        // redraw wait for the e-ink refresh of the panel (~0.3 s).
        if self.mode == Mode::Feeds {
            self.refresh_feeds(false, &mut RenderQueue::new());
        } else if self.panel_index().is_some() {
            self.refresh_entries(false, hub, &mut RenderQueue::new(), context);
        }
        let top = if std::mem::take(&mut self.keep_header) && !self.search_visible {
            rect.min.y + status_h
        } else {
            rect.min.y
        };
        rq.add(RenderData::new(self.id, rect![rect.min.x, top, rect.max.x, rect.max.y], UpdateMode::Gui));
        if self.mode == Mode::Feeds {
            self.fetch_feeds_if_stale(hub, rq, context);
        }
    }

    // ------------------------------------------------------------ Components

    /// The "continue reading" card: the book opened last, laid out in the background so
    /// that "Read" is instant.
    fn continue_card(&mut self, rect: Rectangle, books: &[Info], hub: &Hub, context: &mut Context) -> ContinueCard {
        let info = continue_reading(books);
        if let Some(info) = info.as_ref() {
            let path = context.library.home.join(&info.file.path);
            let settings = layout_settings(info.reader.as_ref(), &context.settings, context.display.dims);
            let page = info.reader.as_ref().map_or(0, |r| r.current_page);
            context.prepared.prepare_in_background(path, settings, page);
        }
        let cover = info.as_ref().map(|info| self.cover(info, hub, context));
        let chapter = info.as_ref().and_then(|info| self.chapter(info, hub, context));
        ContinueCard::new(rect, info, cover, chapter)
    }

    /// The books added lately.
    fn recent_row(&self, rect: Rectangle, books: &[Info], hub: &Hub, context: &Context) -> RecentRow {
        let recent = library::recently_added(books);
        let covers = recent.iter().map(|info| Some(self.cover(info, hub, context))).collect();
        RecentRow::new(rect, recent, covers)
    }

    /// The first books of the library grid, with its filters.
    fn library_card(&self, rect: Rectangle, books: Vec<Info>, hub: &Hub, context: &Context) -> LibraryCard {
        let covers = LibraryCard::candidates(&books).into_iter()
            .map(|info| (info.file.path.clone(), self.cover(info, hub, context)))
            .collect();
        LibraryCard::new(rect, books, covers, self.tab)
    }

    fn shortcuts(&self, rect: Rectangle, books: &[Info]) -> Shortcuts {
        Shortcuts::new(rect, books.iter().map(highlights_count).sum(), books.iter().map(notes_count).sum())
    }

    // ------------------------------------------------------------ Layouts

    /// Classic: the rail on the left, from top to bottom; on its right the greeting and the
    /// "continue reading" card when there's room, then what the rail selects (Home's two shelves,
    /// History…), and the Activity strip at the bottom. Folders alone in Files.
    /// The greeting, the card, the shelves and the strip share one left and one right edge.
    fn place_classic(&mut self, area: Rectangle, books: Vec<Info>, hub: &Hub, context: &mut Context) {
        const GREETING_HEIGHT: f32 = 150.0;
        const CARD_HEIGHT: f32 = 340.0;
        // The panel below the card keeps at least this much, or the card is left out. Upright,
        // less: one shelf (the books added lately) is enough beside the book being read, and the
        // Voyage's shorter screen (1448 pixels) has ~510 left there; on its side (landscape) the
        // panel keeps its room.
        const PANEL_MIN_HEIGHT: f32 = 640.0;
        const PANEL_MIN_HEIGHT_UPRIGHT: f32 = 440.0;
        let mut panel_rect = area;
        if self.mode != Mode::Files {
            let side_w = px(widgets::RAIL_WIDTH).min(area.width() as i32 / 4);
            let side = SideNav::new(rect![area.min.x, area.min.y, area.min.x + side_w, area.max.y]);
            self.children.push(Box::new(side) as Box<dyn View>);
            panel_rect.min.x += side_w;
        }
        // The shelves' own margin, for the edges to line up.
        let margin = widgets::HOME_MARGIN;
        let (x0, x1) = (panel_rect.min.x + px(margin), panel_rect.max.x - px(margin));
        // At the bottom, Home's Activity strip, whatever the rail selects (as the card).
        if self.mode == Mode::Home && !self.search_visible {
            let bottom = panel_rect.max.y - px(20.0);
            let top = bottom - px(ActivityStrip::HEIGHT);
            self.children.push(Box::new(backdrop::Backdrop::new(rect![panel_rect.min.x, top - px(16.0), panel_rect.max.x, panel_rect.max.y])) as Box<dyn View>);
            self.children.push(Box::new(ActivityStrip::new(rect![x0, top, x1, bottom])) as Box<dyn View>);
            panel_rect.max.y = top - px(16.0);
        }

        let header_h = px(24.0) + px(GREETING_HEIGHT) + px(CARD_HEIGHT) + px(20.0);
        let upright = area.height() > area.width();
        let panel_min = px(if upright { PANEL_MIN_HEIGHT_UPRIGHT } else { PANEL_MIN_HEIGHT });
        let show_header = self.mode == Mode::Home && !self.search_visible &&
                          panel_rect.height() as i32 - header_h >= panel_min;
        if show_header {
            let mut y = panel_rect.min.y;
            // Behind the greeting, the card's rounded corners, and on both sides: the picture.
            self.children.push(Box::new(backdrop::Backdrop::new(rect![panel_rect.min.x, y, panel_rect.max.x,
                                                                      y + header_h])) as Box<dyn View>);
            // "Good afternoon," and a line under it, the mountains of the drawing on the right.
            y += px(24.0);
            self.children.push(Box::new(ShortGreeting::new(rect![x0, y, x1, y + px(GREETING_HEIGHT)])) as Box<dyn View>);
            y += px(GREETING_HEIGHT);
            let card = self.continue_card(rect![x0, y, x1, y + px(CARD_HEIGHT)], &books, hub, context);
            self.children.push(Box::new(card) as Box<dyn View>);
            panel_rect.min.y = y + px(CARD_HEIGHT) + px(20.0);
        }

        // The panel shows what the side navigation selects, like a tab.
        if self.shows_insights() {
            self.children.push(Box::new(InsightsPanel::new(panel_rect, books)) as Box<dyn View>);
        } else {
            self.children.push(Box::new(self.home_panel(panel_rect)) as Box<dyn View>);
        }
    }

    /// The Library screen: header, the books added lately, filters, books. Or Insights,
    /// or the books with highlights or notes, opened from the dashboard.
    fn place_library_screen(&mut self, area: Rectangle, books: Vec<Info>, hub: &Hub, context: &mut Context) {
        // Under the Recently Added row and the filters, the books keep at least this much, at
        // 300 DPI, or the row is left out. Upright, the wide cards and a row of covers: the
        // Oasis has ~850 there, the Voyage ~620. On its side, a row of covers: the Oasis has
        // ~440, the Voyage ~250.
        const LIBRARY_PANEL_MIN_HEIGHT: f32 = 700.0;
        const LIBRARY_PANEL_MIN_HEIGHT_SIDE: f32 = 350.0;
        let mut y = area.min.y;
        let section = self.library_section;
        if !self.search_visible && section == Section::Insights {
            // Its own header: the period tabs are on its right.
            let panel = InsightsPanel::new(rect![area.min.x, y, area.max.x, area.max.y], books).screen();
            self.children.push(Box::new(panel) as Box<dyn View>);
            return;
        }
        if !self.search_visible {
            let h = px(crate::view::ui::HEADER_HEIGHT);
            let (title, count) = match section {
                Section::Highlights => (HIGHLIGHTS_TITLE, books.iter().filter(|i| in_section(Section::Highlights, i)).count()),
                Section::Annotations => (ANNOTATIONS_TITLE, books.iter().filter(|i| in_section(Section::Annotations, i)).count()),
                Section::History => ("History", books.iter().filter(|i| in_section(Section::History, i)).count()),
                Section::Insights => ("Insights", books.len()),
                _ => ("Library", books.len()),
            };
            let header = if section == Section::Collections {
                let n = context.library.list(&context.library.home, None, true).1.len();
                LibraryHeader::with_subtitle(rect![area.min.x, y, area.max.x, y + h], "Collections",
                                             Some(format!("{} collection{}", n, if n == 1 { "" } else { "s" })))
            } else {
                LibraryHeader::new(rect![area.min.x, y, area.max.x, y + h], title,
                                   (section != Section::Insights).then_some(count))
            };
            self.children.push(Box::new(header) as Box<dyn View>);
            y += h;
            // Its books, the filters and a page of the others (wide cards and a row of
            // covers): without room for them all (a short screen), the books alone.
            let room = area.max.y - y - px(RECENT_HEIGHT) - px(FILTER_HEIGHT);
            let min = if area.height() > area.width() { LIBRARY_PANEL_MIN_HEIGHT } else { LIBRARY_PANEL_MIN_HEIGHT_SIDE };
            if self.shows_recent_row(books.len()) && room >= px(min) {
                let h = px(RECENT_HEIGHT);
                let row = self.recent_row(rect![area.min.x, y, area.max.x, y + h], &books, hub, context);
                if !row.is_empty() {
                    self.children.push(Box::new(row) as Box<dyn View>);
                    y += h;
                }
            }
        }
        // Collections: the folders, without the books' filters.
        if section == Section::Collections {
            let panel = LibraryPanel::with_style(rect![area.min.x, y, area.max.x, area.max.y], Tab::All, self.library_style).plain();
            self.children.push(Box::new(panel) as Box<dyn View>);
            return;
        }
        let h = px(FILTER_HEIGHT);
        let listed: Vec<Info> = books.into_iter().filter(|i| in_section(section, i)).collect();
        let bar = FilterBar::new(rect![area.min.x, y, area.max.x, y + h], self.tab,
                                 library::filter_counts(&listed), library::sort_label(self.sort_method),
                                 self.library_style);
        self.children.push(Box::new(bar) as Box<dyn View>);
        y += h;

        let panel = LibraryPanel::with_style(rect![area.min.x, y, area.max.x, area.max.y], self.tab, self.library_style);
        self.children.push(Box::new(panel) as Box<dyn View>);
    }

    /// The cards' layouts (the dashboard, Wibu, downloaded ones): each block of the layout's
    /// file where `ui::home_layout::place` puts it, on the picture behind them (`Backdrop`).
    /// A drawing the icon pack doesn't have is left out, its room to the others.
    fn place_cards(&mut self, area: Rectangle, books: Vec<Info>, hub: &Hub, context: &mut Context) {
        // Cloned: the cards are made by `self`.
        let Some(layout) = self.layout.clone() else { return };
        self.children.push(Box::new(backdrop::Backdrop::new(area)) as Box<dyn View>);
        let metrics = Metrics { px: &|v| px(v), card_inset: widgets::card_inset() };
        let shown = |b: &Block| b.kind != BlockKind::Art || b.art.as_deref().and_then(art_slot).is_some_and(art::has);
        let placed = home_layout::place(&layout, area, &metrics, &shown);
        // The library card takes the books: made last.
        let mut library = None;
        for p in &placed {
            let r = p.rect;
            let slot = p.block.art.as_deref().and_then(art_slot);
            let view: Box<dyn View> = match p.block.kind {
                BlockKind::Greeting => Box::new(Greeting::new(r, &books, context.settings.home.picture == backdrop::TITOS)),
                BlockKind::Banner => Box::new(Banner::new(r, &context.settings.home.name)),
                BlockKind::Reading => {
                    let mut card = self.continue_card(r, &books, hub, context);
                    if let Some(heading) = &p.block.heading {
                        card = card.with_heading("logo", heading);
                    }
                    if let Some(slot) = slot {
                        card = card.with_art(slot);
                    }
                    Box::new(card)
                },
                BlockKind::Shortcuts if p.block.apps.is_empty() => Box::new(self.shortcuts(r, &books)),
                BlockKind::Shortcuts => {
                    let tiles = p.block.apps.iter().filter_map(|a| shortcut_tile(a)).collect();
                    let row = Shortcuts::with_tiles(r, tiles);
                    Box::new(if p.block.icons_only { row.icons_only() } else { row })
                },
                BlockKind::Library => {
                    library = Some((r, p.block.filters, p.in_card));
                    continue;
                },
                BlockKind::Activity => {
                    let activity = Activity::new(r, &books);
                    Box::new(if let Some(slot) = slot { activity.with_art(slot) } else { activity })
                },
                BlockKind::Recent if p.in_card => Box::new(self.recent_row(r, &books, hub, context).frameless()),
                BlockKind::Recent => Box::new(self.recent_row(r, &books, hub, context).card()),
                BlockKind::Suggestions => {
                    let picks = self.suggestions(&books);
                    let covers = picks.iter().map(|info| Some(self.cover(info, hub, context))).collect();
                    let row = RecentRow::new(r, picks, covers)
                        .titled("sparkle", "Suggestions", "Every book has been opened.", 4);
                    Box::new(if p.in_card { row.frameless() } else { row.card() })
                },
                BlockKind::Art => match slot {
                    Some(slot) => Box::new(art::Art::new(r, slot)),
                    None => continue,
                },
                BlockKind::Card => Box::new(Frame::new(r, p.dividers.clone())),
                _ => continue,
            };
            self.children.push(view);
        }
        if let Some((r, filters, in_card)) = library {
            let mut card = self.library_card(r, books, hub, context);
            if !filters {
                card = card.without_filters();
            }
            if in_card {
                card = card.frameless();
            }
            self.children.push(Box::new(card) as Box<dyn View>);
        }
    }

    /// Books never opened, a few of them, picked anew each time Home is come back to.
    fn suggestions(&self, books: &[Info]) -> Vec<Info> {
        let mut new: Vec<Info> = books.iter().filter(|i| Tab::New.keeps(i)).cloned().collect();
        let mut rng = Xoroshiro128Plus::seed_from_u64(self.shelf_seed);
        for i in (1..new.len()).rev() {
            new.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
        }
        new.truncate(4);
        new
    }

    fn dashboard_layout(&self) -> bool {
        self.layout.is_some()
    }

    fn shows_dashboard(&self) -> bool {
        self.dashboard_layout() && self.mode == Mode::Home && !self.search_visible
    }

    /// A list of the side navigation in the Library screen (the dashboard's shortcuts).
    fn open_list(&mut self, section: Section, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.close_overlays(hub, rq, context);
        self.keep_header = !self.search_visible;
        self.search_visible = false;
        self.query = None;
        self.query_text.clear();
        self.mode = Mode::Library;
        self.library_section = section;
        self.tab = Tab::All;
        self.current_directory = context.library.home.clone();
        self.current_page = 0;
        self.rebuild(hub, rq, context);
    }

    fn set_library_style(&mut self, style: PanelStyle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if style == self.library_style {
            return;
        }
        self.library_style = style;
        // The same books stay in view: the page that holds the first one.
        let first = self.page_indices(self.current_page).first().copied().unwrap_or(0);
        if let Some(index) = self.panel_index() {
            let rect = *self.child(index).rect();
            let panel = if self.mode == Mode::Home {
                self.home_panel(rect)
            } else {
                let panel = LibraryPanel::with_style(rect, self.tab, style);
                if self.effective_section() == Section::Collections { panel.plain() } else { panel }
            };
            self.children[index] = Box::new(panel) as Box<dyn View>;
            self.current_page = self.page_of(first);
            self.refresh_entries(false, hub, rq, context);
        }
    }

    /// Selected item of the bottom navigation.
    fn nav_index(&self) -> Option<usize> {
        match self.mode {
            Mode::Feeds => Some(NAV_FEEDS),
            Mode::Home if !self.search_visible => Some(NAV_HOME),
            _ => None,
        }
    }

    fn shows_insights(&self) -> bool {
        self.section == Section::Insights && !self.search_visible && self.mode != Mode::Files
    }

    /// Puts the statistics or the library grid in the panel on the right, in the same
    /// place: the rest of the screen stays.
    fn swap_panel(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let index = self.children[..self.base_len].iter()
            .position(|c| c.is::<LibraryPanel>() || c.is::<InsightsPanel>());
        let Some(index) = index else {
            self.rebuild(hub, rq, context);
            return;
        };
        let rect = *self.child(index).rect();
        if self.shows_insights() {
            let (books, _) = context.library.list(&context.library.home, None, false);
            let panel = InsightsPanel::new(rect, books);
            rq.add(RenderData::new(panel.id(), rect, UpdateMode::Gui));
            self.children[index] = Box::new(panel) as Box<dyn View>;
        } else {
            self.children[index] = Box::new(self.home_panel(rect)) as Box<dyn View>;
            self.refresh_entries(true, hub, rq, context);
        }
    }

    /// Home's books: the library's shelves, under the card; another section of the side
    /// navigation as covers or a list, as chosen (on Home or on the Library screen).
    fn home_panel(&self, rect: Rectangle) -> LibraryPanel {
        if self.home_shelves() {
            return LibraryPanel::for_home(rect, Tab::All, false).bare();
        }
        LibraryPanel::for_home(rect, self.tab, self.library_style == PanelStyle::List)
    }

    /// Home's library: its shelves, without heading.
    fn home_shelves(&self) -> bool {
        self.mode == Mode::Home && self.section == Section::Library &&
        !self.search_visible && !self.browsing_folders()
    }

    fn panel_index(&self) -> Option<usize> {
        self.children[..self.base_len].iter().position(|c| c.is::<LibraryPanel>())
    }

    /// How many books a page holds, and how far a page turn goes: a page further with
    /// the plain grid and the list, two books with the Library screen's wide cards.
    fn paging(&self) -> (usize, usize) {
        self.panel_index()
            .and_then(|i| self.child(i).downcast_ref::<LibraryPanel>())
            .map_or((1, 1), |panel| {
                let capacity = panel.capacity().max(1);
                (capacity, panel.page_step().unwrap_or(capacity).clamp(1, capacity))
            })
    }

    /// The entries on page `page`. With the wide cards, a page starts two books after the
    /// one before, and the last books are followed by the first ones (A B / C D E F G, then
    /// C D / E F G H I…, until A B come back).
    fn page_indices(&self, page: usize) -> Vec<usize> {
        let (capacity, step) = self.paging();
        let len = self.entries.len();
        if step == capacity || len <= capacity {
            let lower = (page * capacity).min(len);
            return (lower..(lower + capacity).min(len)).collect();
        }
        (0..capacity).map(|i| (page * step + i) % len).collect()
    }

    /// The page that holds entry `index` (the first one where it is, with the wide cards).
    fn page_of(&self, index: usize) -> usize {
        let (capacity, step) = self.paging();
        if step < capacity && self.entries.len() <= capacity { 0 } else { index / step }
    }

    fn pages_for(&self, len: usize) -> usize {
        let (capacity, step) = self.paging();
        if len == 0 { 0 } else if len <= capacity { 1 } else { len.div_ceil(step) }
    }

    // ---------------------------------------------------------------- Data

    /// What's listed: the Library screen has every book, or the list opened from the
    /// dashboard, whatever the side navigation selects.
    fn effective_section(&self) -> Section {
        if self.mode == Mode::Library { self.library_section } else { self.section }
    }

    fn browsing_folders(&self) -> bool {
        self.mode == Mode::Files || self.effective_section() == Section::Collections
    }

    fn all_books(&self, context: &Context) -> Vec<Info> {
        let (files, _) = context.library.list(&context.library.home, self.query.as_ref(), false);
        files
    }

    fn compute_entries(&self, context: &Context) -> Vec<Entry> {
        let tab_ok = |info: &Info| self.tab.keeps(info);

        if self.browsing_folders() {
            let home = &context.library.home;
            let dir = &self.current_directory;
            let (files, dirs) = context.library.list(dir, self.query.as_ref(), false);
            let relat_dir = dir.strip_prefix(home).unwrap_or(dir).to_path_buf();
            let mut entries = Vec::new();
            if dir != home {
                if let Some(parent) = dir.parent() {
                    entries.push(Entry::Parent(parent.to_path_buf()));
                }
            }
            for path in dirs {
                let relat = path.strip_prefix(home).unwrap_or(&path).to_path_buf();
                let count = files.iter().filter(|info| info.file.path.starts_with(&relat)).count();
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                entries.push(Entry::Dir { path, name, count });
            }
            entries.extend(files.into_iter()
                                .filter(|info| info.file.path.parent() == Some(relat_dir.as_path()))
                                .filter(|info| tab_ok(info))
                                .map(Entry::Book));
            return entries;
        }

        let mut books = self.all_books(context);
        // Not twice on one screen: the Library screen's Recently Added books are in their row
        // above the others, Home's book in progress in its card (unless it's the only one).
        let elsewhere: Vec<PathBuf> = if self.shows_recent_row(books.len()) && self.query.is_none() &&
                                         self.children.iter().any(|c| c.is::<RecentRow>()) {
            library::recently_added(&books).into_iter().map(|info| info.file.path).collect()
        } else if self.mode == Mode::Home && self.section == Section::Library && !self.search_visible && books.len() > 1 {
            self.hero_path().into_iter().collect()
        } else {
            Vec::new()
        };
        // The Library screen has every book, whatever the side navigation selects.
        let section = self.effective_section();
        books.retain(|info| in_section(section, info) && !elsewhere.contains(&info.file.path));
        match section {
            Section::History => {
                books.sort_by(|a, b| b.reader.as_ref().unwrap().opened
                                      .cmp(&a.reader.as_ref().unwrap().opened));
            },
            // Home's list, as its shelves: the books being read, the one read last first,
            // then the books added last.
            Section::Library if self.mode == Mode::Home && self.query.is_none() => {
                books.sort_by(|a, b| {
                    let opened = |i: &Info| i.reader.as_ref().filter(|r| !r.finished).map(|r| r.opened);
                    match (opened(a), opened(b)) {
                        (Some(x), Some(y)) => y.cmp(&x),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => b.added.cmp(&a.added),
                    }
                });
            },
            _ => (),
        }
        books.into_iter().filter(|info| tab_ok(info)).map(Entry::Book).collect()
    }

    /// The Library screen's Recently Added row, above the filters, for a library of `count`
    /// books: not in a small one, whose books are all on the first page anyway.
    fn shows_recent_row(&self, count: usize) -> bool {
        self.mode == Mode::Library && self.library_section == Section::Library &&
        !self.search_visible && count > library::RECENT_MIN_LIBRARY
    }

    /// The book of Home's "continue reading" card, when it shows.
    fn hero_path(&self) -> Option<PathBuf> {
        self.children[..self.base_len.min(self.children.len())].iter()
            .find_map(|c| c.downcast_ref::<ContinueCard>())
            .and_then(|card| card.path().cloned())
    }

    /// Home's library, all books: shelves instead of pages.
    fn shows_shelves(&self) -> bool {
        self.home_shelves() && self.query.is_none()
    }

    /// The books of Home's two shelves: some picked at random (`shelf_seed`), then the
    /// ones added last; and how many are on the first. The book of the "continue
    /// reading" card isn't picked.
    fn shelf_entries(&self, context: &Context) -> (Vec<Entry>, usize) {
        let (size, single) = self.panel_index()
            .and_then(|i| self.child(i).downcast_ref::<LibraryPanel>())
            .map_or((4, false), |panel| (panel.shelf_size(), panel.single_shelf()));
        let mut books = self.all_books(context);
        let current = continue_reading(&books).map(|info| info.file.path);
        books.sort_by(|a, b| b.added.cmp(&a.added));
        let recent: Vec<Info> = books.drain(..size.min(books.len())).collect();
        // Room for one shelf only: the books added lately.
        if single {
            return (recent.into_iter().map(Entry::Book).collect(), 0);
        }
        books.retain(|info| Some(&info.file.path) != current.as_ref());
        // The books being read, the one read last first; then books picked at random.
        let (mut reading, mut books): (Vec<Info>, Vec<Info>) = books.into_iter()
            .partition(|info| info.reader.as_ref().is_some_and(|r| !r.finished));
        reading.sort_by(|a, b| b.reader.as_ref().unwrap().opened.cmp(&a.reader.as_ref().unwrap().opened));
        reading.truncate(size);
        // Fisher–Yates, enough of it for what's left of the shelf.
        let mut rng = Xoroshiro128Plus::seed_from_u64(self.shelf_seed);
        let picks = (size - reading.len()).min(books.len());
        for i in 0..picks {
            let j = i + (rng.next_u64() % (books.len() - i) as u64) as usize;
            books.swap(i, j);
        }
        books.truncate(picks);
        reading.extend(books);
        let first = reading.len();
        (reading.into_iter().chain(recent).map(Entry::Book).collect(), first)
    }

    /// Recomputes the visible entries and updates the grid.
    fn refresh_entries(&mut self, reset_page: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.mode == Mode::Feeds {
            self.refresh_feeds(reset_page, rq);
            return;
        }
        // Every card of the dashboard shows something of the library.
        if self.shows_dashboard() {
            self.rebuild(hub, rq, context);
            return;
        }
        let shelves = self.shows_shelves().then(|| self.shelf_entries(context));
        if let Some(panel) = self.panel_index().and_then(|i| self.children[i].downcast_mut::<LibraryPanel>()) {
            panel.set_shelves(shelves.as_ref().map(|s| s.1));
        }
        self.entries = match shelves {
            Some((entries, _)) => entries,
            None => self.compute_entries(context),
        };
        self.pages_count = self.pages_for(self.entries.len());
        if reset_page {
            self.current_page = 0;
        } else if self.current_page >= self.pages_count {
            self.current_page = self.pages_count.saturating_sub(1);
        }
        self.update_panel(hub, rq, context);
    }

    fn update_panel(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let index = match self.panel_index() {
            Some(index) => index,
            None => return,
        };
        let entries: Vec<Entry> = self.page_indices(self.current_page).into_iter()
            .map(|i| self.entries[i].clone()).collect();
        let covers = entries.iter().map(|entry| match entry {
            Entry::Book(info) => Some(self.cover(info, hub, context)),
            _ => None,
        }).collect();

        let (title, subtitle) = self.panel_titles(context);
        let empty = if self.query.is_some() {
            "No book matches the search."
        } else if self.tab == Tab::Favorites {
            "No favorites yet. Tap the heart on a book to add it."
        } else if self.tab != Tab::All {
            "No book in this category."
        } else {
            match self.effective_section() {
                _ if self.browsing_folders() => "This folder is empty.",
                Section::Highlights => "No highlights yet.\nHold a word, then drag, to highlight a passage.",
                Section::Annotations => "No notes yet.\nHighlight a passage, then tap Note to write on it.",
                Section::History => "No book opened yet.",
                _ => "No books. Copy EPUB files to the library folder.",
            }
        };

        let title_link = self.mode == Mode::Home && self.section == Section::Library &&
                         !self.browsing_folders() && !self.search_visible;
        if self.mode == Mode::Library {
            let section = self.library_section;
            let books: Vec<Info> = self.all_books(context).into_iter().filter(|i| in_section(section, i)).collect();
            let counts = library::filter_counts(&books);
            let sort = library::sort_label(self.sort_method);
            let tab = self.tab;
            for bar in self.children.iter_mut().filter_map(|c| c.downcast_mut::<FilterBar>()) {
                bar.update(tab, counts, sort, rq);
            }
        }
        // Highlights are a list of passages, not of covers.
        let style_switch = !matches!(self.effective_section(), Section::Highlights | Section::Annotations);
        let panel = self.children[index].downcast_mut::<LibraryPanel>().unwrap();
        panel.set_title_link(title_link);
        panel.set_style_switch(style_switch);
        panel.update(title, subtitle, self.tab, entries, covers,
                     self.current_page, self.pages_count, empty.to_string(), rq);
    }

    fn panel_titles(&self, context: &Context) -> (String, String) {
        if self.search_visible && self.query.is_some() {
            return ("Results".to_string(), format!("{}", self.entries.len()));
        }
        if self.browsing_folders() {
            let title = if self.mode == Mode::Files { "Files" } else { "Collections" };
            let relat = self.current_directory.strip_prefix(&context.library.home)
                            .unwrap_or(&self.current_directory);
            return (title.to_string(), relat.to_string_lossy().into_owned());
        }
        let title = match self.section {
            Section::Library if self.mode == Mode::Home => "Your books",
            Section::Library => "Library",
            Section::Collections => "Collections",
            Section::Highlights => HIGHLIGHTS_TITLE,
            Section::Annotations => ANNOTATIONS_TITLE,
            Section::Insights => "Insights",
            Section::History => "History",
        };
        (title.to_string(), String::new())
    }

    /// Path of the cached cover of `info`. Starts generating it if it's missing.
    fn cover(&self, info: &Info, hub: &Hub, context: &Context) -> PathBuf {
        book_cover(info, hub, context)
    }

    /// Title of the chapter at the reading position of `info` and the first words of the
    /// page there, when known. Otherwise, starts looking for them.
    fn chapter(&mut self, info: &Info, hub: &Hub, context: &Context) -> Option<(String, String)> {
        let path = &info.file.path;
        let offset = info.reader.as_ref()?.current_page;
        let key = (path.clone(), offset);
        if let Some(title) = self.chapters.get(&key) {
            return Some(title.clone());
        }
        // Only ask once: some books have no table of contents.
        if !self.chapter_requests.insert(key) {
            return None;
        }
        let hub = hub.clone();
        let path = path.clone();
        let full_path = context.library.home.join(&path);
        // The page as the reader will show it.
        let layout = layout_settings(info.reader.as_ref(), &context.settings, context.display.dims);
        thread::spawn(move || {
            let _guard = EXCLUSIVE_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mut doc) = book::open(&full_path) {
                doc.set_layout(&layout);
                let toc = doc.toc();
                let title = doc.chapter(offset, &toc)
                    .map(|(entry, _)| entry.title.trim().to_string())
                    .unwrap_or_default();
                let excerpt = page_excerpt(doc.as_mut(), offset);
                if !title.is_empty() || !excerpt.is_empty() {
                    hub.send(Event::Home(Action::Chapter(path, offset, title, excerpt))).ok();
                }
            }
        });
        None
    }

    // ---------------------------------------------------------------- Navigation

    /// Whether anything changed: not when `mode` is already shown as it starts.
    fn set_mode(&mut self, mode: Mode, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let at_home_dir = self.current_directory == context.library.home;
        let pristine = match mode {
            Mode::Home => self.section == Section::Library && self.tab == Tab::All && at_home_dir,
            Mode::Library => self.library_section == Section::Library,
            Mode::Files => at_home_dir,
            Mode::Feeds => self.feed_tab == FeedTab::Today && self.feed_category.is_none() && self.feed_page == 0,
        };
        if mode == self.mode && !self.search_visible && self.current_page == 0 && pristine {
            return false;
        }
        self.close_overlays(hub, rq, context);
        // Same status bar and header, unless the search bar goes away.
        self.keep_header = !self.search_visible;
        if self.search_visible {
            self.search_visible = false;
            self.query = None;
            self.query_text.clear();
        }
        if mode == Mode::Home && self.mode != Mode::Home {
            self.shelf_seed = context.rng.next_u64();
        }
        if mode == Mode::Files && self.mode != Mode::Files {
            self.current_directory = context.library.home.clone();
        }
        if mode != Mode::Files && self.mode == Mode::Files && self.section != Section::Collections {
            self.current_directory = context.library.home.clone();
        }
        if mode == Mode::Feeds {
            self.feed_query = None;
            if self.mode == Mode::Feeds {
                self.feed_tab = FeedTab::Today;
                self.feed_category = None;
            }
            self.feed_page = 0;
        }
        // Home is always the shelves: the rail's lists are screens of their own.
        if mode == Mode::Home {
            self.section = Section::Library;
            self.tab = Tab::All;
            self.current_directory = context.library.home.clone();
        }
        if mode == Mode::Library {
            self.library_section = Section::Library;
        }
        self.mode = mode;
        self.current_page = 0;
        self.rebuild(hub, rq, context);
        true
    }

    /// A greeting and a proverb, in the top third of the screen, in English or Vietnamese.
    fn greet(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let text = greetings::pick(context.rng.next_u64());
        let notif = Notification::centered(text, "smile", hub, rq, context);
        self.children.push(Box::new(notif) as Box<dyn View>);
    }

    fn set_section(&mut self, section: Section, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if section == self.section && section != Section::Collections {
            return;
        }
        // The statistics and the library grid are different panels, in the same place.
        if section == Section::Insights || self.section == Section::Insights {
            self.section = section;
            self.current_directory = context.library.home.clone();
            self.current_page = 0;
            self.rebuild_side(context, rq);
            self.swap_panel(hub, rq, context);
            return;
        }
        self.section = section;
        self.current_directory = context.library.home.clone();
        self.current_page = 0;
        // The side navigation shows the selection.
        self.rebuild_side(context, rq);
        if self.mode == Mode::Home {
            // The library's shelves have no heading, the other lists have theirs.
            self.swap_panel(hub, rq, context);
        } else {
            self.refresh_entries(true, hub, rq, context);
        }
    }

    fn rebuild_side(&mut self, _context: &mut Context, rq: &mut RenderQueue) {
        if let Some(index) = self.children[..self.base_len].iter().position(|c| c.is::<SideNav>()) {
            let rect = *self.child(index).rect();
            let side = SideNav::new(rect);
            rq.add(RenderData::new(side.id(), rect, UpdateMode::Gui));
            self.children[index] = Box::new(side) as Box<dyn View>;
        }
    }

    fn set_tab(&mut self, tab: Tab, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if tab == self.tab {
            return;
        }
        self.tab = tab;
        // The library card shows the filter: nothing else changes.
        if self.shows_dashboard() {
            for card in self.children.iter_mut().filter_map(|c| c.downcast_mut::<LibraryCard>()) {
                card.set_tab(tab, rq);
            }
            return;
        }
        self.refresh_entries(true, hub, rq, context);
    }

    fn open_dir(&mut self, path: &Path, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if !path.starts_with(&context.library.home) {
            return;
        }
        if !self.browsing_folders() {
            self.section = Section::Collections;
            self.rebuild_side(context, rq);
        }
        self.current_directory = path.to_path_buf();
        self.refresh_entries(true, hub, rq, context);
    }

    fn go_to_neighbor(&mut self, dir: CycleDir, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.mode == Mode::Feeds {
            match dir {
                CycleDir::Next if self.feed_page + 1 < self.feed_pages.len() => self.feed_page += 1,
                CycleDir::Previous if self.feed_page > 0 => self.feed_page -= 1,
                _ => return,
            }
            self.update_feeds_panel(rq);
            return;
        }
        if let Some(index) = self.children[..self.base_len].iter().position(|c| c.is::<InsightsPanel>()) {
            self.children[index].downcast_mut::<InsightsPanel>().unwrap().cycle(dir, rq);
            return;
        }
        match dir {
            CycleDir::Next if self.current_page + 1 < self.pages_count => self.current_page += 1,
            CycleDir::Previous if self.current_page > 0 => self.current_page -= 1,
            _ => return,
        }
        self.update_panel(hub, rq, context);
    }

    fn go_to_page(&mut self, index: usize, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.mode == Mode::Feeds {
            if index < self.feed_pages.len() && index != self.feed_page {
                self.feed_page = index;
                self.update_feeds_panel(rq);
            }
            return;
        }
        if index >= self.pages_count || index == self.current_page {
            return;
        }
        self.current_page = index;
        self.update_panel(hub, rq, context);
    }

    /// Refreshes everything that depends on the library's content.
    fn refresh_all(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.rebuild(hub, rq, context);
    }

    // ---------------------------------------------------------------- Overlays

    fn close_overlays(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.focus.is_some() {
            self.toggle_keyboard(false, hub, rq, context);
        }
        let mut index = self.children.len();
        while index > self.base_len {
            index -= 1;
            if self.children[index].is::<Menu>() || self.children[index].is::<NamedInput>() ||
               self.children[index].is::<QuickPanel>() || self.children[index].is::<LauncherPanel>() {
                rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
                self.children.remove(index);
            }
        }
    }

    fn toggle_keyboard(&mut self, enable: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        // Addresses and file names: their keys, no Telex.
        let mode = match self.focus {
            Some(ViewId::GoToPageInput) => KbdMode::Number,
            Some(ViewId::AddFeedInput) => KbdMode::Url,
            Some(ViewId::RenameDocumentInput) => KbdMode::Name,
            _ => KbdMode::Text,
        };
        if let Some(index) = rlocate::<Keyboard>(self).filter(|&i| i >= self.base_len) {
            if enable {
                if let Some(keyboard) = self.children[index].downcast_mut::<Keyboard>() {
                    keyboard.set_mode(mode, rq);
                }
                return;
            }
            let mut rect = *self.child(index).rect();
            rect.absorb(self.child(index - 1).rect());
            self.children.drain(index - 1..=index);
            context.kb_rect = Rectangle::default();
            hub.send(Event::Focus(None)).ok();
            rq.add(RenderData::expose(rect, UpdateMode::Gui));
        } else {
            if !enable {
                return;
            }
            let nav_top = self.rect.max.y - px(NAV_HEIGHT);
            let height = px(3.0 * 163.0);
            let mut kb_rect = rect![self.rect.min.x, nav_top - height, self.rect.max.x, nav_top];
            let keyboard = Keyboard::with_mode(&mut kb_rect, mode, context);
            let line = px(2.0);
            let separator = Filler::new(rect![self.rect.min.x, kb_rect.min.y - line, self.rect.max.x, kb_rect.min.y],
                                        crate::color::BLACK);
            rq.add(RenderData::new(separator.id(), *separator.rect(), UpdateMode::Gui));
            rq.add(RenderData::new(keyboard.id(), *keyboard.rect(), UpdateMode::Gui));
            // Below the dialogs, above the screen.
            let index = self.base_len;
            self.children.insert(index, Box::new(keyboard) as Box<dyn View>);
            self.children.insert(index, Box::new(separator) as Box<dyn View>);
        }
    }

    fn toggle_search(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let enable = enable.unwrap_or(!self.search_visible);
        if enable == self.search_visible {
            return;
        }
        self.close_overlays(hub, rq, context);
        self.search_visible = enable;
        if !enable {
            self.query = None;
            self.query_text.clear();
            self.feed_query = None;
        }
        self.current_page = 0;
        self.feed_page = 0;
        self.rebuild(hub, rq, context);
        if enable {
            hub.send(Event::Focus(Some(ViewId::HomeSearchInput))).ok();
        }
    }

    fn sort_entries(&self) -> Vec<EntryKind> {
        let methods = [("Date Opened", SortMethod::Opened), ("Date Added", SortMethod::Added),
                       ("Status", SortMethod::Status), ("Progress", SortMethod::Progress),
                       ("Author", SortMethod::Author), ("Title", SortMethod::Title),
                       ("Year", SortMethod::Year), ("Series", SortMethod::Series),
                       ("File Size", SortMethod::Size), ("File Name", SortMethod::FileName)];
        let mut entries: Vec<EntryKind> = methods.iter().map(|(label, method)| {
            EntryKind::RadioButton(label.to_string(), EntryId::Sort(*method), self.sort_method == *method)
        }).collect();
        entries.push(EntryKind::Separator);
        entries.push(EntryKind::CheckBox("Reverse Order".to_string(), EntryId::ReverseOrder, self.reverse_order));
        entries
    }

    fn toggle_sort_menu(&mut self, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::SortMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let entries = self.sort_entries();
        let menu = Menu::new(rect, ViewId::SortMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    fn toggle_book_menu(&mut self, info: &Info, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::BookMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let path = &info.file.path;
        let mut entries = Vec::new();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            entries.push(EntryKind::Command("Show Folder".to_string(),
                                            EntryId::SelectDirectory(context.library.home.join(parent))));
        }
        if !info.author.is_empty() {
            entries.push(EntryKind::Command("Search Author".to_string(),
                                            EntryId::SearchAuthor(info.author.clone())));
        }
        if !entries.is_empty() {
            entries.push(EntryKind::Separator);
        }
        let others: &[SimpleStatus] = match info.simple_status() {
            SimpleStatus::New => &[SimpleStatus::Reading, SimpleStatus::Finished],
            SimpleStatus::Reading => &[SimpleStatus::New, SimpleStatus::Finished],
            SimpleStatus::Finished => &[SimpleStatus::New, SimpleStatus::Reading],
        };
        let favorite = if info.favorite { "Remove from Favorites" } else { "Add to Favorites" };
        entries.push(EntryKind::Command(favorite.to_string(), EntryId::SetFavorite(path.clone(), !info.favorite)));
        entries.push(EntryKind::SubMenu("Mark As".to_string(),
            others.iter().map(|s| EntryKind::Command(s.to_string(), EntryId::SetStatus(path.clone(), *s))).collect()));
        entries.push(EntryKind::Separator);
        entries.push(EntryKind::Command("Rename".to_string(), EntryId::Rename(path.clone())));
        entries.push(EntryKind::Command("Remove".to_string(), EntryId::Remove(path.clone())));
        let menu = Menu::new(rect, ViewId::BookMenu, MenuKind::Contextual, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    /// The Applications or Tools panel, above the bottom bar. Opening one closes the other.
    fn toggle_launcher(&mut self, kind: LauncherKind, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = rlocate::<LauncherPanel>(self).filter(|&i| i >= self.base_len) {
            let open = self.children[index].downcast_ref::<LauncherPanel>().map(|p| p.kind);
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            if open == Some(kind) {
                return;
            }
        }
        let margin = px(26.0);
        // Under the status bar.
        let top = self.rect.min.y + px(STATUS_HEIGHT) + px(12.0);
        let bounds = rect![self.rect.min.x + margin, top, self.rect.max.x - margin, self.rect.max.y];
        let bottom = self.rect.max.y - px(NAV_HEIGHT);
        let panel = LauncherPanel::new(kind, bounds, bottom, context);
        rq.add(RenderData::new(panel.id(), *panel.rect(), UpdateMode::Gui));
        self.children.push(Box::new(panel) as Box<dyn View>);
    }

    fn toggle_quick_panel(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::QuickPanel) {
            if enable == Some(true) {
                return;
            }
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            // Wi-Fi may have changed.
            if let Some(bar) = self.children.iter_mut().find_map(|c| c.downcast_mut::<StatusBar>()) {
                bar.update(context, rq);
            }
        } else {
            if enable == Some(false) {
                return;
            }
            self.close_overlays(hub, rq, context);
            // Over the status bar: the panel's header shows the time and the battery.
            let top = self.rect.min.y;
            let panel = QuickPanel::new(&self.rect, top, context);
            rq.add(RenderData::new(panel.id(), *panel.rect(), UpdateMode::Gui));
            self.children.push(Box::new(panel) as Box<dyn View>);
        }
    }

    fn quick_action(&mut self, action: QuickAction, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.toggle_quick_panel(Some(false), hub, rq, context);
        match action {
            QuickAction::Close => (),
            QuickAction::Refresh => {
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
            },
            QuickAction::Reading(rect) => self.toggle_reading_menu(rect, rq, context),
            QuickAction::Display(rect) => self.toggle_display_menu(rect, rq, context),
            QuickAction::System(rect) => toggle_main_menu(self, rect, Some(true), rq, context),
        }
    }

    /// Default layout of the books (those whose layout wasn't changed in the reader).
    fn toggle_reading_menu(&mut self, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::ReadingMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let reader = &context.settings.reader;
        // Whole points: the range goes up to 28 pt.
        let sizes = (reader.min_font_size.ceil() as i32..=reader.max_font_size.floor() as i32).map(|v| {
            let size = v as f32;
            EntryKind::RadioButton(format!("{}", v), EntryId::SetFontSize(v * 10),
                                   (size - reader.font_size).abs() < 0.05)
        }).collect();
        let margins = (reader.min_margin_width..=reader.max_margin_width).map(|mw| {
            EntryKind::RadioButton(mw.to_string(), EntryId::SetMarginWidth(mw), mw == reader.margin_width)
        }).collect();
        let spacings = (0..=10).map(|x| {
            let lh = 1.0 + x as f32 / 10.0;
            EntryKind::RadioButton(format!("{:.1}", lh), EntryId::SetLineHeight(x),
                                   (lh - reader.line_height).abs() < 0.05)
        }).collect();
        let entries = vec![EntryKind::SubMenu("Font Size".to_string(), sizes),
                           EntryKind::SubMenu("Margins".to_string(), margins),
                           EntryKind::SubMenu("Line Spacing".to_string(), spacings)];
        let menu = Menu::new(rect, ViewId::ReadingMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    fn toggle_display_menu(&mut self, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::DisplayMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let rotation = CURRENT_DEVICE.to_canonical(context.display.rotation);
        let rotate = (0..4).map(|n| {
            EntryKind::RadioButton((n as i16 * 90).to_string(),
                                   EntryId::Rotate(CURRENT_DEVICE.from_canonical(n)), n == rotation)
        }).collect();
        let mut entries = vec![EntryKind::Command("Frontlight".to_string(), EntryId::ShowFrontlight),
                               EntryKind::Separator,
                               EntryKind::SubMenu("Rotate".to_string(), rotate)];
        if CURRENT_DEVICE.has_gyroscope() {
            let lock = context.settings.rotation_lock;
            entries.push(EntryKind::SubMenu("Gyroscope".to_string(), vec![
                EntryKind::RadioButton("Auto".to_string(), EntryId::SetRotationLock(None), lock.is_none()),
                EntryKind::Separator,
                EntryKind::RadioButton("Portrait".to_string(), EntryId::SetRotationLock(Some(RotationLock::Portrait)),
                                       lock == Some(RotationLock::Portrait)),
                EntryKind::RadioButton("Landscape".to_string(), EntryId::SetRotationLock(Some(RotationLock::Landscape)),
                                       lock == Some(RotationLock::Landscape)),
                EntryKind::RadioButton("Ignore".to_string(), EntryId::SetRotationLock(Some(RotationLock::Current)),
                                       lock == Some(RotationLock::Current)),
            ]));
        }
        if CURRENT_DEVICE.has_page_turn_buttons() {
            let scheme = context.settings.button_scheme;
            entries.push(EntryKind::SubMenu("Button Scheme".to_string(), vec![
                EntryKind::RadioButton(ButtonScheme::Natural.to_string(), EntryId::SetButtonScheme(ButtonScheme::Natural),
                                       scheme == ButtonScheme::Natural),
                EntryKind::RadioButton(ButtonScheme::Inverted.to_string(), EntryId::SetButtonScheme(ButtonScheme::Inverted),
                                       scheme == ButtonScheme::Inverted),
            ]));
        }
        let menu = Menu::new(rect, ViewId::DisplayMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    /// The Library screen's "⋮" menu: the library chosen, its maintenance.
    fn toggle_library_menu(&mut self, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::LibraryMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let selected_library = context.settings.selected_library;
        let library_settings = &context.settings.libraries[selected_library];
        // Searching and sorting are the screen's own buttons, beside this one.
        let mut entries = Vec::new();
        if context.settings.libraries.len() > 1 {
            let libraries = context.settings.libraries.iter().enumerate().map(|(index, lib)| {
                EntryKind::RadioButton(lib.name.clone(), EntryId::LoadLibrary(index), index == selected_library)
            }).collect();
            entries.push(EntryKind::SubMenu("Library".to_string(), libraries));
            entries.push(EntryKind::Separator);
        }
        if library_settings.mode == LibraryMode::Database {
            entries.push(EntryKind::Command("Import Books".to_string(), EntryId::Import));
        } else {
            entries.push(EntryKind::CheckBox("Show Hidden".to_string(), EntryId::ToggleShowHidden, context.library.show_hidden));
            entries.push(EntryKind::Command("Clean Up".to_string(), EntryId::CleanUp));
        }
        entries.push(EntryKind::Command("Save Library".to_string(), EntryId::Flush));

        if trash_files(&context.library.home.join(TRASH_DIRNAME)).next().is_some() {
            entries.push(EntryKind::Separator);
            entries.push(EntryKind::Command("Empty Trash".to_string(), EntryId::EmptyTrash));
        }
        let menu = Menu::new(rect, ViewId::LibraryMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    fn toggle_rename_document(&mut self, enable: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::RenameDocument) {
            if enable {
                return;
            }
            self.target_document = None;
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            if let Some(ViewId::RenameDocumentInput) = self.focus {
                self.toggle_keyboard(false, hub, rq, context);
            }
        } else {
            if !enable {
                return;
            }
            let mut ren_doc = NamedInput::new("Rename document".to_string(), ViewId::RenameDocument,
                                              ViewId::RenameDocumentInput, 21, context)
                                  .kind(KbdMode::Name);
            if let Some(text) = self.target_document.as_ref()
                                    .and_then(|path| path.file_name())
                                    .and_then(|file_name| file_name.to_str()) {
                ren_doc.set_text(text, rq, context);
            }
            rq.add(RenderData::new(ren_doc.id(), *ren_doc.rect(), UpdateMode::Gui));
            hub.send(Event::Focus(Some(ViewId::RenameDocumentInput))).ok();
            self.children.push(Box::new(ren_doc) as Box<dyn View>);
        }
    }

    fn notify(&mut self, message: String, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let notif = Notification::new(message, hub, rq, context);
        self.children.push(Box::new(notif) as Box<dyn View>);
    }

    /// Asks before `entry` is done: its OK sends `Event::Confirmed(entry)`.
    fn confirm(&mut self, question: String, entry: EntryId, rq: &mut RenderQueue, context: &mut Context) {
        if locate_by_id(self, ViewId::ConfirmDialog).is_some() {
            return;
        }
        let dialog = Dialog::new(ViewId::ConfirmDialog, Some(Event::Confirmed(entry)), question, context);
        rq.add(RenderData::new(dialog.id(), *dialog.rect(), UpdateMode::Gui));
        self.children.push(Box::new(dialog) as Box<dyn View>);
    }

    // ---------------------------------------------------------------- Feeds

    fn feeds_panel_index(&self) -> Option<usize> {
        self.children[..self.base_len].iter().position(|c| c.is::<FeedsPanel>())
    }

    fn feed_store(&mut self) -> &mut FeedStore {
        self.feeds.get_or_insert_with(FeedStore::load)
    }

    /// Rebuilds the rows of the feeds panel from the store.
    fn refresh_feeds(&mut self, reset_page: bool, rq: &mut RenderQueue) {
        let index = match self.feeds_panel_index() {
            Some(index) => index,
            None => return,
        };
        let rect = *self.child(index).rect();
        let (tab, category, query) = (self.feed_tab, self.feed_category.clone(), self.feed_query.clone());
        let store = self.feed_store();
        let rows = build_rows(store, tab, category.as_deref(), query.as_deref());
        self.feed_pages = paginate(&rect, rows);
        if reset_page {
            self.feed_page = 0;
        } else if self.feed_page >= self.feed_pages.len() {
            self.feed_page = self.feed_pages.len().saturating_sub(1);
        }
        self.update_feeds_panel(rq);
    }

    fn update_feeds_panel(&mut self, rq: &mut RenderQueue) {
        let index = match self.feeds_panel_index() {
            Some(index) => index,
            None => return,
        };
        let rows = self.feed_pages.get(self.feed_page).cloned().unwrap_or_default();
        let count: usize = self.feed_pages.iter().flatten().filter(|r| matches!(r, feeds::Row::Item(..))).count();
        let store = self.feeds.get_or_insert_with(FeedStore::load);
        let unread = store.unread_count();
        let no_items = store.items.is_empty();
        let no_feeds = store.feeds.is_empty();
        let (title, subtitle) = if self.feed_query.is_some() {
            ("Results".to_string(), count.to_string())
        } else if let Some(category) = self.feed_category.as_ref() {
            (category.clone(), count.to_string())
        } else {
            ("Feeds".to_string(), self.feeds_status.clone())
        };
        let empty = if no_feeds {
            "No feeds. Add one from the menu, top right."
        } else if self.feeds_fetching && no_items {
            "Fetching the feeds…"
        } else if no_items {
            "No articles yet. Turn on Wi-Fi, then tap the refresh button."
        } else if self.feed_query.is_some() {
            "No article matches the search."
        } else {
            match self.feed_tab {
                FeedTab::Today => "Nothing new in the last 24 hours.",
                FeedTab::Unread => "All caught up.",
                FeedTab::Saved => "No saved articles. Hold an article to save it.",
                FeedTab::Categories => "No articles in this category yet.",
            }
        };
        let in_category = self.feed_category.is_some() && self.feed_query.is_none();
        let (tab, page, pages_count) = (self.feed_tab, self.feed_page, self.feed_pages.len());
        let panel = self.children[index].downcast_mut::<FeedsPanel>().unwrap();
        panel.update(tab, title, subtitle, in_category, unread, rows, page, pages_count, empty.to_string(), rq);
    }

    fn set_feeds_status(&mut self, status: String, rq: &mut RenderQueue) {
        self.feeds_status = status;
        if self.feed_query.is_none() && self.feed_category.is_none() {
            if let Some(index) = self.feeds_panel_index() {
                let status = self.feeds_status.clone();
                self.children[index].downcast_mut::<FeedsPanel>().unwrap().set_subtitle(status, rq);
            }
        }
    }

    fn fetch_feeds_if_stale(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let now = chrono::Utc::now().timestamp();
        if self.feeds_last_fetch.is_none_or(|t| now - t > FEEDS_MAX_AGE) {
            self.fetch_feeds(None, false, hub, rq, context);
        }
    }

    /// Downloads the feeds (or only `only`) in the background. The results come back as
    /// `Action::FeedFetched`, then `Action::FeedsDone`, then `Action::FeedThumbs`.
    fn fetch_feeds(&mut self, only: Option<Vec<String>>, manual: bool, hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        if self.feeds_fetching {
            return;
        }
        let feeds: Vec<_> = self.feed_store().feeds.iter()
                                .filter(|f| only.as_ref().is_none_or(|urls| urls.contains(&f.url)))
                                .cloned().collect();
        if feeds.is_empty() {
            return;
        }
        self.feeds_fetching = true;
        self.feeds_manual = manual;
        self.set_feeds_status("Updating…".to_string(), rq);
        let hub = hub.clone();
        thread::spawn(move || {
            let total = feeds.len();
            // One thread per site: several feeds from the same site at once get refused
            // (Google News answers 429).
            let mut by_host: Vec<(String, Vec<_>)> = Vec::new();
            for feed in feeds {
                let host = crate::feeds::host(&feed.url);
                match by_host.iter_mut().find(|(h, _)| *h == host) {
                    Some((_, group)) => group.push(feed),
                    None => by_host.push((host, vec![feed])),
                }
            }
            // Thumbnails are made while the other feeds are still downloading, by a few
            // workers: each one is mostly waiting on the network (TLS) or decoding
            // (~0.3 s on the Kindle), and the CPU has two cores.
            // Newest first across all feeds: the list shows those on its first pages.
            let queue = Arc::new((Mutex::new(ThumbQueue::default()), Condvar::new()));
            // Thumbnails made since the last `FeedThumbs`, and when it was sent.
            let progress = Arc::new(Mutex::new((0usize, Instant::now())));
            let workers: Vec<_> = (0..THUMB_WORKERS).map(|_| {
                let (queue, hub, progress) = (queue.clone(), hub.clone(), progress.clone());
                thread::spawn(move || {
                    // Leave the CPU to the UI first.
                    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
                    while let Some(item) = queue_pop(&queue) {
                        if make_thumb(&item) {
                            let mut progress = progress.lock().unwrap();
                            progress.0 += 1;
                            if progress.0 >= 4 || progress.1.elapsed() >= Duration::from_secs(2) {
                                hub.send(Event::Home(Action::FeedThumbs)).ok();
                                *progress = (0, Instant::now());
                            }
                        }
                    }
                })
            }).collect();
            let handles: Vec<_> = by_host.into_iter().map(|(_, group)| {
                let (hub, queue) = (hub.clone(), queue.clone());
                thread::spawn(move || {
                    group.iter().map(|feed| {
                        let result = fetch_feed(feed);
                        if let Err(ref e) = result.items {
                            eprintln!("Can't fetch {}: {}.", feed.url, e);
                        }
                        hub.send(Event::Home(Action::FeedFetched(Box::new(result.clone())))).ok();
                        if let Ok(items) = result.items.as_ref() {
                            let (lock, cvar) = &*queue;
                            let mut queue = lock.lock().unwrap();
                            for item in items.iter().filter(|i| i.image.is_some() && !i.thumb_path().exists()) {
                                if queue.seen.insert(item.id.clone()) {
                                    queue.heap.push(ByDate(item.clone()));
                                }
                            }
                            cvar.notify_all();
                        }
                        result
                    }).collect::<Vec<_>>()
                })
            }).collect();
            let results: Vec<FetchResult> = handles.into_iter().filter_map(|h| h.join().ok()).flatten().collect();
            let errors: Vec<String> = results.iter().filter_map(|r| r.items.as_ref().err().cloned()).collect();
            hub.send(Event::Home(Action::FeedsDone { failed: total - (results.len() - errors.len()),
                                                     total, error: errors.into_iter().next() })).ok();
            queue.0.lock().unwrap().closed = true;
            queue.1.notify_all();
            for worker in workers {
                worker.join().ok();
            }
            if progress.lock().unwrap().0 > 0 {
                hub.send(Event::Home(Action::FeedThumbs)).ok();
            }
            // Full texts last: the list is complete by then, and articles open instantly
            // (offline too) instead of showing the feed's summary.
            let items: Vec<Item> = results.into_iter().filter_map(|r| r.items.ok()).flatten().collect();
            let saved = prefetch_articles(items);
            if saved > 0 {
                println!("Prefetched {} articles.", saved);
                hub.send(Event::Home(Action::ArticlesPrefetched)).ok();
            }
        });
    }

    fn feeds_action(&mut self, action: &FeedsAction, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        match action {
            FeedsAction::Tab(tab) => {
                if self.search_visible {
                    self.feed_tab = *tab;
                    self.feed_category = None;
                    self.toggle_search(Some(false), hub, rq, context);
                    return;
                }
                if *tab == self.feed_tab && self.feed_category.is_none() {
                    return;
                }
                self.feed_tab = *tab;
                self.feed_category = None;
                self.refresh_feeds(true, rq);
            },
            FeedsAction::Category(category) => {
                self.feed_tab = FeedTab::Categories;
                self.feed_category = category.clone();
                self.refresh_feeds(true, rq);
            },
            FeedsAction::Open(id) => {
                self.article_queue = self.feed_pages.iter().flatten().filter_map(|row| match row {
                    feeds::Row::Item(item) => Some(item.id.clone()),
                    _ => None,
                }).collect();
                self.open_article(id, false, hub, rq);
            },
            // From the reader, at the end of an article: Home is below it (`app.rs`), not shown.
            FeedsAction::Next(id) => {
                match self.next_in_queue(id) {
                    Some(next) => self.open_article(&next, true, hub, rq),
                    None => { hub.send(Event::Notify("No more articles.".to_string())).ok(); },
                }
            },
            FeedsAction::ItemMenu(id, rect) => self.toggle_article_menu(id, *rect, rq, context),
            FeedsAction::Refresh => self.fetch_feeds(None, true, hub, rq, context),
            FeedsAction::Search => self.toggle_search(None, hub, rq, context),
            FeedsAction::More(rect) => self.toggle_feeds_menu(*rect, rq, context),
        }
    }

    /// Opens an article in the reader. When the feed only gives a summary, the article's
    /// page is downloaded first (in the background) for its full text.
    /// `replace`: the reader's Next, the article takes the place of the one shown.
    fn open_article(&mut self, id: &str, replace: bool, hub: &Hub, rq: &mut RenderQueue) {
        let item = match self.feed_store().item(id) {
            Some(item) => item.clone(),
            None => return,
        };
        if !item.needs_article() {
            // The one still downloading no longer opens over this one.
            self.article_loading = None;
            self.open_article_now(id, replace, hub);
            return;
        }
        // The last one tapped wins: the other's `ArticleFetched` is then ignored.
        if self.article_loading.as_deref() == Some(id) {
            return;
        }
        self.article_loading = Some(item.id.clone());
        self.article_replace = replace;
        if replace {
            hub.send(Event::Notify("Opening the next article…".to_string())).ok();
        } else if let Some(index) = self.feeds_panel_index() {
            self.children[index].downcast_mut::<FeedsPanel>().unwrap().set_subtitle("Opening…".to_string(), rq);
        }
        // Already on its way (`prefetch_next`): its `ArticleFetched` opens it.
        if self.article_prefetch.as_deref() != Some(id) {
            Self::spawn_fetch(item, hub);
        }
    }

    /// Downloads an article's text; `Action::ArticleFetched` says when it's in (failed or not).
    fn spawn_fetch(item: Item, hub: &Hub) {
        let hub2 = hub.clone();
        thread::spawn(move || {
            if let Err(e) = fetch_article(&item) {
                eprintln!("Can't fetch the article {}: {:#}.", item.link, e);
            }
            hub2.send(Event::Home(Action::ArticleFetched(item.id))).ok();
        });
    }

    fn next_in_queue(&self, id: &str) -> Option<String> {
        self.article_queue.iter().position(|i| i == id)
            .and_then(|i| self.article_queue.get(i + 1)).cloned()
    }

    /// While an article is read, the next one's text downloads, for Next to open at once.
    fn prefetch_next(&mut self, id: &str, hub: &Hub) {
        if self.article_prefetch.is_some() {
            return;
        }
        let Some(next) = self.next_in_queue(id) else { return };
        let Some(item) = self.feed_store().item(&next).filter(|item| item.needs_article()).cloned() else { return };
        self.article_prefetch = Some(next);
        Self::spawn_fetch(item, hub);
    }

    fn open_article_now(&mut self, id: &str, replace: bool, hub: &Hub) {
        let store = self.feed_store();
        let (html, was_read) = match store.item(id) {
            Some(item) => (article_html(item, &store.source(item)), item.read),
            None => return,
        };
        if !was_read {
            store.item_mut(id).unwrap().read = true;
            store.save_items();
        }
        // Coming back from the reader rebuilds the screen (`Event::Reseed`): the article shows as read.
        hub.send(if replace { Event::ReplaceHtml(html) } else { Event::OpenHtml(html, None) }).ok();
        self.prefetch_next(id, hub);
    }

    fn toggle_article_menu(&mut self, id: &str, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::BookMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let (read, saved) = match self.feed_store().item(id) {
            Some(item) => (item.read, item.saved),
            None => return,
        };
        let id = id.to_string();
        let entries = vec![
            EntryKind::Command(if saved { "Remove from Saved" } else { "Save" }.to_string(),
                               EntryId::FeedToggleSaved(id.clone())),
            EntryKind::Command(if read { "Mark as Unread" } else { "Mark as Read" }.to_string(),
                               EntryId::FeedToggleRead(id.clone())),
            EntryKind::Separator,
            EntryKind::Command("Full page".to_string(), EntryId::FeedFullPage(id)),
        ];
        let menu = Menu::new(rect, ViewId::BookMenu, MenuKind::Contextual, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    fn toggle_feeds_menu(&mut self, rect: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::FeedsMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let feeds: Vec<EntryKind> = self.feed_store().feeds.iter().map(|f| {
            EntryKind::Command(f.title.clone(), EntryId::FeedRemove(f.url.clone()))
        }).collect();
        // The catalog's categories with feeds not subscribed to yet.
        let store = self.feed_store();
        let addable: Vec<EntryKind> = feed_catalog().into_iter()
            .filter(|(_, feeds)| feeds.iter().any(|(_, url)| store.feed(url).is_none()))
            .map(|(name, _)| EntryKind::Command(name.to_string(), EntryId::FeedAddCategory(name.to_string())))
            .collect();
        let categories: Vec<EntryKind> = store.categories().into_iter()
            .map(|name| EntryKind::Command(name.clone(), EntryId::FeedRemoveCategory(name)))
            .collect();
        let mut entries = vec![EntryKind::Command("Mark All as Read".to_string(), EntryId::FeedMarkAllRead),
                               EntryKind::Separator];
        if !addable.is_empty() {
            entries.push(EntryKind::SubMenu("Add Category".to_string(), addable));
        }
        entries.push(EntryKind::Command("Add Feed".to_string(), EntryId::FeedAdd));
        if !categories.is_empty() {
            entries.push(EntryKind::SubMenu("Remove Category".to_string(), categories));
        }
        if !feeds.is_empty() {
            entries.push(EntryKind::SubMenu("Remove Feed".to_string(), feeds));
        }
        let menu = Menu::new(rect, ViewId::FeedsMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    fn toggle_add_feed(&mut self, enable: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::AddFeed) {
            if enable {
                return;
            }
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            if let Some(ViewId::AddFeedInput) = self.focus {
                self.toggle_keyboard(false, hub, rq, context);
            }
        } else {
            if !enable {
                return;
            }
            let input = NamedInput::new("Feed URL".to_string(), ViewId::AddFeed, ViewId::AddFeedInput, 32, context)
                                  .kind(KbdMode::Url);
            rq.add(RenderData::new(input.id(), *input.rect(), UpdateMode::Gui));
            hub.send(Event::Focus(Some(ViewId::AddFeedInput))).ok();
            self.children.push(Box::new(input) as Box<dyn View>);
        }
    }

    // The article's web page, whole, in a reader (`Event::OpenUrl`).
    fn open_full_page(&mut self, id: &str, hub: &Hub, rq: &mut RenderQueue) {
        let link = match self.feed_store().item(id) {
            Some(item) if !item.link.is_empty() => item.link.clone(),
            _ => return,
        };
        if let Some(item) = self.feed_store().item_mut(id) {
            item.read = true;
        }
        self.feed_store().save_items();
        self.refresh_feeds(false, rq);
        hub.send(Event::OpenUrl(link, WebMode::FullPage)).ok();
    }

    // ---------------------------------------------------------------- Library operations

    fn sort(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        context.library.sort(self.sort_method, self.reverse_order);
        self.refresh_entries(true, hub, rq, context);
    }

    fn set_status(&mut self, path: &Path, status: SimpleStatus, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        context.library.set_status(path, status);
        if self.sort_method.is_status_related() {
            context.library.sort(self.sort_method, self.reverse_order);
        }
        self.refresh_all(hub, rq, context);
    }

    /// Hearts a book or not: the card and the grid show it at once, nothing else moves.
    fn set_favorite(&mut self, path: &Path, favorite: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        context.library.set_favorite(path, favorite);
        for card in self.children.iter_mut().filter_map(|c| c.downcast_mut::<ContinueCard>()) {
            card.set_favorite(path, favorite);
        }
        if self.mode != Mode::Feeds {
            self.refresh_entries(false, hub, rq, context);
        }
    }

    fn rename(&mut self, path: &Path, file_name: &str, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Result<(), Error> {
        context.library.rename(path, file_name)?;
        self.refresh_all(hub, rq, context);
        Ok(())
    }

    fn remove(&mut self, path: &Path, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Result<(), Error> {
        let full_path = context.library.home.join(path);
        // `Library::clean_up` doesn't know about the covers.
        if full_path.exists() || context.library.paths.contains_key(path) {
            fs::remove_file(cover_path(context, path)).ok();
        }
        if full_path.exists() {
            let trash_path = context.library.home.join(TRASH_DIRNAME);
            if !trash_path.is_dir() {
                fs::create_dir(&trash_path)?;
            }
            let mut trash = Library::new(trash_path, LibraryMode::Database)?;
            context.library.move_to(path, &mut trash)?;
            let (mut files, _) = trash.list(&trash.home, None, false);
            let mut size = files.iter().map(|info| info.file.size).sum::<u64>();
            if size > context.settings.home.max_trash_size {
                sort(&mut files, SortMethod::Added, true);
                while size > context.settings.home.max_trash_size {
                    let info = files.pop().unwrap();
                    if let Err(e) = trash.remove(&info.file.path) {
                        eprintln!("Can't erase {}: {:#}", info.file.path.display(), e);
                        break;
                    }
                    size -= info.file.size;
                }
            }
            trash.flush();
        } else {
            context.library.remove(path)?;
        }
        self.refresh_all(hub, rq, context);
        Ok(())
    }

    fn empty_trash(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let trash_path = context.library.home.join(TRASH_DIRNAME);
        let mut trash = match Library::new(trash_path, LibraryMode::Database) {
            Ok(trash) => trash,
            Err(e) => {
                eprintln!("Can't load trash: {:#}.", e);
                return;
            },
        };
        let (files, _) = trash.list(&trash.home, None, false);
        let mut count = 0;
        for info in files {
            match trash.remove(&info.file.path) {
                Err(e) => eprintln!("Can't erase {}: {:#}.", info.file.path.display(), e),
                Ok(()) => count += 1,
            }
        }
        trash.flush();
        // What File Manager put there (the trash is shared), not in the trash's library.
        for path in trash_files(&trash.home) {
            let removed = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            match removed {
                Err(e) => eprintln!("Can't erase {}: {:#}.", path.display(), e),
                Ok(()) => count += 1,
            }
        }
        if count == 0 {
            return;
        }
        let message = format!("Removed {} item{}.", count, if count != 1 { "s" } else { "" });
        self.notify(message, hub, rq, context);
    }

    fn load_library(&mut self, index: usize, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if index == context.settings.selected_library {
            return;
        }
        let library_settings = context.settings.libraries[index].clone();
        let library = match Library::new(&library_settings.path, library_settings.mode) {
            Ok(library) => library,
            Err(e) => {
                eprintln!("Can't load library: {:#}.", e);
                return;
            },
        };
        context.library.flush();
        context.library = library;
        context.settings.selected_library = index;
        self.sort_method = library_settings.sort_method;
        self.reverse_order = library_settings.sort_method.reverse_order();
        context.library.sort(self.sort_method, self.reverse_order);
        self.current_directory = context.library.home.clone();
        self.query = None;
        self.query_text.clear();
        self.search_visible = false;
        self.current_page = 0;
        self.chapters.clear();
        self.chapter_requests.clear();
        self.rebuild(hub, rq, context);
    }

    fn reseed(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        context.library.sort(self.sort_method, self.reverse_order);
        self.rebuild(hub, rq, context);
    }
}

/// The icon pack's drawing a layout's file names (`art = "reading"`).
fn art_slot(name: &str) -> Option<&'static str> {
    [art::BANNER, art::READING, art::INSIGHTS, art::SUGGESTIONS, art::CORNER].into_iter().find(|s| *s == name)
}

/// A shortcut a layout's file lists (`apps = ["calendar", …]`, `home_layout::SHORTCUTS`).
fn shortcut_tile(name: &str) -> Option<Tile> {
    let (icon, label, to) = match name {
        "calendar" => ("calendar", "Calendar", Shortcut::App("calendar")),
        "notes" => ("notebook-pen", "Notes", Shortcut::App("notes")),
        "sudoku" => ("sudoku", "Sudoku", Shortcut::App("sudoku")),
        "flashcards" => ("flashcards", "Flashcards", Shortcut::App("flashcards")),
        "files" => ("folder-open", "Files", Shortcut::App("files")),
        "transfer" => ("upload", "Wi-Fi Transfer", Shortcut::App("transfer")),
        "folders" => ("folder", "Folders", Shortcut::Files),
        "highlights" => ("pencil", HIGHLIGHTS_TITLE, Shortcut::List(Section::Highlights)),
        "annotations" => ("notebook-pen", ANNOTATIONS_TITLE, Shortcut::List(Section::Annotations)),
        "history" => ("history", "History", Shortcut::List(Section::History)),
        "collections" => ("folder-open", "Collections", Shortcut::List(Section::Collections)),
        "insights" => ("chart", "Insights", Shortcut::List(Section::Insights)),
        _ => return None,
    };
    Some(Tile { icon, label, sub: None, to })
}

/// Where the cover of `info` is cached; made in the background if it isn't there yet
/// (`Event::RefreshBookPreview` once it is).
pub(crate) fn book_cover(info: &Info, hub: &Hub, context: &Context) -> PathBuf {
    let cover = cover_path(context, &info.file.path);
    if !cover.exists() {
        let mut pending = PENDING_COVERS.lock().unwrap_or_else(|e| e.into_inner());
        if pending.insert(cover.clone()) {
            let job = CoverJob { hub: hub.clone(), path: info.file.path.clone(),
                                 full_path: context.library.home.join(&info.file.path), cover: cover.clone() };
            COVER_JOBS.lock().unwrap_or_else(|e| e.into_inner()).send(job).ok();
        }
    }
    cover
}

struct CoverJob {
    hub: Hub,
    path: PathBuf,
    full_path: PathBuf,
    cover: PathBuf,
}

lazy_static! {
    // One thread makes the covers, one book after the other.
    static ref COVER_JOBS: Mutex<std::sync::mpsc::Sender<CoverJob>> = {
        let (tx, rx) = std::sync::mpsc::channel::<CoverJob>();
        thread::spawn(move || {
            // A book stays in PENDING_COVERS: one without a cover isn't tried again.
            for job in rx {
                make_cover(&job);
            }
        });
        Mutex::new(tx)
    };
}

// Written next to the cover, then renamed: a cover is whole or isn't there.
fn make_cover(job: &CoverJob) {
    let _guard = EXCLUSIVE_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pixmap) = book::open(&job.full_path).and_then(|mut doc| {
        doc.thumbnail(COVER_WIDTH as u32, COVER_HEIGHT as u32, CURRENT_DEVICE.color_samples())
    }) else {
        return;
    };
    if let Some(parent) = job.cover.parent() {
        fs::create_dir_all(parent).ok();
    }
    let part = job.cover.with_extension("png.part");
    if pixmap.save(&part.to_string_lossy()).is_ok() && fs::rename(&part, &job.cover).is_ok() {
        job.hub.send(Event::RefreshBookPreview(job.path.clone(), Some(job.cover.clone()))).ok();
    } else {
        fs::remove_file(&part).ok();
    }
}

/// The files and folders in the trash, its library's own files (hidden) left out.
fn trash_files(trash: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(trash).into_iter().flatten().flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
}

/// Cached cover of a book, next to the library's thumbnail previews.
fn cover_path(context: &Context, path: &Path) -> PathBuf {
    let thumb = context.library.thumbnail_preview(path);
    let stem = thumb.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    thumb.with_file_name(format!("{}-cover.png", stem))
}

/// Whether a list of the side navigation has the book (those that aren't lists have
/// every book).
fn in_section(section: Section, info: &Info) -> bool {
    match section {
        Section::Highlights => highlights_count(info) > 0,
        Section::Annotations => notes_count(info) > 0,
        Section::History => info.reader.is_some(),
        _ => true,
    }
}

/// The book that was opened last and isn't finished.
fn continue_reading(books: &[Info]) -> Option<Info> {
    books.iter()
         .filter(|info| info.reader.as_ref().is_some_and(|r| !r.finished))
         .max_by_key(|info| info.reader.as_ref().unwrap().opened)
         .cloned()
}

/// The title of the books with highlights.
pub const HIGHLIGHTS_TITLE: &str = "Highlights";
/// The title of the books with notes ("Notes" is the Notes app).
pub const ANNOTATIONS_TITLE: &str = "Annotations";

// Highlights without a note.
fn highlights_count(info: &Info) -> usize {
    info.reader.as_ref().map_or(0, |r| r.annotations.iter().filter(|a| a.note.is_empty()).count())
}

fn notes_count(info: &Info) -> usize {
    info.reader.as_ref().map_or(0, |r| r.annotations.iter().filter(|a| !a.note.is_empty()).count())
}

/// The first words of the page at `offset`, up to a few lines' worth. A page rarely starts
/// with a sentence: it's shown after an ellipsis.
fn page_excerpt(doc: &mut dyn Book, offset: usize) -> String {
    let Some(page) = doc.page_at(offset) else { return String::new() };
    let words = doc.page_words(page);
    let mut text = String::new();
    for word in words {
        let w = word.text.trim();
        if w.is_empty() {
            continue;
        }
        // The parts of a word broken at a soft hyphen are joined, as the reader does.
        if text.ends_with('\u{AD}') {
            text.pop();
        } else if !text.is_empty() && !text.ends_with('-') {
            text.push(' ');
        }
        text.push_str(w);
        if text.chars().count() > 320 {
            break;
        }
    }
    // Start at the next sentence when it's close: "…nhau. Thế rồi…" → "Thế rồi…".
    let head: String = text.chars().take(120).collect();
    if let Some(pos) = [". ", "! ", "? ", "… ", ".\u{201D} "].iter().filter_map(|p| head.find(p).map(|i| i + p.len())).min() {
        let rest = text[pos..].trim_start();
        if rest.chars().next().is_some_and(|c| c.is_uppercase() || c == '\u{201C}' || c == '"') {
            return rest.to_string();
        }
    }
    format!("\u{2026}{}", text)
}

impl View for Home {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            // Wi-Fi icon of the status bar.
            Event::Device(DeviceEvent::NetUp) | Event::Device(DeviceEvent::NetDown) => {
                if let Some(bar) = self.children.iter_mut().find_map(|c| c.downcast_mut::<StatusBar>()) {
                    bar.update(context, rq);
                }
                false
            },
            Event::Home(ref action) => {
                match action {
                    Action::Mode(mode) => { self.set_mode(*mode, hub, rq, context); },
                    Action::HomeAgain => if !self.set_mode(Mode::Home, hub, rq, context) {
                        self.greet(hub, rq, context);
                    },
                    Action::Section(section) => self.set_section(*section, hub, rq, context),

                    Action::OpenList(section) => self.open_list(*section, hub, rq, context),

                    Action::Tab(tab) => self.set_tab(*tab, hub, rq, context),
                    Action::LibraryStyle(style) => self.set_library_style(*style, hub, rq, context),
                    Action::OpenDir(path) => self.open_dir(path, hub, rq, context),
                    Action::Search => self.toggle_search(None, hub, rq, context),
                    Action::BookMenu(info, rect) => self.toggle_book_menu(info, *rect, rq, context),
                    Action::AppsMenu(_) => self.toggle_launcher(LauncherKind::Apps, rq, context),
                    Action::ToolsMenu(_) => self.toggle_launcher(LauncherKind::Tools, rq, context),
                    Action::QuickPanel => self.toggle_quick_panel(None, hub, rq, context),
                    Action::Quick(action) => self.quick_action(*action, hub, rq, context),
                    Action::Feeds(action) => self.feeds_action(action, hub, rq, context),
                    Action::ArticleRead(id) => {
                        let store = self.feed_store();
                        if let Some(item) = store.item_mut(id).filter(|item| !item.read) {
                            item.read = true;
                            store.save_items();
                        }
                    },
                    Action::ArticleFetched(id) => {
                        if self.article_prefetch.as_ref() == Some(id) {
                            self.article_prefetch = None;
                        }
                        if self.article_loading.as_ref() == Some(id) {
                            self.article_loading = None;
                            if let Some(index) = self.feeds_panel_index() {
                                let status = self.feeds_status.clone();
                                self.children[index].downcast_mut::<FeedsPanel>().unwrap().set_subtitle(status, rq);
                            }
                            if self.mode == Mode::Feeds {
                                self.open_article_now(id, self.article_replace, hub);
                            }
                        }
                    },
                    Action::FeedFetched(result) => {
                        // Shown when every feed is in (`FeedsDone`), but the first time,
                        // when the list is still empty.
                        let store = self.feed_store();
                        let was_empty = store.items.is_empty();
                        store.merge(result);
                        if was_empty && !store.items.is_empty() && self.mode == Mode::Feeds {
                            self.refresh_feeds(false, rq);
                        }
                    },
                    Action::FeedsDone { failed, total, error } => {
                        self.feeds_fetching = false;
                        let now = chrono::Utc::now().timestamp();
                        // Nothing came (Wi-Fi not quite back after a wake): try again in a minute.
                        self.feeds_last_fetch = Some(if *failed == *total { now - FEEDS_MAX_AGE + 60 } else { now });
                        if *failed != *total {
                            remember_feeds_fetch(now);
                        }
                        self.feed_store().save_items();
                        let status = if *failed == *total { "Offline".to_string() } else { updated_label(now, &context.settings.time_format) };
                        self.feeds_status = status;
                        if self.mode == Mode::Feeds {
                            self.refresh_feeds(false, rq);
                        }
                        if *failed > 0 && self.feeds_manual {
                            let error = error.clone().unwrap_or_default();
                            let message = if *failed == *total {
                                format!("Can't fetch the feeds: {}", error)
                            } else {
                                format!("{} of {} feeds failed: {}", failed, total, error)
                            };
                            self.notify(message, hub, rq, context);
                        }
                    },
                    Action::ArticlesPrefetched => {
                        if self.mode == Mode::Feeds {
                            self.refresh_feeds(false, rq);
                        }
                    },
                    Action::FeedsCheck => if context.online {
                        self.fetch_feeds_if_stale(hub, rq, context);
                    },
                    Action::FeedThumbs => {
                        if let Some(index) = self.feeds_panel_index() {
                            self.children[index].downcast_ref::<FeedsPanel>().unwrap().refresh_thumbs(rq);
                        }
                    },
                    Action::Chapter(path, offset, title, excerpt) => {
                        self.chapters.insert((path.clone(), *offset), (title.clone(), excerpt.clone()));
                        if let Some(card) = self.children.iter_mut()
                                                .filter_map(|c| c.downcast_mut::<ContinueCard>())
                                                .find(|c| c.path() == Some(path)) {
                            card.set_chapter((title.clone(), excerpt.clone()), rq);
                        }
                    },
                }
                true
            },
            Event::Gesture(GestureEvent::Rotate { quarter_turns, .. }) if quarter_turns != 0 => {
                let (_, dir) = CURRENT_DEVICE.mirroring_scheme();
                let n = (4 + (context.display.rotation - dir * quarter_turns)) % 4;
                hub.send(Event::Select(EntryId::Rotate(n))).ok();
                true
            },
            Event::HideKeyboard => {
                self.toggle_keyboard(false, hub, rq, context);
                true
            },
            Event::Focus(v) => {
                if self.focus != v {
                    self.focus = v;
                    if v.is_some() {
                        self.toggle_keyboard(true, hub, rq, context);
                    }
                }
                true
            },
            Event::Show(ViewId::Keyboard) => {
                self.toggle_keyboard(true, hub, rq, context);
                true
            },
            Event::Toggle(ViewId::SearchBar) => {
                self.toggle_search(None, hub, rq, context);
                true
            },
            Event::Close(ViewId::SearchBar) => {
                self.toggle_search(Some(false), hub, rq, context);
                true
            },
            Event::Submit(ViewId::HomeSearchInput, ref text) if self.mode == Mode::Feeds => {
                let query = fold(text.trim());
                self.query_text = text.clone();
                self.feed_query = if query.is_empty() { None } else { Some(query) };
                self.toggle_keyboard(false, hub, rq, context);
                self.refresh_feeds(true, rq);
                true
            },
            Event::Submit(ViewId::HomeSearchInput, ref text) => {
                self.query = BookQuery::new(text);
                self.query_text = text.clone();
                if self.query.is_some() {
                    self.toggle_keyboard(false, hub, rq, context);
                    self.refresh_entries(true, hub, rq, context);
                } else {
                    self.notify("Invalid search query.".to_string(), hub, rq, context);
                }
                true
            },
            Event::Select(EntryId::SearchAuthor(ref author)) => {
                let text = format!("'a {}", author);
                if let Some(query) = BookQuery::new(&text) {
                    self.close_overlays(hub, rq, context);
                    self.search_visible = true;
                    self.query = Some(query);
                    self.query_text = text;
                    self.current_page = 0;
                    self.rebuild(hub, rq, context);
                }
                true
            },
            Event::ToggleNear(ViewId::SortMenu, rect) | Event::ToggleNear(ViewId::TitleMenu, rect) => {
                self.toggle_sort_menu(rect, rq, context);
                true
            },
            Event::ToggleNear(ViewId::MainMenu, rect) => {
                toggle_main_menu(self, rect, None, rq, context);
                true
            },
            Event::ToggleNear(ViewId::BatteryMenu, rect) => {
                toggle_battery_menu(self, rect, None, rq, context);
                true
            },
            Event::ToggleNear(ViewId::ClockMenu, rect) => {
                toggle_clock_menu(self, rect, None, rq, context);
                true
            },
            Event::ToggleNear(ViewId::LibraryMenu, rect) => {
                self.toggle_library_menu(rect, rq, context);
                true
            },
            Event::Select(EntryId::FeedToggleSaved(ref id)) => {
                if let Some(item) = self.feed_store().item_mut(id) {
                    item.saved = !item.saved;
                }
                self.feed_store().save_items();
                self.refresh_feeds(false, rq);
                true
            },
            Event::Select(EntryId::FeedToggleRead(ref id)) => {
                if let Some(item) = self.feed_store().item_mut(id) {
                    item.read = !item.read;
                }
                self.feed_store().save_items();
                self.refresh_feeds(false, rq);
                true
            },
            Event::Select(EntryId::FeedFullPage(ref id)) => {
                self.open_full_page(id, hub, rq);
                true
            },
            Event::Select(EntryId::FeedMarkAllRead) => {
                self.confirm("Mark every article as read?".to_string(), EntryId::FeedMarkAllRead, rq, context);
                true
            },
            Event::Confirmed(EntryId::FeedMarkAllRead) => {
                self.feed_store().mark_all_read();
                self.refresh_feeds(false, rq);
                true
            },
            Event::Select(EntryId::FeedAdd) => {
                self.toggle_add_feed(true, hub, rq, context);
                true
            },
            Event::Close(ViewId::AddFeed) => {
                self.toggle_add_feed(false, hub, rq, context);
                true
            },
            Event::Submit(ViewId::AddFeedInput, ref url) => {
                self.toggle_add_feed(false, hub, rq, context);
                let url = url.trim().to_string();
                if url.is_empty() {
                    return true;
                }
                match self.feed_store().add_feed(&url) {
                    Ok(()) => {
                        let url = self.feed_store().feeds.last().map(|f| vec![f.url.clone()]);
                        self.refresh_feeds(false, rq);
                        self.fetch_feeds(url, true, hub, rq, context);
                    },
                    Err(e) => self.notify(format!("Can't add the feed: {}.", e), hub, rq, context),
                }
                true
            },
            Event::Select(EntryId::FeedAddCategory(ref name)) => {
                let added = self.feed_store().add_category(name);
                if !added.is_empty() {
                    self.refresh_feeds(false, rq);
                    self.fetch_feeds(Some(added), true, hub, rq, context);
                }
                true
            },
            Event::Select(EntryId::FeedRemoveCategory(ref name)) => {
                self.confirm(format!("Remove the {} feeds?", name), EntryId::FeedRemoveCategory(name.clone()), rq, context);
                true
            },
            Event::Confirmed(EntryId::FeedRemoveCategory(ref name)) => {
                self.feed_store().remove_category(name);
                if self.feed_category.as_deref() == Some(name.as_str()) {
                    self.feed_category = None;
                }
                self.refresh_feeds(false, rq);
                true
            },
            Event::Select(EntryId::FeedRemove(ref url)) => {
                let title = self.feed_store().feeds.iter().find(|f| &f.url == url)
                                .map_or_else(|| url.clone(), |f| f.title.clone());
                self.confirm(format!("Remove the feed {}?", title), EntryId::FeedRemove(url.clone()), rq, context);
                true
            },
            Event::Confirmed(EntryId::FeedRemove(ref url)) => {
                self.feed_store().remove_feed(url);
                self.refresh_feeds(false, rq);
                true
            },
            Event::Select(EntryId::SearchBooks) => {
                if self.mode == Mode::Feeds {
                    self.close_overlays(hub, rq, context);
                    self.mode = Mode::Home;
                    self.search_visible = true;
                    self.query = None;
                    self.query_text.clear();
                    self.current_page = 0;
                    self.rebuild(hub, rq, context);
                    hub.send(Event::Focus(Some(ViewId::HomeSearchInput))).ok();
                } else {
                    self.toggle_search(Some(true), hub, rq, context);
                }
                true
            },
            Event::Close(ViewId::RenameDocument) => {
                self.toggle_rename_document(false, hub, rq, context);
                true
            },
            Event::Select(EntryId::Sort(sort_method)) => {
                let selected_library = context.settings.selected_library;
                context.settings.libraries[selected_library].sort_method = sort_method;
                self.sort_method = sort_method;
                self.reverse_order = sort_method.reverse_order();
                let reverse_order = self.reverse_order;
                if let Some(index) = locate_by_id(self, ViewId::SortMenu) {
                    if let Some(entry) = self.child_mut(index).children_mut().last_mut()
                                             .and_then(|c| c.downcast_mut::<MenuEntry>()) {
                        entry.update(reverse_order, rq);
                    }
                }
                self.sort(hub, rq, context);
                true
            },
            Event::Select(EntryId::ReverseOrder) => {
                self.reverse_order = !self.reverse_order;
                self.sort(hub, rq, context);
                true
            },
            Event::Select(EntryId::LoadLibrary(index)) => {
                self.load_library(index, hub, rq, context);
                true
            },
            Event::Select(EntryId::Import) => {
                context.library.import(&context.settings.import);
                context.library.sort(self.sort_method, self.reverse_order);
                self.refresh_all(hub, rq, context);
                true
            },
            Event::Select(EntryId::CleanUp) => {
                context.library.clean_up();
                self.refresh_all(hub, rq, context);
                true
            },
            Event::Select(EntryId::Flush) => {
                context.library.flush();
                true
            },
            Event::Select(EntryId::ToggleShowHidden) => {
                context.library.show_hidden = !context.library.show_hidden;
                self.refresh_all(hub, rq, context);
                true
            },
            Event::Select(EntryId::SetStatus(ref path, status)) => {
                self.set_status(path, status, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetFavorite(ref path, favorite)) => {
                self.set_favorite(path, favorite, hub, rq, context);
                true
            },
            Event::Select(EntryId::EmptyTrash) => {
                self.confirm("Erase every book in the trash? This can't be undone.".to_string(),
                             EntryId::EmptyTrash, rq, context);
                true
            },
            Event::Confirmed(EntryId::EmptyTrash) => {
                self.empty_trash(hub, rq, context);
                true
            },
            Event::Select(EntryId::Rename(ref path)) => {
                self.target_document = Some(path.clone());
                self.toggle_rename_document(true, hub, rq, context);
                true
            },
            Event::Submit(ViewId::RenameDocumentInput, ref file_name) => {
                if let Some(ref path) = self.target_document.take() {
                    if let Err(e) = self.rename(path, file_name, hub, rq, context) {
                        eprintln!("Can't rename document: {:#}.", e);
                        self.notify(format!("Can't rename: {}.", e), hub, rq, context);
                    }
                }
                true
            },
            Event::Select(EntryId::Remove(ref path)) => {
                let name = path.file_name().map_or_else(|| path.display().to_string(),
                                                        |n| n.to_string_lossy().into_owned());
                self.confirm(format!("Move {} to the trash?", name), EntryId::Remove(path.clone()), rq, context);
                true
            },
            Event::Confirmed(EntryId::Remove(ref path)) => {
                if let Err(e) = self.remove(path, hub, rq, context) {
                    eprintln!("Can't remove document: {:#}.", e);
                    self.notify(format!("Can't remove: {}.", e), hub, rq, context);
                }
                true
            },
            Event::Close(ViewId::ConfirmDialog) => {
                if let Some(index) = locate_by_id(self, ViewId::ConfirmDialog) {
                    rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
                    self.children.remove(index);
                }
                true
            },
            Event::SelectDirectory(ref path) |
            Event::Select(EntryId::SelectDirectory(ref path)) => {
                let path = path.clone();
                self.open_dir(&path, hub, rq, context);
                true
            },
            Event::Page(dir) => {
                self.go_to_neighbor(dir, hub, rq, context);
                true
            },
            Event::Chapter(dir) => {
                let last = self.pages_count.saturating_sub(1);
                let page = if dir == CycleDir::Previous { 0 } else { last };
                self.go_to_page(page, hub, rq, context);
                true
            },
            Event::GoTo(location) => {
                self.go_to_page(location, hub, rq, context);
                true
            },
            Event::Device(DeviceEvent::Button { code: ButtonCode::Backward, status: ButtonStatus::Pressed, .. }) => {
                self.go_to_neighbor(CycleDir::Previous, hub, rq, context);
                true
            },
            Event::Device(DeviceEvent::Button { code: ButtonCode::Forward, status: ButtonStatus::Pressed, .. }) => {
                self.go_to_neighbor(CycleDir::Next, hub, rq, context);
                true
            },
            // Reading defaults, from the quick settings.
            Event::Select(EntryId::SetFontSize(v)) => {
                context.settings.reader.font_size = v as f32 / 10.0;
                true
            },
            Event::Select(EntryId::SetMarginWidth(width)) => {
                context.settings.reader.margin_width = width;
                true
            },
            Event::Select(EntryId::SetLineHeight(x)) => {
                context.settings.reader.line_height = 1.0 + x as f32 / 10.0;
                true
            },
            Event::Select(EntryId::ShowFrontlight) => {
                hub.send(Event::Show(ViewId::Frontlight)).ok();
                true
            },
            Event::Reseed => {
                self.reseed(hub, rq, context);
                true
            },
            _ => false,
        }
    }

    fn render(&self, _fb: &mut dyn Framebuffer, _rect: Rectangle, _fonts: &mut Fonts) {
    }

    fn resize(&mut self, rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        // Drop the overlays: they're positioned for the previous geometry. Not the messages: a
        // reminder stays until tapped, and comes only once.
        let notifications: Vec<Box<dyn View>> = self.children.split_off(self.base_len.min(self.children.len()))
                                                    .into_iter().filter(|c| c.is::<Notification>()).collect();
        if self.focus.is_some() {
            context.kb_rect = Rectangle::default();
            self.focus = None;
        }
        self.rect = rect;
        self.rebuild(hub, rq, context);
        for mut notif in notifications {
            notif.resize(rect, hub, rq, context);
            self.children.push(notif);
        }
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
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

/// When the feeds were last fetched, kept across Titos' restarts (it starts again after every
/// app): without it, each return from Notes or the Calendar downloaded all the feeds again.
/// In `/tmp`: gone with a reboot, and no write to the flash.
#[cfg(not(feature = "emulator"))]
const FEEDS_FETCHED_FILE: &str = "/tmp/titos_feeds_fetched";

#[cfg(not(feature = "emulator"))]
fn remembered_feeds_fetch() -> Option<i64> {
    let then: i64 = std::fs::read_to_string(FEEDS_FETCHED_FILE).ok()?.trim().parse().ok()?;
    // Not from a clock that has since been set back.
    (then <= chrono::Utc::now().timestamp()).then_some(then)
}

#[cfg(not(feature = "emulator"))]
fn remember_feeds_fetch(now: i64) {
    std::fs::write(FEEDS_FETCHED_FILE, now.to_string()).ok();
}

#[cfg(feature = "emulator")]
fn remembered_feeds_fetch() -> Option<i64> {
    None
}

#[cfg(feature = "emulator")]
fn remember_feeds_fetch(_now: i64) {
}
