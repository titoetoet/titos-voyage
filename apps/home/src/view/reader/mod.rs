pub mod chrome;
mod font_extras;
mod bilingual;
mod contents;
mod results_bar;
mod results_label;
mod edge_light;
mod selection;

use std::thread;
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::atomic::Ordering as AtomicOrdering;
use std::path::{Path, PathBuf};
use std::io::prelude::*;
use std::fs::OpenOptions;
use std::collections::{VecDeque, BTreeMap};
use fxhash::{FxHashMap, FxHashSet};
use chrono::Local;
use regex::Regex;
use septem::prelude::*;
use septem::{Roman, Digit};
use rand_core::RngCore;
use crate::input::{DeviceEvent, FingerStatus, ButtonCode, ButtonStatus};
use crate::framebuffer::{Framebuffer, UpdateMode, Pixmap};
use crate::view::{View, Event, Hub, Bus, RenderQueue, RenderData};
use crate::view::{ViewId, Id, ID_FEEDER, EntryKind, EntryId, SliderId, WebMode};
use crate::view::{SMALL_BAR_HEIGHT, BIG_BAR_HEIGHT, THICKNESS_MEDIUM};
use crate::unit::{scale_by_dpi, mm_to_px};
use crate::device::CURRENT_DEVICE;
use crate::helpers::AsciiExtension;
use crate::font::Fonts;
use self::chrome::{TopBar, BottomBar, ReadingSettings, ReadingState, Progress, Action as ReadingAction, Tab as ReadingTab, tone_curve};
use self::results_bar::ResultsBar;
use self::bilingual::Bilingual;
use self::contents::{ContentsDrawer, Contents, ChapterItem, BookmarkItem, NoteItem, WordItem, Tab as ContentsTab};
use crate::view::common::{locate, rlocate, locate_by_id};
use crate::view::common::{toggle_main_menu, toggle_battery_menu, toggle_clock_menu};
use crate::view::filler::Filler;
use crate::view::named_input::NamedInput;
use crate::view::search_bar::SearchBar;
use crate::view::keyboard::Keyboard;
use crate::view::menu::{Menu, MenuKind};
use crate::view::notification::Notification;
use crate::view::explain::Explain;
use crate::view::footnote::Footnote;
use crate::view::picture::Picture;
use crate::settings::{FinishedAction, ButtonHoldAction, TapZones, TapZone};

/// The largest text the reading settings offer, in points, whatever `titos.toml` says
/// (it used to stop at 1.5 times the default size).
const MAX_FONT_SIZE: f32 = 28.0;
use crate::document::prepared::{layout_settings, LayoutSettings, PreparedSlot};
use crate::gesture::{GestureEvent, QuickHolds};
use crate::document::book::{self, Book, Chapter, Pos, Target, Word, ResolvedToc};
use crate::document::{SimpleTocEntry, TocLocation};
use crate::metadata::{Info, FileInfo, ReaderInfo, Annotation, TextAlign, make_query};
use crate::metadata::{DEFAULT_CONTRAST_EXPONENT, DEFAULT_CONTRAST_GRAY, DEFAULT_TEXT_WEIGHT, ContrastTheme};
use crate::geom::{Point, Rectangle, Boundary, CornerSpec, BorderSpec};
use crate::geom::{Dir, DiagDir, CycleDir, LinearDir, halves};
use crate::color::{BLACK, WHITE, GRAY08, GRAY10};
use crate::context::Context;
use crate::view::home::{Action as HomeAction, HomeQuickPanel, QuickAction};
use crate::view::ui::{self as kit, px};
use crate::view::home::feeds::FeedsAction;

const HISTORY_SIZE: usize = 32;
/// Page turns the back chip stays for after a jump.
const BACK_CHIP_TURNS: u8 = 3;
/// Titos: the reading position is saved every so many pages or so long after it changed, not
/// only when the reader goes away: a crash or a kill in between loses a few pages at most.
const SAVE_EVERY_PAGES: usize = 8;
const SAVE_EVERY: Duration = Duration::from_secs(120);
/// Titos: that save waits for the reader to have been left alone this long: it writes the
/// book's whole reading state (every highlight) and syncs it, on the thread that draws the
/// pages. Done in the page turn that made it due, that page waited for the storage.
const SAVE_QUIET: Duration = Duration::from_millis(1500);
/// Titos: pages leafed through without such a moment: saved all the same once this many
/// have gone by.
const SAVE_AT_LATEST_PAGES: usize = 4 * SAVE_EVERY_PAGES;
/// Titos: a search stops at this many matches ("First N results"): a common word matched on
/// every page, each match an event for the main loop and boxes kept for good.
const MAX_SEARCH_RESULTS: usize = 500;
/// Titos: a thread that walks the book (the search, the table of contents) lets go of it this
/// long after each page or entry: a page turn waiting for the book gets it then, where the
/// search took it again at once, page after page.
const BOOK_PAUSE: Duration = Duration::from_millis(1);
const RECT_DIST_JITTER: f32 = 24.0;
// Titos: how far from a word a tap still selects it (the gaps between paragraphs show the bars).
const TAP_WORD_JITTER: f32 = 6.0;
// Titos: a second tap on a word this soon after the first selects its sentence; a single tap
// on a word waits this long before showing or hiding the bars.
const DOUBLE_TAP_DELAY: Duration = Duration::from_millis(300);
// Titos: how far from the selection's first or last word a finger put down takes that end, to
// drag it at once (no hold needed).
const HANDLE_JITTER: f32 = 40.0;
const ANNOTATION_DRIFT: u8 =  0x44;
const HIGHLIGHT_DRIFT: u8 =  0x22;
const MEM_SCHEME: &str = "mem:";

/// Titos: the reading settings (font, size, spacing…) last chosen in a feed article,
/// for the next articles. Feed articles are documents in memory, with no metadata to keep them.
static ARTICLE_SETTINGS: Mutex<Option<ReaderInfo>> = Mutex::new(None);

/// Titos: a web page loading (`open_url`). One at a time: taps while it loads are ignored.
static WEB_LOADING: AtomicBool = AtomicBool::new(false);

/// Titos: `Event::OpenUrl`. Loads the page in the background, then has the app open it in a new
/// reader (`Event::OpenWebPage`, or `Event::OpenHtml` for its reader view); Back comes back here.
pub fn open_url(url: &str, mode: WebMode, hub: &Hub, context: &Context) {
    // Wi-Fi turned off on purpose: left off. Only idled off to save the battery
    // (`context.online` is false then too), the thread below wakes it, as the feeds do.
    if wifi_off(context.settings.wifi, context.online) {
        hub.send(Event::Notify("Wi-Fi is off.".to_string())).ok();
        return;
    }
    if WEB_LOADING.swap(true, AtomicOrdering::SeqCst) {
        return;
    }
    hub.send(Event::Notify("Loading page…".to_string())).ok();
    let url = url.to_string();
    let hub = hub.clone();
    thread::spawn(move || {
        let online = ::ui::net::ensure_online(::ui::net::WAIT);
        let page = match mode {
            WebMode::FullPage => crate::web::fetch_page(&url).map(Event::OpenWebPage),
            WebMode::ReaderView => crate::web::reader_page(&url).map(|html| Event::OpenHtml(html, None)),
        };
        WEB_LOADING.store(false, AtomicOrdering::SeqCst);
        match page {
            Ok(evt) => { hub.send(evt).ok(); },
            Err(e) => {
                eprintln!("Can't open {}: {:#}.", url, e);
                let message = if online { format!("Can't open the page: {}.", e) } else { "No connection.".to_string() };
                hub.send(Event::Notify(message)).ok();
            },
        }
    });
}

/// Whether a request is not even to be tried: Wi-Fi is off in the settings (`wifi`), and
/// nothing else connects (`online`: the emulator has no Wi-Fi setting to speak of).
fn wifi_off(wifi: bool, online: bool) -> bool {
    !wifi && !online
}

/// Dark mode is the reader's alone (`appearance.dark-mode`, its Theme sheet): the screen is
/// inverted while a reader is the view and dark mode is on, never elsewhere. Inverted, an e-ink
/// screen ghosts too much for Home, menus and keyboards (A2 and DU have no waveforms for it).
/// Called by the main loop before it renders: on a change, the whole screen again.
pub fn follow_dark(view: &dyn View, rq: &mut RenderQueue, context: &mut Context) {
    let dark = context.settings.inverted && view.is::<Reader>();
    if context.fb.inverted() != dark {
        context.fb.set_inverted(dark);
        rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Full));
    }
}

pub struct Reader {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    doc: Arc<Mutex<Box<dyn Book>>>,
    cache: BTreeMap<usize, Resource>,                // Cached page pixmaps.
    unrendered: FxHashSet<usize>,                    // Titos: the blank ones of `cache`, failed.
    blank_notified: Option<usize>,                   // Titos: the blank page last said to be so.
    prefetch: Arc<AtomicUsize>,                      // Bumped on each update: older prefetches stop.
    epoch: usize,                                    // Titos: the layout's, new when the cache is cleared.
    chunks: Vec<RenderChunk>,                        // Chunks of pages being rendered.
    text: FxHashMap<usize, Vec<Word>>,               // Words of the current chunks.
    // Titos: the same words as the vocabulary keeps them (`vocabulary::normalize`), made once
    // per page (`load_text`): drawing the page looks each of them up in `vocabulary`.
    text_keys: FxHashMap<usize, Vec<String>>,
    annotations: FxHashMap<usize, Vec<Annotation>>,  // Annotations for the current chunks.
    noninverted_regions: FxHashMap<usize, Vec<Boundary>>,
    focus: Option<ViewId>,
    search: Option<Search>,
    search_direction: LinearDir,
    held_buttons: FxHashSet<ButtonCode>,
    selection: Option<Selection>,
    // Titos: a tap on a word or a picture waiting for a second one (`DOUBLE_TAP_DELAY`): where, on what,
    // its number (`Event::TapTimeout`), the page it was on.
    pending_tap: Option<(Point, TapTarget, u32, usize)>,
    tap_count: u32,
    // Titos: an end of the selection taken by a finger put down on it: the selection then.
    grab: Option<[Pos; 2]>,
    // Titos: what's left of a finger that dragged an end, when it lifted: its swipe turns no
    // page, and its tap (`true`: it moved the end) does nothing either.
    swallow: Option<bool>,
    // Titos: holds are quick (`HOLD_DELAY_QUICK`) while a reader is open.
    _quick_holds: QuickHolds,
    target_annotation: Option<[Pos; 2]>,
    history: VecDeque<usize>,
    state: State,
    info: Info,
    current_page: usize,
    pages_count: usize,
    contrast: Contrast,
    // Titos: text weight and contrast theme, applied when the page is drawn.
    tone: Option<Box<[u8; 256]>>,
    page_turns: usize,
    ephemeral: bool,
    // A bookmark, highlight or note was added, changed or removed: saved after the event.
    marks_changed: bool,
    finished: bool,
    // Titos: the page the reading position was last saved at (or seen: `position_seen`), the
    // pages gone to since, and when the first of them was.
    saved_position: (usize, usize, Option<Instant>),
    // Titos: when the last of those pages was gone to, and when the `SavePosition` that is
    // on its way is due (`position_seen`).
    last_turn: Instant,
    save_asked: Option<Instant>,
    page_end: Option<usize>,                         // Titos: where the page shown ends (`update`).
    // Where to hand the document back when the reader goes away, with its path and
    // layout settings (set by `quit`).
    prepared: Option<(PreparedSlot, PathBuf, LayoutSettings)>,
    // Titos: the feed item shown, from the `titos-article` meta of an article's HTML.
    // Turning the page past its end opens the next article.
    article: Option<String>,
    // Titos: the web page shown, from the `titos-url` meta (`crate::web`), and how.
    web: Option<(String, WebMode)>,
    // Font size changes asked: taps on A−/A+ in a row lay the book out once.
    font_changes: usize,
    // The table of contents with its entries' positions: resolved in the background once the
    // book is open (`resolve_toc_ahead`), or here when it's needed before that's done.
    resolved_toc: TocSlot,
    // After a jump (a link, a footnote, the contents…): "← p. N" at the bottom of the page,
    // back to where the jump started, for a few page turns.
    back_chip: Option<BackChip>,
    // `settings.reader.progress_line`, for drawing.
    progress_line: bool,
    // Light from a finger sliding along the page's left or right edge.
    edge_light: edge_light::EdgeLight,
    // Titos: Bilingual mode, on (the translations shown) or off. Shown in landscape only.
    bilingual: Option<Bilingual>,
    // Titos: the rotation Bilingual mode turned the screen from (to landscape): turning it off
    // turns the screen back.
    bilingual_rotation: Option<i8>,
    // Titos: the words looked up in the book (`crate::vocabulary`), as normalized: they're
    // underlined faintly where they come again.
    vocabulary: FxHashSet<String>,
}

type TocSlot = Arc<Mutex<Option<Arc<ResolvedToc>>>>;

#[derive(Debug)]
struct BackChip {
    label: String,
    turns_left: u8,
}

// Titos: what a tap waiting for a second one was on: two taps on a word select its sentence,
// on a picture show it on the whole screen.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum TapTarget {
    Word(Pos),
    Picture(Pos, usize),
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum State {
    Idle,
    Selection(i32),
}

#[derive(Debug)]
struct Selection {
    start: Pos,
    end: Pos,
    anchor: Pos,
    // Titos: the words of the pages turned with it (a swipe or a button keeps it, for a tap
    // on the next page to stretch it there): its text is taken from them too.
    kept: Vec<Word>,
    // What the finger's drag drew in A2 (black and white, fast): updated in full when it lifts.
    drawn_fast: Option<Rectangle>,
}

#[derive(Debug)]
struct Resource {
    pixmap: Pixmap,
    frame: Rectangle,  // The part of the pixmap shown: all of it.
    scale: f32,
}

#[derive(Debug, Clone)]
struct RenderChunk {
    location: usize,
    frame: Rectangle,  // A subrectangle of the corresponding resource's frame.
    position: Point,
    scale: f32,
}

#[derive(Debug)]
struct Search {
    /// Titos: what its results are sent with, told from an earlier search's.
    id: usize,
    query: String,
    highlights: BTreeMap<usize, Vec<Vec<Boundary>>>,
    running: Arc<AtomicBool>,
    current_page: usize,
    results_count: usize,
    /// Titos: stopped at `MAX_SEARCH_RESULTS`.
    capped: bool,
}

// Titos: searches' and layouts' ids, across readers.
static IDS: AtomicUsize = AtomicUsize::new(1);

fn next_id() -> usize {
    IDS.fetch_add(1, AtomicOrdering::Relaxed)
}

impl Default for Search {
    fn default() -> Self {
        Search {
            id: next_id(),
            query: String::new(),
            highlights: BTreeMap::new(),
            running: Arc::new(AtomicBool::new(true)),
            current_page: 0,
            results_count: 0,
            capped: false,
        }
    }
}

#[derive(Debug)]
struct Contrast {
    exponent: f32,
    gray: f32,
}

impl Default for Contrast {
    fn default() -> Contrast {
        Contrast {
            exponent: DEFAULT_CONTRAST_EXPONENT,
            gray: DEFAULT_CONTRAST_GRAY,
        }
    }
}

/// A page from another one.
#[derive(Debug, Copy, Clone)]
enum Step {
    At(Pos),
    Next(Pos),
    Previous(Pos),
}

impl Step {
    fn resolve(self, doc: &mut dyn Book) -> Option<Pos> {
        match self {
            Step::At(pos) => doc.page_at(pos),
            Step::Next(page) => doc.next_page(page),
            Step::Previous(page) => doc.previous_page(page),
        }
    }
}

fn word_separator(lang: &str) -> &'static str {
    let l = lang.to_ascii_lowercase();
    match l.as_str() {
        // https://en.wikipedia.org/wiki/Scriptio_continua
        // Japanese, Chinese, Burmese, Lao, Khmer, Thai, Bengali, Javanese, Sundanese.
        "ja" | "zh" | "my" | "lo" | "km" | "th" | "bn" | "jv" | "su" => "",
        _ => " ",
    }
}

impl Reader {
    pub fn new(rect: Rectangle, mut info: Info, hub: &Hub, context: &mut Context) -> Option<Reader> {
        let id = ID_FEEDER.next();
        // The dictionaries' indexes, read before the first word is looked up.
        crate::dictionary::warm();
        let settings = &context.settings;
        let path = context.library.home.join(&info.file.path);

        // Bilingual mode in landscape: the book in the left half.
        let bilingual = info.reader.as_ref().map_or(false, |r| r.bilingual).then(|| {
            Bilingual::new(Some(crate::translate::store_path(&context.library.home, &info.file.path.to_string_lossy())))
        });
        // The words looked up in it, underlined.
        let vocabulary = crate::vocabulary::words(&info.file.path.to_string_lossy()).into_iter()
                                                .map(|w| w.word).collect::<FxHashSet<String>>();
        let dims = context.display.dims;
        let dims = if bilingual.is_some() && dims.0 > dims.1 { (dims.0 / 2, dims.1) } else { dims };
        let layout_settings = layout_settings(info.reader.as_ref(), settings, dims);
        // A prepared book has this layout already: it's told all the same, for the chapters
        // that couldn't be read when it was last open (`Book::set_layout`).
        let doc = context.prepared.take(&path, &layout_settings).or_else(|| book::open(&path)).map(|mut doc| {
            doc.set_layout(&layout_settings);
            doc
        });

        doc.and_then(|mut doc| {
            // Where it was left, or its first page (a new book, a finished one, a position
            // that no longer holds). Only that page's chapter is laid out here, on the main
            // thread: the first chapter used to be too, every time, just to know that the
            // book has a page.
            let left_at = info.reader.as_ref().filter(|r| !r.finished).map(|r| r.current_page);
            let current_page = left_at.and_then(|pos| doc.page_at(pos))
                                      .or_else(|| doc.page_at(0))?;

            let mut contrast = Contrast::default();
            let pages_count = doc.end();

            // TODO: use get_or_insert_with?
            if let Some(ref mut r) = info.reader {
                r.opened = Local::now().naive_local();

                if r.finished {
                    r.finished = false;
                    r.current_page = current_page;
                }

                if let Some(exponent) = r.contrast_exponent {
                    contrast.exponent = exponent;
                }

                if let Some(gray) = r.contrast_gray {
                    contrast.gray = gray;
                }
            } else {
                info.reader = Some(ReaderInfo {
                    current_page,
                    pages_count,
                    .. Default::default()
                });
            }

            let tone = info.reader.as_ref().and_then(|r| {
                tone_curve(r.contrast_theme.unwrap_or_default(),
                           contrast.exponent, contrast.gray)
            });

            println!("{}", info.file.path.display());

            hub.send(Event::Update(UpdateMode::Partial)).ok();

            let reader = Reader {
                id,
                rect,
                children: Vec::new(),
                doc: Arc::new(Mutex::new(doc)),
                cache: BTreeMap::new(),
                unrendered: FxHashSet::default(),
            blank_notified: None,
                prefetch: Arc::new(AtomicUsize::new(0)),
                epoch: next_id(),
                chunks: Vec::new(),
                text: FxHashMap::default(),
                text_keys: FxHashMap::default(),
                annotations: FxHashMap::default(),
                noninverted_regions: FxHashMap::default(),
                focus: None,
                search: None,
                search_direction: LinearDir::Forward,
                held_buttons: FxHashSet::default(),
                selection: None,
                pending_tap: None,
                tap_count: 0,
                grab: None,
                swallow: None,
                _quick_holds: QuickHolds::new(),
                target_annotation: None,
                history: VecDeque::new(),
                state: State::Idle,
                info,
                current_page,
                pages_count,
                page_turns: 0,
                contrast,
                tone,
                ephemeral: false,
                marks_changed: false,
                finished: false,
                saved_position: (current_page, 0, None),
                last_turn: Instant::now(),
                save_asked: None,
                page_end: None,
                prepared: None,
                article: None,
                web: None,
                font_changes: 0,
                resolved_toc: TocSlot::default(),
                back_chip: None,
                progress_line: context.settings.reader.progress_line,
                edge_light: Default::default(),
                bilingual_rotation: (bilingual.is_some() && context.display.dims.0 > context.display.dims.1)
                    .then_some((context.display.rotation + 3) % 4),
                bilingual,
                vocabulary,
            };
            reader.resolve_toc_ahead();
            Some(reader)
        })
    }

    pub fn from_html(rect: Rectangle, html: &str, link_uri: Option<&str>, hub: &Hub, context: &mut Context) -> Reader {
        Reader::from_doc(rect, book::from_html(html), html, link_uri, hub, context)
    }

    /// Titos: a web page loaded whole (`web::fetch_page`), its folder giving the CSS and images.
    pub fn from_web_page(rect: Rectangle, path: &Path, hub: &Hub, context: &mut Context) -> Option<Reader> {
        let doc = book::open(path)?;
        let mut reader = Reader::from_doc(rect, doc, "", None, hub, context);
        reader.web = reader.web.take().map(|(url, _)| (url, WebMode::FullPage));
        Some(reader)
    }

    // A document of its own, not in the library. `html` is its source, where `link_uri` is looked for.
    fn from_doc(rect: Rectangle, mut doc: Box<dyn Book>, html: &str, link_uri: Option<&str>, hub: &Hub, context: &mut Context) -> Reader {
        let id = ID_FEEDER.next();

        let mut info = Info {
            file: FileInfo {
                path: PathBuf::from(MEM_SCHEME),
                kind: "html".to_string(),
                size: html.len() as u64,
            },
            .. Default::default()
        };

        let article = doc.metadata("titos-article");
        let web = doc.metadata(crate::web::URL_META).map(|url| (url, WebMode::ReaderView));
        // A reading state of its own, so that changing the font, size… shows in the menus.
        // Articles and web pages start with the settings of the previous one.
        let remembered = (article.is_some() || web.is_some()).then(|| ARTICLE_SETTINGS.lock().unwrap().clone()).flatten();
        info.reader = Some(remembered.unwrap_or_default());
        doc.set_layout(&layout_settings(info.reader.as_ref(), &context.settings, context.display.dims));
        let tone = info.reader.as_ref().and_then(|r| {
            tone_curve(r.contrast_theme.unwrap_or_default(),
                       DEFAULT_CONTRAST_EXPONENT, DEFAULT_CONTRAST_GRAY)
        });
        let pages_count = doc.end();
        info.title = doc.info().title;

        // The page with the link to `link_uri` (the current chapter in a table of contents).
        // Positions are byte offsets in `html`: the link's tag in the source says where it is;
        // the pages are searched only if it can't be found there (the URI written escaped…).
        let mut current_page = 0;
        if let Some(link_uri) = link_uri {
            let found = link_offset(html, link_uri).and_then(|pos| doc.page_at(pos))
                                                   .filter(|&p| doc.page_links(p).iter().any(|link| link.uri == link_uri));
            if let Some(p) = found {
                current_page = p;
            } else {
                let mut page = doc.page_at(0);
                while let Some(p) = page {
                    if doc.page_links(p).iter().any(|link| link.uri == link_uri) {
                        current_page = p;
                        break;
                    }
                    page = doc.next_page(p);
                }
            }
        }

        hub.send(Event::Update(UpdateMode::Partial)).ok();

        let reader = Reader {
            id,
            rect,
            children: Vec::new(),
            doc: Arc::new(Mutex::new(doc)),
            cache: BTreeMap::new(),
            unrendered: FxHashSet::default(),
            blank_notified: None,
            prefetch: Arc::new(AtomicUsize::new(0)),
            epoch: next_id(),
            chunks: Vec::new(),
            text: FxHashMap::default(),
            text_keys: FxHashMap::default(),
            annotations: FxHashMap::default(),
            noninverted_regions: FxHashMap::default(),
            focus: None,
            search: None,
            search_direction: LinearDir::Forward,
            held_buttons: FxHashSet::default(),
            selection: None,
            pending_tap: None,
            tap_count: 0,
            grab: None,
            swallow: None,
            _quick_holds: QuickHolds::new(),
            target_annotation: None,
            history: VecDeque::new(),
            state: State::Idle,
            info,
            current_page,
            pages_count,
            page_turns: 0,
            contrast: Contrast::default(),
            tone,
            ephemeral: true,
            marks_changed: false,
            finished: false,
            saved_position: (current_page, 0, None),
            last_turn: Instant::now(),
            save_asked: None,
            page_end: None,
            prepared: None,
            article,
            web,
            font_changes: 0,
            resolved_toc: TocSlot::default(),
            back_chip: None,
            progress_line: context.settings.reader.progress_line,
            edge_light: Default::default(),
            bilingual: None,
            bilingual_rotation: None,
            vocabulary: FxHashSet::default(),
        };
        reader.resolve_toc_ahead();
        reader
    }

    fn load_pixmap(&mut self, location: usize, hub: &Hub) {
        self.drop_unrendered(location);
        if self.cache.contains_key(&location) {
            return;
        }

        let (pixmap, dims) = {
            let mut doc = self.doc.lock().unwrap();
            (doc.render_page(location, CURRENT_DEVICE.color_samples()), doc.page_size())
        };
        // Titos: shown blank (`store_pixmap`): said once, not at each redraw of the page.
        if pixmap.is_some() {
            self.blank_notified = None;
        } else if self.blank_notified.replace(location) != Some(location) {
            eprintln!("Reader: the page at {} couldn't be drawn.", location);
            hub.send(Event::Notify("This page can't be shown.".to_string())).ok();
        }
        self.store_pixmap(location, pixmap, dims);
    }

    // Titos: no page kept, and none rendered before arrives later (`Event::StorePixmap`).
    fn clear_cache(&mut self) {
        self.cache.clear();
        self.unrendered.clear();
        self.epoch = next_id();
    }

    // Titos: a page whose rendering failed is shown blank, and tried again next time.
    fn drop_unrendered(&mut self, location: usize) {
        if self.unrendered.remove(&location) {
            self.cache.remove(&location);
        }
    }

    // A page's pixmap in the cache, whole.
    fn store_pixmap(&mut self, location: usize, pixmap: Option<Pixmap>, dims: (f32, f32)) {
        // Pages are laid out at the screen's size.
        let scale = 1.0;
        if let Some(pixmap) = pixmap {
            let frame = pixmap.rect();
            self.unrendered.remove(&location);
            self.cache.insert(location, Resource { pixmap, frame, scale });
        } else {
            self.unrendered.insert(location);
            let width = (dims.0 as f32 * scale).max(1.0) as u32;
            let height = (dims.1 as f32 * scale).max(1.0) as u32;
            let pixmap = Pixmap::empty(width, height, CURRENT_DEVICE.color_samples());
            let frame = pixmap.rect();
            self.cache.insert(location, Resource { pixmap, frame, scale });
        }
    }

    fn load_text(&mut self, location: usize) {
        if self.text.contains_key(&location) {
            return;
        }

        let words = self.doc.lock().unwrap().page_words(location);
        self.text_keys.insert(location, words.iter().map(|w| crate::vocabulary::normalize(&w.text)).collect());
        self.text.insert(location, words);
    }

    fn go_to_page(&mut self, location: usize, record: bool, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        let (loc, failed, bytes_per_page) = {
            let mut doc = self.doc.lock().unwrap();
            let loc = doc.page_at(location);
            (loc, doc.failed(), doc.bytes_per_page())
        };
        // Titos: the contents, the scrubber or a link led where the book can't be read: said,
        // where nothing happened at all.
        if loc.is_none() && failed {
            eprintln!("Reader: no page at {}, the book couldn't be read.", location);
            hub.send(Event::Notify("Can't open this part of the book.".to_string())).ok();
        }

        if let Some(location) = loc {
            if record {
                self.history.push_back(self.current_page);
                if self.history.len() > HISTORY_SIZE {
                    self.history.pop_front();
                }
                if location != self.current_page {
                    let progress = Progress {
                        current_page: self.current_page,
                        pages_count: self.pages_count,
                        bytes_per_page: bytes_per_page.round() as usize,
                    };
                    self.back_chip = Some(BackChip {
                        label: format!("p. {}", progress.page_number(self.current_page)),
                        turns_left: BACK_CHIP_TURNS,
                    });
                }
            } else {
                self.back_chip = None;
            }

            if let Some(ref mut s) = self.search {
                s.current_page = s.highlights.range(..=location).count().saturating_sub(1);
            }

            self.current_page = location;
            // Reading on elsewhere after "The end of the book.": not finished any more (it
            // opened at the first page again the next time).
            self.finished = false;
            self.selection = None;
            self.drop_selection_bar(rq);
            self.state = State::Idle;
            self.update(None, hub, rq, context);
            self.update_bottom_bar(rq);

            if self.search.is_some() {
                self.update_results_bar(rq);
            }
        }
    }

    fn go_to_chapter(&mut self, dir: CycleDir, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        let current_page = self.current_page;
        let loc = {
            let mut guard = self.doc.lock().unwrap();
            let doc: &mut dyn Book = guard.as_mut();
            let toc = self.resolved_toc(doc);
            // Back: to the start of the current chapter first.
            let start = if dir == CycleDir::Previous {
                toc.chapter(current_page, doc.end())
                   .and_then(|(_, _, start, _)| doc.page_at(start))
                   .filter(|page| *page < current_page)
            } else {
                None
            };
            start.or_else(|| {
                let pos = toc.relative(current_page, dir, || doc.next_page(current_page))?;
                doc.page_at(pos)
            })
        };
        if let Some(location) = loc {
            self.go_to_page(location, true, hub, rq, context);
            // Chapter after chapter: no way back offered.
            self.back_chip = None;
        }
    }

    /// The bookmarks on the page shown, which ends at `end` (`Book::page_end`). A bookmark
    /// is where its page started when it was set: with another font size, margins or the
    /// screen turned, the same text is in the middle of a page.
    fn bookmarks_here(&self, end: Option<usize>) -> Vec<usize> {
        self.info.reader.as_ref()
            .map(|r| bookmarks_on_page(&r.bookmarks, self.current_page, end))
            .unwrap_or_default()
    }

    fn go_to_last_page(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        if let Some(location) = self.history.pop_back() {
            self.go_to_page(location, false, hub, rq, context);
        }
    }

    fn go_to_neighbor(&mut self, dir: CycleDir, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.chunks.is_empty() {
            return;
        }

        let current_page = self.current_page;
        let (loc, failed) = {
            let step = match dir {
                CycleDir::Previous => Step::Previous(current_page),
                CycleDir::Next => Step::Next(current_page),
            };
            let mut doc = self.doc.lock().unwrap();
            let loc = step.resolve(doc.as_mut());
            (loc, doc.failed())
        };
        // Titos: no page because the book couldn't be read: not its end (no "finished", which
        // would reopen it at the start). The page stays, the next try may work.
        if failed && loc.is_none_or(|l| l == current_page) {
            eprintln!("Reader: no {:?} page, the book couldn't be read.", dir);
            let notif = Notification::new("Can't read this part of the book. Try again.".to_string(),
                                          hub, rq, context);
            self.children.push(Box::new(notif) as Box<dyn View>);
            return;
        }
        match loc {
            Some(location) if location != current_page => {
                if let Some(ref mut s) = self.search {
                    s.current_page = s.highlights.range(..=location).count().saturating_sub(1);
                }

                self.current_page = location;
                self.finished = false;
                // Titos: the selection stays, for a tap on this page to stretch it here; the
                // words of the page left are kept with it, for its text.
                let keep = self.selection.is_some();
                if let Some(sel) = self.selection.as_mut() {
                    for words in self.text.values() {
                        for w in words.iter() {
                            if !sel.kept.iter().any(|k| k.pos == w.pos) {
                                sel.kept.push(w.clone());
                            }
                        }
                    }
                    sel.kept.sort_by_key(|w| w.pos);
                    sel.drawn_fast = None;
                }
                self.drop_selection_bar(rq);
                self.state = State::Idle;
                if dir == CycleDir::Next {
                    crate::reading_stats::page_turned();
                }
                let mode = self.page_turn_mode(context);
                self.page_turned();
                self.update(Some(mode), hub, rq, context);
                self.update_bottom_bar(rq);
                if keep {
                    eprintln!("Selection: kept over the page turn.");
                    self.toggle_selection_bar(Some(true), hub, rq, context);
                }

                if self.search.is_some() {
                    self.update_results_bar(rq);
                }
            },
            _ => {
                match dir {
                    CycleDir::Next if self.article.is_some() => {
                        // The end of a feed article: on to the next one, which takes this
                        // reader's place (`Event::ReplaceHtml`) without going back to Home.
                        // Its reading settings carry over (`quit`).
                        let id = self.article.clone().unwrap();
                        self.quit(context);
                        hub.send(Event::Home(HomeAction::Feeds(FeedsAction::Next(id)))).ok();
                    },
                    CycleDir::Next => {
                        self.finished = true;
                        let action = if self.ephemeral {
                            FinishedAction::Notify
                        } else {
                            context.settings.reader.finished
                        };
                        match action {
                            FinishedAction::Notify => {
                                let msg = if self.ephemeral { "No next page." } else { "The end of the book." };
                                let notif = Notification::new(msg.to_string(), hub, rq, context);
                                self.children.push(Box::new(notif) as Box<dyn View>);
                            },
                            FinishedAction::Close => {
                                self.quit(context);
                                hub.send(Event::Back).ok();
                            },
                        }
                    },
                    CycleDir::Previous => {
                        let notif = Notification::new("No previous page.".to_string(),
                                                      hub, rq, context);
                        self.children.push(Box::new(notif) as Box<dyn View>);
                    },
                }
            },
        }
    }

    fn go_to_results_page(&mut self, index: usize, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        let mut loc = None;
        if let Some(ref mut s) = self.search {
            if index < s.highlights.len() {
                s.current_page = index;
                loc = Some(*s.highlights.keys().nth(index).unwrap());
            }
        }
        if let Some(location) = loc {
            self.current_page = location;
            self.finished = false;
            self.selection = None;
            self.drop_selection_bar(rq);
            self.state = State::Idle;
            self.update_results_bar(rq);
            self.update_bottom_bar(rq);
            self.update(None, hub, rq, context);
        }
    }

    fn go_to_results_neighbor(&mut self, dir: CycleDir, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        let loc = self.search.as_ref().and_then(|s| {
            match dir {
                CycleDir::Next => s.highlights.range(self.current_page+1..)
                                              .next().map(|e| *e.0),
                CycleDir::Previous => s.highlights.range(..self.current_page)
                                                  .next_back().map(|e| *e.0),
            }
        });
        if let Some(location) = loc {
            if let Some(ref mut s) = self.search {
                s.current_page = s.highlights.range(..=location).count().saturating_sub(1);
            }
            self.current_page = location;
            self.finished = false;
            self.update_results_bar(rq);
            self.update_bottom_bar(rq);
            let mode = self.page_turn_mode(context);
            self.page_turned();
            self.update(Some(mode), hub, rq, context);
        }
    }

    // Titos: the chapter and the bookmark in the header, the progress in the toolbar's scrubber.
    fn update_bottom_bar(&mut self, rq: &mut RenderQueue) {
        if locate::<TopBar>(self).is_none() {
            return;
        }
        let (chapter, progress, bookmarked) = self.chrome_info();
        if let Some(index) = locate::<TopBar>(self) {
            self.child_mut(index).downcast_mut::<TopBar>().unwrap().update(chapter, bookmarked, rq);
        }
        if let Some(index) = locate::<BottomBar>(self) {
            self.child_mut(index).downcast_mut::<BottomBar>().unwrap().update(progress, rq);
        }
    }

    // The current chapter's title, the progress and whether the page is bookmarked.
    fn chrome_info(&self) -> (String, Progress, bool) {
        let mut guard = self.doc.lock().unwrap();
        let doc: &mut dyn Book = guard.as_mut();
        let chapter = self.resolved_toc(doc)
                          .chapter(self.current_page, doc.end())
                          .map(|(_, title, _, _)| title.to_string())
                          .unwrap_or_default();
        let progress = Progress {
            current_page: self.current_page,
            pages_count: self.pages_count,
            bytes_per_page: doc.bytes_per_page().round() as usize,
        };
        let bookmarked = !self.bookmarks_here(doc.page_end(self.current_page)).is_empty();
        (chapter, progress, bookmarked)
    }

    fn reading_state(&self, context: &Context) -> ReadingState {
        let settings = &context.settings.reader;
        let r = self.info.reader.as_ref();
        ReadingState {
            font_family: r.and_then(|r| r.font_family.clone()).unwrap_or_else(|| settings.font_family.clone()),
            font_size: r.and_then(|r| r.font_size).unwrap_or(settings.font_size),
            min_font_size: settings.min_font_size,
            max_font_size: settings.max_font_size.max(MAX_FONT_SIZE),
            weight: r.and_then(|r| r.text_weight).unwrap_or(DEFAULT_TEXT_WEIGHT),
            line_height: r.and_then(|r| r.line_height).unwrap_or(settings.line_height),
            theme: r.and_then(|r| r.contrast_theme).unwrap_or_default(),
            margin_width: r.and_then(|r| r.margin_width).unwrap_or(settings.margin_width),
            text_align: r.and_then(|r| r.text_align).unwrap_or(settings.text_align),
            publisher_styles: !settings.ignore_document_css,
            dark: context.fb.inverted(),
            progress_line: settings.progress_line,
            refresh_rate: settings.refresh_rate.global.regular,
            dithered: context.fb.dithered(),
            bilingual: self.bilingual.is_some(),
            // A quarter turn, and back.
            rotate_to: {
                let rotation = context.display.rotation;
                if self.rect.width() < self.rect.height() { (rotation + 1) % 4 } else { (rotation + 3) % 4 }
            },
            can_save: self.ephemeral,
        }
    }

    fn update_reading_settings(&mut self, rq: &mut RenderQueue, context: &Context) {
        if let Some(index) = locate::<ReadingSettings>(self) {
            let state = self.reading_state(context);
            self.child_mut(index).downcast_mut::<ReadingSettings>().unwrap().update(state, rq);
        }
    }

    // Opens the contents popup on `tab`, switches to it, or closes the drawer (`None`, or
    // the tab that's already shown).
    fn toggle_contents(&mut self, tab: Option<ContentsTab>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate::<ContentsDrawer>(self) {
            let drawer = self.child_mut(index).downcast_mut::<ContentsDrawer>().unwrap();
            match tab {
                Some(tab) if tab != drawer.tab() => drawer.set_tab(tab, rq),
                _ => {
                    rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
                    self.children.remove(index);
                    self.set_nav_active(None, rq);
                },
            }
        } else if let Some(tab) = tab {
            // One thing over the page at a time.
            self.toggle_reading_settings(None, hub, rq, context);
            self.toggle_bars(Some(true), hub, rq, context);
            self.set_nav_active(Some(chrome::NAV_CONTENTS), rq);
            let drawer = ContentsDrawer::new(self.rect, tab, self.contents());
            rq.add(RenderData::new(drawer.id(), *drawer.rect(), UpdateMode::Gui));
            self.children.push(Box::new(drawer) as Box<dyn View>);
        }
    }

    // The Quick Panel, below the status row (shown with the header, or not): Wi-Fi,
    // Bluetooth, dark mode, rotation, light, what plays. It sends its switches to the app
    // (`Event::Select`), and `QuickAction::Close` here.
    fn toggle_quick_panel(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate::<HomeQuickPanel>(self) {
            if enable == Some(true) {
                return;
            }
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
            // Wi-Fi may have changed.
            if let Some(index) = locate::<TopBar>(self) {
                self.child_mut(index).downcast_mut::<TopBar>().unwrap().reseed(rq, context);
            }
        } else {
            if enable == Some(false) {
                return;
            }
            // One thing over the page at a time.
            self.toggle_reading_settings(None, hub, rq, context);
            self.toggle_contents(None, hub, rq, context);
            let top = self.rect.min.y + px(kit::STATUS_BAR_HEIGHT);
            let panel = HomeQuickPanel::new(&self.rect, top, context);
            rq.add(RenderData::new(panel.id(), *panel.rect(), UpdateMode::Gui));
            self.children.push(Box::new(panel) as Box<dyn View>);
        }
    }

    // The back chip, in the bottom margin at the left, above the progress line (the toolbar
    // covers it while it's shown).
    fn back_chip_rect(&self) -> Rectangle {
        let (w, h) = (px(210.0), px(66.0));
        let x = self.rect.min.x + px(32.0);
        let y = self.rect.max.y - px(30.0);
        rect![x, y - h, x + w, y]
    }

    // The thin progress line, in the page's bottom margin.
    fn progress_line_rect(&self) -> Rectangle {
        let y = self.rect.max.y - px(14.0);
        rect![self.rect.min.x + px(40.0), y - px(6.0), self.rect.max.x - px(40.0), y]
    }

    // The toolbar's item for what's open over the page.
    fn set_nav_active(&mut self, active: Option<usize>, rq: &mut RenderQueue) {
        if let Some(index) = locate::<BottomBar>(self) {
            self.child_mut(index).downcast_mut::<BottomBar>().unwrap().set_active(active, rq);
        }
    }

    // A book opened outside the library has no title of its own: the book's, or its name.
    fn book_title(info: &Info, doc: &mut dyn Book) -> String {
        let mut title = info.title.trim().to_string();
        if title.is_empty() {
            title = doc.info().title.trim().to_string();
        }
        if title.is_empty() {
            title = info.file.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        title
    }

    /// The drawer's lists: the table of contents with page numbers, the bookmarks and the
    /// highlights in the book's order, each with its chapter.
    fn contents(&self) -> Contents {
        fn walk(resolved: &ResolvedToc, toc: &[Chapter], depth: usize, current: Option<usize>,
                progress: &Progress, out: &mut Vec<ChapterItem>) {
            for entry in toc {
                let pos = resolved.position(entry.index);
                out.push(ChapterItem {
                    title: entry.title.clone(),
                    depth,
                    target: entry.target.clone(),
                    page: pos.map(|p| format!("{} · {}%", progress.page_number(p), progress.percent(p))),
                    current: current == Some(entry.index),
                });
                walk(resolved, &entry.children, depth + 1, current, progress, out);
            }
        }

        let mut guard = self.doc.lock().unwrap();
        let doc: &mut dyn Book = &mut **guard;
        let toc = self.resolved_toc(doc);
        let progress = Progress {
            current_page: self.current_page,
            pages_count: self.pages_count,
            bytes_per_page: doc.bytes_per_page().round() as usize,
        };
        let current = toc.chapter(self.current_page, doc.end()).map(|(index, ..)| index);
        drop(guard);
        let mut chapters = Vec::new();
        walk(&toc, &toc.chapters, 0, current, &progress, &mut chapters);

        // The chapter of a position, from the entries in the book's order.
        let chapter_of = |pos: Pos| toc.entries().filter(|(p, _)| *p <= pos).last()
                                       .map(|(_, t)| t.to_string()).unwrap_or_default();

        let reader = self.info.reader.as_ref();
        let bookmarks: Vec<BookmarkItem> = reader.map(|r| r.bookmarks.iter().map(|&location| BookmarkItem {
            location,
            label: format!("p. {} ({}%)", progress.page_number(location), progress.percent(location)),
            chapter: chapter_of(location),
        }).collect()).unwrap_or_default();
        let mut annotations: Vec<&Annotation> = reader.map(|r| r.annotations.iter().collect()).unwrap_or_default();
        annotations.sort_by_key(|a| a.selection[0]);
        let notes: Vec<NoteItem> = annotations.into_iter().map(|a| {
            let pos = a.selection[0];
            let page = format!("p. {}", progress.page_number(pos));
            let chapter = chapter_of(pos);
            NoteItem {
                selection: a.selection,
                text: format!("“{}”", a.text.split_whitespace().collect::<Vec<_>>().join(" ")),
                note: a.note.split_whitespace().collect::<Vec<_>>().join(" "),
                chapter: if chapter.is_empty() { page } else { format!("{} · {}", page, chapter) },
            }
        }).collect();

        // Where the reader is in each list: the last entry at or before the page.
        let here = |positions: &mut dyn Iterator<Item = Pos>| positions.enumerate()
                                                                     .filter(|(_, p)| *p <= self.current_page)
                                                                     .map(|(i, _)| i).last();
        let chapter_here = chapters.iter().position(|c| c.current);
        let bookmark_here = here(&mut bookmarks.iter().map(|b| b.location));
        let note_here = here(&mut notes.iter().map(|n| n.selection[0]));

        // The words looked up, in the order they were. Their meanings are the popup's to look
        // up, for the rows it shows (a dictionary lookup per word, here, for every tab and at
        // each bookmark toggled).
        let words: Vec<WordItem> = self.vocabulary_key().map(|key| crate::vocabulary::words(&key)).unwrap_or_default()
            .into_iter().map(|w| WordItem { word: w.word, meaning: None, location: w.pos, carded: w.carded })
            .collect();

        Contents {
            chapters,
            bookmarks,
            notes,
            words,
            here: [chapter_here, bookmark_here, note_here, None],
        }
    }

    // Opens the panel on `tab`, switches to it, or closes the panel (`None`, or the tab
    // that's already shown).
    fn toggle_reading_settings(&mut self, tab: Option<ReadingTab>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let nav_item = |tab: Option<ReadingTab>| match tab {
            Some(ReadingTab::Light) => Some(chrome::NAV_LIGHT),
            Some(ReadingTab::More) => Some(chrome::NAV_MORE),
            Some(_) => Some(chrome::NAV_DISPLAY),
            None => None,
        };
        let mut active = None;

        if let Some(index) = locate::<ReadingSettings>(self) {
            let current = self.child(index).downcast_ref::<ReadingSettings>().unwrap().tab();
            match tab {
                Some(tab) if tab != current => {
                    self.child_mut(index).downcast_mut::<ReadingSettings>().unwrap().set_tab(tab, rq);
                    active = nav_item(Some(tab));
                },
                _ => {
                    let index = locate::<ReadingSettings>(self).unwrap();
                    rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
                    self.children.remove(index);
                },
            }
        } else if let Some(tab) = tab {
            // One thing over the page at a time.
            self.toggle_contents(None, hub, rq, context);
            self.toggle_bars(Some(true), hub, rq, context);
            let state = self.reading_state(context);
            let panel = ReadingSettings::new(self.rect, tab, state, context);
            rq.add(RenderData::new(panel.id(), *panel.rect(), UpdateMode::Gui));
            self.children.push(Box::new(panel) as Box<dyn View>);
            active = nav_item(Some(tab));
        } else {
            return;
        }

        self.set_nav_active(active, rq);
    }

    fn update_tone(&mut self) {
        let theme = self.info.reader.as_ref().and_then(|r| r.contrast_theme).unwrap_or_default();
        self.tone = tone_curve(theme, self.contrast.exponent, self.contrast.gray);
    }

    fn reading_action(&mut self, action: ReadingAction, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        match action {
            ReadingAction::Settings(tab) => self.toggle_reading_settings(tab, hub, rq, context),
            ReadingAction::FontSize(size) => self.ask_font_size(size, hub, rq, context),
            // Taken before this (`View::handle_event`).
            ReadingAction::SavePosition => (),
            ReadingAction::ApplyFontSize(change) => {
                if change == self.font_changes {
                    if let Some(size) = self.info.reader.as_ref().and_then(|r| r.font_size) {
                        self.set_font_size(size, hub, rq, context);
                    }
                }
            },
            ReadingAction::LineHeight(lh) => self.set_line_height(lh, hub, rq, context),
            ReadingAction::MarginWidth(mw) => self.set_margin_width(mw, hub, rq, context),
            ReadingAction::TextAlign(align) => self.set_text_align(align, hub, rq, context),
            ReadingAction::Weight(weight) => {
                // As the other setters: the book isn't given another layout under a search.
                if self.search_busy(hub) {
                    return;
                }
                if let Some(ref mut r) = self.info.reader {
                    r.text_weight = Some(weight).filter(|&w| w != DEFAULT_TEXT_WEIGHT);
                }
                // Only the glyphs change: the pages are painted again, not laid out.
                self.doc.lock().unwrap().set_layout(&self.layout(context));
                self.clear_cache();
                self.update(None, hub, rq, context);
                self.update_reading_settings(rq, context);
            },
            ReadingAction::Theme(theme) => {
                if let Some(ref mut r) = self.info.reader {
                    r.contrast_theme = Some(theme).filter(|&t| t != ContrastTheme::Default);
                }
                self.update_tone();
                self.update(None, hub, rq, context);
                self.update_reading_settings(rq, context);
            },
            ReadingAction::PublisherStyles(enabled) => self.set_publisher_styles(enabled, hub, rq, context),
            ReadingAction::ResetBook => self.reset_reading_settings(hub, rq, context),
            ReadingAction::SaveDefaults => self.save_default_settings(hub, context),
            ReadingAction::DarkMode(dark) => {
                if dark != context.fb.inverted() {
                    hub.send(Event::Select(EntryId::ToggleInverted)).ok();
                }
            },
            ReadingAction::ToggleBookmark => self.toggle_bookmark(rq),
            ReadingAction::Display => {
                // "Aa" closes the text settings on whichever tab they are, or opens them.
                let open = locate::<ReadingSettings>(self)
                    .map(|i| self.child(i).downcast_ref::<ReadingSettings>().unwrap().tab());
                match open {
                    Some(tab) if !matches!(tab, ReadingTab::Light | ReadingTab::More) => self.toggle_reading_settings(None, hub, rq, context),
                    _ => self.toggle_reading_settings(Some(ReadingTab::Font), hub, rq, context),
                }
            },
            ReadingAction::Contents(tab) => self.toggle_contents(tab, hub, rq, context),
            ReadingAction::QuickPanel => self.toggle_quick_panel(None, hub, rq, context),
            ReadingAction::ProgressLine(shown) => {
                context.settings.reader.progress_line = shown;
                self.progress_line = shown;
                rq.add(RenderData::new(self.id, self.progress_line_rect(), UpdateMode::Gui));
            },
            ReadingAction::WordsToFlashcards => self.words_to_flashcards(hub, rq, context),
            ReadingAction::RemoveWord(index) => {
                if let Some(key) = self.vocabulary_key() {
                    if let Some(w) = crate::vocabulary::words(&key).get(index) {
                        crate::vocabulary::remove(&key, &w.word);
                        self.vocabulary.remove(&w.word);
                        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                    }
                }
            },
            ReadingAction::RemoveBookmark(location) => {
                if let Some(r) = self.info.reader.as_mut() {
                    r.bookmarks.remove(&location);
                    self.marks_changed = true;
                }
                if location == self.current_page {
                    self.bookmark_changed(rq);
                }
            },
        }
    }

    // The engine reads this setting when a book is opened: it's applied to the open book too.
    fn set_publisher_styles(&mut self, enabled: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }
        context.settings.reader.ignore_document_css = !enabled;
        self.relayout(hub, rq, context);
        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    // This book's settings, every book's from now on.
    fn save_default_settings(&mut self, hub: &Hub, context: &mut Context) {
        let state = self.reading_state(context);
        let settings = &mut context.settings.reader;
        settings.font_family = state.font_family;
        settings.font_size = state.font_size;
        settings.line_height = state.line_height;
        settings.margin_width = state.margin_width;
        settings.text_align = state.text_align;
        hub.send(Event::Notify("Saved as the default for every book.".to_string())).ok();
    }

    // Back to the reader's defaults, with a single layout.
    fn reset_reading_settings(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }
        if let Some(ref mut r) = self.info.reader {
            r.font_family = None;
            r.font_size = None;
            r.line_height = None;
            r.margin_width = None;
            r.text_align = None;
            r.text_weight = None;
            r.contrast_theme = None;
        }
        self.relayout(hub, rq, context);
        self.update_tone();
        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn update_results_bar(&mut self, rq: &mut RenderQueue) {
        if self.search.is_none() {
            return;
        }
        let (count, capped, current_page, pages_count) = {
            let s = self.search.as_ref().unwrap();
            (s.results_count, s.capped, s.current_page, s.highlights.len())
        };
        if let Some(index) = locate::<ResultsBar>(self) {
            let results_bar = self.child_mut(index).downcast_mut::<ResultsBar>().unwrap();
            results_bar.update_results_label(count, capped, rq);
            results_bar.update_page_label(current_page, pages_count, rq);
            results_bar.update_icons(current_page, pages_count, rq);
        }
    }

    #[inline]
    fn update_noninverted_regions(&mut self, inverted: bool) {
        self.noninverted_regions.clear();
        if inverted {
            for chunk in &self.chunks {
                let images = self.doc.lock().unwrap().page_images(chunk.location);
                if !images.is_empty() {
                    self.noninverted_regions.insert(chunk.location, images);
                }
            }
        }
    }

    #[inline]
    fn update_annotations(&mut self) {
        self.annotations.clear();
        if let Some(annotations) = self.info.reader.as_ref().map(|r| &r.annotations).filter(|a| !a.is_empty()) {
            for chunk in &self.chunks {
                let words = &self.text[&chunk.location];
                if words.is_empty() {
                    continue;
                }
                for annot in annotations {
                    let [start, end] = annot.selection;
                    // Titos: overlapping the page, also from a page before to one after.
                    if start <= words[words.len()-1].pos && end >= words[0].pos {
                        self.annotations.entry(chunk.location)
                            .or_insert_with(Vec::new)
                            .push(annot.clone());
                    }
                }
            }
        }
    }

    // A page turned (forward or back, not a jump nor a new layout): every so many of them,
    // the screen is refreshed in full (`refresh-rate`), which clears the ghosting.
    fn page_turn_mode(&mut self, context: &Context) -> UpdateMode {
        self.page_turns += 1;
        let pair = context.settings.reader.refresh_rate.by_kind
                                   .get(&self.info.file.kind)
                                   .unwrap_or(&context.settings.reader.refresh_rate.global);
        let refresh_rate = if context.fb.inverted() { pair.inverted } else { pair.regular };
        if refresh_rate == 0 || self.page_turns % (refresh_rate as usize) != 0 {
            UpdateMode::Partial
        } else {
            UpdateMode::Full
        }
    }

    // A page turned: the back chip goes after a few.
    fn page_turned(&mut self) {
        if let Some(chip) = self.back_chip.as_mut() {
            chip.turns_left = chip.turns_left.saturating_sub(1);
            if chip.turns_left == 0 {
                self.back_chip = None;
            }
        }
    }

    fn update(&mut self, update_mode: Option<UpdateMode>, hub: &Hub, rq: &mut RenderQueue, context: &Context) {
        let update_mode = update_mode.unwrap_or(UpdateMode::Partial);

        self.chunks.clear();
        let location = self.current_page;
        // Where the page ends, for its bookmarks: from its own chapter (`Book::page_end`).
        // `next_page` laid out the next chapter here, before a chapter's last page was shown.
        self.page_end = self.doc.lock().unwrap().page_end(location);
        self.load_pixmap(location, hub);
        self.load_text(location);
        let Resource { frame, scale, .. } = self.cache[&location];
        // Bilingual mode: the page on the left.
        let dx = if self.bilingual_active() { 0 } else { (self.rect.width() - frame.width()) as i32 / 2 };
        let dy = (self.rect.height() - frame.height()) as i32 / 2;
        self.chunks.push(RenderChunk { frame, location, position: pt!(dx, dy), scale });

        rq.add(RenderData::new(self.id, self.rect, update_mode));
        let first_location = self.chunks.first().map(|c| c.location).unwrap();
        let last_location = self.chunks.last().map(|c| c.location).unwrap();

        while self.cache.len() > 3 {
            let left_count = self.cache.range(..first_location).count();
            let right_count = self.cache.range(last_location+1..).count();
            let extremum = if left_count >= right_count {
                self.cache.keys().next().cloned().unwrap()
            } else {
                self.cache.keys().next_back().cloned().unwrap()
            };
            self.cache.remove(&extremum);
        }
        // The words of the pages kept, no more: they'd pile up with every page read.
        let cache = &self.cache;
        self.text.retain(|location, _| cache.contains_key(location));
        self.text_keys.retain(|location, _| cache.contains_key(location));

        self.update_annotations();
        self.update_noninverted_regions(context.fb.inverted());
        self.request_translations(&[location], hub, context);

        {
            // The next page, then the previous one, rendered here, away from the main thread:
            // it only stores them (`Event::StorePixmap`). A page turned in the meantime makes
            // them useless: they stop.
            let generation = self.prefetch.fetch_add(1, AtomicOrdering::SeqCst) + 1;
            let prefetch = self.prefetch.clone();
            let epoch = self.epoch;
            // Bilingual mode: the next page's translation is asked once that page is known.
            let translating = self.bilingual_active();
            let cached: Vec<usize> = self.cache.keys().copied().collect();
            let doc = self.doc.clone();
            let hub = hub.clone();
            thread::spawn(move || {
                let neighbors: [fn(&mut dyn Book, usize, usize) -> Option<usize>; 2] =
                    [|doc, _, last| doc.next_page(last), |doc, first, _| doc.previous_page(first)];
                for neighbor in neighbors {
                    if prefetch.load(AtomicOrdering::SeqCst) != generation {
                        return;
                    }
                    let mut doc = doc.lock().unwrap();
                    let Some(location) = neighbor(doc.as_mut(), first_location, last_location) else { continue };
                    if translating && location > last_location {
                        hub.send(Event::NextPage(epoch, last_location, location)).ok();
                    }
                    if cached.contains(&location) || prefetch.load(AtomicOrdering::SeqCst) != generation {
                        continue;
                    }
                    if let Some(pixmap) = doc.render_page(location, CURRENT_DEVICE.color_samples()) {
                        hub.send(Event::StorePixmap(epoch, location, Arc::new(Mutex::new(Some(pixmap))))).ok();
                    }
                }
            });
        }
    }

    fn search(&mut self, text: &str, query: Regex, hub: &Hub, rq: &mut RenderQueue) {
        // The one before stops: it went on through the book, holding it.
        if let Some(ref old) = self.search {
            old.running.store(false, AtomicOrdering::Relaxed);
        }
        let s = Search {
            query: text.to_string(),
            .. Default::default()
        };

        let hub2 = hub.clone();
        let doc2 = Arc::clone(&self.doc);
        let running = Arc::clone(&s.running);
        let id = s.id;
        let current_page = self.current_page;
        let search_direction = self.search_direction;
        let ws = word_separator(&self.info.language);

        thread::spawn(move || {
            let mut loc = Step::At(current_page);
            let mut started = false;
            // Titos: around once, no more: a book whose pages can't be found no longer loops.
            let mut wrapped = false;
            let mut sent = 0;

            while running.load(AtomicOrdering::Relaxed) && sent < MAX_SEARCH_RESULTS {
                // Titos: the book is held for one page's words only, not while they're
                // searched, and let go between pages (`BOOK_PAUSE`).
                let page = {
                    let mut doc = doc2.lock().unwrap();
                    match loc.resolve(doc.as_mut()) {
                        Some(location) => Some((location, doc.page_words(location))),
                        None if wrapped || doc.failed() => break,
                        None => {
                            wrapped = true;
                            loc = match search_direction {
                                LinearDir::Forward => Step::At(0),
                                LinearDir::Backward => Step::At(doc.end().saturating_sub(1)),
                            };
                            None
                        },
                    }
                };

                if let Some((location, words)) = page {
                    if location == current_page && started {
                        break;
                    }
                    let mut text = String::new();
                    let mut rects = BTreeMap::new();
                    for word in &words {
                        if text.ends_with('\u{00AD}') {
                            text.pop();
                        } else if !text.ends_with('-') && !text.is_empty() {
                            text.push_str(ws);
                        }
                        rects.insert(text.len(), word.rect);
                        text += &word.text;
                    }
                    for m in query.find_iter(&text) {
                        if sent >= MAX_SEARCH_RESULTS {
                            break;
                        }
                        if let Some((first, _)) = rects.range(..= m.start()).next_back() {
                            let mut match_rects = Vec::new();
                            for (_, rect) in rects.range(*first .. m.end()) {
                                match_rects.push(*rect);
                            }
                            hub2.send(Event::SearchResult(id, location, match_rects)).ok();
                            sent += 1;
                        }
                    }
                    loc = match search_direction {
                        LinearDir::Forward => Step::Next(location),
                        LinearDir::Backward => Step::Previous(location),
                    };
                }

                started = true;
                thread::sleep(BOOK_PAUSE);
            }

            running.store(false, AtomicOrdering::Relaxed);
            hub2.send(Event::EndOfSearch(id)).ok();
        });

        if self.search.is_some() {
            self.render_results(rq);
        }

        self.search = Some(s);
    }

    fn toggle_keyboard(&mut self, enable: bool, id: Option<ViewId>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate::<Keyboard>(self) {
            if enable {
                return;
            }

            let mut rect = *self.child(index).rect();
            rect.absorb(self.child(index-1).rect());

            if index == 1 {
                rect.absorb(self.child(index+1).rect());
                self.children.drain(index - 1 ..= index + 1);
                rq.add(RenderData::expose(rect, UpdateMode::Gui));
            } else {
                self.children.drain(index - 1 ..= index);

                let start_index = locate::<TopBar>(self).map(|index| index+2).unwrap_or(0);
                let y_min = self.child(start_index).rect().min.y;
                let delta_y = rect.height() as i32;

                for i in start_index..index-1 {
                    let shifted_rect = *self.child(i).rect() + pt!(0, delta_y);
                    self.child_mut(i).resize(shifted_rect, hub, rq, context);
                    rq.add(RenderData::new(self.child(i).id(), shifted_rect, UpdateMode::Gui));
                }

                let rect = rect![self.rect.min.x, y_min, self.rect.max.x, y_min + delta_y];
                rq.add(RenderData::expose(rect, UpdateMode::Gui));
            }

            context.kb_rect = Rectangle::default();
            hub.send(Event::Focus(None)).ok();
        } else {
            if !enable {
                return;
            }

            let dpi = CURRENT_DEVICE.dpi;
            let (small_height, big_height) = (scale_by_dpi(SMALL_BAR_HEIGHT, dpi) as i32,
                                              scale_by_dpi(BIG_BAR_HEIGHT, dpi) as i32);
            let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
            let (small_thickness, big_thickness) = halves(thickness);

            let mut kb_rect = rect![self.rect.min.x,
                                    self.rect.max.y - (small_height + 3 * big_height) as i32 + big_thickness,
                                    self.rect.max.x,
                                    self.rect.max.y - small_height - small_thickness];

            // Above the bottom bar, which is taller than a small bar.
            if let Some(index) = locate::<BottomBar>(self) {
                kb_rect.max.y = kb_rect.max.y.min(self.child(index).rect().min.y - small_thickness);
            }

            let number = matches!(id, Some(ViewId::GoToPageInput) |
                                      Some(ViewId::GoToResultsPageInput) |
                                      Some(ViewId::NamePageInput));

            let index = rlocate::<Filler>(self).unwrap_or(0);

            if index == 0 {
                let separator = Filler::new(rect![self.rect.min.x, kb_rect.max.y,
                                                  self.rect.max.x, kb_rect.max.y + thickness],
                                            BLACK);
                self.children.insert(index, Box::new(separator) as Box<dyn View>);
            }

            let keyboard = Keyboard::new(&mut kb_rect, number, context);
            self.children.insert(index, Box::new(keyboard) as Box<dyn View>);

            let separator = Filler::new(rect![self.rect.min.x, kb_rect.min.y - thickness,
                                              self.rect.max.x, kb_rect.min.y],
                                        BLACK);
            self.children.insert(index, Box::new(separator) as Box<dyn View>);

            if index == 0 {
                for i in index..index+3 {
                    rq.add(RenderData::new(self.child(i).id(), *self.child(i).rect(), UpdateMode::Gui));
                }
            } else {
                for i in index..index+2 {
                    rq.add(RenderData::new(self.child(i).id(), *self.child(i).rect(), UpdateMode::Gui));
                }

                let delta_y = kb_rect.height() as i32 + thickness;
                let start_index = locate::<TopBar>(self).map(|index| index+2).unwrap_or(0);

                for i in start_index..index {
                    let shifted_rect = *self.child(i).rect() + pt!(0, -delta_y);
                    self.child_mut(i).resize(shifted_rect, hub, rq, context);
                    rq.add(RenderData::new(self.child(i).id(), shifted_rect, UpdateMode::Gui));
                }
            }
        }
    }

    fn toggle_results_bar(&mut self, enable: bool, rq: &mut RenderQueue, _context: &mut Context) {
        if let Some(index) = locate::<ResultsBar>(self) {
            if enable {
                return;
            }

            let mut rect = *self.child(index).rect();
            rect.absorb(self.child(index - 1).rect());
            self.children.drain(index - 1 ..= index);
            rq.add(RenderData::expose(rect, UpdateMode::Gui));
        } else {
            if !enable {
                return;
            }

            let dpi = CURRENT_DEVICE.dpi;
            let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
            let small_height = scale_by_dpi(SMALL_BAR_HEIGHT, dpi) as i32;
            let index = locate::<TopBar>(self).map(|index| index+2).unwrap_or(0);

            let sp_rect = *self.child(index).rect() - pt!(0, small_height);
            let y_min = sp_rect.max.y;
            let mut rect = rect![self.rect.min.x, y_min,
                                 self.rect.max.x, y_min + small_height - thickness];

            if let Some(ref s) = self.search {
                let results_bar = ResultsBar::new(rect, s.current_page,
                                                  s.highlights.len(), s.results_count, s.capped,
                                                  !s.running.load(AtomicOrdering::Relaxed));
                self.children.insert(index, Box::new(results_bar) as Box<dyn View>);
                let separator = Filler::new(sp_rect, BLACK);
                self.children.insert(index, Box::new(separator) as Box<dyn View>);
                rect.absorb(&sp_rect);
                rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
            }
        }
    }

    /// Takes the search bar and the results bar away, and nothing else: the top bar, the
    /// toolbar and an open sheet (Display, where the font was just changed) stay.
    fn drop_search_bars(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(ViewId::ReaderSearchInput) = self.focus {
            self.toggle_keyboard(false, None, hub, rq, context);
            hub.send(Event::Focus(None)).ok();
        }
        self.toggle_results_bar(false, rq, context);
        if let Some(index) = locate::<SearchBar>(self) {
            // Alone, the search bar has a line under it too; with the bars, that line is
            // the toolbar's.
            let last = if locate::<TopBar>(self).is_some() { index } else { index + 1 };
            let mut rect = *self.child(index).rect();
            for i in index - 1 ..= last {
                rect.absorb(self.child(i).rect());
            }
            self.children.drain(index - 1 ..= last);
            rq.add(RenderData::expose(rect, UpdateMode::Gui));
        }
    }

    fn toggle_search_bar(&mut self, enable: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate::<SearchBar>(self) {
            if enable {
                return;
            }

            if let Some(ViewId::ReaderSearchInput) = self.focus {
                self.toggle_keyboard(false, None, hub, rq, context);
            }

            if self.child(0).is::<TopBar>() {
                self.toggle_bars(Some(false), hub, rq, context);
            } else {
                let mut rect = *self.child(index).rect();
                rect.absorb(self.child(index-1).rect());
                rect.absorb(self.child(index+1).rect());
                self.children.drain(index - 1 ..= index + 1);
                rq.add(RenderData::expose(rect, UpdateMode::Gui));
            }
        } else {
            if !enable {
                return;
            }

            let dpi = CURRENT_DEVICE.dpi;
            let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
            let (small_thickness, big_thickness) = halves(thickness);
            let small_height = scale_by_dpi(SMALL_BAR_HEIGHT, dpi) as i32;
            let index = locate::<TopBar>(self).map(|index| index+2).unwrap_or(0);
            // Titos: the search bar goes right above the bottom bar, which is taller than
            // Plato's small bar (`toggle_bars` puts it there too): it was drawn under it, hidden.
            let bottom = if locate::<BottomBar>(self).is_some() {
                self.rect.max.y - chrome::nav_height()
            } else {
                self.rect.max.y - small_height
            };

            if index == 0 {
                let sp_rect = rect![self.rect.min.x, bottom - small_thickness,
                                    self.rect.max.x, bottom + big_thickness];
                let separator = Filler::new(sp_rect, BLACK);
                self.children.insert(index, Box::new(separator) as Box<dyn View>);
            }

            let sp_rect = rect![self.rect.min.x, bottom - small_height - small_thickness,
                                self.rect.max.x, bottom - small_height + big_thickness];
            let y_min = sp_rect.max.y;
            let rect = rect![self.rect.min.x, y_min,
                             self.rect.max.x, y_min + small_height - thickness];
            let search_bar = SearchBar::new(rect, ViewId::ReaderSearchInput, "", "", context);
            self.children.insert(index, Box::new(search_bar) as Box<dyn View>);

            let separator = Filler::new(sp_rect, BLACK);
            self.children.insert(index, Box::new(separator) as Box<dyn View>);

            rq.add(RenderData::new(self.child(index).id(), *self.child(index).rect(), UpdateMode::Gui));
            rq.add(RenderData::new(self.child(index+1).id(), *self.child(index+1).rect(), UpdateMode::Gui));

            if index == 0 {
                rq.add(RenderData::new(self.child(index+2).id(), *self.child(index+2).rect(), UpdateMode::Gui));
            }

            self.toggle_keyboard(true, Some(ViewId::ReaderSearchInput), hub, rq, context);
            hub.send(Event::Focus(Some(ViewId::ReaderSearchInput))).ok();
        }
    }

    fn toggle_bars(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if locate::<TopBar>(self).is_some() {
            if let Some(true) = enable {
                return;
            }

            self.toggle_reading_settings(None, hub, rq, context);
            // The contents drawer and the Quick Panel go with them: left floating over the
            // page (the touch lock, the first search result), nothing closed them.
            if locate::<ContentsDrawer>(self).is_some() {
                self.toggle_contents(None, hub, rq, context);
            }
            self.toggle_quick_panel(Some(false), hub, rq, context);

            let Some(top_index) = locate::<TopBar>(self) else { return };
            if let Some(bottom_index) = locate::<BottomBar>(self) {
                let mut top_rect = *self.child(top_index).rect();
                top_rect.absorb(self.child(top_index+1).rect());
                let mut bottom_rect = *self.child(bottom_index).rect();
                for i in top_index+2 .. bottom_index {
                    bottom_rect.absorb(self.child(i).rect());
                }

                self.children.drain(top_index..=bottom_index);

                rq.add(RenderData::expose(top_rect, UpdateMode::Gui));
                rq.add(RenderData::expose(bottom_rect, UpdateMode::Gui));
                hub.send(Event::Focus(None)).ok();
            }
        } else {
            if let Some(false) = enable {
                return;
            }

            let dpi = CURRENT_DEVICE.dpi;
            let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
            let (small_thickness, big_thickness) = halves(thickness);
            let small_height = scale_by_dpi(SMALL_BAR_HEIGHT, dpi) as i32;

            let (top_height, nav_height) = (chrome::top_height(), chrome::nav_height());
            let (chapter, progress, bookmarked) = self.chrome_info();
            let title = {
                let mut doc = self.doc.lock().unwrap();
                Self::book_title(&self.info, &mut **doc)
            };
            let mut index = 0;

            let top_bar = TopBar::new(rect![self.rect.min.x,
                                            self.rect.min.y,
                                            self.rect.max.x,
                                            self.rect.min.y + top_height - small_thickness],
                                      title,
                                      chapter,
                                      bookmarked,
                                      self.web_switch(),
                                      context);

            self.children.insert(index, Box::new(top_bar) as Box<dyn View>);
            index += 1;

            let separator = Filler::new(rect![self.rect.min.x,
                                              self.rect.min.y + top_height - small_thickness,
                                              self.rect.max.x,
                                              self.rect.min.y + top_height + big_thickness],
                                        GRAY10);
            self.children.insert(index, Box::new(separator) as Box<dyn View>);
            index += 1;

            // Top of the toolbar.
            let bottom = self.rect.max.y - nav_height;

            if let Some(ref s) = self.search {
                if let Some(sindex) = rlocate::<SearchBar>(self) {
                    index = sindex + 2;
                } else {
                    let separator = Filler::new(rect![self.rect.min.x,
                                                      bottom - 2 * small_height - small_thickness,
                                                      self.rect.max.x,
                                                      bottom - 2 * small_height + big_thickness],
                                                BLACK);
                    self.children.insert(index, Box::new(separator) as Box<dyn View>);
                    index += 1;

                    let results_bar = ResultsBar::new(rect![self.rect.min.x,
                                                            bottom - 2 * small_height + big_thickness,
                                                            self.rect.max.x,
                                                            bottom - small_height - small_thickness],
                                                      s.current_page, s.highlights.len(),
                                                      s.results_count, s.capped,
                                                      !s.running.load(AtomicOrdering::Relaxed));
                    self.children.insert(index, Box::new(results_bar) as Box<dyn View>);
                    index += 1;

                    let separator = Filler::new(rect![self.rect.min.x,
                                                      bottom - small_height - small_thickness,
                                                      self.rect.max.x,
                                                      bottom - small_height + big_thickness],
                                                BLACK);
                    self.children.insert(index, Box::new(separator) as Box<dyn View>);
                    index += 1;

                    let search_bar = SearchBar::new(rect![self.rect.min.x,
                                                          bottom - small_height + big_thickness,
                                                          self.rect.max.x,
                                                          bottom - small_thickness],
                                                    ViewId::ReaderSearchInput,
                                                    "", &s.query, context);
                    self.children.insert(index, Box::new(search_bar) as Box<dyn View>);
                    index += 1;
                }
            }

            let separator = Filler::new(rect![self.rect.min.x,
                                              bottom - small_thickness,
                                              self.rect.max.x,
                                              bottom + big_thickness],
                                        GRAY10);
            self.children.insert(index, Box::new(separator) as Box<dyn View>);
            index += 1;

            let bottom_bar = BottomBar::new(rect![self.rect.min.x,
                                                  bottom + big_thickness,
                                                  self.rect.max.x,
                                                  self.rect.max.y],
                                            progress,
                                            None);
            self.children.insert(index, Box::new(bottom_bar) as Box<dyn View>);

            for i in 0..=index {
                rq.add(RenderData::new(self.child(i).id(), *self.child(i).rect(), UpdateMode::Gui));
            }
        }
    }

    fn toggle_edit_note(&mut self, text: Option<String>, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::EditNote) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);

            if self.focus.map(|focus_id| focus_id == ViewId::EditNoteInput).unwrap_or(false) {
                self.toggle_keyboard(false, None, hub, rq, context);
            }
        } else {
            if let Some(false) = enable {
                return;
            }

            let mut edit_note = NamedInput::new("Note".to_string(), ViewId::EditNote, ViewId::EditNoteInput, 32, context);
            if let Some(text) = text.as_ref() {
                edit_note.set_text(text, &mut RenderQueue::new(), context);
            }

            rq.add(RenderData::new(edit_note.id(), *edit_note.rect(), UpdateMode::Gui));
            hub.send(Event::Focus(Some(ViewId::EditNoteInput))).ok();

            self.children.push(Box::new(edit_note) as Box<dyn View>);
        }
    }

    fn toggle_name_page(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::NamePage) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);

            if self.focus.map(|focus_id| focus_id == ViewId::NamePageInput).unwrap_or(false) {
                self.toggle_keyboard(false, None, hub, rq, context);
            }
        } else {
            if let Some(false) = enable {
                return;
            }

            let name_page = NamedInput::new("Name page".to_string(), ViewId::NamePage, ViewId::NamePageInput, 4, context);
            rq.add(RenderData::new(name_page.id(), *name_page.rect(), UpdateMode::Gui));
            hub.send(Event::Focus(Some(ViewId::NamePageInput))).ok();

            self.children.push(Box::new(name_page) as Box<dyn View>);
        }
    }

    fn toggle_go_to_page(&mut self, enable: Option<bool>, id: ViewId, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let (text, input_id) = if id == ViewId::GoToPage {
            ("Go to page", ViewId::GoToPageInput)
        } else {
            ("Go to results page", ViewId::GoToResultsPageInput)
        };

        if let Some(index) = locate_by_id(self, id) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);

            if self.focus.map(|focus_id| focus_id == input_id).unwrap_or(false) {
                self.toggle_keyboard(false, None, hub, rq, context);
            }
        } else {
            if let Some(false) = enable {
                return;
            }

            let go_to_page = NamedInput::new(text.to_string(), id, input_id, 4, context);
            rq.add(RenderData::new(go_to_page.id(), *go_to_page.rect(), UpdateMode::Gui));
            hub.send(Event::Focus(Some(input_id))).ok();

            self.children.push(Box::new(go_to_page) as Box<dyn View>);
        }
    }

    pub fn toggle_annotation_menu(&mut self, annot: &Annotation, rect: Rectangle, enable: Option<bool>, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::AnnotationMenu) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        } else {
            if let Some(false) = enable {
                return;
            }

            let sel = annot.selection;
            let mut entries = Vec::new();

            if annot.note.is_empty() {
                entries.push(EntryKind::Command("Remove Highlight".to_string(), EntryId::RemoveAnnotation(sel)));
                entries.push(EntryKind::Separator);
                entries.push(EntryKind::Command("Add Note".to_string(), EntryId::EditAnnotationNote(sel)));
            } else {
                entries.push(EntryKind::Command("Remove Annotation".to_string(), EntryId::RemoveAnnotation(sel)));
                entries.push(EntryKind::Separator);
                entries.push(EntryKind::Command("Edit Note".to_string(), EntryId::EditAnnotationNote(sel)));
                entries.push(EntryKind::Command("Remove Note".to_string(), EntryId::RemoveAnnotationNote(sel)));
            }

            let selection_menu = Menu::new(rect, ViewId::AnnotationMenu, MenuKind::Contextual, entries, context);
            rq.add(RenderData::new(selection_menu.id(), *selection_menu.rect(), UpdateMode::Gui));
            self.children.push(Box::new(selection_menu) as Box<dyn View>);
        }
    }

    // Titos: the selection's bar at the bottom of the screen (at the top when the selection is
    // down there): Look Up, Explain, Highlight… in place of the selection menu, the bars
    // hidden while it shows. It keeps the menu's view id: closing it drops the selection.
    pub fn toggle_selection_bar(&mut self, enable: Option<bool>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if locate_by_id(self, ViewId::SelectionMenu).is_some() {
            if let Some(true) = enable {
                return;
            }
            self.drop_selection_bar(rq);
        } else {
            if let Some(false) = enable {
                return;
            }
            self.toggle_bars(Some(false), hub, rq, context);
            let height = chrome::SelectionBar::height();
            let mut rect = rect![self.rect.min.x, self.rect.max.y - height, self.rect.max.x, self.rect.max.y];
            if self.selection_rect().is_some_and(|sel| sel.max.y > rect.min.y - height / 2) {
                rect = rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + height];
            }
            let page_names = self.info.reader.as_ref().map_or(false, |r| !r.page_names.is_empty());
            let bar = chrome::SelectionBar::new(rect, self.selected_word().is_some(), page_names);
            rq.add(RenderData::new(bar.id(), *bar.rect(), UpdateMode::Gui));
            self.children.push(Box::new(bar) as Box<dyn View>);
        }
    }

    // Titos: the selection's bar goes (the page was turned, the selection dropped…).
    fn drop_selection_bar(&mut self, rq: &mut RenderQueue) {
        if let Some(index) = locate_by_id(self, ViewId::SelectionMenu) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        }
    }

    // Titos: drops the selection, and its bar.
    fn clear_selection(&mut self, rq: &mut RenderQueue) {
        self.drop_selection_bar(rq);
        if let Some(rect) = self.selection_rect() {
            rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
        }
        self.selection = None;
        if matches!(self.state, State::Selection(..)) {
            self.state = State::Idle;
        }
    }

    // Titos: the word nearest to `pt`, within `dmax` (a squared distance), and where it is.
    fn word_at(&self, pt: Point, dmax: u32) -> Option<(Word, Rectangle)> {
        let mut found = None;
        let mut dmin = u32::MAX;
        for chunk in &self.chunks {
            for word in &self.text[&chunk.location] {
                let rect = (word.rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
                let d = pt.rdist2(&rect);
                if d < dmax && d < dmin {
                    dmin = d;
                    found = Some((word.clone(), rect));
                }
            }
        }
        found
    }

    // Titos: the word a tap at `pt` off the words is on, if on a line's blank (see
    // `selection::line_word`), on the page (of two side by side) it's on.
    fn line_word_at(&self, pt: Point) -> Option<Pos> {
        self.chunks.iter().find_map(|chunk| {
            let frame = chunk.frame - chunk.frame.min + chunk.position;
            if !frame.includes(pt) {
                return None;
            }
            let words = self.text.get(&chunk.location)?.iter()
                            .map(|w| ((w.rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position, w.pos))
                            .collect::<Vec<_>>();
            selection::line_word(pt, &words)
        })
    }

    // Titos: the end of the selection that stays put when a finger put down at `pt` drags the
    // other one: the last word if `pt` is on the first, the first if on the last. `None` away
    // from both.
    fn handle_at(&self, pt: Point) -> Option<Pos> {
        let sel = self.selection.as_ref()?;
        let dmax = (scale_by_dpi(HANDLE_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;
        let d_start = self.text_rect([sel.start, sel.start]).map(|r| pt.rdist2(&r)).filter(|&d| d < dmax);
        let d_end = self.text_rect([sel.end, sel.end]).map(|r| pt.rdist2(&r)).filter(|&d| d < dmax);
        match (d_start, d_end) {
            (Some(a), Some(b)) => Some(if a < b { sel.end } else { sel.start }),
            (Some(_), None) => Some(sel.end),
            (None, Some(_)) => Some(sel.start),
            (None, None) => None,
        }
    }

    // Titos: selects `word`, or shows the menu of the highlight it's in (no selection then).
    fn select_word(&mut self, word: &Word, rect: Rectangle, pt: Point, rq: &mut RenderQueue, context: &mut Context) {
        let anchor = word.pos;
        if let Some(annot) = self.annotations.values().flatten()
                                 .find(|annot| anchor >= annot.selection[0] && anchor <= annot.selection[1]).cloned() {
            let radius = scale_by_dpi(24.0, CURRENT_DEVICE.dpi) as i32;
            self.toggle_annotation_menu(&annot, Rectangle::from_disk(pt, radius), Some(true), rq, context);
        } else {
            self.selection = Some(Selection {
                start: anchor,
                end: anchor,
                anchor,
                kept: Vec::new(),
                drawn_fast: None,
            });
            rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
        }
    }

    // Titos: a tap at `center` on `target` waits `DOUBLE_TAP_DELAY` for a second one
    // (`pending_tap`); `Event::TapTimeout` comes then.
    fn wait_for_second_tap(&mut self, center: Point, target: TapTarget, hub: &Hub) {
        self.tap_count = self.tap_count.wrapping_add(1);
        let count = self.tap_count;
        self.pending_tap = Some((center, target, count, self.current_page));
        let hub2 = hub.clone();
        thread::spawn(move || {
            thread::sleep(DOUBLE_TAP_DELAY);
            hub2.send(Event::TapTimeout(count)).ok();
        });
    }

    // Titos: the sentence of the word at `pos` (two taps on it), or the menu of the highlight
    // it's in, and what the selection can be used for.
    fn select_sentence(&mut self, pos: Pos, pt: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(annot) = self.annotations.values().flatten()
                                 .find(|annot| pos >= annot.selection[0] && pos <= annot.selection[1]).cloned() {
            let radius = scale_by_dpi(24.0, CURRENT_DEVICE.dpi) as i32;
            self.toggle_annotation_menu(&annot, Rectangle::from_disk(pt, radius), Some(true), rq, context);
            return;
        }
        let [start, end] = self.sentence_bounds([pos, pos]).unwrap_or([pos, pos]);
        eprintln!("Selection: double tap at {}, sentence {:?}..{:?}.", pt, start, end);
        self.selection = Some(Selection {
            start,
            end,
            anchor: start,
            kept: Vec::new(),
            drawn_fast: None,
        });
        if let Some(rect) = self.text_rect([start, end]) {
            rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
        }
        self.toggle_selection_bar(Some(true), hub, rq, context);
    }

    // Titos: where the book's words are kept (`crate::vocabulary`): none for a web page or a
    // feed article.
    fn vocabulary_key(&self) -> Option<String> {
        (!self.ephemeral).then(|| self.info.file.path.to_string_lossy().into_owned())
    }

    // Titos: the book's words not in Flashcards yet go to its `Reading` deck, as Look Up's
    // "+ Flashcard" would have made them (a word no longer in the dictionaries is skipped).
    fn words_to_flashcards(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(key) = self.vocabulary_key() else { return };
        let dir = crate::crossapp::flashcards_dir();
        let mut carded = Vec::new();
        let mut failed = None;
        for w in crate::vocabulary::words(&key).into_iter().filter(|w| !w.carded) {
            let Some(entry) = crate::dictionary::lookup(&w.word).into_iter().next() else { continue };
            let (front, back) = crate::crossapp::dictionary_card_faces(&entry, &w.sentence);
            match crate::crossapp::add_card(&dir, crate::crossapp::READING_DECK, &front, &back) {
                Ok(_) => carded.push(w.word),
                Err(e) => { failed = Some(format!("{:#}", e)); break; },
            }
        }
        crate::vocabulary::set_carded(&key, &carded);
        eprintln!("Vocabulary: {} words sent to Flashcards.", carded.len());
        let message = match failed {
            Some(e) => format!("Couldn't add the words to Flashcards: {}.", e),
            None if carded.len() == 1 => "1 word added to Flashcards (Reading).".to_string(),
            None => format!("{} words added to Flashcards (Reading).", carded.len()),
        };
        let notif = Notification::new(message, hub, rq, context);
        self.children.push(Box::new(notif) as Box<dyn View>);
    }

    fn toggle_page_menu(&mut self, rect: Rectangle, enable: Option<bool>, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::PageMenu) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        } else {
            if let Some(false) = enable {
                return;
            }

            let has_name = self.info.reader.as_ref()
                               .map_or(false, |r| r.page_names.contains_key(&self.current_page));

            let mut entries = vec![EntryKind::Command("Name".to_string(), EntryId::SetPageName)];
            if has_name {
                entries.push(EntryKind::Command("Remove Name".to_string(), EntryId::RemovePageName));
            }
            let names = self.info.reader.as_ref()
                            .map(|r| r.page_names.iter()
                                      .map(|(i, s)| EntryKind::Command(s.to_string(), EntryId::GoTo(*i)))
                                      .collect::<Vec<EntryKind>>())
                            .unwrap_or_default();
            if !names.is_empty() {
                entries.push(EntryKind::Separator);
                entries.push(EntryKind::SubMenu("Go To".to_string(), names));
            }

            let page_menu = Menu::new(rect, ViewId::PageMenu, MenuKind::DropDown, entries, context);
            rq.add(RenderData::new(page_menu.id(), *page_menu.rect(), UpdateMode::Gui));
            self.children.push(Box::new(page_menu) as Box<dyn View>);
        }
    }

    fn toggle_search_menu(&mut self, rect: Rectangle, enable: Option<bool>, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::SearchMenu) {
            if let Some(true) = enable {
                return;
            }

            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        } else {
            if let Some(false) = enable {
                return;
            }

            let entries = vec![EntryKind::RadioButton("Forward".to_string(),
                                                      EntryId::SearchDirection(LinearDir::Forward),
                                                      self.search_direction == LinearDir::Forward),
                               EntryKind::RadioButton("Backward".to_string(),
                                                      EntryId::SearchDirection(LinearDir::Backward),
                                                      self.search_direction == LinearDir::Backward)];

            let search_menu = Menu::new(rect, ViewId::SearchMenu, MenuKind::Contextual, entries, context);
            rq.add(RenderData::new(search_menu.id(), *search_menu.rect(), UpdateMode::Gui));
            self.children.push(Box::new(search_menu) as Box<dyn View>);
        }
    }

    // Titos: the layout setters used to give up silently while any background thread
    // shared the document, which is the case right after each page turn (the next and
    // previous pages are laid out ahead). Locking the document waits for those threads,
    // only a running search still blocks the change.
    /// The book's layout as its reading settings say, at the reader's size.
    // Lays the book out again with the settings in force, on the page holding where the
    // reader was.
    fn relayout(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        // Titos: a search's matches are boxes on the pages as they were, and its pages may be
        // no page's start any more: the search goes, its bars too. Here and now: a
        // `Close(SearchBar)` sent through the hub stops at the app's loop, and the bars
        // stayed, with the results of a search that was no more.
        if let Some(s) = self.search.take() {
            s.running.store(false, AtomicOrdering::Relaxed);
            self.drop_search_bars(hub, rq, context);
            hub.send(Event::Notify("Search closed: the pages changed.".to_string())).ok();
        }
        if let Some(bl) = self.bilingual.as_mut() {
            bl.reset();
        }
        let mut doc = self.doc.lock().unwrap();
        doc.set_layout(&self.layout(context));
        self.pages_count = doc.end();
        let position = self.current_page.min(self.pages_count.saturating_sub(1));
        if let Some(location) = doc.page_at(position) {
            self.current_page = location;
        }
    }

    fn layout(&self, context: &Context) -> LayoutSettings {
        let width = if self.bilingual_active() { self.rect.width() / 2 } else { self.rect.width() };
        layout_settings(self.info.reader.as_ref(), &context.settings, (width, self.rect.height()))
    }

    // Titos: Bilingual mode shows (in landscape).
    fn bilingual_active(&self) -> bool {
        self.bilingual.is_some() && self.rect.width() > self.rect.height()
    }

    // Titos: the translation's column, right of the page, with the page's margins; its top
    // is the top of the page's text.
    fn bilingual_rect(&self, context_margin: i32) -> Rectangle {
        let mid = self.rect.min.x + self.rect.width() as i32 / 2;
        let top = self.text.get(&self.current_page)
                      .and_then(|words| words.iter().map(|w| w.rect.min.y as i32).min())
                      .map_or(self.rect.min.y + context_margin, |y| self.rect.min.y + y);
        rect![mid + context_margin, top, self.rect.max.x - context_margin, self.rect.max.y - context_margin]
    }

    // Titos: the translation's cache file of this book.
    fn translation_store(&self, context: &Context) -> Option<PathBuf> {
        let id = if self.ephemeral {
            Some(self.info.title.clone()).filter(|t| !t.is_empty()).map(|t| format!("{}{}", MEM_SCHEME, t))?
        } else {
            self.info.file.path.to_string_lossy().into_owned()
        };
        Some(crate::translate::store_path(&context.library.home, &id))
    }

    // Titos: Bilingual mode on or off. On in portrait, the screen turns to landscape.
    fn toggle_bilingual(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let on = self.bilingual.is_none();
        self.bilingual = on.then(|| Bilingual::new(self.translation_store(context)));
        if let Some(r) = self.info.reader.as_mut() {
            r.bilingual = on;
        }
        if on && self.rect.width() < self.rect.height() {
            if self.might_rotate() {
                self.bilingual_rotation = Some(context.display.rotation);
                hub.send(Event::Select(EntryId::Rotate((context.display.rotation + 1) % 4))).ok();
            }
            return;
        }
        // Off: back to the way the screen was before Bilingual mode turned it.
        if let Some(n) = self.bilingual_rotation.take().filter(|_| !on) {
            if self.rect.width() > self.rect.height() && n != context.display.rotation && self.might_rotate() {
                hub.send(Event::Select(EntryId::Rotate(n))).ok();
                return;
            }
        }
        self.relayout(hub, rq, context);
        self.text.clear();
        self.clear_cache();
        self.update(Some(UpdateMode::Full), hub, rq, context);
        self.update_bottom_bar(rq);
    }

    // Titos: asks the translations of `locations`: the page shown, then, once the prefetch
    // thread has found it (`Event::NextPage`), the next one. Finding it here laid out the next
    // chapter before a chapter's last page was shown.
    fn request_translations(&mut self, locations: &[usize], hub: &Hub, context: &Context) {
        if !self.bilingual_active() {
            return;
        }
        let current = self.current_page;
        let layout = self.layout(context);
        let Some(bl) = self.bilingual.as_mut() else { return };
        bl.margin = mm_to_px(layout.margin_width.max(4) as f32, CURRENT_DEVICE.dpi) as i32;
        bl.points = layout.font_size;
        // The pages left behind (not the one after, which may be known already).
        if bl.pages.len() > 8 {
            let next = bl.pages.keys().copied().filter(|&l| l > current).min();
            bl.pages.retain(|&l, _| l == current || Some(l) == next);
        }
        let (locations, blocked) = bl.wanted(locations, Instant::now(), context.online,
                                             crate::translate::settings_stamp());
        if locations.is_empty() {
            return;
        }
        let generation = bl.generation;
        let store = bl.store.clone();
        let doc = self.doc.clone();
        let hub = hub.clone();
        let title = self.info.title.clone();
        let online = context.online;
        let separator = word_separator(&self.info.language).to_string();
        thread::spawn(move || {
            for location in locations {
                let (words, before) = {
                    let mut doc = doc.lock().unwrap();
                    let before = doc.previous_page(location).and_then(|p| doc.page_words(p).pop());
                    (doc.page_words(location), before)
                };
                let paragraphs = bilingual::paragraphs(&words, &separator);
                let whole = bilingual::whole(&paragraphs, before.as_ref().map(|w| w.text.as_str()));
                let result = if paragraphs.is_empty() {
                    Ok(Vec::new())
                } else {
                    crate::translate::translate(store.as_deref(), &title, &paragraphs, &whole, online, blocked.as_ref())
                };
                if let Err(ref e) = result {
                    eprintln!("Can't translate page {}: {}", location, e.message);
                }
                hub.send(Event::Translated(generation, location, result)).ok();
            }
        });
    }

    fn search_running(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.running.load(AtomicOrdering::Relaxed))
    }

    // The search walks the laid-out book: a new layout waits until it's done.
    fn search_busy(&self, hub: &Hub) -> bool {
        let busy = self.search_running();
        if busy {
            hub.send(Event::Notify("Searching the book: try again when it's done.".to_string())).ok();
        }
        busy
    }

    // A−/A+: the panel shows the new size at once, the book is laid out when the taps stop.
    fn ask_font_size(&mut self, font_size: f32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }
        if let Some(ref mut r) = self.info.reader {
            r.font_size = Some(font_size);
        }
        self.update_reading_settings(rq, context);
        self.font_changes += 1;
        let (change, hub) = (self.font_changes, hub.clone());
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(400));
            hub.send(Event::Reading(ReadingAction::ApplyFontSize(change))).ok();
        });
    }

    fn set_font_size(&mut self, font_size: f32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.font_size = Some(font_size);
        }

        self.relayout(hub, rq, context);

        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn set_text_align(&mut self, text_align: TextAlign, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.text_align = Some(text_align);
        }

        self.relayout(hub, rq, context);

        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn set_font_family(&mut self, font_family: &str, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.font_family = Some(font_family.to_string());
        }

        self.relayout(hub, rq, context);

        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn set_line_height(&mut self, line_height: f32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.line_height = Some(line_height);
        }

        self.relayout(hub, rq, context);

        self.clear_cache();
        self.text.clear();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn set_margin_width(&mut self, width: i32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.search_busy(hub) {
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.margin_width = Some(width);
        }
        self.relayout(hub, rq, context);

        self.text.clear();
        self.clear_cache();
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
        self.update_bottom_bar(rq);
    }

    fn toggle_bookmark(&mut self, rq: &mut RenderQueue) {
        let end = self.doc.lock().unwrap().page_end(self.current_page);
        self.page_end = end;
        let here = self.bookmarks_here(end);
        let page = self.current_page;
        if let Some(ref mut r) = self.info.reader {
            if here.is_empty() {
                r.bookmarks.insert(page);
            } else {
                for location in here {
                    r.bookmarks.remove(&location);
                }
            }
            self.marks_changed = true;
        }
        self.bookmark_changed(rq);
        // The drawer's Bookmarks, if it's open.
        if let Some(index) = locate::<ContentsDrawer>(self) {
            let contents = self.contents();
            self.child_mut(index).downcast_mut::<ContentsDrawer>().unwrap().set_contents(contents);
            rq.add(RenderData::new(self.child(index).id(), *self.child(index).rect(), UpdateMode::Gui));
        }
    }

    // The page's bookmark mark is drawn again, and the header's.
    fn bookmark_changed(&mut self, rq: &mut RenderQueue) {
        self.update_bottom_bar(rq);
        let dpi = CURRENT_DEVICE.dpi;
        let thickness = scale_by_dpi(3.0, dpi) as u16;
        let radius = mm_to_px(0.4, dpi) as i32 + thickness as i32;
        let center = pt!(self.rect.max.x - 5 * radius,
                         self.rect.min.y + 5 * radius);
        let rect = Rectangle::from_disk(center, radius);
        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
    }

    fn set_contrast_exponent(&mut self, exponent: f32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(ref mut r) = self.info.reader {
            r.contrast_exponent = Some(exponent);
        }
        self.contrast.exponent = exponent;
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
    }

    fn set_contrast_gray(&mut self, gray: f32, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(ref mut r) = self.info.reader {
            r.contrast_gray = Some(gray);
        }
        self.contrast.gray = gray;
        self.update(None, hub, rq, context);
        self.update_reading_settings(rq, context);
    }

    // The table of contents with its entries' positions, resolved once (see `ResolvedToc`):
    // the header shows the chapter at each page turn, the contents list every entry. The
    // positions don't change with the layout: it's kept across font sizes and rotations.
    fn resolved_toc(&self, doc: &mut dyn Book) -> Arc<ResolvedToc> {
        let mut slot = self.resolved_toc.lock().unwrap();
        if let Some(toc) = slot.as_ref() {
            return toc.clone();
        }
        // Asked before the background thread was done (it holds the book for an entry at a
        // time, and stops when it finds this one).
        let chapters = self.toc().unwrap_or_else(|| doc.toc());
        let toc = Arc::new(ResolvedToc::new(doc, chapters));
        *slot = Some(toc.clone());
        toc
    }

    // Titos: resolves the table of contents in a thread, right after the book is opened: an
    // entry that points into a chapter (`#fragment`) has that chapter's source read, which
    // the header's first showing or the first page turn under it did on the main thread.
    fn resolve_toc_ahead(&self) {
        let slot = Arc::downgrade(&self.resolved_toc);
        let doc = self.doc.clone();
        let chapters = self.toc();
        thread::spawn(move || {
            // The reader gone, its table reset, or resolved here meanwhile: no more.
            let wanted = || slot.upgrade().is_some_and(|slot| slot.lock().unwrap().is_none());
            let chapters = match chapters {
                Some(chapters) => chapters,
                None => doc.lock().unwrap().toc(),
            };
            let toc = ResolvedToc::with(chapters, |target| {
                // The main thread gets the book between two entries.
                thread::sleep(BOOK_PAUSE);
                wanted().then(|| doc.lock().unwrap().resolve(target))
            });
            if let (Some(toc), Some(slot)) = (toc, slot.upgrade()) {
                slot.lock().unwrap().get_or_insert(Arc::new(toc));
            }
        });
    }

    fn toc(&self) -> Option<Vec<Chapter>> {
        let mut index = 0;
        self.info.toc.as_ref()
            .map(|simple_toc| self.toc_aux(simple_toc, &mut index))
    }

    fn toc_aux(&self, simple_toc: &[SimpleTocEntry], index: &mut usize) -> Vec<Chapter> {
        let mut toc = Vec::new();
        for entry in simple_toc {
            *index += 1;
            match entry {
                SimpleTocEntry::Leaf(title, location) | SimpleTocEntry::Container(title, location, _) => {
                    let current_title = title.clone();
                    let current_target = match location {
                        TocLocation::Uri(uri) if uri.starts_with('\'') => {
                            self.find_page_by_name(&uri[1..])
                                .map(Target::Pos)
                                .unwrap_or_else(|| location.clone().into())
                        },
                        _ => location.clone().into(),
                    };
                    let current_index = *index;
                    let current_children = if let SimpleTocEntry::Container(_, _, children) = entry {
                        self.toc_aux(children, index)
                    } else {
                        Vec::new()
                    };
                    toc.push(Chapter {
                        title: current_title,
                        target: current_target,
                        index: current_index,
                        children: current_children,
                    });
                },
            }
        }
        toc
    }

    fn find_page_by_name(&self, name: &str) -> Option<usize> {
        self.info.reader.as_ref().and_then(|r| {
            if let Ok(a) = name.parse::<u32>() {
                r.page_names
                 .iter().filter_map(|(i, s)| s.parse::<u32>().ok().map(|b| (b, i)))
                 .filter(|(b, _)| *b <= a)
                 .max_by(|x, y| x.0.cmp(&y.0))
                 .map(|(b, i)| *i + (a - b) as usize)
            } else if let Some(a) = name.chars().next().and_then(|c| c.to_alphabetic_digit()) {
                r.page_names
                 .iter().filter_map(|(i, s)| s.chars().next()
                                              .and_then(|c| c.to_alphabetic_digit())
                                              .map(|c| (c, i)))
                 .filter(|(b, _)| *b <= a)
                 .max_by(|x, y| x.0.cmp(&y.0))
                 .map(|(b, i)| *i + (a - b) as usize)
            } else if let Ok(a) = Roman::from_str(name) {
                r.page_names
                 .iter().filter_map(|(i, s)| Roman::from_str(s).ok().map(|b| (*b, i)))
                 .filter(|(b, _)| *b <= *a)
                 .max_by(|x, y| x.0.cmp(&y.0))
                 .map(|(b, i)| *i + (*a - b) as usize)
            } else {
                None
            }
        })
    }

    /// Titos: the selection taken away, with its text, read before: once taken, the words of
    /// the pages it was carried across (`kept`) are gone with it.
    fn take_selection(&mut self) -> Option<([Pos; 2], Option<String>)> {
        let sel = self.selection.as_ref().map(|s| [s.start, s.end])?;
        let text = self.text_excerpt(sel);
        self.selection = None;
        Some((sel, text))
    }

    fn text_excerpt(&self, sel: [Pos; 2]) -> Option<String> {
        let [start, end] = sel;
        // Titos: with the words of the pages turned with the selection, once each.
        let kept = self.selection.as_ref().map_or(&[][..], |s| &s.kept[..]);
        let mut words = self.text.values().flatten().chain(kept.iter())
                            .filter(|bnd| bnd.pos >= start && bnd.pos <= end)
                            .collect::<Vec<&Word>>();
        words.sort_by_key(|w| w.pos);
        words.dedup_by_key(|w| w.pos);
        let parts = words.iter().map(|bnd| bnd.text.as_str()).collect::<Vec<&str>>();

        if parts.is_empty() {
            return None;
        }

        let ws = word_separator(&self.info.language);
        let mut text = parts[0].to_string();

        for p in &parts[1..] {
            if text.ends_with('\u{00AD}') {
                text.pop();
            } else if !text.ends_with('-') {
                text.push_str(ws);
            }
            text += p;
        }

        Some(text)
    }

    // Titos: the sentence(s) around `sel` on the current page, sent with the selection to
    // the AI so that it explains the words as they're used here.
    fn selection_context(&self, sel: [Pos; 2]) -> Option<String> {
        let words = self.page_words();
        let (first, last) = sentence_span(&words, sel, 40)?;
        let ws = word_separator(&self.info.language);
        let mut text = String::new();
        for w in &words[first..=last] {
            if text.ends_with('\u{00AD}') {
                text.pop();
            } else if !text.is_empty() && !text.ends_with('-') {
                text.push_str(ws);
            }
            text += &w.text;
        }
        Some(text)
    }

    // Titos: the words on the screen, in the book's order.
    fn page_words(&self) -> Vec<&Word> {
        let mut words: Vec<&Word> = self.text.values().flatten().collect();
        words.sort_by(|a, b| a.pos.cmp(&b.pos));
        words.dedup_by(|a, b| a.pos == b.pos);
        words
    }

    // Titos: the sentence(s) from `sel[0]` to `sel[1]`, whole, as far as the screen shows them:
    // their first and last words.
    fn sentence_bounds(&self, sel: [Pos; 2]) -> Option<[Pos; 2]> {
        let words = self.page_words();
        let (first, last) = sentence_span(&words, sel, 150)?;
        Some([words[first].pos, words[last].pos])
    }
}

// Titos: where the sentence(s) around `sel` start and end in `words` (sorted), at most
// `max_extra` words further on each side; a list item, a heading or a paragraph ends them.
fn sentence_span(words: &[&Word], sel: [Pos; 2], max_extra: usize) -> Option<(usize, usize)> {
    let start = words.iter().position(|w| w.pos >= sel[0])?;
    let end = words.iter().rposition(|w| w.pos <= sel[1])?;
    let ends_sentence = |w: &Word| {
        w.text.trim_end_matches(['"', '\'', '\u{201D}', '\u{2019}', ')', '\u{BB}'])
         .ends_with(['.', '!', '?', '\u{2026}'])
    };
    let mut first = start;
    while first > 0 && start - first < max_extra && !ends_sentence(words[first - 1]) &&
          !paragraph_break(words, first) {
        first -= 1;
    }
    // Not the item's marker itself.
    while first < start && is_list_marker(words[first]) {
        first += 1;
    }
    let mut last = end.max(start);
    while last + 1 < words.len() && last - end < max_extra && !ends_sentence(words[last]) &&
          !paragraph_break(words, last + 1) {
        last += 1;
    }
    Some((first, last))
}

// Titos: whether a block starts at `words[i]`: a list item, a gap above it (`block_break`), or
// a line indented further than the one before it (paragraphs set without a gap between them,
// as most books are).
fn paragraph_break(words: &[&Word], i: usize) -> bool {
    let (a, b) = (words[i - 1], words[i]);
    if block_break(a, b) {
        return true;
    }
    let height = (a.rect.max.y - a.rect.min.y).max(1.0);
    let same_line = |w: &Word| (w.rect.max.y - a.rect.max.y).abs() < height / 2.0;
    // A line under `a`'s, not `a`'s itself nor the top of another column.
    if b.rect.min.y < a.rect.min.y + height / 2.0 {
        return false;
    }
    let line_start = words[..i].iter().rev().take_while(|w| same_line(w))
                               .map(|w| w.rect.min.x).fold(a.rect.min.x, f32::min);
    b.rect.min.x > line_start + 0.8 * height
}

impl Reader {

    /// The text of a footnote over the page, for the link at `link_rect` (on the screen) that
    /// leads to `location`.
    fn open_footnote(&mut self, link_rect: Rectangle, link: &book::Link, page: Pos, text: String,
                     location: Pos, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::Footnote) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        }
        // The link's text ("3", "[12]"), from the words drawn in its box.
        let label = self.text.get(&page).map(|words| {
            words.iter()
                 .filter(|w| w.rect.min.x < link.rect.max.x && w.rect.max.x > link.rect.min.x
                             && w.rect.min.y < link.rect.max.y && w.rect.max.y > link.rect.min.y)
                 .map(|w| w.text.as_str())
                 .collect::<Vec<_>>()
                 .join(" ")
        }).unwrap_or_default();
        eprintln!("Footnote: {} ({:?}, {} chars).", link.uri, label, text.chars().count());
        let popup = Footnote::new(link_rect, label, text, location, context);
        rq.add(RenderData::new(popup.id(), *popup.rect(), UpdateMode::Gui));
        self.children.push(Box::new(popup) as Box<dyn View>);
    }

    /// The picture at `pt` on the screen: its page and its index in `Book::page_images`.
    /// Small ones (ornaments, drop caps) aren't.
    fn picture_at(&self, pt: Point) -> Option<(Pos, usize)> {
        let min_size = scale_by_dpi(48.0, CURRENT_DEVICE.dpi) as u32;
        for chunk in &self.chunks {
            let images = self.doc.lock().ok()
                             .map(|mut doc| doc.page_images(chunk.location))
                             .unwrap_or_default();
            for (index, image) in images.iter().enumerate() {
                let rect = (*image * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
                if rect.includes(pt) && rect.width() >= min_size && rect.height() >= min_size {
                    return Some((chunk.location, index));
                }
            }
        }
        None
    }

    /// Picture `index` of `page` on the whole screen.
    fn open_picture(&mut self, page: Pos, index: usize, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let found = self.doc.lock().ok().and_then(|mut doc| doc.page_picture(page, index));
        let Some((path, bytes)) = found else { return false };
        let picture = Picture::new(self.rect, path, bytes, hub, context);
        if let Some(index) = locate_by_id(self, ViewId::PictureZoom) {
            self.children.remove(index);
        }
        self.selection = None;
        self.drop_selection_bar(rq);
        self.state = State::Idle;
        rq.add(RenderData::new(picture.id(), *picture.rect(), UpdateMode::Full));
        self.children.push(Box::new(picture) as Box<dyn View>);
        true
    }

    fn explain_selection(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some((sel, excerpt)) = self.take_selection() else { return };
        let rect = self.text_rect(sel);
        if let Some(rect) = rect {
            rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
        }
        let Some(text) = excerpt else { return };
        let selection = text.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
        if selection.is_empty() {
            return;
        }
        let sentence = self.selection_context(sel).unwrap_or_else(|| text.clone());
        let title = self.info.title.clone();

        if let Some(index) = locate_by_id(self, ViewId::Explain) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        }
        let request = context.rng.next_u64();
        let popup = Explain::new(rect.unwrap_or(self.rect), request, selection.clone(), sentence.clone(), context);
        eprintln!("Explain: opened for {:?}.", selection);
        crate::reading_stats::word_looked_up(&selection);
        rq.add(RenderData::new(popup.id(), *popup.rect(), UpdateMode::Gui));
        self.children.push(Box::new(popup) as Box<dyn View>);

        let hub = hub.clone();
        thread::spawn(move || {
            let result = crate::ai::explain(&selection, &sentence, &title).map_err(|e| format!("{:#}", e));
            if let Err(ref e) = result {
                eprintln!("Can't explain {:?}: {}.", selection, e);
            }
            hub.send(Event::Explained(request, result)).ok();
        });
    }

    // Titos: the selected word, if the selection is a single word (its punctuation left out).
    fn selected_word(&self) -> Option<String> {
        let sel = self.selection.as_ref().map(|s| [s.start, s.end])?;
        if sel[0] != sel[1] {
            return None;
        }
        let text = self.text_excerpt(sel)?;
        let word = text.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
        (!word.is_empty() && crate::ai::word_count(&word) == 1).then_some(word)
    }

    // Titos: the popup with the dictionaries' entry for the selected word, if the selection
    // is a single word (see `crate::dictionary`), or how to add a dictionary. The selection
    // stays, for the popup's "Ask AI".
    fn look_up_selection(&mut self, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let Some(sel) = self.selection.as_ref().map(|s| [s.start, s.end]) else { return false };
        let Some(word) = self.selected_word() else { return false };
        let dictionaries = crate::dictionary::dictionaries();
        let missing = match dictionaries {
            None => Some("The dictionaries are still being read: try again in a moment."),
            Some(ref d) if d.is_empty() => Some("No dictionary on this Kindle yet. Copy a StarDict dictionary \
                                                  (its .ifo, .idx and .dict files) into the “dictionaries” \
                                                  folder of the Kindle's USB drive, next to “documents”."),
            Some(_) => None,
        };
        let text = self.text_excerpt(sel).unwrap_or_else(|| word.clone());
        let sentence = self.selection_context(sel).unwrap_or_else(|| text.clone());
        if let Some(index) = locate_by_id(self, ViewId::Explain) {
            rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
            self.children.remove(index);
        }
        let anchor = self.text_rect(sel).unwrap_or(self.rect);
        let popup = if let Some(message) = missing {
            eprintln!("Dictionary: {:?}: no dictionary.", word);
            Explain::no_dictionary(anchor, word, sentence, message, context)
        } else {
            let entries = crate::dictionary::lookup(&word);
            eprintln!("Dictionary: {:?}: {} entries.", word, entries.len());
            crate::reading_stats::word_looked_up(&word);
            // Found: kept in the book's words, underlined where it comes again.
            if let Some(key) = self.vocabulary_key().filter(|_| !entries.is_empty()) {
                crate::vocabulary::add(&key, &word, &sentence, sel[0]);
                if self.vocabulary.insert(crate::vocabulary::normalize(&word)) {
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
            }
            Explain::dictionary(anchor, word, sentence, entries, context)
        };
        rq.add(RenderData::new(popup.id(), *popup.rect(), UpdateMode::Gui));
        self.children.push(Box::new(popup) as Box<dyn View>);
        true
    }

    // Titos: appends the selection to the book's note in Notes (one note per book, or per feed
    // article), with the chapter, the page and the date (see `crate::crossapp`).
    fn send_selection_to_notes(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some((sel, text)) = self.take_selection() else { return };
        if let Some(rect) = self.text_rect(sel) {
            rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
        }
        let Some(text) = text else { return };
        let (chapter, progress, _) = self.chrome_info();
        let page = if progress.pages_count == 0 {
            String::new()
        } else {
            let bpp = progress.bytes_per_page.max(1);
            let count = progress.pages_count.div_ceil(bpp).max(1);
            format!("tr. {}/{}", (progress.current_page / bpp + 1).min(count), count)
        };
        let date = Local::now().format("%d/%m/%Y %H:%M").to_string();

        // A feed article: its note is named after it, and says where it comes from.
        let article = self.article.as_ref().and_then(|id| {
            let store = crate::feeds::FeedStore::load();
            store.item(id).map(|item| {
                let mut intro = format!("Source: {}", store.source(item));
                if !item.link.is_empty() {
                    intro += &format!(" · {}", item.link);
                }
                (item.title.clone(), intro)
            })
        });
        let (title, intro) = article.unwrap_or_else(|| {
            let title = if self.info.title.trim().is_empty() {
                self.info.file.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            } else {
                self.info.title.clone()
            };
            let intro = if self.info.author.trim().is_empty() {
                String::new()
            } else {
                format!("Author: {}", self.info.author.trim())
            };
            (title, intro)
        });

        let source = [chapter.as_str(), page.as_str(), date.as_str()].iter()
                         .filter(|s| !s.trim().is_empty()).cloned().collect::<Vec<_>>().join(" · ");
        let entry = crate::crossapp::quote_entry(&text, &source);
        let dir = crate::crossapp::notes_dir();
        let message = match crate::crossapp::append_to_note(&dir, &title, &intro, &entry) {
            Ok(path) => {
                eprintln!("Notes: selection appended to {}.", path.display());
                let mut short: String = title.chars().take(36).collect();
                if short.len() < title.len() {
                    short.push('…');
                }
                format!("Sent to Notes: {}", short)
            },
            Err(e) => {
                eprintln!("Notes: can't append to {:?} in {}: {:#}.", title, dir.display(), e);
                "Couldn't send to Notes.".to_string()
            },
        };
        let notif = Notification::new(message, hub, rq, context);
        self.children.push(Box::new(notif) as Box<dyn View>);
    }

    fn selected_text(&self) -> Option<String> {
        self.selection.as_ref().and_then(|sel| self.text_excerpt([sel.start, sel.end]))
    }

    fn text_rect(&self, sel: [Pos; 2]) -> Option<Rectangle> {
        let [start, end] = sel;
        let mut result: Option<Rectangle> = None;

        for chunk in &self.chunks {
            if let Some(words) = self.text.get(&chunk.location) {
                for word in words {
                    if word.pos >= start && word.pos <= end {
                        let rect = (word.rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
                        if let Some(ref mut r) = result {
                            r.absorb(&rect);
                        } else {
                            result = Some(rect);
                        }
                    }
                }
            }
        }

        result
    }

    fn render_results(&self, rq: &mut RenderQueue) {
        for chunk in &self.chunks {
            if let Some(groups) = self.search.as_ref().and_then(|s| s.highlights.get(&chunk.location)) {
                for rects in groups {
                    if let Some(rect) = match_rect(chunk, rects) {
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                    }
                }
            }
        }
    }

    fn selection_rect(&self) -> Option<Rectangle> {
        self.selection.as_ref().and_then(|sel| self.text_rect([sel.start, sel.end]))
    }

    fn find_annotation_ref(&mut self, sel: [Pos; 2]) -> Option<&Annotation> {
        self.info.reader.as_ref()
            .and_then(|r| r.annotations.iter()
                           .find(|a| a.selection[0] == sel[0] && a.selection[1] == sel[1]))
    }

    fn find_annotation_mut(&mut self, sel: [Pos; 2]) -> Option<&mut Annotation> {
        self.info.reader.as_mut()
            .and_then(|r| r.annotations.iter_mut()
                           .find(|a| a.selection[0] == sel[0] && a.selection[1] == sel[1]))
    }

    fn reseed(&mut self, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate::<TopBar>(self) {
            if let Some(top_bar) = self.child_mut(index).downcast_mut::<TopBar>() {
                top_bar.reseed(rq, context);
            }
        }

        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    // Titos: the address of the web page shown, or of the feed article's item.
    // Titos: a feed article (`Event::ReplaceHtml` puts the next one in its place).
    pub fn is_article(&self) -> bool {
        self.article.is_some()
    }

    // Titos: a web page or a feed article, the way the top bar's icon shows it: its page whole
    // (Full page) from a reader view or a feed article that's only a summary, its article only
    // (Reader view) from a page. A feed article with its full text has no use for its page.
    fn web_switch(&self) -> Option<WebMode> {
        // Feed articles carry their address too (`web::URL_META`), as a reader view.
        if let Some(ref id) = self.article {
            let item = crate::feeds::FeedStore::load().item(id).cloned()?;
            let web = item.link.starts_with("http:") || item.link.starts_with("https:");
            return (web && !item.has_full_text()).then_some(WebMode::FullPage);
        }
        match self.web {
            Some((_, WebMode::FullPage)) => Some(WebMode::ReaderView),
            Some(_) => Some(WebMode::FullPage),
            None => None,
        }
    }

    fn web_url(&self) -> Option<String> {
        if let Some((ref url, _)) = self.web {
            return Some(url.clone());
        }
        let id = self.article.as_ref()?;
        crate::feeds::FeedStore::load().item(id)
                                       .map(|item| item.link.clone())
                                       .filter(|link| link.starts_with("http:") || link.starts_with("https:"))
    }

    fn quit(&mut self, context: &mut Context) {
        if let Some(ref mut s) = self.search {
            s.running.store(false, AtomicOrdering::Relaxed);
        }

        if self.ephemeral {
            if self.article.is_some() || self.web.is_some() {
                if let Some(ref r) = self.info.reader {
                    *ARTICLE_SETTINGS.lock().unwrap() = Some(ReaderInfo {
                        font_family: r.font_family.clone(),
                        font_size: r.font_size,
                        line_height: r.line_height,
                        margin_width: r.margin_width,
                        text_align: r.text_align,
                        text_weight: r.text_weight,
                        contrast_theme: r.contrast_theme,
                        .. Default::default()
                    });
                }
            }
            return;
        }

        if let Some(ref mut r) = self.info.reader {
            r.current_page = self.current_page;
            r.pages_count = self.pages_count;
            r.finished = self.finished;
            r.dithered = context.fb.dithered();

            r.rotation = Some(CURRENT_DEVICE.to_canonical(context.display.rotation));
            r.bilingual = self.bilingual.is_some();

            if (self.contrast.exponent - DEFAULT_CONTRAST_EXPONENT).abs() > f32::EPSILON {
                r.contrast_exponent = Some(self.contrast.exponent);
                if (self.contrast.gray - DEFAULT_CONTRAST_GRAY).abs() > f32::EPSILON {
                    r.contrast_gray = Some(self.contrast.gray);
                } else {
                    r.contrast_gray = None;
                }
            } else {
                r.contrast_exponent = None;
                r.contrast_gray = None;
            }

            context.library.sync_reader_info(&self.info.file.path, r);
            // Saved now, not at the next sleep or quit: a crash or the USB drive in between
            // would lose the page and the marks.
            context.library.flush();
        }

        let path = context.library.home.join(&self.info.file.path);
        // As laid out (half the screen in Bilingual mode).
        let settings = self.layout(context);
        // A size asked for a moment ago, not laid out yet: now, or the book handed back as
        // "laid out like this" opened at the old size (nothing to do otherwise).
        self.doc.lock().unwrap().set_layout(&settings);
        self.prepared = Some((context.prepared.clone(), path, settings));
    }

}

impl Reader {
    // The marks (bookmarks, highlights, notes) saved as soon as one changes, with the page.
    fn save_marks(&mut self, context: &mut Context) {
        self.marks_changed = false;
        self.save_position(context);
    }

    // Titos: after each event: the page gone to counts, and a save of the position is asked
    // for when enough of them have, or the first is old enough (`position_save_due`). Asked
    // for, not done: the page of this very event isn't drawn yet (the render queue runs when
    // the event is handled), and the save writes and syncs a file. `SavePosition` comes back
    // through the main loop `SAVE_QUIET` later, with the page long on the screen.
    fn position_seen(&mut self, hub: &Hub) {
        let (page, turns, since) = &mut self.saved_position;
        if *page != self.current_page {
            *page = self.current_page;
            *turns += 1;
            since.get_or_insert_with(Instant::now);
            self.last_turn = Instant::now();
        }
        // One on its way is enough; one that never came (another view had the events, the
        // sleep screen) is asked for again.
        let waiting = self.save_asked.is_some_and(|due| due.elapsed() < SAVE_QUIET);
        if !waiting && position_save_due(*turns, since.map(|t| t.elapsed())) {
            self.ask_save(SAVE_QUIET, hub);
        }
    }

    fn ask_save(&mut self, after: Duration, hub: &Hub) {
        self.save_asked = Some(Instant::now() + after);
        let hub = hub.clone();
        thread::spawn(move || {
            thread::sleep(after);
            hub.send(Event::Reading(ReadingAction::SavePosition)).ok();
        });
    }

    // Titos: `SavePosition` is here. Pages still being turned: it waits for the reader to be
    // left alone (the save would hold the next page back). Already saved meanwhile (a
    // bookmark, the book closed and this is another one): nothing to do. One thread writes
    // the reading state, this one, so this save and the one on the way out can't cross.
    fn save_position_when_quiet(&mut self, hub: &Hub, context: &mut Context) {
        self.save_asked = None;
        let (_, turns, since) = self.saved_position;
        if !position_save_due(turns, since.map(|t| t.elapsed())) {
            return;
        }
        match save_wait(self.last_turn.elapsed(), turns) {
            Some(wait) => self.ask_save(wait, hub),
            None => self.save_position(context),
        }
    }

    // The page read, in the book's reading state (one small file, written whole then renamed).
    fn save_position(&mut self, context: &mut Context) {
        self.saved_position = (self.current_page, 0, None);
        if self.ephemeral {
            return;
        }
        if let Some(ref mut r) = self.info.reader {
            r.current_page = self.current_page;
            r.pages_count = self.pages_count;
            context.library.store_reader_info(&self.info.file.path, r);
            context.library.flush();
        }
    }

    fn handle_event_inner(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        // Titos: a finger put down on an end of the selection drags it (see `handle_at`), even
        // in the strips along the sides where the light is changed.
        let on_handle = matches!(*evt, Event::Device(DeviceEvent::Finger { status: FingerStatus::Down, position, .. })
                                       if self.handle_at(position).is_some() &&
                                          !self.children.iter().any(|c| c.rect().includes(position)));
        if self.edge_light.handle(evt, self.rect, self.state == State::Idle && !on_handle, &mut self.children, rq, context) {
            return true;
        }
        // Titos: the selection bar's entries: the bar goes (the selection stays, for them).
        if let Event::Select(EntryId::LookUpSelection | EntryId::ExplainSelection |
                             EntryId::HighlightSelection | EntryId::AnnotateSelection |
                             EntryId::SendSelectionToNotes | EntryId::CopySelection |
                             EntryId::SearchForSelection | EntryId::GoToSelectedPageName) = evt {
            self.toggle_selection_bar(Some(false), hub, rq, context);
        }
        // A finger held still on the edge before it slid started a selection, which the
        // light now has: the selection goes.
        if self.edge_light.following().is_some_and(|id| self.state == State::Selection(id)) {
            if let Some(rect) = self.selection_rect() {
                rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
            }
            if let Some(rect) = self.selection.as_ref().and_then(|sel| sel.drawn_fast) {
                rq.add(RenderData::new(self.id, rect, UpdateMode::Full));
            }
            self.selection = None;
            self.drop_selection_bar(rq);
            self.state = State::Idle;
            return true;
        }
        match *evt {
            Event::Gesture(GestureEvent::Rotate { quarter_turns, .. }) if quarter_turns != 0 => {
                let (_, dir) = CURRENT_DEVICE.mirroring_scheme();
                let n = (4 + (context.display.rotation - dir * quarter_turns)) % 4;
                hub.send(Event::Select(EntryId::Rotate(n))).ok();
                true
            },
            // A pull down from the top edge, where the status row is when the header shows:
            // the Quick Panel.
            Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start, .. })
                if self.rect.includes(start) && start.y < self.rect.min.y + px(kit::STATUS_BAR_HEIGHT) => {
                self.toggle_quick_panel(Some(true), hub, rq, context);
                true
            },
            Event::Home(HomeAction::Quick(action)) => {
                self.toggle_quick_panel(Some(false), hub, rq, context);
                match action {
                    QuickAction::Refresh => rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full)),
                    QuickAction::System(rect) => toggle_main_menu(self, rect, Some(true), rq, context),
                    QuickAction::Close | QuickAction::Reading(_) | QuickAction::Display(_) => (),
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.rect.includes(start) => {
                // Titos: not the finger that just dragged an end of the selection.
                if self.swallow.take().is_some() {
                    return true;
                }
                // Titos: a swipe turns the page, and hides the bars.
                if matches!(dir, Dir::West | Dir::East) {
                    self.toggle_bars(Some(false), hub, rq, context);
                }
                match dir {
                    Dir::West => self.go_to_neighbor(CycleDir::Next, hub, rq, context),
                    Dir::East => self.go_to_neighbor(CycleDir::Previous, hub, rq, context),
                    Dir::South | Dir::North => (),
                };
                true
            },
            // Titos: a swipe slanted across the page (a thumb's, from the corner of the
            // Kindle) turns the page too, by which way it goes across.
            Event::Gesture(GestureEvent::SlantedSwipe { dir, start, end }) if self.rect.includes(start) => {
                if self.swallow.take().is_some() {
                    return true;
                }
                // Steeper than 45°: not a page turn.
                if (end.x - start.x).abs() < (end.y - start.y).abs() {
                    return true;
                }
                self.toggle_bars(Some(false), hub, rq, context);
                match dir {
                    DiagDir::NorthWest | DiagDir::SouthWest => self.go_to_neighbor(CycleDir::Next, hub, rq, context),
                    DiagDir::NorthEast | DiagDir::SouthEast => self.go_to_neighbor(CycleDir::Previous, hub, rq, context),
                }
                true
            },
            // A swipe with a sharp bend, or two at once (Plato's arrows, corners, cross and
            // diamond, which jumped chapters, toggled the light, left the book… with nothing
            // on the screen saying so): nothing here.
            Event::Gesture(GestureEvent::Arrow { .. } | GestureEvent::Corner { .. } |
                           GestureEvent::MultiCorner { .. } | GestureEvent::Cross(..) |
                           GestureEvent::Diamond(..)) => true,
            // A held page-turn button: its action (Settings → Page-turn buttons), and no
            // page turn when it comes up. With no action, it turns the page as a press does.
            Event::Gesture(GestureEvent::HoldButtonShort(code, ..)) => {
                let action = context.settings.reader.button_hold.action(code, context.settings.button_scheme);
                match action {
                    None | Some(ButtonHoldAction::None) => return true,
                    Some(ButtonHoldAction::ToggleDark) => { hub.send(Event::Select(EntryId::ToggleInverted)).ok(); },
                    Some(ButtonHoldAction::ToggleFrontlight) => { hub.send(Event::ToggleFrontlight).ok(); },
                    Some(ButtonHoldAction::ToggleBookmark) => self.toggle_bookmark(rq),
                    Some(ButtonHoldAction::Refresh) => rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full)),
                    Some(ButtonHoldAction::TouchLock) => { hub.send(Event::ToggleTouchLock).ok(); },
                    Some(ButtonHoldAction::Chapter) => {
                        let dir = if code == ButtonCode::Forward { CycleDir::Next } else { CycleDir::Previous };
                        self.go_to_chapter(dir, hub, rq, context);
                    },
                }
                self.held_buttons.insert(code);
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Released, .. }) => {
                if !self.held_buttons.remove(&code) {
                    // Turning the page hides the bars, as a tap or a swipe does; not under the
                    // Display sheet, which shows its changes on the pages turned under it.
                    if matches!(code, ButtonCode::Forward | ButtonCode::Backward) &&
                       locate::<ReadingSettings>(self).is_none() {
                        self.toggle_bars(Some(false), hub, rq, context);
                    }
                    match code {
                        ButtonCode::Backward => {
                            if self.search.is_none() {
                                self.go_to_neighbor(CycleDir::Previous, hub, rq, context);
                            } else {
                                self.go_to_results_neighbor(CycleDir::Previous, hub, rq, context);
                            }
                        },
                        ButtonCode::Forward => {
                            if self.search.is_none() {
                                self.go_to_neighbor(CycleDir::Next, hub, rq, context);
                            } else {
                                self.go_to_results_neighbor(CycleDir::Next, hub, rq, context);
                            }
                        },
                        _ => (),
                    }
                }
                true
            },
            // Titos: a finger put down on the selection's first or last word takes that end:
            // it moves with the finger at once, as after a hold.
            Event::Device(DeviceEvent::Finger { position, status: FingerStatus::Down, id, .. })
                if self.state == State::Idle && self.focus.is_none() && self.rect.includes(position) => {
                self.swallow = None;
                // On a popup (a lookup right under the word): not the selection's end below it.
                let on_child = self.children.iter().any(|c| c.rect().includes(position));
                if let Some(anchor) = self.handle_at(position).filter(|_| !on_child) {
                    if let Some(sel) = self.selection.as_mut() {
                        eprintln!("Selection: finger {} down on an end at {}.", id, position);
                        self.grab = Some([sel.start, sel.end]);
                        sel.anchor = anchor;
                        self.state = State::Selection(id);
                    }
                }
                false
            },
            Event::Device(DeviceEvent::Finger { position, status: FingerStatus::Motion, id, .. }) if self.state == State::Selection(id) => {
                // Titos: the word nearest to the finger, however far: in the margins, between
                // the lines, the selection still follows it.
                let mut nearest_word = None;
                let mut dmin = u32::MAX;
                let mut rects = Vec::new();

                for chunk in &self.chunks {
                    for word in &self.text[&chunk.location] {
                        let rect = (word.rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
                        rects.push((rect, word.pos));
                        let d = position.rdist2(&rect);
                        if d < dmin {
                            dmin = d;
                            nearest_word = Some(word.clone());
                        }
                    }
                }

                let selection = self.selection.as_mut().unwrap();
                let mut drawn: Vec<Rectangle> = Vec::new();

                if let Some(word) = nearest_word {
                    let old_start = selection.start;
                    let old_end = selection.end;
                    let (start, end) = (word.pos.min(selection.anchor), word.pos.max(selection.anchor));

                    if start == old_start && end == old_end {
                        return true;
                    }

                    let (start_low, start_high) = (old_start.min(start), old_start.max(start));
                    let (end_low, end_high) = (old_end.min(end), old_end.max(end));

                    if start_low != start_high {
                        if let Some(mut i) = rects.iter().position(|(_, loc)| *loc == start_low) {
                            let mut rect = rects[i].0;
                            while rects[i].1 < start_high {
                                let next_rect = rects[i+1].0;
                                if rect.max.y.min(next_rect.max.y) - rect.min.y.max(next_rect.min.y) >
                                   rect.height().min(next_rect.height()) as i32 / 2 {
                                    if rects[i+1].1 == start_high {
                                        if rect.min.x < next_rect.min.x {
                                            rect.max.x = next_rect.min.x;
                                        } else {
                                            rect.min.x = next_rect.max.x;
                                        }
                                        rect.min.y = rect.min.y.min(next_rect.min.y);
                                        rect.max.y = rect.max.y.max(next_rect.max.y);
                                    } else {
                                        rect.absorb(&next_rect);
                                    }
                                } else {
                                    drawn.push(rect);
                                    rect = next_rect;
                                }
                                i += 1;
                            }
                            drawn.push(rect);
                        }
                    }

                    if end_low != end_high {
                        if let Some(mut i) = rects.iter().rposition(|(_, loc)| *loc == end_high) {
                            let mut rect = rects[i].0;
                            while rects[i].1 > end_low {
                                let prev_rect = rects[i-1].0;
                                if rect.max.y.min(prev_rect.max.y) - rect.min.y.max(prev_rect.min.y) >
                                   rect.height().min(prev_rect.height()) as i32 / 2 {
                                    if rects[i-1].1 == end_low {
                                        if rect.min.x > prev_rect.min.x {
                                            rect.min.x = prev_rect.max.x;
                                        } else {
                                            rect.max.x = prev_rect.min.x;
                                        }
                                        rect.min.y = rect.min.y.min(prev_rect.min.y);
                                        rect.max.y = rect.max.y.max(prev_rect.max.y);
                                    } else {
                                        rect.absorb(&prev_rect);
                                    }
                                } else {
                                    drawn.push(rect);
                                    rect = prev_rect;
                                }
                                i -= 1;
                            }
                            drawn.push(rect);
                        }
                    }

                    selection.start = start;
                    selection.end = end;
                    // In A2 while the finger moves: a gray update for each word took 250 ms and
                    // more, waited for before the next, and the selection fell behind the finger.
                    // The lines it went over are cleaned once it lifts (`drawn_fast`).
                    for rect in drawn {
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Fast));
                        selection.drawn_fast.get_or_insert(rect).absorb(&rect);
                    }
                    // The bar comes back when the finger lifts.
                    self.drop_selection_bar(rq);
                }
                true
            },
            Event::Device(DeviceEvent::Finger { status: FingerStatus::Up, position, id, .. }) if self.state == State::Selection(id) => {
                self.state = State::Idle;
                if let Some(sel) = self.selection.as_mut() {
                    // A finger that took an end: what its lifting leaves (a swipe, a tap) does
                    // nothing more; a tap that moved nothing is still a tap.
                    if let Some(before) = self.grab.take() {
                        self.swallow = Some(before != [sel.start, sel.end]);
                    }
                }
                if let Some(rect) = self.selection.as_mut().and_then(|sel| sel.drawn_fast.take()) {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Full));
                }
                eprintln!("Selection: finger {} up at {}.", id, position);
                // What the selection can be used for, in a bar (the dictionary is Look Up's).
                self.toggle_selection_bar(Some(true), hub, rq, context);
                true
            },
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if self.focus.is_some() {
                    return true;
                }
                // Titos: the finger that just dragged an end of the selection.
                if self.swallow.take() == Some(true) {
                    return true;
                }

                // Titos: with a selection, a tap on a word does what `selection::tap` says: on
                // its first word (its start) drops it, after its end stretches it, before its
                // start turns it on that start, inside shrinks it, on its end keeps it. A tap
                // on a line's blank (after a short line, an indent) is on that line's last or
                // first word; anywhere else off the words (margins, between paragraphs) it
                // drops the selection. Anywhere on the page, the sides too: they turn no page
                // while there's a selection (a swipe does, keeping it), and links aren't
                // followed then.
                if let Some(sel) = self.selection.as_ref() {
                    let tap_jitter = (scale_by_dpi(TAP_WORD_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;
                    let old = [sel.start, sel.end];
                    let pos = self.word_at(center, tap_jitter).map(|(w, _)| w.pos)
                                  .or_else(|| self.line_word_at(center));
                    let Some(pos) = pos else {
                        eprintln!("Selection: tapped at {}, off the words: dropped.", center);
                        self.clear_selection(rq);
                        return true;
                    };
                    let [start, end] = old;
                    let new = match selection::tap(old, pos) {
                        selection::Tap::Drop => {
                            eprintln!("Selection: tapped its first word at {}: dropped.", center);
                            self.clear_selection(rq);
                            return true;
                        },
                        selection::Tap::Keep => {
                            eprintln!("Selection: tapped its last word at {}: kept.", center);
                            return true;
                        },
                        selection::Tap::Set(new) => new,
                    };
                    eprintln!("Selection: tapped at {}, {:?}..{:?} → {:?}..{:?}.", center, start, end, new[0], new[1]);
                    // What it was is drawn again too (a shrunk selection leaves the page there).
                    let old_rect = self.selection_rect();
                    if let Some(sel) = self.selection.as_mut() {
                        sel.start = new[0];
                        sel.end = new[1];
                        sel.anchor = new[0];
                    }
                    let rect = match (old_rect, self.text_rect(new)) {
                        (Some(mut a), Some(b)) => { a.absorb(&b); Some(a) },
                        (a, b) => a.or(b),
                    };
                    if let Some(rect) = rect {
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                    }
                    // Look Up comes and goes with a single word; the bar may move.
                    self.drop_selection_bar(rq);
                    self.toggle_selection_bar(Some(true), hub, rq, context);
                    return true;
                }

                // Titos: a second tap on the word of a tap that waits (`pending_tap`) selects its
                // sentence, on its picture shows the picture on the whole screen; a tap elsewhere
                // lets the first one do what it does now (show or hide the bars).
                if let Some((first_pt, target, ..)) = self.pending_tap.take() {
                    let tap_jitter = (scale_by_dpi(TAP_WORD_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;
                    let near = (center - first_pt).length() < scale_by_dpi(TAP_WORD_JITTER, CURRENT_DEVICE.dpi);
                    match target {
                        TapTarget::Word(pos) if near || self.word_at(center, tap_jitter).is_some_and(|(w, _)| w.pos == pos) => {
                            self.select_sentence(pos, center, hub, rq, context);
                            return true;
                        },
                        TapTarget::Picture(page, index) if near || self.picture_at(center) == Some((page, index)) => {
                            eprintln!("Picture: double tap at {}.", center);
                            if self.open_picture(page, index, hub, rq, context) {
                                return true;
                            }
                        },
                        _ => (),
                    }
                    self.toggle_bars(None, hub, rq, context);
                }

                // "← p. N": back to where the last jump started.
                if self.back_chip.is_some() && self.back_chip_rect().includes(center) {
                    self.go_to_last_page(hub, rq, context);
                    return true;
                }

                // Titos: a web page has links everywhere: there, links are only followed in the
                // middle of the page, so that its sides always turn pages and a band at its top
                // and bottom always shows or hides the bars.
                let (width, height) = (self.rect.width() as i32, self.rect.height() as i32);
                let (x, y) = (center.x - self.rect.min.x, center.y - self.rect.min.y);
                let in_band = 8 * y < height || 8 * y >= 7 * height;
                let links_here = self.web.is_none() || (5 * x >= width && 5 * x < 4 * width && !in_band);

                let mut nearest_link = None;
                let mut dmin = u32::MAX;
                let dmax = (scale_by_dpi(RECT_DIST_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;

                for chunk in self.chunks.iter().filter(|_| links_here) {
                    let links = self.doc.lock().ok()
                                    .map(|mut doc| doc.page_links(chunk.location))
                                    .unwrap_or_default();
                    for link in links {
                        let rect = (link.rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
                        let d = center.rdist2(&rect);
                        if d < dmax && d < dmin {
                            dmin = d;
                            nearest_link = Some((link.clone(), chunk.location, rect));
                        }
                    }
                }

                if let Some((link, page, link_rect)) = nearest_link.take() {
                    let mut doc = self.doc.lock().unwrap();
                    if let Some(location) = doc.follow_link(page, &link.uri) {
                        // A footnote or an endnote: its text over the page, the jump on demand.
                        let note = doc.note(page, &link.uri);
                        drop(doc);
                        match note {
                            Some(text) => self.open_footnote(link_rect, &link, page, text, location, rq, context),
                            None => { hub.send(Event::GoTo(location)).ok(); },
                        }
                    } else {
                        // Titos: a link of a web page or a feed article opens its page in a new reader.
                        // A `#fragment` the page lacks isn't another page.
                        let web_link = self.web_url().filter(|_| !link.uri.starts_with('#'))
                                           .and_then(|base| crate::web::resolve(&base, &link.uri));
                        if let Some(url) = web_link {
                            hub.send(Event::OpenUrl(url, WebMode::FullPage)).ok();
                        } else if link.uri.starts_with("https:") || link.uri.starts_with("http:") {
                            if let Some(path) = context.settings.external_urls_queue.as_ref() {
                                if let Ok(mut file) = OpenOptions::new().create(true)
                                                                        .append(true)
                                                                        .open(path) {
                                    if let Err(e) = writeln!(file, "{}", link.uri) {
                                        eprintln!("Couldn't write to {}: {:#}.", path.display(), e);
                                    } else {
                                        let message = format!("Queued {}.", link.uri);
                                        let notif = Notification::new(message, hub, rq, context);
                                        self.children.push(Box::new(notif) as Box<dyn View>);
                                    }
                                }
                            }
                        } else {
                            eprintln!("Can't resolve URI: {}.", link.uri);
                        }
                    }
                    return true;
                }

                let tap_zones = context.settings.reader.tap_zones;
                let columns = tap_zones == TapZones::Columns;

                // Columns: a picture, in the middle column (its sides still turn pages): two
                // taps show it on the whole screen; one shows or hides the bars, once no second
                // tap came. (Like a Kindle, a tap turns the page at once: a hold shows it.)
                if columns && 5 * x >= width && 5 * x < 4 * width {
                    if let Some((page, index)) = self.picture_at(center) {
                        self.wait_for_second_tap(center, TapTarget::Picture(page, index), hub);
                        return true;
                    }
                }

                // Columns: a tap on a word, in the middle column, selects nothing (a hold does):
                // it shows or hides the bars, as a tap off the text does, but only once no
                // second tap came (`DOUBLE_TAP_DELAY`): two taps on a word select its sentence.
                let tap_jitter = (scale_by_dpi(TAP_WORD_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;
                let words_here = self.web.is_none() || !in_band;
                if columns && words_here && 5 * x >= width && 5 * x < 4 * width {
                    if let Some((word, _)) = self.word_at(center, tap_jitter) {
                        self.wait_for_second_tap(center, TapTarget::Word(word.pos), hub);
                        return true;
                    }
                }

                // Like a Kindle: with the bars up, a tap on the page puts them away, and turns
                // no page (the reader looks at the page they covered).
                if !columns && locate::<TopBar>(self).is_some() {
                    self.toggle_bars(Some(false), hub, rq, context);
                    return true;
                }

                // Where the tap landed (`TapZones`): like a Kindle, the left quarter goes back,
                // the rest of the page forward, a band along the top and the bottom shows the
                // bars; in columns, 1/5 back, 3/5 the bars, 1/5 forward. A web page's top and
                // bottom bands always show the bars.
                let zone = if self.web.is_some() && in_band && 5 * x >= width && 5 * x < 4 * width {
                    TapZone::Bars
                } else {
                    tap_zones.zone(x, y, width, height)
                };
                match zone {
                    TapZone::Previous => {
                        // Titos: turning the page hides the bars.
                        self.toggle_bars(Some(false), hub, rq, context);
                        if self.search.is_none() {
                            self.go_to_neighbor(CycleDir::Previous, hub, rq, context);
                        } else {
                            self.go_to_results_neighbor(CycleDir::Previous, hub, rq, context);
                        }
                    },
                    TapZone::Next => {
                        self.toggle_bars(Some(false), hub, rq, context);
                        if self.search.is_none() {
                            self.go_to_neighbor(CycleDir::Next, hub, rq, context);
                        } else {
                            self.go_to_results_neighbor(CycleDir::Next, hub, rq, context);
                        }
                    },
                    TapZone::Bars => self.toggle_bars(None, hub, rq, context),
                }

                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, id)) if self.rect.includes(center) => {
                if self.focus.is_some() {
                    return true;
                }
                self.pending_tap = None;

                let dmax = (scale_by_dpi(RECT_DIST_JITTER, CURRENT_DEVICE.dpi) as i32).pow(2) as u32;

                // Titos: a finger that took an end of the selection (`handle_at`) and stays
                // still keeps dragging it.
                if self.state == State::Selection(id) && self.grab.is_some() {
                    return true;
                }
                // Titos: with a selection, a hold anywhere drops it and starts a new one there.
                if self.selection.is_some() {
                    eprintln!("Selection: held at {}: dropped, started again.", center);
                    self.clear_selection(rq);
                }

                // A hold on a picture shows it on the whole screen.
                if let Some((page, index)) = self.picture_at(center) {
                    if self.open_picture(page, index, hub, rq, context) {
                        return true;
                    }
                }

                if let Some((word, rect)) = self.word_at(center, dmax) {
                    eprintln!("Selection: held at {}, word {}.", center, rect);
                    self.select_word(&word, rect, center, rq, context);
                    if self.selection.is_some() {
                        self.state = State::Selection(id);
                    }
                }

                true
            },
            Event::TapTimeout(count) => {
                // Not once the page was turned, or a hold selected a word meanwhile.
                if let Some((.., c, page)) = self.pending_tap.filter(|(.., c, _)| *c == count) {
                    self.pending_tap = None;
                    if c == count && page == self.current_page && self.selection.is_none() {
                        self.toggle_bars(None, hub, rq, context);
                    }
                }
                true
            },
            Event::Update(mode) => {
                self.update(Some(mode), hub, rq, context);
                true
            },
            Event::Select(EntryId::ToggleBilingual) => {
                self.toggle_bilingual(hub, rq, context);
                true
            },
            Event::Translated(generation, location, ref result) => {
                let active = self.bilingual_active();
                if let Some(bl) = self.bilingual.as_mut().filter(|bl| bl.generation == generation) {
                    bl.answered(location, result.clone(), Instant::now(), crate::translate::settings_stamp());
                    if active && location == self.current_page {
                        let mid = self.rect.min.x + self.rect.width() as i32 / 2;
                        let column = rect![mid + 1, self.rect.min.y, self.rect.max.x, self.rect.max.y];
                        rq.add(RenderData::new(self.id, column, UpdateMode::Partial));
                    }
                }
                true
            },
            // Laid out the same still, and the page shown still the one before it.
            Event::NextPage(epoch, location, next) => {
                if epoch == self.epoch && location == self.current_page {
                    self.request_translations(&[next], hub, context);
                }
                true
            },
            Event::StorePixmap(epoch, location, ref pixmap) => {
                let pixmap = pixmap.lock().unwrap().take();
                // Titos: rendered in another layout (font, rotation…) or for another book.
                if epoch != self.epoch {
                    return true;
                }
                if pixmap.is_some() && !self.cache.contains_key(&location) {
                    self.store_pixmap(location, pixmap, (0.0, 0.0));
                }
                true
            },
            Event::Submit(ViewId::GoToPageInput, ref text) => {
                let re = Regex::new(r#"^([-+'])?(.+)$"#).unwrap();
                if let Some(caps) = re.captures(text) {
                    let prefix = caps.get(1).map(|m| m.as_str());
                    if prefix == Some("'") {
                        if let Some(location) = self.find_page_by_name(&caps[2]) {
                            self.go_to_page(location, true, hub, rq, context);
                        }
                    } else {
                        if text == "_" {
                            let location = (context.rng.next_u64() % self.pages_count as u64) as usize;
                            self.go_to_page(location, true, hub, rq, context);
                        } else if text == "(" {
                            self.go_to_page(0, true, hub, rq, context);
                        } else if text == ")" {
                            self.go_to_page(self.pages_count.saturating_sub(1), true, hub, rq, context);
                        } else if let Some(percent) = text.strip_suffix('%') {
                            if let Ok(number) = percent.parse::<f64>() {
                                let location = (number.max(0.0).min(100.0) / 100.0 * self.pages_count as f64).round() as usize;
                                // Titos: 100% is the last page, the end itself isn't one.
                                let location = location.min(self.pages_count.saturating_sub(1));
                                self.go_to_page(location, true, hub, rq, context);
                            }
                        } else if let Ok(number) = caps[2].parse::<f64>() {
                            let location = {
                                let bpp = self.doc.lock().unwrap().bytes_per_page();
                                match prefix {
                                    Some("-") => self.current_page.saturating_sub((number * bpp).max(0.0).round() as usize),
                                    Some("+") => self.current_page + (number * bpp).max(0.0).round() as usize,
                                    // Page n starts after n - 1 pages.
                                    _ => ((number - 1.0) * bpp).max(0.0).round() as usize,
                                }
                            };
                            // The page that starts there or after: the one holding that
                            // position starts before it, and is numbered n - 1.
                            let location = if prefix.is_none() {
                                let mut doc = self.doc.lock().unwrap();
                                match doc.page_at(location) {
                                    Some(p) if p < location => doc.next_page(p).unwrap_or(location),
                                    _ => location,
                                }
                            } else {
                                location
                            };
                            self.go_to_page(location, true, hub, rq, context);
                        }
                    }
                }
                true
            },
            Event::Submit(ViewId::GoToResultsPageInput, ref text) => {
                if let Ok(index) = text.parse::<usize>() {
                    self.go_to_results_page(index.saturating_sub(1), hub, rq, context);
                }
                true
            },
            Event::Submit(ViewId::NamePageInput, ref text) => {
                if !text.is_empty() {
                    if let Some(ref mut r) = self.info.reader {
                        r.page_names.insert(self.current_page, text.to_string());
                    }
                    // Entries of the table of contents can point to page names.
                    self.resolved_toc = TocSlot::default();
                }
                self.toggle_keyboard(false, None, hub, rq, context);
                true
            },
            Event::Submit(ViewId::EditNoteInput, ref note) => {
                if let Some((sel, text)) = self.take_selection() {
                    let text = text.unwrap_or_default();
                    if let Some(r) = self.info.reader.as_mut() {
                        r.annotations.push(Annotation {
                            selection: sel,
                            note: note.to_string(),
                            text,
                            modified: Local::now().naive_local(),
                        });
                        self.marks_changed = true;
                    }
                    if let Some(rect) = self.text_rect(sel) {
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                    }
                } else {
                    if let Some(sel) = self.target_annotation.take() {
                        if let Some(annot) = self.find_annotation_mut(sel) {
                            annot.note = note.to_string();
                            annot.modified = Local::now().naive_local();
                            self.marks_changed = true;
                        }
                        if let Some(rect) = self.text_rect(sel) {
                            rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                        }
                    }
                }

                self.update_annotations();
                self.toggle_keyboard(false, None, hub, rq, context);
                true
            },
            Event::Submit(ViewId::ReaderSearchInput, ref text) => {
                match make_query(text) {
                    Some(query) => {
                        self.search(text, query, hub, rq);
                        self.toggle_keyboard(false, None, hub, rq, context);
                        self.toggle_results_bar(true, rq, context);
                    },
                    None => {
                        let notif = Notification::new("Invalid search query.".to_string(),
                                                      hub, rq, context);
                        self.children.push(Box::new(notif) as Box<dyn View>);
                    },
                }
                true
            },
            Event::Page(dir) => {
                self.go_to_neighbor(dir, hub, rq, context);
                true
            },
            Event::GoTo(location) | Event::Select(EntryId::GoTo(location)) => {
                self.go_to_page(location, true, hub, rq, context);
                true
            },
            Event::GoToTarget(ref target) => {
                let offset_opt = {
                    let mut doc = self.doc.lock().unwrap();
                    doc.resolve(target)
                };
                if let Some(offset) = offset_opt {
                    self.go_to_page(offset, true, hub, rq, context);
                }
                true
            },
            Event::Chapter(dir) => {
                self.go_to_chapter(dir, hub, rq, context);
                true
            },
            Event::ResultsPage(dir) => {
                self.go_to_results_neighbor(dir, hub, rq, context);
                true
            },
            Event::Reading(action) => {
                self.reading_action(action, hub, rq, context);
                true
            },
            Event::Toggle(ViewId::TopBottomBars) => {
                self.toggle_bars(None, hub, rq, context);
                true
            },
            Event::Toggle(ViewId::GoToPage) => {
                self.toggle_go_to_page(None, ViewId::GoToPage, hub, rq, context);
                true
            },
            Event::Toggle(ViewId::GoToResultsPage) => {
                self.toggle_go_to_page(None, ViewId::GoToResultsPage, hub, rq, context);
                true
            },
            Event::Slider(SliderId::FontSize, font_size, FingerStatus::Up) => {
                self.set_font_size(font_size, hub, rq, context);
                true
            },
            Event::Slider(SliderId::ContrastExponent, exponent, FingerStatus::Up) => {
                self.set_contrast_exponent(exponent, hub, rq, context);
                true
            },
            Event::Slider(SliderId::ContrastGray, gray, FingerStatus::Up) => {
                self.set_contrast_gray(gray, hub, rq, context);
                true
            },
            Event::Select(EntryId::GoToPage) => {
                self.toggle_go_to_page(Some(true), ViewId::GoToPage, hub, rq, context);
                true
            },
            // The touch lock went on (the app's main loop): the toolbars couldn't be closed any more.
            Event::SetTouchLock(true) => {
                self.toggle_bars(Some(false), hub, rq, context);
                // A selection couldn't be extended or dismissed any more.
                if self.selection.take().is_some() {
                    self.drop_selection_bar(rq);
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
                if matches!(self.state, State::Selection(..)) {
                    self.state = State::Idle;
                }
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
            Event::ToggleNear(ViewId::SearchMenu, rect) => {
                self.toggle_search_menu(rect, None, rq, context);
                true
            },
            Event::ToggleNear(ViewId::PageMenu, rect) => {
                self.toggle_page_menu(rect, None, rq, context);
                true
            },
            Event::Close(ViewId::MainMenu) => {
                toggle_main_menu(self, Rectangle::default(), Some(false), rq, context);
                true
            },
            Event::Close(ViewId::SearchBar) => {
                self.toggle_results_bar(false, rq, context);
                self.toggle_search_bar(false, hub, rq, context);
                if let Some(ref mut s) = self.search {
                    s.running.store(false, AtomicOrdering::Relaxed);
                    self.render_results(rq);
                    self.search = None;
                }
                true
            },
            Event::Close(ViewId::GoToPage) => {
                self.toggle_go_to_page(Some(false), ViewId::GoToPage, hub, rq, context);
                true
            },
            Event::Close(ViewId::GoToResultsPage) => {
                self.toggle_go_to_page(Some(false), ViewId::GoToResultsPage, hub, rq, context);
                true
            },
            Event::Close(ViewId::SelectionMenu) => {
                if self.state == State::Idle && self.target_annotation.is_none() {
                    if let Some(rect) = self.selection_rect() {
                        self.selection = None;
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
                    }
                }
                false
            },
            Event::Close(ViewId::EditNote) => {
                self.toggle_edit_note(None, Some(false), hub, rq, context);
                if let Some(rect) = self.selection_rect() {
                    self.selection = None;
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
                }
                self.target_annotation = None;
                false
            },
            Event::Close(ViewId::NamePage) => {
                self.toggle_keyboard(false, None, hub, rq, context);
                false
            },
            Event::Show(ViewId::TableOfContents) => {
                if locate::<ContentsDrawer>(self).is_none() {
                    self.toggle_contents(Some(ContentsTab::Chapters), hub, rq, context);
                }
                true
            },
            Event::Show(ViewId::SearchBar) => {
                self.toggle_search_bar(true, hub, rq, context);
                true
            },
            Event::SearchResult(id, location, ref rects) => {
                // Not an earlier search's, nor more than the search keeps.
                let Some(s) = self.search.as_mut().filter(|s| s.id == id && s.results_count < MAX_SEARCH_RESULTS) else {
                    return true;
                };

                let pages_count = s.highlights.len();
                s.highlights.entry(location).or_insert_with(Vec::new).push(rects.clone());
                s.results_count += 1;
                let results_count = s.results_count;
                if results_count > 1 && location <= self.current_page && s.highlights.len() > pages_count {
                    s.current_page += 1;
                }
                if results_count >= MAX_SEARCH_RESULTS {
                    s.capped = true;
                    s.running.store(false, AtomicOrdering::Relaxed);
                }

                self.update_results_bar(rq);

                if results_count == 1 {
                    self.toggle_results_bar(false, rq, context);
                    self.toggle_search_bar(false, hub, rq, context);
                    self.go_to_page(location, true, hub, rq, context);
                    let notif = Notification::new("The page buttons now go from match to match: tap the top, then close the search, to turn pages again.".to_string(),
                                                  hub, rq, context);
                    self.children.push(Box::new(notif) as Box<dyn View>);
                } else if location == self.current_page {
                    // Titos: the match's box alone: the whole page was laid out for it and
                    // drawn again, once per match on it.
                    for chunk in self.chunks.iter().filter(|c| c.location == location) {
                        if let Some(rect) = match_rect(chunk, rects) {
                            rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                        }
                    }
                }

                true
            },
            Event::EndOfSearch(id) => {
                if self.search.as_ref().is_some_and(|s| s.id != id) {
                    return true;
                }
                let results_count = self.search.as_ref().map(|s| s.results_count)
                                        .unwrap_or(usize::MAX);
                if results_count == 0 {
                    let notif = Notification::new("No search results.".to_string(),
                                                  hub, rq, context);
                    self.children.push(Box::new(notif) as Box<dyn View>);
                    self.toggle_search_bar(true, hub, rq, context);
                    hub.send(Event::Focus(Some(ViewId::ReaderSearchInput))).ok();
                }
                true
            },
            Event::Select(EntryId::SetRefreshRate(n)) => {
                context.settings.reader.refresh_rate.global.regular = n;
                true
            },
            Event::Select(EntryId::LookUpSelection) => {
                self.look_up_selection(rq, context);
                true
            },
            Event::Select(EntryId::ExplainSelection) => {
                self.explain_selection(hub, rq, context);
                true
            },
            Event::Close(ViewId::Explain) => {
                if let Some(index) = locate_by_id(self, ViewId::Explain) {
                    eprintln!("Explain: popup removed.");
                    rq.add(RenderData::expose(*self.child(index).rect(), UpdateMode::Gui));
                    self.children.remove(index);
                }
                // The word the dictionary popup was for.
                // Its bar too: it came back over the popup when a finger lifted on it.
                if self.state == State::Idle && self.selection.is_some() {
                    self.clear_selection(rq);
                }
                true
            },
            Event::Select(EntryId::AnnotateSelection) => {
                self.toggle_edit_note(None, Some(true), hub, rq, context);
                true
            },
            // "To Notes" in the selection bar.
            Event::Select(EntryId::SendSelectionToNotes) => {
                self.send_selection_to_notes(hub, rq, context);
                true
            },
            // "Copy" in the selection bar: Notes' clipboard, for its Paste.
            Event::Select(EntryId::CopySelection) => {
                if let Some(text) = self.selected_text() {
                    let message = match crate::crossapp::copy_for_notes(&text) {
                        Ok(()) => "Copied: paste it in Notes.".to_string(),
                        Err(e) => {
                            eprintln!("Notes: can't copy the selection: {:#}.", e);
                            "Couldn't copy.".to_string()
                        },
                    };
                    let notif = Notification::new(message, hub, rq, context);
                    self.children.push(Box::new(notif) as Box<dyn View>);
                }
                if let Some(rect) = self.selection_rect() {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
                }
                self.selection = None;
                true
            },
            Event::Select(EntryId::HighlightSelection) => {
                if let Some((sel, text)) = self.take_selection() {
                    let text = text.unwrap_or_default();
                    if let Some(r) = self.info.reader.as_mut() {
                        r.annotations.push(Annotation {
                            selection: sel,
                            note: String::new(),
                            text,
                            modified: Local::now().naive_local(),
                        });
                        self.marks_changed = true;
                    }
                    if let Some(rect) = self.text_rect(sel) {
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                    }
                    self.update_annotations();
                }

                true
            },
            Event::Select(EntryId::SearchForSelection) => {
                if let Some(text) = self.selected_text() {
                    let text = text.trim_matches(|c: char| !c.is_alphanumeric());
                    match make_query(text) {
                        Some(query) => {
                            self.search(text, query, hub, rq);
                            // Its bars, as for a search typed in: what it looks for, how many
                            // found, and how to close it. Without them the page buttons went
                            // from match to match with nothing on the screen to say so.
                            self.toggle_bars(Some(true), hub, rq, context);
                        },
                        None => {
                            let notif = Notification::new("Invalid search query.".to_string(),
                                                          hub, rq, context);
                            self.children.push(Box::new(notif) as Box<dyn View>);
                        },
                    }
                }
                self.clear_selection(rq);
                true
            },
            Event::Select(EntryId::GoToSelectedPageName) => {
                if let Some(loc) = self.selected_text().and_then(|text| {
                    let end = text.find(|c: char| !c.is_ascii_digit() &&
                                                  Digit::from_char(c).is_err() &&
                                                  !c.is_ascii_uppercase())
                                  .unwrap_or_else(|| text.len());
                    self.find_page_by_name(&text[..end])
                }) {
                    self.go_to_page(loc, true, hub, rq, context);
                }
                if let Some(rect) = self.selection_rect() {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Partial));
                }
                self.selection = None;
                true
            },
            Event::Select(EntryId::EditAnnotationNote(sel)) => {
                let text = self.find_annotation_ref(sel).map(|annot| annot.note.clone());
                self.toggle_edit_note(text, Some(true), hub, rq, context);
                self.target_annotation = Some(sel);
                true
            },
            Event::Select(EntryId::RemoveAnnotationNote(sel)) => {
                if let Some(annot) = self.find_annotation_mut(sel) {
                    annot.note.clear();
                    annot.modified = Local::now().naive_local();
                    self.marks_changed = true;
                    self.update_annotations();
                }
                if let Some(rect) = self.text_rect(sel) {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                }
                true
            },
            Event::Select(EntryId::RemoveAnnotation(sel)) => {
                if let Some(annotations) = self.info.reader.as_mut().map(|r| &mut r.annotations) {
                    annotations.retain(|annot| annot.selection[0] != sel[0] || annot.selection[1] != sel[1]); 
                    self.marks_changed = true;
                    self.update_annotations();
                }
                if let Some(rect) = self.text_rect(sel) {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                }
                true
            },
            Event::Select(EntryId::WebMode(mode)) => {
                if let Some(url) = self.web_url() {
                    hub.send(Event::OpenUrl(url, mode)).ok();
                }
                true
            },
            Event::Select(EntryId::Save) => {
                let name = format!("{}-{}.{}", self.info.title.to_lowercase().replace(' ', "_"),
                                   Local::now().format("%Y%m%d_%H%M%S"),
                                   self.info.file.kind);
                let doc = self.doc.lock().unwrap();
                let msg = match doc.save(Path::new(&name)) {
                    Err(e) => format!("{}", e),
                    Ok(()) => format!("Saved {}.", name),
                };
                let notif = Notification::new(msg, hub, rq, context);
                self.children.push(Box::new(notif) as Box<dyn View>);
                true
            },
            Event::Select(EntryId::SearchDirection(dir)) => {
                self.search_direction = dir;
                true
            },
            Event::Select(EntryId::SetFontFamily(ref font_family)) => {
                self.set_font_family(font_family, hub, rq, context);
                true
            },
            Event::Select(EntryId::DownloadFont(ref id)) => {
                font_extras::download(id, hub, context);
                true
            },
            Event::Select(EntryId::SetTextAlign(text_align)) => {
                self.set_text_align(text_align, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetFontSize(v)) => {
                let font_size = self.info.reader.as_ref()
                                    .and_then(|r| r.font_size)
                                    .unwrap_or(context.settings.reader.font_size);
                let font_size = font_size - 1.0 + v as f32 / 10.0;
                self.set_font_size(font_size, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetMarginWidth(width)) => {
                self.set_margin_width(width, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetLineHeight(v)) => {
                let line_height = 1.0 + v as f32 / 10.0;
                self.set_line_height(line_height, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetContrastExponent(v)) => {
                let exponent = 1.0 + v as f32 / 2.0;
                self.set_contrast_exponent(exponent, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetContrastGray(v)) => {
                let gray = ((1 << 8) - (1 << (8 - v))) as f32;
                self.set_contrast_gray(gray, hub, rq, context);
                true
            },
            Event::Select(EntryId::SetPageName) => {
                self.toggle_name_page(None, hub, rq, context);
                true
            },
            Event::Select(EntryId::RemovePageName) => {
                if let Some(ref mut r) = self.info.reader {
                    r.page_names.remove(&self.current_page);
                }
                self.resolved_toc = TocSlot::default();
                true
            },
            Event::Select(EntryId::ToggleInverted) => {
                self.update_noninverted_regions(!context.fb.inverted());
                false
            },
            Event::Reseed => {
                self.reseed(rq, context);
                true
            },
            Event::ToggleFrontlight => true,
            Event::Device(DeviceEvent::Button { code: ButtonCode::Home, status: ButtonStatus::Pressed, .. }) => {
                self.quit(context);
                hub.send(Event::Back).ok();
                true
            },
            Event::Select(EntryId::Quit) |
            Event::Select(EntryId::Reboot) |
            Event::Back |
            Event::Suspend => {
                self.quit(context);
                false
            },
            Event::HideKeyboard => {
                self.toggle_keyboard(false, None, hub, rq, context);
                true
            },
            Event::Focus(v) => {
                if self.focus != v {
                    if let Some(ViewId::ReaderSearchInput) = v {
                        self.toggle_results_bar(false, rq, context);
                        if let Some(ref mut s) = self.search {
                            s.running.store(false, AtomicOrdering::Relaxed);
                        }
                        self.render_results(rq);
                        self.search = None;
                    }
                    self.focus = v;
                    if v.is_some() {
                        self.toggle_keyboard(true, v, hub, rq, context);
                    }
                }
                true
            },
            _ => false,
        }
    }
}

impl View for Reader {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        if let Event::Reading(ReadingAction::SavePosition) = *evt {
            self.save_position_when_quiet(hub, context);
            return true;
        }
        let handled = self.handle_event_inner(evt, hub, bus, rq, context);
        if self.marks_changed {
            self.save_marks(context);
        } else {
            self.position_seen(hub);
        }
        handled
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&rect, WHITE);

        for chunk in &self.chunks {
            let Resource { ref pixmap, scale, .. } = self.cache[&chunk.location];
            let chunk_rect = chunk.frame - chunk.frame.min + chunk.position;

            if let Some(region_rect) = rect.intersection(&chunk_rect) {
                let chunk_frame = region_rect - chunk.position + chunk.frame.min;
                let chunk_position = region_rect.min;
                if let Some(ref lut) = self.tone {
                    fb.draw_framed_pixmap_lut(pixmap, &chunk_frame, chunk_position, lut);
                } else {
                    fb.draw_framed_pixmap_contrast(pixmap, &chunk_frame, chunk_position, self.contrast.exponent, self.contrast.gray);
                }

                if let Some(rects) = self.noninverted_regions.get(&chunk.location) {
                    for r in rects {
                        let rect = (*r * scale).to_rect() - chunk.frame.min + chunk.position;
                        if let Some(ref image_rect) = rect.intersection(&region_rect) {
                            fb.invert_region(image_rect);
                        }
                    }
                }

                if let Some(groups) = self.search.as_ref().and_then(|s| s.highlights.get(&chunk.location)) {
                    for rects in groups {
                        let mut last_rect: Option<Rectangle> = None;
                        for r in rects {
                            let rect = (*r * scale).to_rect() - chunk.frame.min + chunk.position;
                            if let Some(ref search_rect) = rect.intersection(&region_rect) {
                                fb.invert_region(search_rect);
                            }
                            if let Some(last) = last_rect {
                                if rect.max.y.min(last.max.y) - rect.min.y.max(last.min.y) > rect.height().min(last.height()) as i32 / 2 &&
                                   (last.max.x < rect.min.x || rect.max.x < last.min.x) {
                                    let space = if last.max.x < rect.min.x {
                                        rect![last.max.x, (last.min.y + rect.min.y) / 2,
                                              rect.min.x, (last.max.y + rect.max.y) / 2]
                                    } else {
                                        rect![rect.max.x, (last.min.y + rect.min.y) / 2,
                                              last.min.x, (last.max.y + rect.max.y) / 2]
                                    };
                                    if let Some(ref res_rect) = space.intersection(&region_rect) {
                                        fb.invert_region(res_rect);
                                    }
                                }
                            }
                            last_rect = Some(rect);
                        }
                    }
                }

                // Titos: the words looked up in the book, underlined with gray dots.
                if !self.vocabulary.is_empty() {
                    if let (Some(text), Some(keys)) = (self.text.get(&chunk.location), self.text_keys.get(&chunk.location)) {
                        let (dot, gap) = (px(4.0), px(5.0));
                        for (word, _) in text.iter().zip(keys).filter(|(_, key)| self.vocabulary.contains(*key)) {
                            let rect = (word.rect * scale).to_rect() - chunk.frame.min + chunk.position;
                            let y = rect.max.y + px(2.0);
                            let mut x = rect.min.x;
                            while x + dot <= rect.max.x {
                                if let Some(r) = rect![x, y, x + dot, y + px(3.0)].intersection(&region_rect) {
                                    fb.draw_rectangle(&r, GRAY08);
                                }
                                x += dot + gap;
                            }
                        }
                    }
                }

                if let Some(annotations) = self.annotations.get(&chunk.location) {
                    for annot in annotations {
                        let drift = if annot.note.is_empty() { HIGHLIGHT_DRIFT } else { ANNOTATION_DRIFT };
                        let [start, end] = annot.selection;
                        if let Some(text) = self.text.get(&chunk.location) {
                            let mut last_rect: Option<Rectangle> = None;
                            for word in text.iter().filter(|w| w.pos >= start && w.pos <= end) {
                                let rect = (word.rect * scale).to_rect() - chunk.frame.min + chunk.position;
                                if let Some(ref sel_rect) = rect.intersection(&region_rect) {
                                    fb.shift_region(sel_rect, drift);
                                }
                                if let Some(last) = last_rect {
                                    // Are `rect` and `last` on the same line?
                                    if rect.max.y.min(last.max.y) - rect.min.y.max(last.min.y) > rect.height().min(last.height()) as i32 / 2 &&
                                       (last.max.x < rect.min.x || rect.max.x < last.min.x) {
                                        let space = if last.max.x < rect.min.x {
                                            rect![last.max.x, (last.min.y + rect.min.y) / 2,
                                                  rect.min.x, (last.max.y + rect.max.y) / 2]
                                        } else {
                                            rect![rect.max.x, (last.min.y + rect.min.y) / 2,
                                                  last.min.x, (last.max.y + rect.max.y) / 2]
                                        };
                                        if let Some(ref sel_rect) = space.intersection(&region_rect) {
                                            fb.shift_region(sel_rect, drift);
                                        }
                                    }
                                }
                                last_rect = Some(rect);
                            }
                        }
                    }
                }

                if let Some(sel) = self.selection.as_ref() {
                    if let Some(text) = self.text.get(&chunk.location) {
                        let mut last_rect: Option<Rectangle> = None;
                        for word in text.iter().filter(|w| w.pos >= sel.start && w.pos <= sel.end) {
                            let rect = (word.rect * scale).to_rect() - chunk.frame.min + chunk.position;
                            if let Some(ref sel_rect) = rect.intersection(&region_rect) {
                                fb.invert_region(sel_rect);
                            }
                            if let Some(last) = last_rect {
                                if rect.max.y.min(last.max.y) - rect.min.y.max(last.min.y) > rect.height().min(last.height()) as i32 / 2 &&
                                   (last.max.x < rect.min.x || rect.max.x < last.min.x) {
                                    let space = if last.max.x < rect.min.x {
                                        rect![last.max.x, (last.min.y + rect.min.y) / 2,
                                              rect.min.x, (last.max.y + rect.max.y) / 2]
                                    } else {
                                        rect![rect.max.x, (last.min.y + rect.min.y) / 2,
                                              last.min.x, (last.max.y + rect.max.y) / 2]
                                    };
                                    if let Some(ref sel_rect) = space.intersection(&region_rect) {
                                        fb.invert_region(sel_rect);
                                    }
                                }
                            }
                            last_rect = Some(rect);
                        }
                    }
                }
            }
        }

        // Titos: Bilingual mode, the translation on the right. Drawn apart, then only its part
        // in `rect` copied: the bars and menus may be over it.
        if self.bilingual_active() {
            let mid = self.rect.min.x + self.rect.width() as i32 / 2;
            let area = rect![mid, self.rect.min.y, self.rect.max.x, self.rect.max.y];
            if let Some(clip) = rect.intersection(&area) {
                let bl = self.bilingual.as_ref().unwrap();
                let mut pixmap = Pixmap::new(area.width(), area.height(), CURRENT_DEVICE.color_samples());
                bilingual::render_separator(&mut pixmap, px(1.0), &(self.rect - area.min));
                let column = self.bilingual_rect(bl.margin) - area.min;
                bilingual::render(&mut pixmap, fonts, column, bl.state(self.current_page), bl.points);
                let frame = clip - area.min;
                if let Some(ref lut) = self.tone {
                    fb.draw_framed_pixmap_lut(&pixmap, &frame, clip.min, lut);
                } else {
                    fb.draw_framed_pixmap(&pixmap, &frame, clip.min);
                }
            }
        }

        if !self.bookmarks_here(self.page_end).is_empty() {
            let dpi = CURRENT_DEVICE.dpi;
            let thickness = scale_by_dpi(3.0, dpi) as u16;
            let radius = mm_to_px(0.4, dpi) as i32 + thickness as i32;
            let center = pt!(self.rect.max.x - 5 * radius,
                             self.rect.min.y + 5 * radius);
            fb.draw_rounded_rectangle_with_border(&Rectangle::from_disk(center, radius),
                                                  &CornerSpec::Uniform(radius),
                                                  &BorderSpec { thickness, color: WHITE },
                                                  &BLACK);
        }

        // Drawn with the page, in the same update.
        if self.progress_line {
            let r = self.progress_line_rect();
            if r.overlaps(&rect) {
                let t = Progress { current_page: self.current_page, pages_count: self.pages_count, bytes_per_page: 1 }
                            .fraction(self.current_page);
                let cy = r.center().y;
                fb.draw_rectangle(&rect![r.min.x, cy - px(1.0), r.max.x, cy + px(1.0)], GRAY10);
                let x = r.min.x + ((r.width() as f32) * t).round() as i32;
                fb.draw_rectangle(&rect![r.min.x, r.min.y, x.max(r.min.x + px(8.0)), r.max.y], BLACK);
            }
        }

        if let Some(chip) = self.back_chip.as_ref() {
            let r = self.back_chip_rect();
            if r.overlaps(&rect) {
                kit::rounded(fb, &r, r.height() as i32 / 2, WHITE, Some((px(3.0), BLACK)));
                let cy = r.center().y;
                kit::draw_icon(fb, "arrow-left", px(40.0), pt!(r.min.x + px(44.0), cy), BLACK);
                let style = kit::bold(72);
                let baseline = cy + kit::metrics(fonts, &style).cap_height / 2;
                kit::draw_text(fb, fonts, &style, &chip.label, r.min.x + px(78.0), baseline,
                               Some(r.width() as i32 - px(96.0)), BLACK);
            }
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect)
            .unwrap_or(self.rect)
    }

    fn resize(&mut self, rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        // Drop the menus before the emptiness check: with only menus open (rotating while
        // the selection menu is up), the children are empty afterwards and `children[0]`
        // below would panic.
        self.children.retain(|child| !child.is::<Menu>());
        // The selection's bar: placed again once the page is laid out (it got the whole screen).
        let selection_bar = locate_by_id(self, ViewId::SelectionMenu).is_some();
        self.children.retain(|child| child.view_id() != Some(ViewId::SelectionMenu));

        if !self.children.is_empty() {
            let dpi = CURRENT_DEVICE.dpi;
            let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
            let (small_thickness, big_thickness) = halves(thickness);
            let (small_height, big_height) = (scale_by_dpi(SMALL_BAR_HEIGHT, dpi) as i32,
                                              scale_by_dpi(BIG_BAR_HEIGHT, dpi) as i32);
            let mut floating_layer_start = 0;

            let (top_height, nav_height) = (chrome::top_height(), chrome::nav_height());

            if self.children[0].is::<TopBar>() {
                let top_bar_rect = rect![rect.min.x, rect.min.y,
                                         rect.max.x, top_height - small_thickness];
                self.children[0].resize(top_bar_rect, hub, rq, context);
                let separator_rect = rect![rect.min.x,
                                           top_height - small_thickness,
                                           rect.max.x,
                                           top_height + big_thickness];
                self.children[1].resize(separator_rect, hub, rq, context);
            } else if self.children[0].is::<Filler>() {
                let mut index = 1;
                // Titos: the keyboard may be hidden, the search bar still there: no child after.
                if self.children.get(index).is_some_and(|c| c.is::<SearchBar>()) {
                    let sb_rect = rect![rect.min.x,
                                        rect.max.y - (3 * big_height + 2 * small_height) as i32 + big_thickness,
                                        rect.max.x,
                                        rect.max.y - (3 * big_height + small_height) as i32 - small_thickness];
                    self.children[index].resize(sb_rect, hub, rq, context);
                    self.children[index-1].resize(rect![rect.min.x, sb_rect.min.y - thickness,
                                                        rect.max.x, sb_rect.min.y],
                                                  hub, rq, context);
                    index += 2;
                }
                if self.children.get(index).is_some_and(|c| c.is::<Keyboard>()) {
                    let kb_rect = rect![rect.min.x,
                                        rect.max.y - (small_height + 3 * big_height) as i32 + big_thickness,
                                        rect.max.x,
                                        rect.max.y - small_height - small_thickness];
                    self.children[index].resize(kb_rect, hub, rq, context);
                    self.children[index+1].resize(rect![rect.min.x, kb_rect.max.y,
                                                        rect.max.x, kb_rect.max.y + thickness],
                                                  hub, rq, context);
                    let kb_rect = *self.children[index].rect();
                    self.children[index-1].resize(rect![rect.min.x, kb_rect.min.y - thickness,
                                                        rect.max.x, kb_rect.min.y],
                                                  hub, rq, context);
                    index += 2;
                }
                floating_layer_start = index.min(self.children.len());
            }

            if let Some(mut index) = locate::<BottomBar>(self) {
                floating_layer_start = index + 1;
                let separator_rect = rect![rect.min.x,
                                           rect.max.y - nav_height - small_thickness,
                                           rect.max.x,
                                           rect.max.y - nav_height + big_thickness];
                self.children[index-1].resize(separator_rect, hub, rq, context);
                let bottom_bar_rect = rect![rect.min.x,
                                            rect.max.y - nav_height + big_thickness,
                                            rect.max.x,
                                            rect.max.y];
                self.children[index].resize(bottom_bar_rect, hub, rq, context);

                index -= 2;

                while index > 2 {
                    let bar_height = if self.children[index].is::<Keyboard>() {
                        3 * big_height
                    } else {
                        small_height
                    } as i32;

                    let y_max = self.children[index+1].rect().min.y;
                    let bar_rect = rect![rect.min.x,
                                         y_max - bar_height + thickness,
                                         rect.max.x,
                                         y_max];
                    self.children[index].resize(bar_rect, hub, rq, context);
                    let y_max = self.children[index].rect().min.y;
                    let sp_rect = rect![rect.min.x,
                                        y_max - thickness,
                                        rect.max.x,
                                        y_max];
                    self.children[index-1].resize(sp_rect, hub, rq, context);

                    index -= 2;
                }
            }

            for i in floating_layer_start..self.children.len() {
                self.children[i].resize(rect, hub, rq, context);
            }
        }

        self.rect = rect;

        self.relayout(hub, rq, context);
        self.text.clear();

        self.clear_cache();
        // The pages changed: the drawer's page numbers too.
        if let Some(index) = locate::<ContentsDrawer>(self) {
            let contents = self.contents();
            self.child_mut(index).downcast_mut::<ContentsDrawer>().unwrap().set_contents(contents);
        }
        self.update(Some(UpdateMode::Full), hub, rq, context);
        // The page count changed too.
        self.update_bottom_bar(rq);
        // The More sheet's Rotate: from the way the screen is turned now.
        self.update_reading_settings(rq, context);
        if selection_bar && self.selection.is_some() {
            self.toggle_selection_bar(Some(true), hub, rq, context);
        }
    }

    fn might_rotate(&self) -> bool {
        self.search.is_none()
    }

    fn is_background(&self) -> bool {
        true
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

// Hand the laid out document back, so that reopening the book is instant.
impl Drop for Reader {
    fn drop(&mut self) {
        let Some((slot, path, settings)) = self.prepared.take() else { return };
        if let Ok(mut doc) = self.doc.lock() {
            let empty = book::from_html("");
            let doc = std::mem::replace(&mut *doc, empty);
            slot.put(path, settings, doc);
        }
    }
}

/// Where a search match (the boxes of its words on the page) is on the screen.
fn match_rect(chunk: &RenderChunk, rects: &[Boundary]) -> Option<Rectangle> {
    let mut result: Option<Rectangle> = None;
    for rect in rects {
        let rect = (*rect * chunk.scale).to_rect() - chunk.frame.min + chunk.position;
        match result {
            Some(ref mut r) => r.absorb(&rect),
            None => result = Some(rect),
        }
    }
    result
}

/// How much longer a due save waits: the last page was gone to `since_turn` ago, and the
/// reader is to have been left alone for `SAVE_QUIET`. `None`: now, which it also is when
/// `turns` pages have gone by unsaved and that's too many to wait any longer.
fn save_wait(since_turn: Duration, turns: usize) -> Option<Duration> {
    if turns >= SAVE_AT_LATEST_PAGES {
        return None;
    }
    SAVE_QUIET.checked_sub(since_turn).filter(|d| !d.is_zero())
}

/// Whether the reading position is to be saved: `turns` pages gone to since it was, the first
/// of them `elapsed` ago.
fn position_save_due(turns: usize, elapsed: Option<Duration>) -> bool {
    turns >= SAVE_EVERY_PAGES || (turns > 0 && elapsed.is_some_and(|e| e >= SAVE_EVERY))
}

/// The bookmarks on the page from `start` to `end`. An unknown end (the page couldn't be laid
/// out) is no page at all, not "to the end of the book": only a bookmark at `start` itself is
/// then on it. Toggling the bookmark removes these, so taking every later one for this page's
/// deleted them all.
fn bookmarks_on_page(bookmarks: &std::collections::BTreeSet<usize>, start: usize, end: Option<usize>) -> Vec<usize> {
    let end = end.unwrap_or(0).max(start + 1);
    bookmarks.range(start..end).copied().collect()
}

/// Where the text of the link to `uri` starts in `html` (after its tag), if it's written as is.
fn link_offset(html: &str, uri: &str) -> Option<usize> {
    let attr = ['"', '\''].iter().find_map(|q| html.find(&format!("href={q}{uri}{q}")))?;
    html[attr..].find('>').map(|i| attr + i + 1)
}

/// A list item's marker drawn as a word: ▸, •, –, "6."…
fn is_list_marker(w: &Word) -> bool {
    let t = w.text.trim();
    matches!(t, "\u{25B8}" | "\u{25B6}" | "\u{2022}" | "\u{2023}" | "\u{25E6}" | "\u{25AA}" | "\u{2013}" | "\u{2014}" | "-" | "*") ||
    (t.len() > 1 && t.len() <= 4 && t.ends_with(['.', ')']) && t[..t.len() - 1].chars().all(|c| c.is_ascii_digit()))
}

/// Whether `b` (the word after `a` in reading order) starts another block: a list item, a
/// heading, a new paragraph. The words carry no block, so it's read from the layout: `b` is a
/// list marker, or a line starts with a gap above it larger than half a line (the paragraph
/// spacing, a heading's margin). A sentence never runs across such a break, though list items
/// and headings have no full stop (seen on the Kindle: a card's context took in a heading
/// and four bullets).
fn block_break(a: &Word, b: &Word) -> bool {
    if is_list_marker(b) {
        return true;
    }
    let height = (a.rect.max.y - a.rect.min.y).max(1.0);
    let gap = b.rect.min.y - a.rect.max.y;
    gap > height / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Vec2;

    fn word(text: &str, x: f32, y: f32) -> Word {
        Word {
            text: text.to_string(),
            rect: Boundary::new(Vec2::new(x, y), Vec2::new(x + 80.0, y + 40.0)),
            pos: Pos::default(),
        }
    }

    #[test]
    fn blocks_break_at_markers_and_gaps() {
        // The same line, and the next line of the same paragraph (tight leading).
        assert!(!block_break(&word("agents", 100.0, 100.0), &word("improve", 200.0, 100.0)));
        assert!(!block_break(&word("specification", 900.0, 100.0), &word("by", 100.0, 150.0)));
        // A list marker starts an item; so does "6.".
        assert!(block_break(&word("plan", 400.0, 100.0), &word("\u{25B8}", 100.0, 150.0)));
        assert!(block_break(&word("critical", 400.0, 100.0), &word("6.", 100.0, 150.0)));
        assert!(!block_break(&word("e.g.", 400.0, 100.0), &word("3.5", 100.0, 150.0)));
        // A heading after a paragraph: a gap above it.
        assert!(block_break(&word("critical", 400.0, 100.0), &word("KEY", 100.0, 190.0)));
        assert!(is_list_marker(&word("\u{2022}", 0.0, 0.0)) && !is_list_marker(&word("Socratic", 0.0, 0.0)));
    }

    #[test]
    fn paragraphs_break_at_indents() {
        // Two lines of a paragraph, then an indented one (no gap above it).
        let words = [word("It", 100.0, 100.0), word("was", 200.0, 100.0), word("late", 100.0, 145.0),
                     word("and", 200.0, 145.0), word("Then", 160.0, 190.0), word("came", 260.0, 190.0)];
        let words: Vec<&Word> = words.iter().collect();
        assert!(!paragraph_break(&words, 1));
        assert!(!paragraph_break(&words, 2));
        assert!(paragraph_break(&words, 4));
        assert!(!paragraph_break(&words, 5));
    }

    #[test]
    fn sentences_stop_at_paragraphs() {
        // A paragraph without a full stop at its end (a heading, a quote cut short) before the
        // word: its sentence starts at the indent.
        let mut words = vec![word("Older", 100.0, 100.0), word("words", 200.0, 100.0),
                             word("Then", 160.0, 145.0), word("came", 260.0, 145.0), word("night", 100.0, 190.0)];
        for (i, w) in words.iter_mut().enumerate() {
            w.pos = i;
        }
        let refs: Vec<&Word> = words.iter().collect();
        assert_eq!(sentence_span(&refs, [3, 3], 150), Some((2, 4)));
    }

    #[test]
    fn bookmarks_of_a_page() {
        let bookmarks: std::collections::BTreeSet<usize> = [100, 150, 200, 900].into_iter().collect();
        assert_eq!(bookmarks_on_page(&bookmarks, 100, Some(200)), vec![100, 150]);
        assert_eq!(bookmarks_on_page(&bookmarks, 120, Some(200)), vec![150]);
        // The page's end unknown: the later bookmarks aren't on it (they were all removed).
        assert_eq!(bookmarks_on_page(&bookmarks, 100, None), vec![100]);
        assert_eq!(bookmarks_on_page(&bookmarks, 120, None), Vec::<usize>::new());
    }

    #[test]
    fn position_saved_now_and_then() {
        assert!(!position_save_due(0, None));
        assert!(!position_save_due(1, Some(Duration::from_secs(5))));
        assert!(position_save_due(SAVE_EVERY_PAGES, Some(Duration::from_secs(5))));
        assert!(position_save_due(1, Some(SAVE_EVERY)));
        // Nothing read since: nothing to write, however long ago.
        assert!(!position_save_due(0, Some(SAVE_EVERY * 10)));
        // A due save waits for the reader to be left alone, by what's missing of the quiet.
        assert_eq!(save_wait(Duration::ZERO, 8), Some(SAVE_QUIET));
        assert_eq!(save_wait(Duration::from_millis(500), 8), Some(SAVE_QUIET - Duration::from_millis(500)));
        assert_eq!(save_wait(SAVE_QUIET, 8), None);
        assert_eq!(save_wait(SAVE_QUIET * 3, 8), None);
        // Leafing through the book without a pause: not for ever.
        assert_eq!(save_wait(Duration::ZERO, SAVE_AT_LATEST_PAGES), None);
    }

    #[test]
    fn a_page_is_asked_unless_wifi_is_off_on_purpose() {
        // Off in the settings: not woken.
        assert!(wifi_off(false, false));
        // On, but idled off (not online): the request's thread wakes it.
        assert!(!wifi_off(true, false));
        assert!(!wifi_off(true, true));
        assert!(!wifi_off(false, true));
    }

    #[test]
    fn link_offsets() {
        let html = "<p><a class='x' href='ch1.xhtml'>One</a> <a href=\"ch2.xhtml#b\">Two</a></p>";
        assert_eq!(link_offset(html, "ch1.xhtml"), html.find("One"));
        assert_eq!(link_offset(html, "ch2.xhtml#b"), html.find("Two"));
        assert_eq!(link_offset(html, "ch3.xhtml"), None);
    }
}
