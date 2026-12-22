//! The root view: Titos' status bar, a header (home, title, search, list/grid, menu),
//! the path as a breadcrumb, then the folder's entries, a page at a time.
//!
//! - Tap a folder: it opens. Tap a file: a sheet with its cover or icon, its details
//!   and Open, Copy, Move, Rename, More. Open shows text and images here; books, notes,
//!   audiobooks and decks go to their app through the hand-off (`fs::Opener`).
//! - Long press: selection (tap to add or remove), with a floating bar: Open, Copy,
//!   Cut, Rename, Trash, More.
//! - Copy or Cut, then in another folder: Paste (the bar at the bottom).
//! - Page-turn buttons, vertical swipes and the arrows at the bottom: pages. Swipe right:
//!   the parent folder. Home quits.
//! - Trash: Titos', `<home>/documents/.trash`, emptied from the menu.
//! - The home (`/mnt/us`) is the top, unless "System folders" is on in the menu: then the whole
//!   file system is browsed. What the Kindle and Titos need (`fs::is_protected`: all of the
//!   system, a few names in the home) can be looked at and copied, not moved, renamed or deleted.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use ui::color::{Color, BLACK, WHITE, GRAY06, GRAY08, GRAY10, GRAY12, GRAY13};
use ui::context::Context;
use ui::font::Fonts;
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Dir, LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use ui::view::{Bus, Event, Hub, Id, KeyboardEvent, RenderData, RenderQueue, View, ID_FEEDER};
use ui::{pt, rect};
use crate::fs::{self as files, Entry, Kind, Opener, Sort};
use ui::kbd::{Enter, Kbd, Mode, Out};
use ui::widgets::{Place, TextField as Field};
use crate::thumbs::{Meta, Thumbs};
use ui::widgets::*;
use crate::viewer::{self, Viewer};

const PREFS_PATH: &str = "file-manager.prefs";
pub const TITLE: &str = "File Manager";

// Geometry, in pixels at 300 DPI.
const MARGIN: f32 = 40.0;
const CRUMBS_H: f32 = 100.0;
const ROW_H: f32 = 112.0;
const FOOTER_H: f32 = 76.0;
const TILE_H: f32 = 372.0;
const GRID_COLS: i32 = 3;
const BUTTON: f32 = 100.0;
const BAR_H: f32 = 156.0;
const SHEET_H: f32 = 712.0;
// Page turns between two full refreshes.
const FULL_EVERY: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    List,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Open,
    Copy,
    Cut,
    Rename,
    Trash,
    Delete,
    More,
    Select,
    SelectAll,
    Info,
    CancelSelect,
    NewFolder,
    ToggleHidden,
    ToggleSystem,
    SortBy(Sort),
    OpenTrash,
    EmptyTrash,
    RefreshScreen,
}

type Menu = ui::widgets::Menu<Act>;
type MenuItem = ui::widgets::MenuItem<Act>;
type Dialog = ui::widgets::Dialog<Ask>;

fn item(icon: &'static str, label: &'static str, act: Act) -> MenuItem {
    MenuItem::new(label, act).icon(icon)
}

#[derive(Debug, Clone, PartialEq)]
enum Ask {
    Rename(PathBuf),
    NewFolder,
    /// Asks before acting on these paths (Delete, EmptyTrash).
    Confirm(Act, Vec<PathBuf>),
    /// A deck (.tsv) for Flashcards.
    Import(PathBuf),
}

struct Clip {
    paths: Vec<PathBuf>,
    cut: bool,
}

/// A background copy or move: what it says while it runs, then its outcome.
struct Job {
    label: String,
    result: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Hit {
    Home,
    Search,
    Layout,
    More,
    CancelSelect,
    SelectAll,
    SearchField,
    SearchClose,
    Item(usize),
    PagePrev,
    PageNext,
    SheetClose,
    SheetAct(usize),
    BarAct(usize),
    PasteCancel,
    PasteHere,
    MenuItem(usize),
    Outside,
    DialogOk,
    DialogCancel,
    DialogField,
    Key(usize),
    Nothing,
}

const SHEET_ACTS: [(&str, &str, Act); 5] = [
    ("external-link", "Open", Act::Open),
    ("copy", "Copy", Act::Copy),
    ("folder-input", "Move", Act::Cut),
    ("pencil", "Rename", Act::Rename),
    ("more-h", "More", Act::More),
];

const BAR_ACTS: [(&str, &str, Act); 6] = [
    ("external-link", "Open", Act::Open),
    ("copy", "Copy", Act::Copy),
    ("scissors", "Cut", Act::Cut),
    ("pencil", "Rename", Act::Rename),
    ("trash", "Trash", Act::Trash),
    ("more-h", "", Act::More),
];

struct Regions {
    status: Rectangle,
    header: Rectangle,
    crumbs: Rectangle,
    body: Rectangle,
    footer: Option<Rectangle>,
    bar: Option<Rectangle>,
}

pub struct App {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    hub: Hub,
    home: PathBuf,
    trash_dir: PathBuf,
    /// The whole file system is browsed, not only the home.
    system: bool,
    cwd: PathBuf,
    all: Vec<Entry>,
    items: Vec<Entry>,
    page: usize,
    layout: Layout,
    hidden: bool,
    sort: Sort,
    selecting: bool,
    selected: BTreeSet<PathBuf>,
    sheet: Option<PathBuf>,
    clip: Option<Clip>,
    job: Option<Job>,
    menu: Option<Menu>,
    dialog: Option<Dialog>,
    search: Option<Field>,
    kbd: Option<Kbd>,
    // Vietnamese typing (the globe key), kept in the prefs.
    telex: bool,
    viewer: Option<Viewer>,
    pressed: Option<Hit>,
    thumbs: Thumbs,
    turns: u32,
    error: Option<String>,
    // Return in a dialog: handled once the context is at hand.
    pending_submit: bool,
}

impl App {
    /// `home`: the documents' root (`/mnt/us`), where it starts the first time, and the top
    /// unless system folders are shown; the trash is Titos' (`trash_dir`).
    pub fn new(rect: Rectangle, home: &Path, hub: Hub) -> App {
        let prefs = fs::read_to_string(PREFS_PATH).unwrap_or_default();
        let pref = |key: &str| prefs.lines().find_map(|l| l.strip_prefix(key).and_then(|v| v.strip_prefix('='))).map(str::trim);
        let system = pref("system") == Some("1");
        let cwd = std::env::var("FILE_MANAGER_START").ok().map(PathBuf::from)
            .or_else(|| pref("cwd").map(PathBuf::from))
            .filter(|p| p.is_dir() && (system || p.starts_with(home)))
            .unwrap_or_else(|| home.to_path_buf());
        let mut app = App {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            thumbs: Thumbs::new(hub.clone()),
            hub,
            home: home.to_path_buf(),
            trash_dir: trash_dir(home),
            system,
            cwd,
            all: Vec::new(),
            items: Vec::new(),
            page: 0,
            layout: if pref("layout") == Some("grid") { Layout::Grid } else { Layout::List },
            hidden: pref("hidden") == Some("1"),
            telex: pref("telex") == Some("1"),
            sort: Sort::from_key(pref("sort").unwrap_or("name")),
            selecting: false,
            selected: BTreeSet::new(),
            sheet: None,
            clip: None,
            job: None,
            menu: None,
            dialog: None,
            search: None,
            kbd: None,
            viewer: None,
            pressed: None,
            turns: 0,
            error: None,
            pending_submit: false,
        };
        app.reload();
        app
    }

    pub fn save(&self) {
        let prefs = format!("layout={}\nhidden={}\nsystem={}\nsort={}\ncwd={}\ntelex={}\n",
                            if self.layout == Layout::Grid { "grid" } else { "list" },
                            self.hidden as u8, self.system as u8, self.sort.key(), self.cwd.display(), self.telex as u8);
        // Whole or not at all: cut short, the layout, the order and the last folder were lost.
        ui::titos_file::write_atomic(std::path::Path::new(PREFS_PATH), prefs.as_bytes()).ok();
    }

    // ------------------------------------------------------------------ Folder

    /// The top folder: nothing above it is shown.
    fn top(&self) -> &Path {
        if self.system { Path::new("/") } else { &self.home }
    }

    /// The folder above, `None` at the top.
    fn parent(&self) -> Option<PathBuf> {
        if self.cwd == self.top() {
            return None;
        }
        self.cwd.parent().filter(|p| p.starts_with(self.top())).map(Path::to_path_buf)
    }

    /// Why `paths` can't be moved, renamed or deleted, if one of them can't.
    fn refusal(&self, paths: &[PathBuf]) -> Option<String> {
        let path = paths.iter().find(|p| files::is_protected(p, &self.home))?;
        let name = path.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy());
        Some(format!("“{}” is needed by the Kindle or Titos: it can only be copied", name))
    }

    fn reload(&mut self) {
        // The folder may be gone (moved, deleted from the PC): its nearest parent.
        while !self.cwd.is_dir() {
            match self.parent() {
                Some(p) => self.cwd = p,
                None => break,
            }
        }
        match files::list(&self.cwd, self.hidden, self.sort) {
            Ok(entries) => {
                self.all = entries;
                self.error = None;
            },
            Err(e) => {
                self.all.clear();
                self.error = Some(format!("Can't open this folder: {}", e));
            },
        }
        self.selected.retain(|p| p.exists());
        if self.sheet.as_ref().is_some_and(|p| !p.exists()) {
            self.sheet = None;
        }
        self.refilter();
    }

    fn refilter(&mut self) {
        self.items = match self.search.as_ref().map(|f| f.text.trim().to_lowercase()).filter(|q| !q.is_empty()) {
            Some(q) => self.all.iter().filter(|e| e.name.to_lowercase().contains(&q)).cloned().collect(),
            None => self.all.clone(),
        };
        let pages = self.pages();
        self.page = self.page.min(pages - 1);
    }

    fn navigate(&mut self, path: PathBuf) {
        let from = self.cwd.clone();
        self.cwd = path;
        self.selecting = false;
        self.selected.clear();
        self.sheet = None;
        self.search = None;
        self.kbd = None;
        self.page = 0;
        self.reload();
        // Going up: the page with the folder we came from.
        if let Some(i) = self.items.iter().position(|e| from.starts_with(&e.path)) {
            self.page = i / self.per_page();
        }
        self.save();
    }

    fn entry(&self, path: &Path) -> Option<&Entry> {
        self.all.iter().find(|e| e.path == path)
    }

    fn in_trash(&self) -> bool {
        self.cwd.starts_with(&self.trash_dir)
    }

    /// The entries the actions apply to: the selection, else the sheet's.
    fn targets(&self) -> Vec<PathBuf> {
        if self.selecting {
            self.selected.iter().cloned().collect()
        } else {
            self.sheet.iter().cloned().collect()
        }
    }

    // ------------------------------------------------------------------ Geometry

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = rect![r.min.x, r.min.y, r.max.x, r.min.y + px(STATUS_BAR_HEIGHT)];
        let header = rect![r.min.x, status.max.y, r.max.x, status.max.y + px(HEADER_HEIGHT)];
        let crumbs = rect![r.min.x, header.max.y, r.max.x, header.max.y + px(CRUMBS_H)];
        let mut bottom = r.max.y;
        if let Some(kbd) = &self.kbd {
            bottom = kbd.rect.min.y;
        }
        let bar = (self.kbd.is_none() && (self.selecting || self.clip.is_some() || self.job.is_some())).then(|| {
            rect![r.min.x + px(70.0), bottom - px(48.0) - px(BAR_H), r.max.x - px(70.0), bottom - px(48.0)]
        });
        let footer = (self.kbd.is_none() && bar.is_none()).then(|| rect![r.min.x, bottom - px(FOOTER_H), r.max.x, bottom]);
        let body_bottom = bar.map(|b| b.min.y - px(24.0)).or(footer.map(|f| f.min.y)).unwrap_or(bottom);
        let body = rect![r.min.x, crumbs.max.y + px(4.0), r.max.x, body_bottom];
        Regions { status, header, crumbs, body, footer, bar }
    }

    fn per_page(&self) -> usize {
        let body = self.regions().body;
        match self.layout {
            Layout::List => (body.height() as i32 / px(ROW_H)).max(1) as usize,
            Layout::Grid => ((body.height() as i32 / self.tile_h()).max(1) * GRID_COLS) as usize,
        }
    }

    /// The height of the grid's tiles: `TILE_H`, or a little less when one more row then fits
    /// (at least 90 %: the Voyage's 1448 px get three rows rather than two and a gap).
    fn tile_h(&self) -> i32 {
        let h = self.regions().body.height() as i32 - px(8.0);
        let rows = (h / px(TILE_H)).max(1);
        let lower = h / (rows + 1);
        if lower * 10 >= px(TILE_H) * 9 { lower } else { px(TILE_H) }
    }

    fn pages(&self) -> usize {
        self.items.len().div_ceil(self.per_page()).max(1)
    }

    /// The rectangle of the `k`-th entry of the page.
    fn item_rect(&self, k: usize) -> Rectangle {
        let body = self.regions().body;
        match self.layout {
            Layout::List => {
                let y = body.min.y + k as i32 * px(ROW_H);
                rect![body.min.x, y, body.max.x, y + px(ROW_H)]
            },
            Layout::Grid => {
                let w = (body.width() as i32 - 2 * px(MARGIN)) / GRID_COLS;
                let (row, col) = (k as i32 / GRID_COLS, k as i32 % GRID_COLS);
                let x = body.min.x + px(MARGIN) + col * w;
                let th = self.tile_h();
                let y = body.min.y + px(8.0) + row * th;
                rect![x, y, x + w, y + th]
            },
        }
    }

    fn page_items(&self) -> std::ops::Range<usize> {
        let start = self.page * self.per_page();
        start.min(self.items.len())..(start + self.per_page()).min(self.items.len())
    }

    /// What the header's lead button does.
    fn header_lead(&self) -> Hit {
        if self.selecting { Hit::CancelSelect } else { Hit::Home }
    }

    /// What the header's buttons on the right do, left to right.
    fn header_items(&self) -> Vec<Hit> {
        if self.selecting { vec![Hit::SelectAll] } else { vec![Hit::Search, Hit::Layout, Hit::More] }
    }

    fn header_title(&self) -> String {
        if self.selecting {
            format!("{} selected", self.selected.len())
        } else if self.in_trash() {
            "Trash".to_string()
        } else {
            TITLE.to_string()
        }
    }

    fn header<'a>(&self, title: &'a str) -> Header<'a> {
        let icon = |hit: &Hit| match hit {
            Hit::Home => "home-o",
            Hit::CancelSelect => "close",
            Hit::Search => "search",
            Hit::Layout => if self.layout == Layout::List { "layout-grid" } else { "layout-list" },
            Hit::More => "more-v",
            _ => "check-check",
        };
        Header::new(title).lead(icon(&self.header_lead()))
              .items(self.header_items().iter().map(|h| HeaderItem::Icon(icon(h))))
              .pressed(self.pressed.as_ref().and_then(|h| self.to_header_hit(h)))
    }

    fn to_header_hit(&self, hit: &Hit) -> Option<HeaderHit> {
        if *hit == self.header_lead() {
            return Some(HeaderHit::Lead);
        }
        self.header_items().iter().position(|h| h == hit).map(HeaderHit::Item)
    }

    fn header_hit(&self, fonts: &mut Fonts, p: Point) -> Option<Hit> {
        match self.header(&self.header_title()).hit(fonts, &self.regions().header, p)? {
            HeaderHit::Lead => Some(self.header_lead()),
            HeaderHit::Item(i) => self.header_items().get(i).cloned(),
        }
    }

    /// The rectangle of a header button.
    fn header_rect(&self, fonts: &mut Fonts, hit: &Hit) -> Option<Rectangle> {
        let h = self.to_header_hit(hit)?;
        Some(self.header(&self.header_title()).hit_rect(fonts, &self.regions().header, h))
    }

    /// The breadcrumb's segments: label, folder, rectangle. Leading ones give way to "…"
    /// when the path is too long.
    fn crumbs(&self, fonts: &mut Fonts) -> Vec<(String, PathBuf, Rectangle)> {
        let c = self.regions().crumbs;
        let mut acc = self.top().to_path_buf();
        let label = if self.system { "/" } else { "Kindle" };
        let mut segs: Vec<(String, PathBuf)> = vec![(label.to_string(), acc.clone())];
        for comp in self.cwd.strip_prefix(self.top()).unwrap_or(Path::new("")).components() {
            acc.push(comp);
            segs.push((comp.as_os_str().to_string_lossy().into_owned(), acc.clone()));
        }
        let (normal, last) = (sans(78), bold(78));
        let sep = px(64.0);
        let avail = c.width() as i32 - 2 * px(MARGIN);
        let width = |fonts: &mut Fonts, segs: &[(String, PathBuf)]| -> i32 {
            segs.iter().enumerate().map(|(i, (s, _))| {
                let style = if i + 1 == segs.len() { &last } else { &normal };
                text_width(fonts, style, s)
            }).sum::<i32>() + sep * (segs.len() as i32 - 1)
        };
        if width(fonts, &segs) > avail {
            while segs.len() > 2 && width(fonts, &segs) > avail {
                segs.remove(1);
                if segs[0].0 != "…" {
                    segs[0].0 = "…".to_string();
                }
                segs[0].1 = segs[1].1.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("/"));
            }
        }
        let mut x = c.min.x + px(MARGIN);
        let n = segs.len();
        segs.into_iter().enumerate().map(|(i, (label, path))| {
            let style = if i + 1 == n { &last } else { &normal };
            let w = text_width(fonts, style, &label).min(c.max.x - px(MARGIN) - x);
            let r = rect![x - px(12.0), c.min.y, x + w + px(12.0), c.max.y];
            x += w + sep;
            (label, path, r)
        }).collect()
    }

    fn search_rects(&self) -> (Rectangle, Rectangle) {
        let c = self.regions().crumbs;
        let field = rect![c.min.x + px(MARGIN), c.min.y + px(12.0), c.max.x - px(MARGIN), c.max.y - px(12.0)];
        let close = rect![field.max.x - field.height() as i32, field.min.y, field.max.x, field.max.y];
        (field, close)
    }

    fn footer_arrows(&self) -> Option<(Rectangle, Rectangle)> {
        let f = self.regions().footer?;
        let b = px(88.0);
        let next = rect![f.max.x - px(MARGIN) - b + px(16.0), f.min.y + (f.height() as i32 - b) / 2, f.max.x - px(MARGIN) + px(16.0), f.min.y + (f.height() as i32 + b) / 2];
        let prev = rect![next.min.x - px(200.0) - b, next.min.y, next.min.x - px(200.0), next.max.y];
        Some((prev, next))
    }

    fn sheet_rect(&self) -> Rectangle {
        let r = self.rect;
        rect![r.min.x + px(8.0), r.max.y - px(8.0) - px(SHEET_H), r.max.x - px(8.0), r.max.y - px(8.0)]
    }

    fn sheet_close(&self) -> Rectangle {
        let s = self.sheet_rect();
        let b = px(BUTTON);
        rect![s.max.x - px(28.0) - b, s.min.y + px(44.0), s.max.x - px(28.0), s.min.y + px(44.0) + b]
    }

    fn sheet_cover(&self) -> Rectangle {
        let s = self.sheet_rect();
        rect![s.min.x + px(52.0), s.min.y + px(72.0), s.min.x + px(52.0) + px(360.0), s.min.y + px(72.0) + px(440.0)]
    }

    fn sheet_buttons(&self) -> Vec<Rectangle> {
        let s = self.sheet_rect();
        let gap = px(18.0);
        let n = SHEET_ACTS.len() as i32;
        let x0 = s.min.x + px(40.0);
        let w = (s.width() as i32 - 2 * px(40.0) - gap * (n - 1)) / n;
        let y = s.max.y - px(40.0) - px(100.0);
        (0..n).map(|i| rect![x0 + i * (w + gap), y, x0 + i * (w + gap) + w, y + px(100.0)]).collect()
    }

    fn bar_buttons(&self) -> Vec<Rectangle> {
        let Some(b) = self.regions().bar else { return Vec::new() };
        if self.selecting {
            let n = BAR_ACTS.len() as i32;
            let w = (b.width() as i32 - px(24.0)) / n;
            (0..n).map(|i| rect![b.min.x + px(12.0) + i * w, b.min.y + px(10.0), b.min.x + px(12.0) + (i + 1) * w, b.max.y - px(10.0)]).collect()
        } else if self.job.is_none() {
            let (bw, bh) = (px(250.0), px(96.0));
            let y = b.min.y + (b.height() as i32 - bh) / 2;
            let paste = rect![b.max.x - px(30.0) - bw, y, b.max.x - px(30.0), y + bh];
            let cancel = rect![paste.min.x - px(20.0) - bw, y, paste.min.x - px(20.0), y + bh];
            vec![cancel, paste]
        } else {
            Vec::new()
        }
    }

    fn dialog_rects(&self, fonts: &mut Fonts) -> Option<(Rectangle, Option<Rectangle>, Rectangle, Rectangle)> {
        let d = self.dialog.as_ref()?;
        let r = d.rects(fonts, self.dialog_place());
        Some((r.card, r.field, r.cancel, r.ok))
    }

    /// Above the keyboard, else in the middle of the screen.
    fn dialog_place(&self) -> Place {
        match &self.kbd {
            Some(k) => Place::Above(self.rect, k.rect.min.y),
            None => Place::Center(self.rect),
        }
    }

    // ------------------------------------------------------------------ Hits

    fn hit(&self, p: Point, fonts: &mut Fonts) -> Hit {
        if let Some((card, field, cancel, ok)) = self.dialog_rects(fonts) {
            if let Some(h) = self.kbd_hit(p) {
                return h;
            }
            if ok.includes(p) {
                return Hit::DialogOk;
            }
            if cancel.includes(p) {
                return Hit::DialogCancel;
            }
            if field.is_some_and(|f| f.includes(p)) {
                return Hit::DialogField;
            }
            return if card.includes(p) { Hit::Nothing } else { Hit::Outside };
        }
        if let Some(menu) = &self.menu {
            if menu.rect.includes(p) {
                return menu.index_at(p).map_or(Hit::Nothing, Hit::MenuItem);
            }
            return Hit::Outside;
        }
        if let Some(h) = self.kbd_hit(p) {
            return h;
        }
        if self.sheet.is_some() {
            if self.sheet_close().includes(p) {
                return Hit::SheetClose;
            }
            if let Some(i) = self.sheet_buttons().iter().position(|r| r.includes(p)) {
                return Hit::SheetAct(i);
            }
            return if self.sheet_rect().includes(p) { Hit::Nothing } else { Hit::Outside };
        }
        let r = self.regions();
        if let Some(bar) = r.bar {
            let buttons = self.bar_buttons();
            if let Some(i) = buttons.iter().position(|b| b.includes(p)) {
                return if self.selecting { Hit::BarAct(i) } else if i == 0 { Hit::PasteCancel } else { Hit::PasteHere };
            }
            if bar.includes(p) {
                return Hit::Nothing;
            }
        }
        if let Some(h) = self.header_hit(fonts, p) {
            return h;
        }
        if r.crumbs.includes(p) {
            if self.search.is_some() {
                let (field, close) = self.search_rects();
                return if close.includes(p) { Hit::SearchClose } else if field.includes(p) { Hit::SearchField } else { Hit::Nothing };
            }
            // The breadcrumb needs fonts: hit-tested in `tap`.
            return Hit::Nothing;
        }
        if let Some((prev, next)) = self.footer_arrows() {
            if prev.includes(p) {
                return Hit::PagePrev;
            }
            if next.includes(p) {
                return Hit::PageNext;
            }
        }
        if r.body.includes(p) {
            let range = self.page_items();
            for (k, i) in range.enumerate() {
                if self.item_rect(k).includes(p) {
                    return Hit::Item(i);
                }
            }
        }
        Hit::Nothing
    }

    fn kbd_hit(&self, p: Point) -> Option<Hit> {
        let kbd = self.kbd.as_ref()?;
        if let Some(i) = kbd.key_at(p) {
            return Some(Hit::Key(i));
        }
        kbd.rect.includes(p).then_some(Hit::Nothing)
    }

    /// The rectangle a pressed button covers (drawn inverted while the finger is down).
    fn hit_rect(&self, hit: &Hit, fonts: &mut Fonts) -> Option<Rectangle> {
        match hit {
            Hit::Home | Hit::Search | Hit::Layout | Hit::More | Hit::CancelSelect | Hit::SelectAll => {
                self.header_rect(fonts, hit)
            },
            Hit::SheetClose => Some(self.sheet_close()),
            Hit::SheetAct(i) => self.sheet_buttons().get(*i).copied(),
            Hit::BarAct(i) => self.bar_buttons().get(*i).copied(),
            Hit::PasteCancel => self.bar_buttons().first().copied(),
            Hit::PasteHere => self.bar_buttons().get(1).copied(),
            Hit::PagePrev => self.footer_arrows().map(|a| a.0),
            Hit::PageNext => self.footer_arrows().map(|a| a.1),
            // Drawn pressed by the menu and the dialog themselves.
            Hit::MenuItem(_) | Hit::DialogOk | Hit::DialogCancel => None,
            Hit::Item(i) => {
                let range = self.page_items();
                range.contains(i).then(|| self.item_rect(i - range.start))
            },
            _ => None,
        }
    }

    // ------------------------------------------------------------------ Updates

    fn redraw(&self, rq: &mut RenderQueue) {
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn notify(&self, msg: impl Into<String>) {
        self.hub.send(Event::Notify(msg.into())).ok();
    }

    fn turn_page(&mut self, forward: bool, rq: &mut RenderQueue) {
        let pages = self.pages();
        let page = if forward { (self.page + 1).min(pages - 1) } else { self.page.saturating_sub(1) };
        if page == self.page {
            return;
        }
        self.page = page;
        self.turns += 1;
        let r = self.regions();
        let area = rect![self.rect.min.x, r.body.min.y, self.rect.max.x, self.rect.max.y];
        if self.turns >= FULL_EVERY {
            self.turns = 0;
            rq.add(RenderData::new(self.id, area, UpdateMode::Full));
        } else {
            rq.add(RenderData::new(self.id, area, UpdateMode::Gui));
        }
    }

    fn set_keyboard(&mut self, on: bool) {
        // A dialog's name is done with the return key; a search hides the keyboard.
        let enter = if self.dialog.is_some() { Enter::Label("Done") } else { Enter::Search };
        if on == self.kbd.is_some() {
            if let Some(kbd) = self.kbd.as_mut() {
                kbd.set_enter(enter);
            }
            return;
        }
        self.kbd = on.then(|| Kbd::new(Kbd::bottom_of(self.rect), Mode::Name).with_enter(enter).with_telex(self.telex));
        self.refilter();
    }

    fn open_menu(&mut self, anchor: Rectangle, above: bool, items: Vec<MenuItem>, fonts: &mut Fonts) {
        let menu = Menu::new(items, anchor, self.rect, fonts);
        self.menu = Some(if above { menu.above(anchor) } else { menu });
    }

    fn main_menu(&self) -> Vec<MenuItem> {
        let sort = |label, s| MenuItem { checked: self.sort == s, ..item("arrow-up-down", label, Act::SortBy(s)) };
        let mut items = vec![
            MenuItem { enabled: !self.in_trash(), ..item("folder-plus", "New folder", Act::NewFolder) },
            MenuItem { checked: self.hidden, ..item("eye", "Hidden files", Act::ToggleHidden) },
            MenuItem { checked: self.system, ..item("chip", "System folders", Act::ToggleSystem) },
            sort("Sort by name", Sort::Name),
            sort("Sort by date", Sort::Date),
            sort("Sort by size", Sort::Size),
        ];
        if !self.in_trash() {
            items.push(MenuItem { enabled: self.trash_dir.is_dir(), ..item("trash", "Open Trash", Act::OpenTrash) });
        }
        items.push(MenuItem { enabled: files::has_trash(&self.trash_dir), ..item("trash", "Empty Trash", Act::EmptyTrash) });
        items.push(item("refresh", "Refresh screen", Act::RefreshScreen));
        items
    }

    fn ask(&mut self, ask: Ask) {
        let (title, message, ok, field) = match &ask {
            Ask::Rename(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut field = Field::new(&name);
                // The cursor before the extension, where a rename usually goes.
                if let Some(dot) = name.rfind('.').filter(|&d| d > 0 && !path.is_dir()) {
                    field.cursor = name[..dot].chars().count();
                }
                ("Rename".to_string(), String::new(), "Rename", Some(field))
            },
            Ask::NewFolder => ("New folder".to_string(), String::new(), "Create", Some(Field::new(""))),
            Ask::Import(path) => ("Import into Flashcards?".to_string(),
                format!("“{}” becomes a deck in Flashcards, which opens.",
                        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                "Import", None),
            Ask::Confirm(Act::EmptyTrash, _) => ("Empty Trash?".to_string(),
                "Everything in the Trash will be deleted. This can't be undone.".to_string(), "Empty", None),
            Ask::Confirm(_, paths) => {
                let what = match paths.as_slice() {
                    [one] => format!("“{}”", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    many => format!("{} items", many.len()),
                };
                (format!("Delete {}?", what), "It will be deleted for good: this can't be undone.".to_string(), "Delete", None)
            },
        };
        let typing = field.is_some();
        let mut dialog = Dialog::new(title, message, ok, ask);
        dialog.field = field;
        self.dialog = Some(dialog);
        self.menu = None;
        self.set_keyboard(typing);
    }

    fn close_dialog(&mut self) {
        let typing = self.dialog.as_ref().is_some_and(|d| d.field.is_some());
        self.dialog = None;
        if typing {
            self.set_keyboard(self.search.is_some());
        }
    }

    // ------------------------------------------------------------------ Actions

    fn act(&mut self, act: Act, anchor: Rectangle, context: &mut Context, rq: &mut RenderQueue) {
        let targets = self.targets();
        // The one way to these actions, whatever the button.
        if matches!(act, Act::Cut | Act::Rename | Act::Trash | Act::Delete) {
            if let Some(why) = self.refusal(&targets) {
                self.notify(why);
                return;
            }
        }
        match act {
            Act::Open => {
                if let [path] = targets.as_slice() {
                    let path = path.clone();
                    self.open(&path, context);
                }
            },
            Act::Copy | Act::Cut => {
                if targets.is_empty() {
                    return;
                }
                self.clip = Some(Clip { paths: targets, cut: act == Act::Cut });
                self.selecting = false;
                self.selected.clear();
                self.sheet = None;
            },
            Act::Rename => {
                if let [path] = targets.as_slice() {
                    self.ask(Ask::Rename(path.clone()));
                }
            },
            Act::Trash => self.trash(targets),
            Act::Delete => {
                if !targets.is_empty() {
                    self.ask(Ask::Confirm(Act::Delete, targets));
                }
            },
            Act::More => {
                let in_trash = self.in_trash();
                let items = if self.selecting {
                    vec![
                        item("check-check", "Select all", Act::SelectAll),
                        MenuItem { enabled: targets.len() == 1, ..item("info", "Details", Act::Info) },
                        item("trash", "Delete for good", Act::Delete),
                        item("close", "Cancel selection", Act::CancelSelect),
                    ]
                } else {
                    vec![
                        item("check", "Select", Act::Select),
                        MenuItem { enabled: !in_trash, ..item("trash", "Move to Trash", Act::Trash) },
                        item("trash", "Delete for good", Act::Delete),
                    ]
                };
                self.open_menu(anchor, true, items, &mut context.fonts);
            },
            Act::Select => {
                self.selecting = true;
                self.selected = targets.into_iter().collect();
                self.sheet = None;
            },
            Act::SelectAll => {
                self.selecting = true;
                self.selected = self.items.iter().map(|e| e.path.clone()).collect();
            },
            Act::Info => {
                if let [path] = targets.as_slice() {
                    self.sheet = Some(path.clone());
                    self.selecting = false;
                    self.selected.clear();
                }
            },
            Act::CancelSelect => {
                self.selecting = false;
                self.selected.clear();
            },
            Act::NewFolder => self.ask(Ask::NewFolder),
            Act::ToggleHidden => {
                self.hidden = !self.hidden;
                self.reload();
                self.save();
            },
            Act::ToggleSystem => {
                self.system = !self.system;
                if self.cwd.starts_with(self.top()) {
                    self.save();
                } else {
                    self.navigate(self.home.clone());
                }
            },
            Act::SortBy(sort) => {
                self.sort = sort;
                self.reload();
                self.save();
            },
            Act::OpenTrash => self.navigate(self.trash_dir.clone()),
            Act::EmptyTrash => self.ask(Ask::Confirm(Act::EmptyTrash, vec![self.trash_dir.clone()])),
            Act::RefreshScreen => {
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
            },
        }
    }

    fn open(&mut self, path: &Path, context: &mut Context) {
        let Some(entry) = self.entry(path).cloned() else { return };
        if let Some(opener) = Opener::of(&entry.path).filter(|_| !entry.is_dir) {
            if ui::handoff::available() {
                if opener == Opener::Flashcards {
                    self.ask(Ask::Import(entry.path));
                } else {
                    self.hand_off(opener, &entry.path);
                }
                return;
            }
            // Started without Titos installed (or in the emulator): nothing would start the
            // other app. Text it still shows itself.
            if entry.kind != Kind::Text {
                self.notify(format!("{} opens it, with Titos installed", opener.name()));
                return;
            }
        }
        match entry.kind {
            Kind::Folder => self.navigate(entry.path),
            Kind::Text | Kind::Image => {
                let r = self.regions();
                let area = rect![self.rect.min.x, r.header.min.y, self.rect.max.x, self.rect.max.y];
                match Viewer::open(&entry.path, entry.kind, area, &mut context.fonts) {
                    Ok(v) => self.viewer = Some(v),
                    Err(e) => self.notify(e),
                }
            },
            Kind::Book => self.notify("Books open in Titos: Library"),
            _ if entry.size < 2 * 1024 * 1024 && looks_like_text(&entry.path) => {
                let r = self.regions();
                let area = rect![self.rect.min.x, r.header.min.y, self.rect.max.x, self.rect.max.y];
                match Viewer::open(&entry.path, Kind::Text, area, &mut context.fonts) {
                    Ok(v) => self.viewer = Some(v),
                    Err(e) => self.notify(e),
                }
            },
            _ => self.notify(format!("No app here opens .{} files", files::extension(&entry.path))),
        }
    }

    /// Quits for `opener` with the file: `titos.sh` starts it.
    fn hand_off(&mut self, opener: Opener, path: &Path) {
        match opener.handoff(path).write() {
            Ok(()) => {
                self.hub.send(Event::Quit).ok();
            },
            Err(e) => self.notify(format!("Can't open it in {}: {}", opener.name(), e)),
        }
    }

    fn trash(&mut self, targets: Vec<PathBuf>) {
        if targets.is_empty() {
            return;
        }
        if self.in_trash() {
            self.ask(Ask::Confirm(Act::Delete, targets));
            return;
        }
        let mut failed = Vec::new();
        let mut errors = Vec::new();
        let mut moved = 0;
        for path in &targets {
            match files::trash(path, &self.trash_dir) {
                Ok(_) => {
                    moved += 1;
                    self.thumbs.forget(path);
                },
                Err(e) if files::is_cross_device(&e) => failed.push(path.clone()),
                Err(e) => errors.push(format!("{}: {}", path.file_name().unwrap_or_default().to_string_lossy(), e)),
            }
        }
        self.selecting = false;
        self.selected.clear();
        self.sheet = None;
        self.reload();
        if moved > 0 {
            self.notify(if moved == 1 { "Moved to Trash".to_string() } else { format!("{} items moved to Trash", moved) });
        }
        if let Some(first) = errors.first() {
            self.notify(format!("Can't move to Trash: {}", first));
        }
        // Not on the trash's file system: they can only be deleted.
        if !failed.is_empty() {
            self.ask(Ask::Confirm(Act::Delete, failed));
        }
    }

    fn confirm_dialog(&mut self, context: &mut Context) {
        let Some(d) = self.dialog.as_mut() else { return };
        match d.action.clone() {
            Ask::Rename(path) => {
                let name = d.field.as_ref().map(|f| f.text.clone()).unwrap_or_default();
                let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
                if let Some(err) = files::invalid_name(&dir, &name, Some(&path)) {
                    d.error = Some(err.to_string());
                    return;
                }
                match files::rename(&path, &name) {
                    Ok(dest) => {
                        self.thumbs.forget(&path);
                        if self.sheet.as_ref() == Some(&path) {
                            self.sheet = Some(dest.clone());
                        }
                        if self.selected.remove(&path) {
                            self.selected.insert(dest);
                        }
                    },
                    Err(e) => self.notify(format!("Can't rename: {}", e)),
                }
            },
            Ask::NewFolder => {
                let name = d.field.as_ref().map(|f| f.text.clone()).unwrap_or_default();
                if let Some(err) = files::invalid_name(&self.cwd, &name, None) {
                    d.error = Some(err.to_string());
                    return;
                }
                match files::new_folder(&self.cwd, &name) {
                    Ok(dest) => {
                        self.reload();
                        if let Some(i) = self.items.iter().position(|e| e.path == dest) {
                            self.page = i / self.per_page();
                        }
                    },
                    Err(e) => self.notify(format!("Can't create it: {}", e)),
                }
            },
            Ask::Import(path) => {
                self.close_dialog();
                self.hand_off(Opener::Flashcards, &path);
                return;
            },
            Ask::Confirm(Act::EmptyTrash, _) => {
                self.notify(match files::empty_trash(&self.trash_dir) {
                    Ok(0) => "Trash emptied".to_string(),
                    Ok(1) => "1 item couldn't be deleted: it's still in the Trash".to_string(),
                    Ok(n) => format!("{} items couldn't be deleted: they're still in the Trash", n),
                    Err(e) => format!("Can't read the trash: {}", e),
                });
            },
            Ask::Confirm(_, paths) => {
                let mut failed = 0;
                for path in &paths {
                    if files::remove(path).is_err() {
                        failed += 1;
                    }
                    self.thumbs.forget(path);
                }
                self.selecting = false;
                self.selected.clear();
                self.sheet = None;
                self.notify(match (paths.len() - failed, failed) {
                    (_, 0) if paths.len() == 1 => "Deleted".to_string(),
                    (n, 0) => format!("{} items deleted", n),
                    (_, f) => format!("{} items couldn't be deleted", f),
                });
            },
        }
        let _ = context;
        self.close_dialog();
        self.reload();
    }

    /// Copies or moves the clipboard here, in the background.
    fn paste(&mut self) {
        let Some(clip) = self.clip.take() else { return };
        let dest = self.cwd.clone();
        let n = clip.paths.len();
        let label = format!("{} {}…", if clip.cut { "Moving" } else { "Copying" }, if n == 1 { "1 item".to_string() } else { format!("{} items", n) });
        let result = Arc::new(Mutex::new(None));
        let result2 = result.clone();
        let hub = self.hub.clone();
        for p in &clip.paths {
            self.thumbs.forget(p);
        }
        thread::spawn(move || {
            let mut errors = Vec::new();
            for src in &clip.paths {
                let out = if clip.cut { files::move_into(src, &dest) } else { files::copy_into(src, &dest) };
                if let Err(e) = out {
                    errors.push(format!("{}: {}", src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), e));
                }
            }
            let msg = match errors.as_slice() {
                [] if clip.cut => if n == 1 { "Moved".to_string() } else { format!("{} items moved", n) },
                [] => if n == 1 { "Copied".to_string() } else { format!("{} items copied", n) },
                [one] => one.clone(),
                many => format!("{} items failed: {}", many.len(), many[0]),
            };
            *result2.lock().unwrap() = Some(msg);
            hub.send(Event::Finished).ok();
        });
        self.job = Some(Job { label, result });
    }

    // ------------------------------------------------------------------ Input

    fn tap(&mut self, p: Point, context: &mut Context, rq: &mut RenderQueue) {
        let hit = self.hit(p, &mut context.fonts);
        match hit {
            Hit::Key(i) => {
                self.key(i, false, rq);
                return;
            },
            Hit::DialogOk => self.confirm_dialog(context),
            Hit::DialogCancel => self.close_dialog(),
            Hit::DialogField => self.set_keyboard(true),
            Hit::MenuItem(i) => {
                let Some(menu) = self.menu.take() else { return };
                let it = &menu.items[i];
                if it.enabled {
                    let anchor = menu.row(i);
                    self.act(it.action, anchor, context, rq);
                } else {
                    self.menu = Some(menu);
                    return;
                }
            },
            Hit::Outside => {
                if self.dialog.is_some() {
                    return;
                }
                self.menu = None;
                self.sheet = None;
            },
            Hit::Home => {
                self.hub.send(Event::Quit).ok();
                return;
            },
            Hit::Search => {
                self.search = Some(Field::default());
                self.set_keyboard(true);
                self.page = 0;
            },
            Hit::SearchField => self.set_keyboard(true),
            Hit::SearchClose => {
                self.search = None;
                self.set_keyboard(false);
                // The keyboard may already be hidden (Enter): set_keyboard did nothing then.
                self.refilter();
            },
            Hit::Layout => {
                let first = self.page * self.per_page();
                self.layout = if self.layout == Layout::List { Layout::Grid } else { Layout::List };
                self.page = first / self.per_page();
                self.save();
            },
            Hit::More => {
                let anchor = self.header_rect(&mut context.fonts, &Hit::More).unwrap_or(self.rect);
                let items = self.main_menu();
                self.open_menu(anchor, false, items, &mut context.fonts);
            },
            Hit::CancelSelect => {
                self.selecting = false;
                self.selected.clear();
            },
            Hit::SelectAll => {
                if self.selected.len() == self.items.len() {
                    self.selected.clear();
                } else {
                    self.selected = self.items.iter().map(|e| e.path.clone()).collect();
                }
            },
            Hit::PagePrev | Hit::PageNext => {
                self.turn_page(hit == Hit::PageNext, rq);
                return;
            },
            Hit::SheetClose => self.sheet = None,
            Hit::SheetAct(i) => {
                let anchor = self.sheet_buttons()[i];
                self.act(SHEET_ACTS[i].2, anchor, context, rq);
            },
            Hit::BarAct(i) => {
                let anchor = self.bar_buttons()[i];
                let act = BAR_ACTS[i].2;
                if self.bar_enabled(act) {
                    self.act(act, anchor, context, rq);
                } else {
                    return;
                }
            },
            Hit::PasteCancel => self.clip = None,
            Hit::PasteHere => self.paste(),
            Hit::Item(i) => {
                let entry = self.items[i].clone();
                if self.selecting {
                    if !self.selected.remove(&entry.path) {
                        self.selected.insert(entry.path);
                    }
                    if self.selected.is_empty() {
                        self.selecting = false;
                    }
                } else if entry.is_dir {
                    self.navigate(entry.path);
                } else {
                    self.sheet = Some(entry.path);
                }
            },
            Hit::Nothing => {
                // The breadcrumb.
                if self.search.is_none() && self.regions().crumbs.includes(p) {
                    let crumbs = self.crumbs(&mut context.fonts);
                    if let Some((_, path, _)) = crumbs.into_iter().find(|(_, _, r)| r.includes(p)) {
                        if path != self.cwd {
                            self.navigate(path);
                        } else {
                            return;
                        }
                    } else {
                        return;
                    }
                } else {
                    return;
                }
            },
        }
        // The selection's bar (or Paste's) gone: more entries a page, fewer pages ("3 / 2").
        self.page = self.page.min(self.pages() - 1);
        self.redraw(rq);
    }

    fn bar_enabled(&self, act: Act) -> bool {
        let n = self.selected.len();
        match act {
            Act::Open | Act::Rename => n == 1,
            Act::More => true,
            _ => n > 0,
        }
    }

    fn hold(&mut self, p: Point, context: &mut Context, rq: &mut RenderQueue) {
        match self.hit(p, &mut context.fonts) {
            Hit::Key(i) => self.key(i, true, rq),
            Hit::Item(i) => {
                let path = self.items[i].path.clone();
                self.sheet = None;
                self.selecting = true;
                self.selected.insert(path);
                self.redraw(rq);
            },
            Hit::Home => {
                self.hub.send(Event::Quit).ok();
            },
            // A long press on a key or a button is a tap.
            _ => self.tap(p, context, rq),
        }
    }

    /// A key of the on-screen keyboard: types into the dialog's field, else the search.
    fn key(&mut self, i: usize, hold: bool, rq: &mut RenderQueue) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let was_shift = kbd.shift_once();
        let out = if hold { kbd.hold(i, &self.hub) } else { kbd.tap(i) };
        let kbd_rect = kbd.rect;
        if was_shift && !kbd.shift_once() {
            rq.add(RenderData::new(self.id, kbd_rect, UpdateMode::Gui));
        }
        match out {
            Out::Text(c) => self.type_char(c, rq),
            Out::Backspace => self.edit(rq, Field::backspace),
            Out::Left => self.edit(rq, Field::left),
            Out::Right => self.edit(rq, Field::right),
            Out::Return => self.submit(rq),
            Out::Globe => {
                self.telex = !self.telex;
                kbd.set_telex(self.telex);
                rq.add(RenderData::new(self.id, kbd.space_rect(), UpdateMode::Gui));
            },
            Out::Hide => {
                self.set_keyboard(false);
                if self.dialog.is_some() {
                    self.close_dialog();
                }
                self.redraw(rq);
            },
            Out::Redraw => rq.add(RenderData::new(self.id, kbd_rect, UpdateMode::Gui)),
            // Names and addresses: no suggestions.
            Out::Suggestion(_) | Out::Nothing => (),
        }
    }

    fn field_mut(&mut self) -> Option<&mut Field> {
        if let Some(d) = self.dialog.as_mut() {
            return d.field.as_mut();
        }
        self.search.as_mut()
    }

    fn type_char(&mut self, c: char, rq: &mut RenderQueue) {
        let telex = self.telex;
        self.edit(rq, |f| f.insert(c, telex));
    }

    fn edit(&mut self, rq: &mut RenderQueue, f: impl FnOnce(&mut Field)) {
        let Some(field) = self.field_mut() else { return };
        f(field);
        if let Some(d) = self.dialog.as_mut() {
            d.error = None;
            // The dialog only.
            rq.add(RenderData::new(self.id, rect![self.rect.min.x, self.regions().header.max.y, self.rect.max.x,
                                                  self.kbd.as_ref().map_or(self.rect.max.y, |k| k.rect.min.y)], UpdateMode::Gui));
            return;
        }
        // Searching: the list follows.
        self.page = 0;
        self.refilter();
        let r = self.regions();
        rq.add(RenderData::new(self.id, rect![self.rect.min.x, r.crumbs.min.y, self.rect.max.x,
                                              self.kbd.as_ref().map_or(self.rect.max.y, |k| k.rect.min.y)], UpdateMode::Gui));
    }

    fn submit(&mut self, rq: &mut RenderQueue) {
        if self.dialog.is_some() {
            // Needs the context: done in handle_event through a pending flag.
            self.pending_submit = true;
            return;
        }
        // Search: the keyboard goes, the filter stays.
        self.set_keyboard(false);
        self.redraw(rq);
    }

    fn finger(&mut self, status: FingerStatus, p: Point, context: &mut Context, rq: &mut RenderQueue) {
        match status {
            FingerStatus::Down => {
                if let Some(v) = self.viewer.as_mut() {
                    if v.back_area().includes(p) {
                        v.pressed_back = true;
                        rq.add(RenderData::new(self.id, v.back_area(), UpdateMode::Fast));
                    }
                    return;
                }
                let hit = self.hit(p, &mut context.fonts);
                if let Hit::Key(i) = hit {
                    if let Some(kbd) = self.kbd.as_mut() {
                        kbd.press(Some(i));
                        if kbd.pressed().is_some() {
                            let (rect, mode) = kbd.press_refresh(i);
                            rq.add(RenderData::new(self.id, rect, mode));
                        }
                    }
                    return;
                }
                if matches!(hit, Hit::Item(_)) {
                    return;
                }
                if let Some(r) = self.menu.as_mut().and_then(|m| m.press(p)) {
                    rq.add(RenderData::new(self.id, r, UpdateMode::Fast));
                    return;
                }
                let place = self.dialog_place();
                if let Some(r) = self.dialog.as_mut().and_then(|d| d.press(p, &mut context.fonts, place)) {
                    rq.add(RenderData::new(self.id, r, UpdateMode::Fast));
                    return;
                }
                if let Some(r) = self.hit_rect(&hit, &mut context.fonts) {
                    self.pressed = Some(hit);
                    rq.add(RenderData::new(self.id, r, UpdateMode::Fast));
                }
            },
            FingerStatus::Up => {
                if let Some(v) = self.viewer.as_mut() {
                    if v.pressed_back {
                        v.pressed_back = false;
                        rq.add(RenderData::new(self.id, v.back_area(), UpdateMode::Gui));
                    }
                }
                if let Some(kbd) = self.kbd.as_mut() {
                    if let Some(i) = kbd.release() {
                        rq.add(RenderData::new(self.id, kbd.key_rect(i), UpdateMode::Gui));
                    }
                }
                if let Some(r) = self.menu.as_mut().and_then(|m| m.release()) {
                    rq.add(RenderData::new(self.id, r, UpdateMode::Gui));
                }
                let place = self.dialog_place();
                if let Some(r) = self.dialog.as_mut().and_then(|d| d.release(&mut context.fonts, place)) {
                    rq.add(RenderData::new(self.id, r, UpdateMode::Gui));
                }
                if let Some(hit) = self.pressed.take() {
                    if let Some(r) = self.hit_rect(&hit, &mut context.fonts) {
                        rq.add(RenderData::new(self.id, r, UpdateMode::Gui));
                    }
                }
            },
            FingerStatus::Motion => (),
        }
    }

    /// Back (Escape in the emulator): closes what's on top.
    fn back(&mut self, rq: &mut RenderQueue) {
        if self.viewer.take().is_some() {
        } else if self.dialog.is_some() {
            self.close_dialog();
        } else if self.menu.take().is_some() {
        } else if self.kbd.is_some() && self.search.is_some() {
            self.set_keyboard(false);
        } else if self.sheet.take().is_some() {
        } else if self.search.is_some() {
            self.search = None;
            self.refilter();
        } else if self.selecting {
            self.selecting = false;
            self.selected.clear();
        } else if let Some(parent) = self.parent() {
            self.navigate(parent);
        } else {
            // Past the top: back to Titos, as the header's arrow and every app.
            self.hub.send(Event::Quit).ok();
            return;
        }
        self.page = self.page.min(self.pages() - 1);
        self.redraw(rq);
    }

    fn viewer_out(&mut self, out: viewer::Out, rq: &mut RenderQueue) {
        match out {
            viewer::Out::None => (),
            viewer::Out::Close => {
                self.viewer = None;
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
            },
            viewer::Out::Turned => {
                self.turns += 1;
                let mode = if self.turns >= FULL_EVERY { self.turns = 0; UpdateMode::Full } else { UpdateMode::Gui };
                if let Some(v) = &self.viewer {
                    rq.add(RenderData::new(self.id, v.rect(), mode));
                }
            },
        }
    }

    // ------------------------------------------------------------------ Drawing

    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        draw_status_bar(fb, fonts, &r, &Status::now());
    }

    fn is_pressed(&self, hit: &Hit) -> bool {
        self.pressed.as_ref() == Some(hit)
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        self.header(&self.header_title()).draw(fb, fonts, &r);
    }

    fn render_crumbs(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        if let Some(field) = &self.search {
            let (f, close) = self.search_rects();
            outline(fb, &f, f.height() as i32 / 2, px(2.5), BLACK);
            draw_icon(fb, "search", px(44.0), pt!(f.min.x + px(50.0), f.center().y), BLACK);
            let style = sans(76);
            let x = f.min.x + px(92.0);
            let max = close.min.x - x - px(10.0);
            if field.text.is_empty() {
                let folder = if self.cwd == self.home { "Kindle".to_string() } else {
                    self.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into())
                };
                draw_label(fb, fonts, &style, &format!("Search in {}", folder), &f, x, GRAY08);
            } else {
                draw_label(fb, fonts, &style, &field.text, &f, x, BLACK);
            }
            if self.kbd.is_some() {
                let before: String = field.text.chars().take(field.cursor).collect();
                let cx = x + text_width(fonts, &style, &before).min(max);
                fb.draw_rectangle(&rect![cx, f.min.y + px(20.0), cx + px(3.0), f.max.y - px(20.0)], BLACK);
            }
            draw_icon(fb, "close", px(40.0), close.center(), BLACK);
            return;
        }
        let crumbs = self.crumbs(fonts);
        let n = crumbs.len();
        let (normal, last) = (sans(78), bold(78));
        for (i, (label, _, cr)) in crumbs.iter().enumerate() {
            let style = if i + 1 == n { &last } else { &normal };
            let x = cr.min.x + px(12.0);
            draw_label(fb, fonts, style, label, &rect![x, r.min.y, r.max.x - px(MARGIN), r.max.y], x, BLACK);
            if i + 1 < n {
                draw_icon(fb, "chevron-right", px(34.0), pt!(cr.max.x + px(20.0), r.center().y), GRAY06);
            }
        }
        hline(fb, r.min.x + px(MARGIN), r.max.x - px(MARGIN), r.max.y - px(2.0), px(1.5).max(1), GRAY12);
    }

    /// A file's icon with its type on it ("PDF"), or a folder.
    fn draw_kind_icon(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, entry: &Entry, size: i32, center: Point) {
        if entry.is_dir {
            draw_icon(fb, "folder", size, center, BLACK);
            return;
        }
        match files::badge(&entry.path) {
            Some(badge) => {
                draw_icon(fb, "file-blank", size, center, BLACK);
                // The icon's body spans 16 of its 24 units: the label fits inside.
                let max_w = size * 13 / 24;
                let mut tp = (size * 10 / 24) as u32;
                let mut style = bold(tp);
                while text_width(fonts, &style, &badge) > max_w && tp > 20 {
                    tp -= 2;
                    style = bold(tp);
                }
                let baseline = center.y + size * 4 / 24 + metrics(fonts, &style).cap_height / 2;
                draw_text_centered(fb, fonts, &style, &badge, center.x, baseline, BLACK);
            },
            None => draw_icon(fb, "file", size, center, BLACK),
        }
    }

    fn render_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, entry: &Entry, r: Rectangle) {
        let checked = self.selecting && self.selected.contains(&entry.path);
        let highlighted = checked || self.sheet.as_ref() == Some(&entry.path);
        let summary = entry.summary();
        let mut row = ListRow::new(&entry.name).lead(Lead::Slot).highlight(highlighted).separator(Separator::Full)
            .value((!summary.is_empty()).then_some(summary.as_str()));
        row = if self.selecting { row.control(Control::Check(checked)) } else { row.chevron() };
        let l = row.draw(fb, fonts, &r);
        self.draw_kind_icon(fb, fonts, entry, px(70.0), l.lead);
    }

    fn tile_cover_size(&self) -> (u32, u32) {
        let r = self.item_rect(0);
        ((r.width() as i32 - px(60.0)) as u32, (r.height() as i32 - px(150.0)) as u32)
    }

    fn render_tile(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, entry: &Entry, r: Rectangle) {
        let checked = self.selecting && self.selected.contains(&entry.path);
        let highlighted = checked || self.sheet.as_ref() == Some(&entry.path);
        let inner = rect![r.min.x + px(10.0), r.min.y + px(6.0), r.max.x - px(10.0), r.max.y - px(10.0)];
        if highlighted {
            rounded(fb, &inner, px(22.0), GRAY13, None);
        }
        let (cw, ch) = self.tile_cover_size();
        let cover_box = rect![r.center().x - cw as i32 / 2, inner.min.y + px(18.0), r.center().x + cw as i32 / 2, inner.min.y + px(18.0) + ch as i32];
        let meta = self.thumbs.get(&entry.path, entry.kind, cw, ch);
        match meta.as_ref().and_then(|m| m.cover.as_ref()) {
            Some(pixmap) => {
                let pt = pt!(cover_box.center().x - pixmap.width as i32 / 2, cover_box.max.y - pixmap.height as i32);
                fb.draw_pixmap(pixmap, pt);
                let frame = rect![pt.x, pt.y, pt.x + pixmap.width as i32, pt.y + pixmap.height as i32];
                outline(fb, &frame, 0, px(1.5).max(1), GRAY08);
            },
            None => self.draw_kind_icon(fb, fonts, entry, px(150.0), cover_box.center()),
        }
        let name = bold(68);
        let y = cover_box.max.y + px(56.0);
        let w = text_width(fonts, &name, &entry.name).min(inner.width() as i32 - px(28.0));
        draw_text(fb, fonts, &name, &entry.name, r.center().x - w / 2, y, Some(inner.width() as i32 - px(28.0)), BLACK);
        let small = sans(60);
        draw_text_centered(fb, fonts, &small, &entry.summary(), r.center().x, y + px(50.0), GRAY06);
        if self.selecting {
            let c = pt!(inner.max.x - px(40.0), inner.min.y + px(40.0));
            if checked {
                disk(fb, c, px(26.0), BLACK, None);
                draw_icon(fb, "check", px(36.0), c, WHITE);
            } else {
                disk(fb, c, px(26.0), WHITE, Some((px(3.0), GRAY08)));
            }
        }
    }

    fn render_body(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, body: Rectangle, clip: &Rectangle) {
        if let Some(area) = body.intersection(clip) {
            fb.draw_rectangle(&area, WHITE);
        }
        if let Some(err) = &self.error {
            draw_centered(fb, fonts, &sans(74), err, &body, GRAY06);
            return;
        }
        if self.items.is_empty() {
            let c = body.center();
            draw_icon(fb, if self.search.is_some() { "search" } else { "folder-open" }, px(140.0), pt!(c.x, c.y - px(80.0)), GRAY10);
            let text = if self.search.is_some() { "No matches" } else if self.in_trash() { "The Trash is empty" } else { "This folder is empty" };
            draw_text_centered(fb, fonts, &sans(80), text, c.x, c.y + px(60.0), GRAY06);
            return;
        }
        for (k, i) in self.page_items().enumerate() {
            let r = self.item_rect(k);
            if !r.overlaps(clip) {
                continue;
            }
            match self.layout {
                Layout::List => self.render_row(fb, fonts, &self.items[i], r),
                Layout::Grid => self.render_tile(fb, fonts, &self.items[i], r),
            }
        }
    }

    fn render_footer(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, f: Rectangle) {
        fb.draw_rectangle(&f, WHITE);
        let small = sans(64);
        let baseline = centered_baseline(fonts, &small, &f);
        let count = match self.items.len() {
            1 => "1 item".to_string(),
            n => format!("{} items", n),
        };
        let count = if self.search.is_some() && self.items.len() != self.all.len() { format!("{} of {}", count, self.all.len()) } else { count };
        draw_text(fb, fonts, &small, &count, f.min.x + px(MARGIN), baseline, None, GRAY06);
        let pages = self.pages();
        if pages > 1 {
            if let Some((prev, next)) = self.footer_arrows() {
                let label = format!("{} / {}", self.page + 1, pages);
                let mid = (prev.max.x + next.min.x) / 2;
                draw_text_centered(fb, fonts, &small, &label, mid, baseline, BLACK);
                for (r, hit, icon, enabled) in [(prev, Hit::PagePrev, "triangle-left", self.page > 0),
                                                (next, Hit::PageNext, "triangle-right", self.page + 1 < pages)] {
                    let active = self.is_pressed(&hit);
                    if active {
                        rounded(fb, &r, r.height() as i32 / 2, BLACK, None);
                    }
                    draw_icon(fb, icon, px(34.0), r.center(), if active { WHITE } else if enabled { BLACK } else { GRAY12 });
                }
            }
        }
    }

    /// A floating card: white, outlined, with a soft shadow below.
    fn card(&self, fb: &mut dyn Framebuffer, r: &Rectangle, radius: i32) {
        let shadow = rect![r.min.x + px(4.0), r.min.y + px(10.0), r.max.x + px(4.0), r.max.y + px(10.0)];
        rounded(fb, &shadow, radius, GRAY13, None);
        rounded(fb, r, radius, WHITE, None);
        outline(fb, r, radius, px(3.0), BLACK);
    }

    #[allow(clippy::too_many_arguments)]
    fn button(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, icon: Option<&str>, label: &str,
              filled: bool, pressed: bool, enabled: bool) {
        let dark = filled != pressed;
        if dark {
            rounded(fb, r, px(22.0), BLACK, None);
        } else {
            rounded(fb, r, px(22.0), WHITE, None);
            outline(fb, r, px(22.0), px(2.5), if enabled { BLACK } else { GRAY10 });
        }
        let fg: Color = if dark { WHITE } else if enabled { BLACK } else { GRAY10 };
        let style = sans(72);
        let tw = if label.is_empty() { 0 } else { text_width(fonts, &style, label) };
        // A narrow button (the sheet's five on the Voyage's 1072 px): the label without its icon.
        let icon = icon.filter(|_| tw == 0 || px(44.0) + px(16.0) + tw <= r.width() as i32 - 2 * px(14.0));
        let iw = if icon.is_some() { px(44.0) } else { 0 };
        let gap = if icon.is_some() && tw > 0 { px(16.0) } else { 0 };
        let x = r.center().x - (iw + gap + tw) / 2;
        if let Some(icon) = icon {
            draw_icon(fb, icon, px(44.0), pt!(x + iw / 2, r.center().y), fg);
        }
        if tw > 0 {
            draw_label(fb, fonts, &style, label, r, x + iw + gap, fg);
        }
    }

    fn render_bar(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, b: Rectangle) {
        self.card(fb, &b, px(40.0));
        if self.selecting {
            let buttons = self.bar_buttons();
            let label = sans(60);
            for (i, r) in buttons.iter().enumerate() {
                let (icon, text, act) = BAR_ACTS[i];
                let enabled = self.bar_enabled(act);
                let pressed = self.is_pressed(&Hit::BarAct(i));
                if pressed {
                    rounded(fb, &rect![r.min.x + px(6.0), r.min.y, r.max.x - px(6.0), r.max.y], px(24.0), BLACK, None);
                }
                let fg = if pressed { WHITE } else if enabled { BLACK } else { GRAY10 };
                let cy = if text.is_empty() { r.center().y } else { r.min.y + px(48.0) };
                draw_icon(fb, icon, px(50.0), pt!(r.center().x, cy), fg);
                if !text.is_empty() {
                    draw_text_centered(fb, fonts, &label, text, r.center().x, r.max.y - px(22.0), fg);
                }
                if i > 0 {
                    vline(fb, r.min.x, r.min.y + px(26.0), r.max.y - px(26.0), px(2.0), GRAY12);
                }
            }
            return;
        }
        let title = bold(76);
        let sub = sans(62);
        let x = b.min.x + px(44.0);
        if let Some(job) = &self.job {
            draw_label(fb, fonts, &title, &job.label, &b, x, BLACK);
            return;
        }
        let Some(clip) = &self.clip else { return };
        let buttons = self.bar_buttons();
        let max = buttons[0].min.x - px(20.0) - x;
        let n = clip.paths.len();
        let what = if n == 1 {
            clip.paths[0].file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            format!("{} items", n)
        };
        draw_text(fb, fonts, &title, &format!("{} {}", if clip.cut { "Move" } else { "Copy" }, what), x, b.min.y + px(68.0), Some(max), BLACK);
        draw_text(fb, fonts, &sub, "Open a folder, then Paste", x, b.min.y + px(118.0), Some(max), GRAY06);
        self.button(fb, fonts, &buttons[0], None, "Cancel", false, self.is_pressed(&Hit::PasteCancel), true);
        self.button(fb, fonts, &buttons[1], Some("clipboard-paste"), "Paste", true, self.is_pressed(&Hit::PasteHere), true);
    }

    fn render_sheet(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let Some(entry) = self.sheet.as_ref().and_then(|p| self.entry(p)) else { return };
        let s = self.sheet_rect();
        self.card(fb, &s, px(48.0));
        // The grip.
        let grip = rect![s.center().x - px(46.0), s.min.y + px(22.0), s.center().x + px(46.0), s.min.y + px(32.0)];
        rounded(fb, &grip, px(5.0), GRAY08, None);

        let cover = self.sheet_cover();
        let (cw, ch) = (cover.width() - px(8.0) as u32, cover.height() - px(8.0) as u32);
        let meta: Option<Meta> = self.thumbs.get(&entry.path, entry.kind, cw, ch);
        match meta.as_ref().and_then(|m| m.cover.as_ref()) {
            Some(pixmap) => {
                let pt = pt!(cover.center().x - pixmap.width as i32 / 2, cover.center().y - pixmap.height as i32 / 2);
                fb.draw_pixmap(pixmap, pt);
                outline(fb, &rect![pt.x, pt.y, pt.x + pixmap.width as i32, pt.y + pixmap.height as i32], px(6.0), px(2.0), BLACK);
            },
            None => {
                outline(fb, &cover, px(20.0), px(2.0), GRAY10);
                self.draw_kind_icon(fb, fonts, entry, px(200.0), cover.center());
            },
        }

        let close = self.sheet_close();
        if self.is_pressed(&Hit::SheetClose) {
            rounded(fb, &close, close.height() as i32 / 2, BLACK, None);
        }
        draw_icon(fb, "close", px(50.0), close.center(), if self.is_pressed(&Hit::SheetClose) { WHITE } else { BLACK });

        let x = cover.max.x + px(48.0);
        let right = s.max.x - px(52.0);
        let name_style = bold(90);
        draw_text(fb, fonts, &name_style, &entry.name, x, s.min.y + px(126.0), Some(close.min.x - px(10.0) - x), BLACK);
        let mut sub = vec![files::type_name(entry)];
        sub.push(if entry.is_dir { entry.summary() } else { files::human_size(entry.size) });
        if let Some((w, h)) = meta.as_ref().and_then(|m| m.dims) {
            sub.push(format!("{} × {}", w, h));
        }
        draw_text(fb, fonts, &sans(68), &sub.join(" · "), x, s.min.y + px(196.0), Some(right - x), GRAY06);
        hline(fb, x, right, s.min.y + px(240.0), px(2.0), GRAY12);

        let mut rows: Vec<(&str, &str, String)> = vec![("calendar", "Modified", files::date(entry.modified))];
        if entry.is_dir {
            rows.push(("info", "Items", entry.items.map_or("—".to_string(), |n| n.to_string())));
        } else {
            rows.push(("info", "Size", format!("{} bytes", files::grouped(entry.size))));
        }
        if let Some(author) = meta.as_ref().and_then(|m| m.author.clone()) {
            rows.push(("file", "Author", author));
        } else if let Some(title) = meta.as_ref().and_then(|m| m.title.clone()) {
            rows.push(("file", "Title", title));
        } else {
            let parent = entry.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            rows.push(("folder", "Folder", parent));
        }
        let h = px(LIST_ROW_SMALL_HEIGHT);
        for (k, (icon, name, value)) in rows.iter().enumerate() {
            let row = rect![x, s.min.y + px(258.0) + k as i32 * h, right, s.min.y + px(258.0) + (k as i32 + 1) * h];
            ListRow::new(name).icon(icon).value(value.as_str()).size(RowSize::Small).margin(0)
                .separator(Separator::None).draw(fb, fonts, &row);
        }

        let buttons = self.sheet_buttons();
        hline(fb, s.min.x + px(52.0), s.max.x - px(52.0), buttons[0].min.y - px(36.0), px(2.0), GRAY12);
        for (i, r) in buttons.iter().enumerate() {
            let (icon, text, act) = SHEET_ACTS[i];
            let text = if act == Act::Open && entry.is_dir { "Open" } else { text };
            let enabled = act != Act::Open || entry.kind.opens_here() || looks_like_text(&entry.path)
                || Opener::of(&entry.path).is_some();
            self.button(fb, fonts, r, Some(icon), text, i == 0 && enabled, self.is_pressed(&Hit::SheetAct(i)), enabled);
        }
    }

    fn render_dialog(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        if let Some(d) = &self.dialog {
            d.render(fb, fonts, self.dialog_place());
        }
    }
}

/// No extension we know, but text inside (a README, a config file): the first bytes
/// are valid UTF-8 without NUL.
fn looks_like_text(path: &Path) -> bool {
    use std::io::Read;
    if !files::extension(path).is_empty() && Kind::of(path, false) != Kind::Other {
        return Kind::of(path, false) == Kind::Text;
    }
    let mut buf = [0u8; 512];
    let Ok(n) = fs::File::open(path).and_then(|mut f| f.read(&mut buf)) else { return false };
    n > 0 && !buf[..n].contains(&0) && (std::str::from_utf8(&buf[..n]).is_ok() || n == buf.len())
}

impl View for App {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let handled = match *evt {
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                self.finger(status, position, context, rq);
                true
            },
            Event::Gesture(GestureEvent::Tap(p)) => {
                if let Some(v) = self.viewer.as_mut() {
                    let out = v.tap(p, &mut context.fonts);
                    self.viewer_out(out, rq);
                } else {
                    self.tap(p, context, rq);
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(p, _)) => {
                if self.viewer.is_none() {
                    self.hold(p, context, rq);
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, .. }) => {
                if let Some(v) = self.viewer.as_mut() {
                    let out = v.swipe(dir, &mut context.fonts);
                    self.viewer_out(out, rq);
                } else if self.dialog.is_none() && self.menu.is_none() {
                    match dir {
                        Dir::North => self.turn_page(true, rq),
                        Dir::South => self.turn_page(false, rq),
                        Dir::East if self.sheet.is_none() && !self.selecting => {
                            if let Some(parent) = self.parent() {
                                self.navigate(parent);
                                self.redraw(rq);
                            }
                        },
                        _ => (),
                    }
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed | ButtonStatus::Repeated, .. }) => {
                if let Some(v) = self.viewer.as_mut() {
                    let out = v.button(code, &mut context.fonts);
                    self.viewer_out(out, rq);
                } else {
                    match code {
                        ButtonCode::Forward => self.turn_page(true, rq),
                        ButtonCode::Backward => self.turn_page(false, rq),
                        _ => (),
                    }
                }
                true
            },
            // The emulator's PC keyboard and scripted typing.
            Event::Keyboard(KeyboardEvent::Append(c)) => {
                self.type_char(c, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Submit) => {
                self.submit(rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { dir, .. }) => {
                if dir == LinearDir::Backward { self.edit(rq, Field::backspace) } else { self.edit(rq, Field::delete) }
                true
            },
            Event::Keyboard(KeyboardEvent::Move { dir, .. }) => {
                if dir == LinearDir::Backward { self.edit(rq, Field::left) } else { self.edit(rq, Field::right) }
                true
            },
            Event::Back => {
                self.back(rq);
                true
            },
            Event::Thumbnail(ref path) => {
                if self.viewer.is_none() {
                    if self.sheet.as_ref() == Some(path) {
                        rq.add(RenderData::new(self.id, self.sheet_rect(), UpdateMode::Gui));
                    } else if self.layout == Layout::Grid {
                        let range = self.page_items();
                        if let Some(k) = self.items[range.clone()].iter().position(|e| &e.path == path) {
                            rq.add(RenderData::new(self.id, self.item_rect(k), UpdateMode::Gui));
                        }
                    }
                }
                true
            },
            Event::Finished => {
                if let Some(job) = self.job.take() {
                    if let Some(msg) = job.result.lock().unwrap().take() {
                        self.notify(msg);
                    }
                    self.reload();
                    if self.viewer.is_none() {
                        self.redraw(rq);
                    }
                }
                true
            },
            Event::ClockTick => {
                rq.add(RenderData::new(self.id, self.regions().status, UpdateMode::Gui));
                true
            },
            _ => false,
        };
        if self.pending_submit {
            self.pending_submit = false;
            self.confirm_dialog(context);
            self.redraw(rq);
        }
        handled
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let r = self.regions();
        if r.status.overlaps(&rect) {
            self.render_status(fb, fonts, r.status);
        }
        if let Some(v) = &self.viewer {
            if v.rect().overlaps(&rect) {
                v.render(fb, fonts);
            }
            return;
        }
        if r.header.overlaps(&rect) {
            self.render_header(fb, fonts, r.header);
        }
        if r.crumbs.overlaps(&rect) {
            self.render_crumbs(fb, fonts, r.crumbs);
        }
        // From the breadcrumb to the bottom (or the keyboard): the list, its footer, the bar.
        let bottom = self.kbd.as_ref().map_or(self.rect.max.y, |k| k.rect.min.y);
        let lower = rect![self.rect.min.x, r.crumbs.max.y, self.rect.max.x, bottom];
        if let Some(area) = lower.intersection(&rect) {
            fb.draw_rectangle(&area, WHITE);
            self.render_body(fb, fonts, r.body, &rect);
            if let Some(f) = r.footer {
                self.render_footer(fb, fonts, f);
            }
            if let Some(b) = r.bar {
                self.render_bar(fb, fonts, b);
            }
        }
        if self.sheet.is_some() && self.sheet_rect().overlaps(&rect) {
            self.render_sheet(fb, fonts);
        }
        if let Some(menu) = &self.menu {
            menu.render(fb, fonts);
        }
        if let Some(kbd) = &self.kbd {
            if kbd.rect.overlaps(&rect) {
                kbd.render(fb, fonts, rect);
            }
        }
        if self.dialog.is_some() {
            self.render_dialog(fb, fonts);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        // The status bar and the header are drawn whole.
        let r = self.regions();
        let mut out = rect.intersection(&self.rect).unwrap_or(*rect);
        for section in [r.status, r.header] {
            if section.overlaps(rect) {
                out.absorb(&section);
            }
        }
        out
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        if self.kbd.is_some() {
            self.kbd = None;
            self.set_keyboard(true);
        }
        self.refilter();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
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

impl ui::app::App for App {
    fn name(&self) -> &str { TITLE }
    fn on_quit(&mut self) { self.save(); }

    /// The screen left while the Kindle sleeps: a folder.
    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let r = fb.rect();
        fb.draw_rectangle(&r, WHITE);
        draw_icon(fb, "folder", px(200.0), pt!(r.center().x, r.center().y - px(200.0)), BLACK);
        let style = bold(140);
        let baseline = centered_baseline(fonts, &style, &r);
        draw_text_centered(fb, fonts, &style, TITLE, r.center().x, baseline + px(40.0), BLACK);
        draw_text_centered(fb, fonts, &sans(80), "Sleeping", r.center().x, baseline + px(160.0), GRAY10);
    }
}

/// The trash: Titos', `documents/.trash` (Titos empties it too), when there's a `documents`
/// folder; what an older File Manager put in `<home>/.trash` is moved there.
fn trash_dir(home: &Path) -> PathBuf {
    let documents = home.join("documents");
    if !documents.is_dir() {
        return home.join(".trash");
    }
    let trash = documents.join(".trash");
    let old = home.join(".trash");
    if let Ok(entries) = fs::read_dir(&old) {
        fs::create_dir_all(&trash).ok();
        for entry in entries.flatten() {
            let dest = files::free_name(&trash, &entry.file_name().to_string_lossy());
            fs::rename(entry.path(), dest).ok();
        }
        fs::remove_dir(&old).ok();
    }
    trash
}
