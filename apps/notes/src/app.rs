//! The root view: the notes as cards, the Markdown viewer and the editor. Every screen
//! has Titos' chrome: a status bar (clock, battery), then a header with the way out on
//! the left (home on the list, back elsewhere), a title and a few icons. Draws itself by
//! regions (status, header, body, footer) so that typing only refreshes the text area.
//! The editor has a formatting bar and its own keyboard (`kbd`); its text is laid out by
//! `rich` (formatted Markdown).

use std::fs;
use std::path::{Path, PathBuf};
use ui::color::{Color, BLACK, WHITE, GRAY04, GRAY06, GRAY07, GRAY08, GRAY10, GRAY12, GRAY13, GRAY14};
use ui::context::Context;
use ui::device::CURRENT_DEVICE;
use ui::font::{font_from_style, Family, Fonts, RenderPlan, Style, Variant};
use std::cell::RefCell;
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::fxhash::FxHashMap;
use ui::geom::{Dir, LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use ui::view::{Bus, Event, Hub, Id, KeyboardEvent, RenderData, RenderQueue, TextKind, View, ID_FEEDER};
use ui::{pt, rect};
use crate::editor::{EditKind, Editor};
use ui::kbd::{Enter, Kbd, Mode, Out};
use crate::rich::{self, Kind, Look, Size};
use crate::markdown::{self, BlockKind, SpanStyle};
use crate::store::{self, Folder, Note, Rescue, Store};
use crate::ui::*;
use ui::widgets::{self, Dialog, DialogHit, Header, HeaderHit, HeaderItem, Menu, MenuHit, MenuItem, Place};
use ui::picker::{DateTimePicker, PickerHit};
use ui::calendar::event::{Event as CalendarEvent, EventTime, Reminders, Source};
use ui::calendar::store::{self as calendar_store, Store as Calendar};
use ui::chrono::{Local, NaiveDateTime};

// Text styles, the same as Titos' home screen (sizes in tenths of a point).
// The notes' text (viewer and editor).
const BODY_SIZE: u32 = 84;
// The status bar, menus, dialogs.
const UI_SIZE: u32 = 66;
const SMALL_SIZE: u32 = 60;
const EMPTY_SIZE: u32 = 68;
const CARD_TITLE_SIZE: u32 = 72;
const CARD_SIZE: u32 = 62;
// Titos' tabs.
const CHIP_SIZE: u32 = 64;
const PREFS_PATH: &str = "notes.prefs";
// What Copy and Cut took, kept for the next time Notes opens.
const CLIPBOARD_PATH: &str = "clipboard.txt";
// After this long without a key, the text typed with the fast waveform is redrawn in grays.
const TYPING_PAUSE: std::time::Duration = std::time::Duration::from_millis(1000);

// Geometry, in pixels at 300 DPI (Titos': status bar, header, margins).
const STATUS_H: f32 = widgets::STATUS_BAR_HEIGHT;
const MARGIN: f32 = 34.0;
const GAP: f32 = 26.0;
// Cards: as high as their text, up to CARD_LINES lines of it.
const CARD_PAD: f32 = 26.0;
const CARD_LINES: usize = 8;
const CARD_MIN_H: f32 = 170.0;
// Below the text: the date, and the ticked tasks.
const CARD_FOOT: f32 = 72.0;
const SECTION_H: f32 = 64.0;
// The row of filter chips (all, checklists, labels) above the cards.
const CHIPS_H: f32 = 92.0;
// The page indicator, at the bottom of the list and the viewer.
const PAGER_H: f32 = 64.0;
const FMT_H: f32 = 96.0;
// Above the first line of the editor's text.
const TEXT_TOP: f32 = 24.0;

fn body_style() -> ui::font::Style {
    sans(BODY_SIZE)
}

fn editor_features() -> Vec<String> {
    vec!["-kern".to_string(), "-liga".to_string()]
}

// The folder listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    All,
    Trash,
}

// What the chips show of all the notes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Filter {
    All,
    Checklists,
    Label(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfirmKind {
    Trash,
    DeleteForever,
    // Every note of the trash (no path).
    EmptyTrash,
    // The last of `rescues`: opened in the editor.
    Restore,
    // Not restored: deleted, or kept for the next start.
    DiscardRescue,
}

// Indices are into the notes of the current tab's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    New,
    Search,
    CloseSearch,
    Quit,
    Back,
    Edit,
    Delete,
    Done,
    ToggleTelex,
    ToggleKeyboard,
    Confirm(bool),
    Tab(Tab),
    // An index into `filters()`.
    Filter(usize),
    // The chips that don't fit, in a menu.
    MoreFilters,
    Pin(usize),
    // A reminder for the note (in the calendar): from its card, its page, the editor.
    Remind(usize),
    RemindViewing,
    RemindEditing,
    Trash(usize),
    Restore(usize),
    DeleteForever(usize),
    EmptyTrash,
    // The editor's.
    Format(Fmt),
    EditorMore,
    PinEditing,
    TrashEditing,
    // The selection's menu.
    Cut,
    Copy,
    Paste,
    SelectAll,
}

// The formatting bar's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fmt {
    Heading,
    Bold,
    Italic,
    Strike,
    Bullet,
    Numbered,
    Task,
    Undo,
    Redo,
}

type Popup = Menu<Action>;
type Confirm = Dialog<(PathBuf, ConfirmKind)>;

/// Asks before moving the note titled `title` to the trash, deleting or restoring it (or what
/// `title` says, for the whole trash).
fn confirm(path: PathBuf, title: &str, kind: ConfirmKind) -> Confirm {
    let (question, verb) = match kind {
        ConfirmKind::Trash => ("Move to the trash?", "Move"),
        ConfirmKind::DeleteForever => ("Delete forever?", "Delete"),
        ConfirmKind::Restore => ("Restore an unsaved note?", "Restore"),
        ConfirmKind::DiscardRescue => ("Delete the unsaved note?", "Delete"),
        ConfirmKind::EmptyTrash => ("Empty the trash?", "Empty"),
    };
    let message = match kind {
        ConfirmKind::EmptyTrash => title.to_string(),
        ConfirmKind::Restore => format!("“{}” couldn't be saved last time.", title),
        ConfirmKind::DiscardRescue => format!("“{}” is deleted forever. Cancel keeps it for the next time Notes opens.", title),
        _ => format!("“{}”", title),
    };
    Dialog::new(question, message, verb, (path, kind))
}

// The cards of a page.
enum Item {
    Section(&'static str, i32),
    Card(usize, Rectangle),
}

// A card's text, shaped (positions relative to the card).
struct CardLine {
    baseline: i32,
    x: i32,
    prefix: Option<RenderPlan>,
    plan: RenderPlan,
    task: Option<bool>,
}

struct CardLayout {
    title: RenderPlan,
    title_baseline: i32,
    lines: Vec<CardLine>,
    // The date (left) and the ticked tasks (right), on the last line.
    date: RenderPlan,
    progress: Option<RenderPlan>,
    box_size: i32,
    x_height: i32,
}

// FAT keeps modification times to 2 s: the text's hash tells edits apart.
type CardKey = (u64, bool, i32, i32);

// A laid out line of the Markdown viewer.
struct Run {
    x: i32,
    text: String,
    family: Family,
    variant: Variant,
    size: u32,
    color: Color,
    strike: bool,
    underline: bool,
}

enum Deco {
    None,
    Bullet(i32),
    Number(i32, String),
    Task { x: i32, done: bool },
    Quote,
    Rule,
    Code,
}

struct VLine {
    height: i32,
    ascent: i32,
    runs: Vec<Run>,
    deco: Deco,
    // Source line of a task item: tapping the line ticks it.
    task: Option<usize>,
}

struct ListState {
    query: Option<Editor>,
}

struct ViewState {
    path: PathBuf,
    text: String,
    lines: Vec<VLine>,
    pages: Vec<(usize, usize)>,
    page: usize,
}

struct EditState {
    path: Option<PathBuf>,
    editor: Editor,
    layout: rich::Layout,
    // The first line shown.
    top: usize,
    advances: FxHashMap<(Look, char), i32>,
    cursor_line: usize,
    cursor_x: i32,
    // When the note was last saved (HH:MM).
    saved: Option<String>,
    // The title and save state the header shows: it's redrawn when they change.
    header_key: String,
    // The copy written elsewhere of these changes, while they can't be saved: it goes once
    // they are.
    rescue: Option<Rescue>,
}

enum Screen {
    List(ListState),
    View(ViewState),
    Edit(EditState),
}

struct Regions {
    // Clock and battery, as on Titos' home screen.
    status: Rectangle,
    // Back (or home), title, icons; the search field while searching.
    header: Rectangle,
    // The filter chips of all the notes.
    chips: Option<Rectangle>,
    body: Rectangle,
    // The editor's formatting bar, above the keyboard.
    footer: Option<Rectangle>,
}

pub struct NotesApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    store: Store,
    hub: Hub,
    // Whether the last save failed: said once, not at every minute's autosave.
    save_failed: bool,
    // Where the changes go when they can't be saved, and those found there at the start, to
    // offer one after the other (from the last).
    rescue_dirs: Vec<PathBuf>,
    rescues: Vec<Rescue>,
    active: Vec<Note>,
    // Read when the trash is shown (`Tab::Trash`), else only counted.
    trashed: Vec<Note>,
    trash_count: usize,
    screen: Screen,
    tab: Tab,
    filter: Filter,
    page: usize,
    popup: Option<Popup>,
    confirm: Option<Confirm>,
    // The calendar, which keeps the notes' reminders (shared with Calendar), and the picker
    // of a note's reminder (for the note at that path).
    calendar: Calendar,
    picker: Option<DateTimePicker<PathBuf>>,
    telex: bool,
    // Card layouts, by note path.
    cards: RefCell<FxHashMap<PathBuf, (CardKey, CardLayout)>>,
    // The last key typed in the editor (drawn with the fast waveform).
    last_key: Option<std::time::Instant>,
    // The editor rows drawn with the fast waveform since the last pause.
    typed: Option<Rectangle>,
    // A note was written since the notes were listed.
    stale: bool,
    kbd: Option<Kbd>,
    // The typing pause's timer: one thread, told each key's time (`typing_timer`), rather
    // than a thread per key.
    typing: Option<std::sync::mpsc::Sender<std::time::Instant>>,
    // What Copy and Cut took (read from CLIPBOARD_PATH at the first Paste).
    clipboard: Option<String>,
    // The finger that holds and slides over the editor's text, selecting, and the word it
    // held first (byte range): the selection always has it.
    drag: Option<(i32, usize, usize)>,
    // Whether Undo and Redo were drawn available, in the formatting bar.
    history_drawn: std::cell::Cell<(bool, bool)>,
}

/// A thread that sends `Event::Update(Gui)` once `TYPING_PAUSE` has passed since the last
/// time it was told: keys typed meanwhile push the deadline back.
fn typing_timer(hub: Hub) -> std::sync::mpsc::Sender<std::time::Instant> {
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = std::sync::mpsc::channel::<std::time::Instant>();
    std::thread::spawn(move || {
        while let Ok(mut last) = rx.recv() {
            loop {
                match rx.recv_timeout((last + TYPING_PAUSE).saturating_duration_since(std::time::Instant::now())) {
                    Ok(next) => last = next,
                    Err(RecvTimeoutError::Timeout) => {
                        if hub.send(Event::Update(UpdateMode::Gui)).is_err() {
                            return;
                        }
                        break;
                    },
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
    tx
}

impl NotesApp {
    /// `rescue_dirs`: where a note that can't be saved goes, and is looked for now.
    pub fn new(store: Store, rescue_dirs: Vec<PathBuf>, hub: &Hub, context: &mut Context) -> NotesApp {
        let rect = context.fb.rect();
        let telex = fs::read_to_string(PREFS_PATH).map(|s| !s.contains("telex=off")).unwrap_or(true);
        let mut app = NotesApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            store,
            hub: hub.clone(),
            save_failed: false,
            rescues: Rescue::list(&rescue_dirs),
            rescue_dirs,
            active: Vec::new(),
            trashed: Vec::new(),
            trash_count: 0,
            screen: Screen::List(ListState { query: None }),
            tab: Tab::All,
            filter: Filter::All,
            page: 0,
            popup: None,
            confirm: None,
            calendar: open_calendar(),
            picker: None,
            telex,
            cards: RefCell::new(FxHashMap::default()),
            last_key: None,
            typed: None,
            stale: false,
            kbd: None,
            typing: None,
            clipboard: None,
            drag: None,
            history_drawn: std::cell::Cell::new((false, false)),
        };
        app.reload_notes();
        app.offer_rescue();
        app
    }

    fn notify(&self, msg: impl Into<String>) {
        self.hub.send(Event::Notify(msg.into())).ok();
    }

    /// On the list: asks whether to restore the next note that couldn't be saved last time.
    fn offer_rescue(&mut self) {
        self.ask_rescue(ConfirmKind::Restore);
    }

    fn ask_rescue(&mut self, kind: ConfirmKind) {
        let Some(rescue) = self.rescues.last() else { return };
        match self.store.load(&rescue.path) {
            Ok(text) => {
                let title = store::title_of(&text).unwrap_or_else(|| "Untitled".to_string());
                self.confirm = Some(confirm(rescue.path.clone(), &title, kind));
            },
            Err(e) => {
                eprintln!("{:#}", e);
                self.rescues.pop();
            },
        }
    }

    /// Opens the rescued note `rescue` in the editor, not saved yet: the copy goes with the
    /// first save, and is still there if that fails too.
    fn restore(&mut self, rescue: Rescue, rq: &mut RenderQueue, context: &mut Context) {
        let text = match self.store.load(&rescue.path) {
            Ok(text) => text,
            Err(e) => {
                self.notify(format!("Can't restore the note: {:#}.", e));
                return self.open_list(rq);
            },
        };
        self.edit_text(rescue.target(), text, rq, context);
        if let Screen::Edit(es) = &mut self.screen {
            es.editor.dirty = true;
            es.rescue = Some(rescue);
            es.header_key = edit_status(es);
        }
        self.save_or_notify();
    }

    fn pad(&self) -> i32 {
        px(MARGIN)
    }

    fn keyboard_top(&self) -> Option<i32> {
        self.kbd.as_ref().map(|k| k.rect.min.y)
    }

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = r.min.y + px(STATUS_H);
        let head = status + px(widgets::HEADER_HEIGHT);
        let bottom = self.keyboard_top().unwrap_or(r.max.y);
        let (body_bottom, footer) = match (&self.screen, self.keyboard_top()) {
            (Screen::Edit(_), Some(kb)) => (kb - px(FMT_H), Some(rect![r.min.x, kb - px(FMT_H), r.max.x, kb])),
            _ => (bottom, None),
        };
        let chips = (matches!(self.screen, Screen::List(_)) && self.tab == Tab::All && self.filters().len() > 1)
            .then(|| rect![r.min.x, head, r.max.x, head + px(CHIPS_H)]);
        let top = chips.map_or(head, |c| c.max.y);
        Regions {
            status: rect![r.min.x, r.min.y, r.max.x, status],
            header: rect![r.min.x, status, r.max.x, head],
            chips,
            body: rect![r.min.x, top, r.max.x, body_bottom],
            footer,
        }
    }

    // ---------------------------------------------------------------- the list's notes

    fn current(&self) -> &Vec<Note> {
        match self.tab {
            Tab::All => &self.active,
            Tab::Trash => &self.trashed,
        }
    }

    fn query(&self) -> Option<&Editor> {
        match &self.screen {
            Screen::List(ls) => ls.query.as_ref(),
            _ => None,
        }
    }

    /// The indices (into `current()`) of the notes shown.
    fn shown(&self) -> Vec<usize> {
        let notes = self.current();
        let folded = self.query().map(|q| store::fold(&q.text)).unwrap_or_default();
        let filter = if self.tab == Tab::All { &self.filter } else { &Filter::All };
        (0..notes.len()).filter(|&i| {
            let n = &notes[i];
            let kept = match filter {
                Filter::All => true,
                Filter::Checklists => n.tasks > 0,
                Filter::Label(l) => n.has_label(l),
            };
            kept && (folded.trim().is_empty() || n.matches(&folded))
        }).collect()
    }

    /// The filters offered: all the notes, the checklists (if any), the labels (`#words`).
    fn filters(&self) -> Vec<Filter> {
        let mut filters = vec![Filter::All];
        if self.active.iter().any(|n| n.tasks > 0) {
            filters.push(Filter::Checklists);
        }
        let mut labels: Vec<String> = Vec::new();
        for note in &self.active {
            for label in &note.labels {
                if !labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
                    labels.push(label.clone());
                }
            }
        }
        labels.sort_by_cached_key(|l| store::fold(l));
        filters.extend(labels.into_iter().map(Filter::Label));
        filters
    }

    fn filter_name(filter: &Filter) -> String {
        match filter {
            Filter::All => "All".to_string(),
            Filter::Checklists => "Checklists".to_string(),
            Filter::Label(l) => format!("#{}", l),
        }
    }

    /// The chips that fit on their row (the current filter always does), then "+N" for
    /// the others: (rect, action, text, selected).
    fn filter_chips(&self, fonts: &mut Fonts) -> Vec<(Rectangle, Action, String, bool)> {
        let Some(row) = self.regions().chips else { return Vec::new() };
        let filters = self.filters();
        let (pad, gap, h) = (px(26.0), px(14.0), px(60.0));
        let (x0, x1) = (row.min.x + px(MARGIN), row.max.x - px(MARGIN));
        let cy = row.center().y + px(6.0);
        let width = |fonts: &mut Fonts, f: &Filter| text_width(fonts, &bold(CHIP_SIZE), &Self::filter_name(f)) + 2 * pad;
        let widths: Vec<i32> = filters.iter().map(|f| width(fonts, f)).collect();
        let more_w = text_width(fonts, &bold(CHIP_SIZE), "+99") + 2 * pad;
        // Which ones fit: in order, keeping room for "+N" (and for the current one).
        let current = filters.iter().position(|f| *f == self.filter).unwrap_or(0);
        let total: i32 = widths.iter().sum::<i32>() + gap * (widths.len() as i32 - 1);
        let mut shown: Vec<usize> = (0..filters.len()).collect();
        if total > x1 - x0 {
            let budget = x1 - x0 - more_w - gap - if current > 0 { widths[current] + gap } else { 0 };
            let mut used = 0;
            shown = (0..filters.len()).take_while(|&i| {
                used += widths[i] + gap;
                used <= budget
            }).collect();
            if !shown.contains(&current) {
                shown.push(current);
            }
        }
        let mut chips = Vec::new();
        let mut x = x0;
        for &i in &shown {
            chips.push((rect![x, cy - h / 2, x + widths[i], cy + h / 2], Action::Filter(i),
                        Self::filter_name(&filters[i]), i == current));
            x += widths[i] + gap;
        }
        let hidden = filters.len() - shown.len();
        if hidden > 0 {
            let text = format!("+{}", hidden);
            let w = text_width(fonts, &bold(CHIP_SIZE), &text) + 2 * pad;
            chips.push((rect![x, cy - h / 2, x + w, cy + h / 2], Action::MoreFilters, text, false));
        }
        chips
    }

    /// Columns of cards: two, three in landscape.
    fn columns(&self) -> usize {
        if self.rect.width() > self.rect.height() { 3 } else { 2 }
    }

    fn card_width(&self) -> i32 {
        let n = self.columns() as i32;
        (self.rect.width() as i32 - 2 * px(MARGIN) - (n - 1) * px(GAP)) / n
    }

    /// The pages of cards, two (or three) by row: pinned notes first (in all notes), then the others.
    fn grid_pages(&self) -> Vec<Vec<Item>> {
        let body = self.regions().body;
        let shown = self.shown();
        let notes = self.current();
        let groups: Vec<(Option<&'static str>, Vec<usize>)> = if self.tab == Tab::All && shown.iter().any(|&i| notes[i].pinned) {
            let (pinned, others): (Vec<usize>, Vec<usize>) = shown.iter().partition(|&&i| notes[i].pinned);
            let mut groups = vec![(Some("Pinned"), pinned)];
            if !others.is_empty() {
                groups.push((Some("Others"), others));
            }
            groups
        } else {
            vec![(None, shown)]
        };

        let (cw, gap, margin) = (self.card_width(), px(GAP), px(MARGIN));
        let top = body.min.y + px(24.0);
        let bottom = body.max.y - px(PAGER_H);
        let mut pages = vec![Vec::new()];
        // The bottom of each column: a card goes in the shortest one.
        let mut cols = vec![top; self.columns()];
        for (title, indices) in groups {
            if let Some(title) = title {
                let mut y = cols.iter().copied().max().unwrap_or(top);
                if y + px(SECTION_H) + px(CARD_MIN_H) > bottom && y > top {
                    pages.push(Vec::new());
                    y = top;
                }
                pages.last_mut().unwrap().push(Item::Section(title, y));
                cols.fill(y + px(SECTION_H));
            }
            for i in indices {
                let h = card_height(&notes[i], cw);
                let mut col = (0..cols.len()).min_by_key(|&c| cols[c]).unwrap_or(0);
                if cols[col] + h > bottom && cols[col] > top {
                    pages.push(Vec::new());
                    cols.fill(top);
                    col = 0;
                }
                let (x, y) = (self.rect.min.x + margin + col as i32 * (cw + gap), cols[col]);
                // Alone and still too high (landscape with the keyboard up, on the Voyage's 1072
                // px): a shorter card, showing the lines that fit, rather than one under the keyboard.
                let h = if y + h > bottom { (bottom - y).max(px(CARD_MIN_H)) } else { h };
                pages.last_mut().unwrap().push(Item::Card(i, rect![x, y, x + cw, y + h]));
                cols[col] = y + h + gap;
            }
        }
        pages
    }

    /// The header's buttons and what they do: back (or home) on the left, the actions
    /// on the right (the trash with the number of notes in it).
    fn header_buttons(&self) -> ((&'static str, Action), Vec<(HeaderItem<'static>, Action)>) {
        let searching = self.query().is_some();
        let lead = match &self.screen {
            Screen::List(_) if searching => ("arrow-left", Action::CloseSearch),
            Screen::List(_) if self.tab != Tab::All => ("arrow-left", Action::Tab(Tab::All)),
            Screen::List(_) => ("home-o", Action::Quit),
            _ => ("arrow-left", Action::Back),
        };
        let items = match &self.screen {
            Screen::List(_) if searching => Vec::new(),
            Screen::List(_) if self.tab == Tab::Trash && self.trashed.is_empty() => Vec::new(),
            Screen::List(_) if self.tab == Tab::Trash => vec![(HeaderItem::Chip { label: "Empty trash", active: false }, Action::EmptyTrash)],
            Screen::List(_) => vec![(HeaderItem::Icon("plus"), Action::New),
                                    (HeaderItem::Badge("trash", self.trash_count), Action::Tab(Tab::Trash))],
            Screen::View(_) => vec![(HeaderItem::Icon("clock"), Action::RemindViewing), (HeaderItem::Icon("edit"), Action::Edit),
                                    (HeaderItem::Icon("trash"), Action::Delete)],
            Screen::Edit(_) => vec![(HeaderItem::Icon("more"), Action::EditorMore), (HeaderItem::Icon("check"), Action::Done)],
        };
        (lead, items)
    }

    /// The header of every screen, for its layout, hit test and drawing. Its title is
    /// empty where the search field goes; the subtitle is added when drawing.
    fn header(&self) -> Header<'static> {
        let (lead, items) = self.header_buttons();
        let trash = matches!(self.screen, Screen::List(_)) && self.tab == Tab::Trash && self.query().is_none();
        Header::new(if trash { "Trash" } else { "" }).lead(lead.0).items(items.into_iter().map(|i| i.0))
    }

    /// What a tap on the header does.
    fn header_action(&self, fonts: &mut Fonts, point: Point) -> Option<Action> {
        let (lead, items) = self.header_buttons();
        match self.header().hit(fonts, &self.regions().header, point)? {
            HeaderHit::Lead => Some(lead.1),
            HeaderHit::Item(i) => items.get(i).map(|i| i.1),
        }
    }

    fn button_rect(&self, fonts: &mut Fonts, action: Action) -> Rectangle {
        let header = self.regions().header;
        match self.header_buttons().1.iter().position(|i| i.1 == action) {
            Some(i) => self.header().hit_rect(fonts, &header, HeaderHit::Item(i)),
            None => header,
        }
    }

    /// The search field, in the header of all the notes (or while searching).
    fn search_field(&self, fonts: &mut Fonts) -> Option<Rectangle> {
        if !matches!(self.screen, Screen::List(_)) || (self.tab != Tab::All && self.query().is_none()) {
            return None;
        }
        let t = self.header().layout(fonts, &self.regions().header).title;
        let h = px(72.0);
        let cy = t.center().y;
        Some(rect![t.min.x, cy - h / 2, t.max.x, cy + h / 2])
    }

    fn pager_rect(&self) -> Rectangle {
        let body = self.regions().body;
        rect![body.min.x, body.max.y - px(PAGER_H), body.max.x, body.max.y]
    }

    fn confirm_place(&self) -> Place {
        Place::Center(self.regions().body)
    }

    fn page_info(&self) -> (usize, usize) {
        match &self.screen {
            Screen::List(_) => (self.page, self.grid_pages().len()),
            Screen::View(vs) => (vs.page, vs.pages.len().max(1)),
            Screen::Edit(_) => (0, 1),
        }
    }

    // ---------------------------------------------------------------- state changes

    fn full_refresh(&self, rq: &mut RenderQueue) {
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    /// A new screen: one flash clears what the previous one left on the panel.
    fn screen_refresh(&self, rq: &mut RenderQueue) {
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
    }

    fn reload_notes(&mut self) {
        self.stale = false;
        let started = std::time::Instant::now();
        self.active = self.store.list(Folder::Notes);
        if std::env::var_os("NOTES_TRACE").is_some() {
            eprintln!("    listed {} notes in {:.1} ms", self.active.len(), started.elapsed().as_secs_f64() * 1000.0);
        }
        self.load_trash();
        if !self.filters().contains(&self.filter) {
            self.filter = Filter::All;
        }
        if matches!(self.screen, Screen::List(_)) {
            self.page = self.page.min(self.grid_pages().len() - 1);
        }
    }

    fn load_trash(&mut self) {
        self.trashed = if self.tab == Tab::Trash { self.store.list(Folder::Trash) } else { Vec::new() };
        self.trash_count = if self.tab == Tab::Trash { self.trashed.len() } else { self.store.trash_count() };
    }

    fn show_keyboard(&mut self, _context: &mut Context) {
        if self.kbd.is_none() {
            let enter = if matches!(self.screen, Screen::Edit(_)) { Enter::Newline } else { Enter::Search };
            self.kbd = Some(Kbd::new(Kbd::bottom_of(self.rect), Mode::Text).with_enter(enter).with_telex(self.telex)
                                .with_suggestions());
            self.word_changed(None);
        }
    }

    /// The word before the cursor (the note's or the search's): the keyboard's suggestions
    /// follow it, their strip redrawn through `rq` when they changed.
    fn word_changed(&mut self, rq: Option<&mut RenderQueue>) {
        let word = match &self.screen {
            Screen::Edit(es) => es.editor.word(),
            Screen::List(ListState { query: Some(q) }) => q.word(),
            _ => "",
        }.to_string();
        if let Some(kbd) = self.kbd.as_mut() {
            if kbd.set_word(&word) {
                if let Some(rq) = rq {
                    rq.add(RenderData::no_wait(self.id, kbd.strip_rect(), UpdateMode::Gui));
                }
            }
        }
    }

    fn hide_keyboard(&mut self) {
        self.kbd = None;
    }

    fn open_list(&mut self, rq: &mut RenderQueue) {
        self.hide_keyboard();
        self.popup = None;
        self.screen = Screen::List(ListState { query: None });
        if self.stale {
            self.reload_notes();
        } else {
            self.page = self.page.min(self.grid_pages().len() - 1);
        }
        self.offer_rescue();
        self.screen_refresh(rq);
    }

    fn open_view(&mut self, path: PathBuf, page: usize, rq: &mut RenderQueue, context: &mut Context) {
        self.hide_keyboard();
        self.popup = None;
        self.confirm = None;
        let text = match self.store.load(&path) {
            Ok(text) => text,
            Err(e) => {
                self.notify(format!("Can't open the note: {:#}.", e));
                return self.open_list(rq);
            },
        };
        self.screen = Screen::View(ViewState { path, text, lines: Vec::new(), pages: Vec::new(), page });
        self.layout_view(&mut context.fonts);
        self.screen_refresh(rq);
    }

    fn open_editor(&mut self, path: Option<PathBuf>, rq: &mut RenderQueue, context: &mut Context) {
        self.popup = None;
        // Unreadable, or not UTF-8: no editor that would save over the note. It stays in the
        // viewer.
        let text = match &path {
            Some(p) => match self.store.load_for_edit(p) {
                Ok(text) => text,
                Err(e) => return self.notify(format!("Can't edit: {:#}.", e)),
            },
            None => String::new(),
        };
        // A new note written while a label is chosen gets the label.
        let text = match (&path, &self.filter) {
            (None, Filter::Label(l)) if self.tab == Tab::All => format!("\n\n#{}", l),
            _ => text,
        };
        self.edit_text(path, text, rq, context);
    }

    /// The editor, on `text` (of the note at `path`, or of a new one).
    fn edit_text(&mut self, path: Option<PathBuf>, text: String, rq: &mut RenderQueue, context: &mut Context) {
        self.popup = None;
        // A rescued note is offered again on the list.
        self.confirm = None;
        let mut editor = Editor::new(text, self.telex);
        if path.is_none() {
            editor.cursor = 0;
        }
        let saved = path.as_deref().and_then(saved_time);
        self.screen = Screen::Edit(EditState {
            path,
            editor,
            layout: rich::Layout::default(),
            top: 0,
            advances: FxHashMap::default(),
            cursor_line: 0,
            cursor_x: 0,
            saved,
            header_key: String::new(),
            rescue: None,
        });
        self.typed = None;
        self.show_keyboard(context);
        self.layout_editor(&mut context.fonts);
        if let Screen::Edit(es) = &mut self.screen {
            es.header_key = edit_status(es);
        }
        self.screen_refresh(rq);
    }

    /// `--open <path>` (File Manager, through the hand-off): the file in the editor, saved in
    /// place. One that can't be written where it is is copied into the notes first; one that
    /// isn't UTF-8 text opens in the viewer.
    pub fn open_file(&mut self, path: &Path, context: &mut Context) {
        let text = match self.store.load_for_edit(path) {
            Ok(text) => text,
            Err(e) => {
                self.notify(format!("Can't edit: {:#}.", e));
                if self.store.load(path).is_ok() {
                    self.open_view(path.to_path_buf(), 0, &mut RenderQueue::new(), context);
                }
                return;
            },
        };
        let writable = fs::OpenOptions::new().append(true).open(path).is_ok();
        let path = if writable {
            path.to_path_buf()
        } else {
            match self.store.save(None, &text) {
                Ok(copy) => {
                    println!("{} is read-only: copied to {}.", path.display(), copy.display());
                    self.stale = true;
                    copy
                },
                Err(e) => return self.notify(format!("Can't open {}: it's read-only, and can't be copied into the notes: {:#}.",
                                                     path.display(), e)),
            }
        };
        self.open_editor(Some(path), &mut RenderQueue::new(), context);
    }

    /// Saves the note being edited, if it changed, saying so when it can't be: once, not at
    /// every autosave while it keeps failing. Whether nothing is left unsaved.
    fn save_or_notify(&mut self) -> bool {
        let was_failing = self.save_failed;
        match self.try_save() {
            Ok(_) => true,
            Err(e) => {
                eprintln!("Can't save the note: {:#}.", e);
                if !was_failing {
                    self.notify(format!("Can't save the note: {}. It's still here.", e));
                }
                false
            },
        }
    }

    /// Saves before Notes may go (quitting, sleeping). When that fails, the changes are
    /// written where there's room, for the next start to offer them.
    fn save_or_rescue(&mut self) {
        if self.save_or_notify() {
            return;
        }
        let Screen::Edit(es) = &mut self.screen else { return };
        match Rescue::write(&self.rescue_dirs, es.path.as_deref(), &es.editor.text) {
            Ok(rescue) => {
                eprintln!("The changes are in {}.", rescue.path.display());
                if let Some(old) = es.rescue.replace(rescue) {
                    old.remove();
                }
            },
            Err(e) => eprintln!("Can't keep a copy of the note either: {:#}.", e),
        }
    }

    /// Saves the note being edited, if it changed: its path, or why it couldn't be saved (the
    /// changes are still in the editor).
    fn try_save(&mut self) -> Result<Option<PathBuf>, ui::anyhow::Error> {
        let result = self.write_edited();
        self.save_failed = result.is_err();
        result
    }

    fn write_edited(&mut self) -> Result<Option<PathBuf>, ui::anyhow::Error> {
        if let Screen::Edit(es) = &mut self.screen {
            if !es.editor.dirty {
                return Ok(es.path.clone());
            }
            if es.path.is_none() && store::title_of(&es.editor.text).is_none() {
                return Ok(None);
            }
            let path = self.store.save(es.path.as_deref(), &es.editor.text)?;
            es.path = Some(path);
            es.editor.dirty = false;
            if let Some(rescue) = es.rescue.take() {
                rescue.remove();
            }
            es.saved = Some(ui::chrono::Local::now().format("%H:%M").to_string());
            self.stale = true;
            return Ok(es.path.clone());
        }
        Ok(None)
    }

    /// Saves before leaving the editor: on an error, says so and stays in it (`None`).
    fn save_to_leave(&mut self, hub: &Hub) -> Option<Option<PathBuf>> {
        match self.try_save() {
            Ok(path) => Some(path),
            Err(e) => {
                eprintln!("Can't save the note: {:#}.", e);
                hub.send(Event::Notify(format!("Can't save the note: {}. It's still here.", e))).ok();
                None
            },
        }
    }

    fn set_telex(&mut self, enable: bool) {
        self.telex = enable;
        match &mut self.screen {
            Screen::Edit(es) => es.editor.telex = enable,
            Screen::List(ListState { query: Some(q) }) => q.telex = enable,
            _ => (),
        }
        if let Some(kbd) = self.kbd.as_mut() {
            kbd.set_telex(enable);
        }
        // The keyboard is redrawn: the words come in the other order.
        self.word_changed(None);
        fs::write(PREFS_PATH, if enable { "telex=on\n" } else { "telex=off\n" })
            .map_err(|e| eprintln!("Can't save {}: {:#}.", PREFS_PATH, e)).ok();
    }

    fn telex_item(&self) -> (String, Action, bool) {
        ("Vietnamese typing (Telex)".to_string(), Action::ToggleTelex, self.telex)
    }

    fn show_popup(&mut self, items: Vec<(String, Action, bool)>, anchor: Rectangle, fonts: &mut Fonts) {
        let items = items.into_iter().map(|(text, action, checked)| MenuItem::new(text, action).checked(checked)).collect();
        self.popup = Some(Menu::new(items, anchor, self.rect, fonts));
    }

    fn card_popup(&mut self, i: usize, anchor: Rectangle, fonts: &mut Fonts) {
        let note = &self.current()[i];
        let items = match self.tab {
            Tab::Trash => vec![("Restore".to_string(), Action::Restore(i), false),
                               ("Delete forever".to_string(), Action::DeleteForever(i), false)],
            Tab::All => vec![(if note.pinned { "Unpin" } else { "Pin" }.to_string(), Action::Pin(i), false),
                             (self.reminder_label(&note.path), Action::Remind(i), false),
                             ("Move to trash".to_string(), Action::Trash(i), false)],
        };
        let anchor = rect![anchor.min.x, anchor.min.y + px(60.0), anchor.max.x, anchor.min.y + px(60.0)];
        self.show_popup(items, anchor, fonts);
    }

    // ---------------------------------------------------------------- reminders

    /// `notes:<file name>`: how the calendar names a note.
    fn note_url(path: &Path) -> String {
        format!("notes:{}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// When the note's reminder is (in the calendar), if it has one.
    fn reminder_of(&self, path: &Path) -> Option<NaiveDateTime> {
        self.calendar.by_source(&Self::note_url(path)).map(|e| e.start.naive())
    }

    fn reminder_label(&self, path: &Path) -> String {
        match self.reminder_of(path) {
            Some(at) => format!("Reminder: {}", at.format("%-d %b, %H:%M")),
            None => "Remind me…".to_string(),
        }
    }

    fn picker_place(&self) -> Rectangle {
        let r = self.regions();
        rect![self.rect.min.x, r.header.max.y, self.rect.max.x, self.rect.max.y]
    }

    /// The picker for the note's reminder: the reminder's time if it has one, else in an hour.
    fn open_reminder(&mut self, path: PathBuf, rq: &mut RenderQueue) {
        self.calendar = open_calendar();
        let now = Local::now().naive_local();
        let quick = DateTimePicker::<PathBuf>::reminder_choices(now);
        let existing = self.reminder_of(&path);
        let at = existing.unwrap_or(quick[0].1);
        self.picker = Some(DateTimePicker::new("Remind me", at.date(), Some(at.time()), path)
                               .with_quick(quick).removable(existing.is_some()).ok_label("Set"));
        self.full_refresh(rq);
    }

    /// Sets the note's reminder at `at`, or takes it away (`None`), in the calendar. False if
    /// it couldn't be saved (said so).
    fn set_reminder(&mut self, path: &Path, at: Option<NaiveDateTime>, hub: &Hub) -> bool {
        let url = Self::note_url(path);
        let existing = self.calendar.by_source(&url).cloned();
        match (at, existing) {
            (None, None) => return true,
            (None, Some(e)) => self.calendar.delete(&e.id),
            (Some(at), existing) => {
                let title = fs::read_to_string(path).ok().and_then(|t| store::title_of(&t)).unwrap_or_else(|| "Note".to_string());
                let mut e = existing.unwrap_or_else(|| {
                    CalendarEvent::new(calendar_store::NOTES, &title, EventTime::local(at), EventTime::local(at))
                });
                e.summary = title.clone();
                e.start = EventTime::local(at);
                e.end = EventTime::local(at);
                e.reminders = Reminders::popup(0);
                e.source = Some(Source { title, url });
                self.calendar.upsert(e);
            },
        }
        if let Err(e) = self.calendar.save() {
            hub.send(Event::Notify(format!("Can't save the reminder: {}", e))).ok();
            // What's shown is what's in the calendar's file.
            self.calendar = open_calendar();
            return false;
        }
        true
    }

    fn picker_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let place = self.picker_place();
        let Some(picker) = self.picker.as_mut() else { return };
        match picker.hit(point, &mut context.fonts, place) {
            PickerHit::Ok => {
                let Some(p) = self.picker.take() else { return };
                let at = p.value();
                if self.set_reminder(&p.action, Some(at), hub) {
                    hub.send(Event::Notify(format!("Reminder set for {}", at.format("%a %-d %b, %H:%M")))).ok();
                }
                self.full_refresh(rq);
            },
            PickerHit::Remove => {
                let Some(p) = self.picker.take() else { return };
                self.set_reminder(&p.action, None, hub);
                self.full_refresh(rq);
            },
            PickerHit::Cancel | PickerHit::Outside => {
                self.picker = None;
                self.full_refresh(rq);
            },
            hit => if picker.apply(hit) {
                let card = picker.rects(&mut context.fonts, place).card;
                rq.add(RenderData::new(self.id, card, UpdateMode::Gui));
            },
        }
    }

    fn move_note(&mut self, i: usize, folder: Folder, hub: &Hub, rq: &mut RenderQueue) {
        let path = self.current()[i].path.clone();
        if let Err(e) = self.store.move_to(&path, folder) {
            hub.send(Event::Notify(format!("Can't move the note: {}", e))).ok();
        }
        self.reload_notes();
        self.full_refresh(rq);
    }

    fn set_tab(&mut self, tab: Tab, rq: &mut RenderQueue) {
        self.tab = tab;
        self.load_trash();
        self.page = 0;
        if let Screen::List(ls) = &mut self.screen {
            ls.query = None;
        }
        self.hide_keyboard();
        self.full_refresh(rq);
    }

    fn do_action(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.popup.take().is_some() {
            self.full_refresh(rq);
        }
        match action {
            Action::Confirm(yes) => {
                if let Some((path, kind)) = self.confirm.take().map(|c| c.action) {
                    if kind == ConfirmKind::Restore {
                        if let (true, Some(rescue)) = (yes, self.rescues.last().cloned()) {
                            self.rescues.pop();
                            return self.restore(rescue, rq, context);
                        }
                        self.ask_rescue(ConfirmKind::DiscardRescue);
                        return self.full_refresh(rq);
                    }
                    if kind == ConfirmKind::DiscardRescue {
                        // The copy only goes when that was asked for: else it's offered again at
                        // the next start.
                        if let (Some(rescue), true) = (self.rescues.pop(), yes) {
                            rescue.remove();
                            if rescue.path.exists() {
                                self.notify("Can't delete the unsaved note.");
                            }
                        }
                        self.offer_rescue();
                        return self.full_refresh(rq);
                    }
                    if yes {
                        let result = match kind {
                            ConfirmKind::Trash => self.store.move_to(&path, Folder::Trash).map(|_| ()),
                            ConfirmKind::DeleteForever => self.store.delete_forever(&path),
                            ConfirmKind::EmptyTrash => self.store.empty_trash(),
                            ConfirmKind::Restore | ConfirmKind::DiscardRescue => Ok(()),
                        };
                        // A note in the trash reminds of nothing. Not again when it's deleted for
                        // good: its name may be a newer note's by then (`notes:<file name>`),
                        // whose reminder that would take away.
                        if result.is_ok() && kind == ConfirmKind::Trash {
                            self.set_reminder(&path, None, hub);
                        }
                        if let Err(e) = result {
                            hub.send(Event::Notify(format!("Can't delete: {}", e))).ok();
                        }
                        self.stale = true;
                        return self.open_list(rq);
                    }
                }
                self.full_refresh(rq);
            },
            Action::New => self.open_editor(None, rq, context),
            Action::Quit => {
                hub.send(Event::Quit).ok();
            },
            Action::Search => {
                if let Screen::List(ls) = &mut self.screen {
                    if ls.query.is_none() {
                        ls.query = Some(Editor::new(String::new(), self.telex));
                        self.page = 0;
                    }
                }
                self.show_keyboard(context);
                self.full_refresh(rq);
            },
            Action::CloseSearch => {
                if let Screen::List(ls) = &mut self.screen {
                    ls.query = None;
                }
                self.page = 0;
                self.hide_keyboard();
                self.full_refresh(rq);
            },
            Action::Back => {
                if matches!(self.screen, Screen::Edit(_)) && self.save_to_leave(hub).is_none() {
                    return;
                }
                self.open_list(rq);
            },
            Action::Edit => {
                if let Screen::View(vs) = &self.screen {
                    let path = vs.path.clone();
                    self.open_editor(Some(path), rq, context);
                }
            },
            Action::Delete => {
                if let Screen::View(vs) = &self.screen {
                    let title = store::title_of(&vs.text).unwrap_or_default();
                    self.confirm = Some(confirm(vs.path.clone(), &title, ConfirmKind::Trash));
                    self.full_refresh(rq);
                }
            },
            Action::Done => {
                match self.save_to_leave(hub) {
                    None => (),
                    Some(Some(path)) => self.open_view(path, 0, rq, context),
                    Some(None) => self.open_list(rq),
                }
            },
            Action::ToggleTelex => {
                self.set_telex(!self.telex);
                if let Some(kbd) = &self.kbd {
                    rq.add(RenderData::new(self.id, kbd.rect, UpdateMode::Gui));
                }
            },
            Action::ToggleKeyboard => {
                if self.keyboard_top().is_some() {
                    self.hide_keyboard();
                } else {
                    self.show_keyboard(context);
                }
                self.layout_editor(&mut context.fonts);
                self.full_refresh(rq);
            },
            Action::Tab(tab) => self.set_tab(tab, rq),
            Action::Filter(i) => {
                if let Some(filter) = self.filters().into_iter().nth(i) {
                    self.filter = filter;
                    self.page = 0;
                    self.full_refresh(rq);
                }
            },
            Action::MoreFilters => {
                let shown: Vec<Action> = self.filter_chips(&mut context.fonts).into_iter().map(|c| c.1).collect();
                let anchor = self.filter_chips(&mut context.fonts).last().map_or(self.regions().header, |c| c.0);
                let items = self.filters().iter().enumerate()
                                .filter(|(i, _)| !shown.contains(&Action::Filter(*i)))
                                .map(|(i, f)| (Self::filter_name(f), Action::Filter(i), *f == self.filter))
                                .collect();
                self.show_popup(items, anchor, &mut context.fonts);
                self.full_refresh(rq);
            },
            Action::Pin(i) => {
                let note = &self.current()[i];
                if let Err(e) = self.store.set_pinned(&note.path, !note.pinned) {
                    hub.send(Event::Notify(format!("{}", e))).ok();
                }
                self.reload_notes();
                self.full_refresh(rq);
            },
            Action::Remind(i) => {
                let path = self.current()[i].path.clone();
                self.open_reminder(path, rq);
            },
            Action::RemindViewing => {
                if let Screen::View(vs) = &self.screen {
                    let path = vs.path.clone();
                    self.open_reminder(path, rq);
                }
            },
            Action::RemindEditing => {
                if let Some(Some(path)) = self.save_to_leave(hub) {
                    self.hide_keyboard();
                    self.open_reminder(path, rq);
                }
            },
            Action::Restore(i) => self.move_note(i, Folder::Notes, hub, rq),
            Action::Trash(i) | Action::DeleteForever(i) => {
                let note = &self.current()[i];
                let kind = if action == Action::Trash(i) { ConfirmKind::Trash } else { ConfirmKind::DeleteForever };
                self.confirm = Some(confirm(note.path.clone(), &note.title, kind));
                self.hide_keyboard();
                self.full_refresh(rq);
            },
            Action::EmptyTrash => {
                let message = match self.trash_count {
                    1 => "The note in it is deleted forever.".to_string(),
                    n => format!("The {} notes in it are deleted forever.", n),
                };
                self.confirm = Some(confirm(PathBuf::new(), &message, ConfirmKind::EmptyTrash));
                self.full_refresh(rq);
            },
            Action::Format(f) => {
                let Some(before) = self.edit_snapshot() else { return };
                let Screen::Edit(es) = &mut self.screen else { return };
                let e = &mut es.editor;
                let selected = e.selection().is_some();
                match f {
                    Fmt::Heading => e.edit(EditKind::Other, |e| rich::toggle_block(e, rich::Block::Heading)),
                    Fmt::Bullet => e.edit(EditKind::Other, |e| rich::toggle_block(e, rich::Block::Bullet)),
                    Fmt::Numbered => e.edit(EditKind::Other, |e| rich::toggle_block(e, rich::Block::Numbered)),
                    Fmt::Task => e.edit(EditKind::Other, |e| rich::toggle_block(e, rich::Block::Task)),
                    Fmt::Bold => e.edit(EditKind::Other, |e| rich::inline_marker(e, "**")),
                    Fmt::Italic => e.edit(EditKind::Other, |e| rich::inline_marker(e, "*")),
                    Fmt::Strike => e.edit(EditKind::Other, |e| rich::inline_marker(e, "~~")),
                    Fmt::Undo | Fmt::Redo => {
                        let done = if f == Fmt::Undo { e.undo() } else { e.redo() };
                        if done {
                            // The change can be anywhere: the whole text is drawn again.
                            self.layout_editor(&mut context.fonts);
                            self.word_changed(Some(rq));
                            let regions = self.regions();
                            rq.add(RenderData::new(self.id, regions.body, UpdateMode::Gui));
                            regions.footer.map(|r| rq.add(RenderData::no_wait(self.id, r, UpdateMode::Gui)));
                        }
                        return;
                    },
                }
                if selected {
                    self.layout_editor(&mut context.fonts);
                    let regions = self.regions();
                    rq.add(RenderData::new(self.id, regions.body, UpdateMode::Gui));
                    regions.footer.map(|r| rq.add(RenderData::no_wait(self.id, r, UpdateMode::Gui)));
                    return;
                }
                self.after_edit(before, hub, rq, context);
            },
            Action::EditorMore => {
                let Screen::Edit(es) = &self.screen else { return };
                let mut items = vec![self.telex_item()];
                if let Some(path) = &es.path {
                    let pinned = self.active.iter().any(|n| n.path == *path && n.pinned);
                    items.push((if pinned { "Unpin" } else { "Pin" }.to_string(), Action::PinEditing, false));
                    // Only for the notes' own files: the calendar knows a note by its file name,
                    // which a file elsewhere (opened from the File Manager) may share.
                    if self.active.iter().any(|n| n.path == *path) {
                        items.push((self.reminder_label(path), Action::RemindEditing, false));
                    }
                    items.push(("Move to trash".to_string(), Action::TrashEditing, false));
                }
                let anchor = self.button_rect(&mut context.fonts, action);
                self.show_popup(items, anchor, &mut context.fonts);
                self.full_refresh(rq);
            },
            Action::PinEditing => {
                let Some(Some(path)) = self.save_to_leave(hub) else { return };
                let pinned = self.active.iter().any(|n| n.path == path && n.pinned);
                if let Err(e) = self.store.set_pinned(&path, !pinned) {
                    hub.send(Event::Notify(format!("{}", e))).ok();
                }
                self.reload_notes();
            },
            Action::TrashEditing => {
                let Some(Some(path)) = self.save_to_leave(hub) else { return };
                let Screen::Edit(es) = &self.screen else { return };
                let title = store::title_of(&es.editor.text).unwrap_or_default();
                self.confirm = Some(confirm(path, &title, ConfirmKind::Trash));
                self.hide_keyboard();
                self.layout_editor(&mut context.fonts);
                self.full_refresh(rq);
            },
            Action::Cut | Action::Copy => {
                let Screen::Edit(es) = &mut self.screen else { return };
                let Some(text) = es.editor.selected_text().map(str::to_string) else { return };
                fs::write(CLIPBOARD_PATH, &text).map_err(|e| eprintln!("Can't save {}: {:#}.", CLIPBOARD_PATH, e)).ok();
                self.clipboard = Some(text);
                if action == Action::Cut {
                    es.editor.edit(EditKind::Other, |e| { e.delete_selection(); });
                } else {
                    es.editor.anchor = None;
                }
                self.edit_changed(rq, context);
            },
            Action::Paste => {
                let Some(text) = self.clipboard_text() else { return };
                let Screen::Edit(es) = &mut self.screen else { return };
                es.editor.edit(EditKind::Other, |e| e.insert_str(&text));
                self.edit_changed(rq, context);
            },
            Action::SelectAll => {
                let Screen::Edit(es) = &mut self.screen else { return };
                es.editor.select_all();
                self.edit_changed(rq, context);
                self.selection_menu(context);
            },
        }
    }

    /// What Copy or Cut took last, in this run or an earlier one.
    fn clipboard_text(&mut self) -> Option<String> {
        if self.clipboard.is_none() {
            self.clipboard = fs::read_to_string(CLIPBOARD_PATH).ok();
        }
        self.clipboard.clone().filter(|t| !t.is_empty())
    }

    /// After a change of the selection or a paste: the text laid out and drawn again, with
    /// the formatting bar (Undo) and the keyboard's suggestions.
    fn edit_changed(&mut self, rq: &mut RenderQueue, context: &mut Context) {
        self.layout_editor(&mut context.fonts);
        self.word_changed(Some(rq));
        let regions = self.regions();
        rq.add(RenderData::new(self.id, regions.body, UpdateMode::Gui));
        if let Some(r) = regions.footer {
            rq.add(RenderData::no_wait(self.id, r, UpdateMode::Gui));
        }
        self.refresh_header(rq);
    }

    /// The menu of the selection (Cut, Copy, Paste, Select all), under its last line; with
    /// nothing selected, Paste and Select all.
    fn selection_menu(&mut self, context: &mut Context) {
        let has_clip = self.clipboard_text().is_some();
        let Screen::Edit(es) = &self.screen else { return };
        let selected = es.editor.selection().is_some();
        let mut items = Vec::new();
        if selected {
            items.push(("Cut".to_string(), Action::Cut, false));
            items.push(("Copy".to_string(), Action::Copy, false));
        }
        if has_clip {
            items.push(("Paste".to_string(), Action::Paste, false));
        }
        let all = es.editor.selection().is_some_and(|r| r.start == 0 && r.end == es.editor.text.len());
        if !all && !es.editor.text.is_empty() {
            items.push(("Select all".to_string(), Action::SelectAll, false));
        }
        if items.is_empty() {
            return;
        }
        // Under the cursor's line, from the cursor.
        let body = self.regions().body;
        let lines = &es.layout.lines;
        let (Some(top), Some(line)) = (lines.get(es.top), lines.get(es.cursor_line)) else { return };
        let y = body.min.y + px(TEXT_TOP) + line.y - top.y;
        let x = body.min.x + self.pad() + es.cursor_x;
        let anchor = rect![x, y, x + px(240.0), (y + line.height).min(body.max.y)];
        self.show_popup(items, anchor, &mut context.fonts);
    }

    /// The editor's line and the byte index under `point`, in the body, and whether it's on
    /// the text (not below it).
    fn edit_hit(&self, point: Point) -> Option<(usize, usize, bool)> {
        let Screen::Edit(es) = &self.screen else { return None };
        let regions = self.regions();
        if !regions.body.includes(point) {
            return None;
        }
        let x0 = regions.body.min.x + self.pad();
        let y0 = regions.body.min.y + px(TEXT_TOP);
        let lines = &es.layout.lines;
        let top_y = lines.get(es.top)?.y;
        match (es.top..lines.len()).find(|&i| point.y < y0 + lines[i].y - top_y + lines[i].height) {
            Some(i) => Some((i, es.layout.index_at(i, point.x - x0), true)),
            None => Some((lines.len() - 1, es.editor.text.len(), false)),
        }
    }

    /// A hold on the editor's text: the word under the finger is selected, and sliding
    /// the finger moves the selection's end; the menu shows when it lifts.
    fn start_selection(&mut self, point: Point, finger: i32, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let Some((_, index, on_text)) = self.edit_hit(point) else { return false };
        let Screen::Edit(es) = &mut self.screen else { return false };
        // Below the text: the cursor at its end, for Paste.
        if on_text {
            es.editor.select_word(index);
        } else {
            es.editor.anchor = None;
            es.editor.cursor = index;
        }
        let start = *es.editor.anchor.get_or_insert(es.editor.cursor);
        self.drag = Some((finger, start, es.editor.cursor));
        self.edit_changed(rq, context);
        true
    }

    fn drag_selection(&mut self, point: Point, rq: &mut RenderQueue, context: &mut Context) {
        let Some((_, index, _)) = self.edit_hit(point) else { return };
        let Some((_, start, end)) = self.drag else { return };
        let Screen::Edit(es) = &mut self.screen else { return };
        // Whole words; before the held word, the selection goes back from its end.
        let word = es.editor.word_at(index);
        let (anchor, cursor) = if index < start {
            (end, word.map_or(index, |w| w.start))
        } else {
            (start, word.map_or(index, |w| w.end).max(end))
        };
        if (Some(anchor), cursor) == (es.editor.anchor, es.editor.cursor) {
            return;
        }
        let (old_line, old_top) = (es.cursor_line, es.top);
        let old_anchor = es.editor.anchor;
        es.editor.anchor = Some(anchor);
        es.editor.cursor = cursor;
        self.layout_editor(&mut context.fonts);
        let Screen::Edit(es) = &self.screen else { return };
        let body = self.regions().body;
        let rect = if es.top != old_top || old_anchor != Some(anchor) {
            body
        } else {
            self.editor_band(old_line.min(es.cursor_line), old_line.max(es.cursor_line) + 1).unwrap_or(body)
        };
        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Fast));
    }

    fn turn_page(&mut self, forward: bool, rq: &mut RenderQueue, context: &mut Context) {
        let (page, count) = self.page_info();
        let regions = self.regions();
        let next = if forward { (page + 1).min(count - 1) } else { page.saturating_sub(1) };
        match &mut self.screen {
            Screen::List(_) => {
                if next != self.page {
                    self.page = next;
                    self.popup = None;
                    rq.add(RenderData::new(self.id, regions.body, UpdateMode::Gui));
                }
            },
            Screen::View(vs) => {
                if next != vs.page {
                    vs.page = next;
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
            },
            Screen::Edit(es) => {
                let lines = &es.layout.lines;
                if lines.is_empty() {
                    return;
                }
                let _ = context;
                let avail = regions.body.height() as i32 - 2 * px(TEXT_TOP);
                let step = avail * 3 / 4;
                let target = lines[es.top].y + if forward { step } else { -step };
                // The last top that still fills the body.
                let max_top = (0..lines.len()).find(|&i| es.layout.height - lines[i].y <= avail).unwrap_or(0);
                let top = (0..lines.len()).find(|&i| lines[i].y >= target).unwrap_or(lines.len() - 1).min(max_top);
                if top != es.top {
                    es.top = top;
                    rq.add(RenderData::new(self.id, regions.body, UpdateMode::Gui));
                }
            },
        }
    }

    // ---------------------------------------------------------------- layout

    fn edit_geo(&self) -> rich::Geo {
        let body = self.regions().body;
        rich::Geo {
            width: body.width() as i32 - 2 * self.pad() - px(10.0),
            indent: px(44.0),
            item: px(56.0),
            quote: px(34.0),
            chip_pad: px(22.0),
            chip_gap: px(16.0),
            chip_line: px(90.0),
            title_gap: px(16.0),
        }
    }

    fn layout_editor(&mut self, fonts: &mut Fonts) {
        let body = self.regions().body;
        let avail = body.height() as i32 - 2 * px(TEXT_TOP);
        let geo = self.edit_geo();
        let Screen::Edit(es) = &mut self.screen else { return };
        rich::normalize(&mut es.editor);
        let mut measure = FontMeasure { fonts, advances: &mut es.advances };
        es.layout = rich::relayout(std::mem::take(&mut es.layout), &es.editor.text, &geo, &mut measure);
        let lines = &es.layout.lines;
        es.cursor_line = es.layout.line_of(es.editor.cursor);
        es.cursor_x = es.layout.x_of(es.editor.cursor);
        es.top = es.top.min(lines.len() - 1);
        if es.cursor_line < es.top {
            es.top = es.cursor_line;
        }
        let cl = &lines[es.cursor_line];
        while es.top < es.cursor_line && cl.y + cl.height - lines[es.top].y > avail {
            es.top += 1;
        }
    }

    /// The cursor line, the first line shown, the count and the height of the lines.
    fn edit_snapshot(&self) -> Option<(usize, usize, usize, i32)> {
        match &self.screen {
            Screen::Edit(es) => Some((es.cursor_line, es.top, es.layout.lines.len(), es.layout.height)),
            _ => None,
        }
    }

    /// After an edit: redraws the lines that changed with the fast (black and white)
    /// waveform, then once more in grays when typing pauses.
    fn after_edit(&mut self, before: (usize, usize, usize, i32), hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let (old_line, old_top, old_count, old_height) = before;
        // A ``` typed or deleted: every paragraph after it changes its look (code or not).
        let fences = |screen: &Screen| match screen {
            Screen::Edit(es) => es.layout.paras.iter().filter(|p| p.kind == Kind::Fence).count(),
            _ => 0,
        };
        let old_fences = fences(&self.screen);
        self.layout_editor(&mut context.fonts);
        let body = self.regions().body;
        let fences_changed = fences(&self.screen) != old_fences;
        let Screen::Edit(es) = &self.screen else { return };
        let first = old_line.min(es.cursor_line);
        let rect = if es.top != old_top {
            body
        } else if es.layout.lines.len() == old_count && es.layout.height == old_height && !fences_changed {
            self.editor_band(first, old_line.max(es.cursor_line) + 1).unwrap_or(body)
        } else {
            self.editor_band(first, usize::MAX).unwrap_or(body)
        };
        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Fast));
        // Undo became possible (or Redo not): the formatting bar's buttons change.
        if (es.editor.can_undo(), es.editor.can_redo()) != self.history_drawn.get() {
            if let Some(r) = self.regions().footer {
                rq.add(RenderData::no_wait(self.id, r, UpdateMode::Gui));
            }
        }
        self.typed = Some(match self.typed {
            Some(mut t) => { t.absorb(&rect); t },
            None => rect,
        });
        let now = std::time::Instant::now();
        self.last_key = Some(now);
        let typing = self.typing.get_or_insert_with(|| typing_timer(hub.clone()));
        if typing.send(now).is_err() {
            self.typing = Some(typing_timer(hub.clone()));
            self.typing.as_ref().map(|t| t.send(now).ok());
        }
    }

    /// Redraws the editor's header if its title or save state changed.
    fn refresh_header(&mut self, rq: &mut RenderQueue) {
        let header = self.regions().header;
        if let Screen::Edit(es) = &mut self.screen {
            let key = edit_status(es);
            if key != es.header_key {
                es.header_key = key;
                rq.add(RenderData::no_wait(self.id, header, UpdateMode::Gui));
            }
        }
    }

    fn fmt_buttons(&self) -> Vec<(Rectangle, Fmt)> {
        let Some(bar) = self.regions().footer.filter(|_| matches!(self.screen, Screen::Edit(_))) else { return Vec::new() };
        let fmts = [Fmt::Heading, Fmt::Bold, Fmt::Italic, Fmt::Strike, Fmt::Bullet, Fmt::Numbered, Fmt::Task, Fmt::Undo, Fmt::Redo];
        let margin = px(MARGIN) / 2;
        let w = (bar.width() as i32 - 2 * margin) / fmts.len() as i32;
        let (y0, y1) = (bar.min.y + px(4.0), bar.max.y - px(4.0));
        fmts.into_iter().enumerate().map(|(k, f)| {
            let x = bar.min.x + margin + k as i32 * w;
            (rect![x, y0, x + w, y1], f)
        }).collect()
    }

    fn layout_view(&mut self, fonts: &mut Fonts) {
        let body = self.regions().body;
        let pad = self.pad();
        let Screen::View(vs) = &mut self.screen else { return };
        vs.lines = layout_markdown(&vs.text, body.width() as i32, pad, fonts);
        let page_height = body.height() as i32 - pad - px(PAGER_H);
        let mut pages = Vec::new();
        let mut start = 0;
        let mut height = 0;
        for (i, line) in vs.lines.iter().enumerate() {
            if height + line.height > page_height && i > start {
                pages.push((start, i));
                start = i;
                height = 0;
            }
            height += line.height;
        }
        pages.push((start, vs.lines.len()));
        vs.pages = pages;
        vs.page = vs.page.min(vs.pages.len() - 1);
    }

    // ---------------------------------------------------------------- events

    fn handle_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.picker.is_some() {
            return self.picker_tap(point, hub, rq, context);
        }
        if self.popup.is_none() && self.confirm.is_none() && self.kbd.as_ref().is_some_and(|k| k.rect.includes(point)) {
            return self.handle_kbd_tap(point, hub, rq, context);
        }
        if let Some(popup) = &self.popup {
            match popup.hit(point) {
                MenuHit::Item(&action) => self.do_action(action, hub, rq, context),
                MenuHit::Inside => (),
                MenuHit::Outside => {
                    self.popup = None;
                    self.full_refresh(rq);
                },
            }
            return;
        }

        if let Some(c) = &self.confirm {
            match c.hit(point, &mut context.fonts, self.confirm_place()) {
                DialogHit::Ok => self.do_action(Action::Confirm(true), hub, rq, context),
                DialogHit::Cancel | DialogHit::Outside => self.do_action(Action::Confirm(false), hub, rq, context),
                DialogHit::Inside | DialogHit::Field => (),
            }
            return;
        }

        let regions = self.regions();
        if regions.header.includes(point) {
            if let Some(action) = self.header_action(&mut context.fonts, point) {
                return self.do_action(action, hub, rq, context);
            }
            if self.search_field(&mut context.fonts).is_some_and(|f| f.includes(point)) && self.keyboard_top().is_none() {
                return self.do_action(Action::Search, hub, rq, context);
            }
            return;
        }
        if matches!(self.screen, Screen::Edit(_)) {
            if let Some((_, f)) = self.fmt_buttons().into_iter().find(|b| b.0.includes(point)) {
                return self.do_action(Action::Format(f), hub, rq, context);
            }
        }
        if regions.chips.is_some_and(|r| r.includes(point)) {
            if let Some(chip) = self.filter_chips(&mut context.fonts).into_iter().find(|c| c.0.includes(point)) {
                self.do_action(chip.1, hub, rq, context);
            }
            return;
        }
        if matches!(self.screen, Screen::List(_)) {
            if self.pager_rect().includes(point) {
                return self.turn_page(point.x > self.rect.center().x, rq, context);
            }
            let pages = self.grid_pages();
            let card = pages.get(self.page).into_iter().flatten().find_map(|item| match item {
                Item::Card(i, r) if r.includes(point) => Some((*i, *r)),
                _ => None,
            });
            if let Some((i, r)) = card {
                if self.tab == Tab::Trash {
                    self.card_popup(i, r, &mut context.fonts);
                    self.full_refresh(rq);
                } else {
                    let path = self.current()[i].path.clone();
                    self.open_view(path, 0, rq, context);
                }
            }
            return;
        }

        if !regions.body.includes(point) {
            return;
        }

        let pad = self.pad();
        match &self.screen {
            Screen::List(_) => (),
            Screen::View(vs) => {
                let (start, end) = vs.pages[vs.page];
                let mut y = regions.body.min.y + pad;
                let mut task = None;
                for line in &vs.lines[start..end] {
                    if point.y >= y && point.y < y + line.height {
                        task = line.task;
                        break;
                    }
                    y += line.height;
                }
                if let Some(n) = task {
                    let text = markdown::toggle_task(&vs.text, n);
                    let (path, page) = (vs.path.clone(), vs.page);
                    // Not UTF-8: what's shown has lost some of its bytes, it isn't saved.
                    match self.store.load_for_edit(&path).and_then(|_| self.store.save(Some(&path), &text)) {
                        Ok(_) => {
                            self.stale = true;
                            self.open_view(path, page, rq, context);
                        },
                        Err(e) => { hub.send(Event::Notify(format!("Can't save: {}.", e))).ok(); },
                    }
                    return;
                }
                let third = regions.body.width() as i32 / 3;
                if point.x > regions.body.max.x - third {
                    self.turn_page(true, rq, context);
                } else if point.x < regions.body.min.x + third {
                    self.turn_page(false, rq, context);
                }
            },
            Screen::Edit(_) => {
                // Read with the keyboard away: the tap still puts the cursor where it landed
                // (or ticks the box), then the keyboard comes. It went back to the old cursor.
                let keyboard_hidden = self.keyboard_top().is_none();
                let Some(before) = self.edit_snapshot() else { return };
                let item = self.edit_geo().item;
                let x0 = regions.body.min.x + pad;
                let y0 = regions.body.min.y + px(TEXT_TOP);
                let Screen::Edit(es) = &mut self.screen else { return };
                let lines = &es.layout.lines;
                let top_y = lines[es.top].y;
                let hit = (es.top..lines.len()).find(|&i| point.y < y0 + lines[i].y - top_y + lines[i].height);
                let index = match hit {
                    Some(i) => {
                        let l = &lines[i];
                        let p = &es.layout.paras[l.para];
                        // The checkbox of a task ticks it.
                        if matches!(p.kind, Kind::Task(_)) && l.start == p.content &&
                           point.x < x0 + l.x - px(4.0) && point.x >= x0 + l.x - item - px(24.0) {
                            let para = l.para;
                            es.editor.edit(EditKind::Other, |e| rich::toggle_task(e, para));
                            return self.after_edit(before, hub, rq, context);
                        }
                        es.layout.index_at(i, point.x - x0)
                    },
                    None => es.editor.text.len(),
                };
                if keyboard_hidden {
                    es.editor.anchor = None;
                    es.editor.cursor = index;
                    self.show_keyboard(context);
                    self.layout_editor(&mut context.fonts);
                    self.word_changed(None);
                    self.full_refresh(rq);
                    return;
                }
                if es.editor.anchor.take().is_some() {
                    es.editor.cursor = index;
                    return self.edit_changed(rq, context);
                }
                if index == es.editor.cursor {
                    return;
                }
                let (old_line, old_top) = (es.cursor_line, es.top);
                es.editor.cursor = index;
                self.layout_editor(&mut context.fonts);
                self.word_changed(Some(rq));
                // Only the lines the cursor left and reached.
                let Screen::Edit(es) = &self.screen else { return };
                let rect = if es.top != old_top {
                    regions.body
                } else {
                    self.editor_band(old_line.min(es.cursor_line), old_line.max(es.cursor_line) + 1).unwrap_or(regions.body)
                };
                rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Gui));
                // Drawn in black and white while typing: in grays at the pause.
                if self.last_key.is_some() {
                    self.typed = Some(match self.typed {
                        Some(mut t) => { t.absorb(&rect); t },
                        None => rect,
                    });
                }
            },
        }
    }

    fn handle_kbd_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let Some(i) = kbd.key_at(point) else { return };
        self.handle_kbd_key(i, false, hub, rq, context);
    }

    /// A key tapped, or held (`hold`: backspace keeps deleting, others type).
    fn handle_kbd_key(&mut self, i: usize, hold: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let once = kbd.shift_once();
        let out = if hold { kbd.hold(i, hub) } else { kbd.tap(i) };
        let kb_rect = kbd.rect;
        // A one-letter shift was used: the letters go back to lower case.
        if once && !kbd.shift_once() && matches!(out, Out::Text(_)) {
            rq.add(RenderData::no_wait(self.id, kb_rect, UpdateMode::Gui));
        }
        let evt = match out {
            Out::Text(c) => KeyboardEvent::Append(c),
            Out::Backspace => KeyboardEvent::Delete { target: TextKind::Char, dir: LinearDir::Backward },
            Out::Return => KeyboardEvent::Submit,
            Out::Left => KeyboardEvent::Move { target: TextKind::Char, dir: LinearDir::Backward },
            Out::Right => KeyboardEvent::Move { target: TextKind::Char, dir: LinearDir::Forward },
            Out::Suggestion(word) => KeyboardEvent::Word(word),
            Out::Nothing => return,
            Out::Globe => return self.do_action(Action::ToggleTelex, hub, rq, context),
            Out::Hide => return self.do_action(Action::ToggleKeyboard, hub, rq, context),
            Out::Redraw => {
                rq.add(RenderData::no_wait(self.id, kb_rect, UpdateMode::Gui));
                return;
            },
        };
        self.handle_keyboard(evt, hub, rq, context);
    }

    fn handle_hold(&mut self, point: Point, finger: i32, rq: &mut RenderQueue, context: &mut Context) {
        if self.confirm.is_some() || self.popup.is_some() || self.picker.is_some() {
            return;
        }
        if matches!(self.screen, Screen::Edit(_)) {
            self.start_selection(point, finger, rq, context);
            return;
        }
        if !matches!(self.screen, Screen::List(_)) {
            return;
        }
        let pages = self.grid_pages();
        let card = pages.get(self.page).into_iter().flatten().find_map(|item| match item {
            Item::Card(i, r) if r.includes(point) => Some((*i, *r)),
            _ => None,
        });
        if let Some((i, r)) = card {
            self.hide_keyboard();
            self.card_popup(i, r, &mut context.fonts);
            self.full_refresh(rq);
        }
    }

    fn handle_keyboard(&mut self, evt: KeyboardEvent, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let regions = self.regions();
        match &mut self.screen {
            Screen::Edit(es) => {
                let before = (es.cursor_line, es.top, es.layout.lines.len(), es.layout.height);
                let e = &mut es.editor;
                // A selection: typing replaces it, deleting deletes it, moving goes to its end.
                let selected = e.selection().is_some();
                match evt {
                    KeyboardEvent::Append(c) => e.edit(EditKind::Type, |e| { e.delete_selection(); e.insert(c) }),
                    KeyboardEvent::Word(ref w) => e.edit(EditKind::Other, |e| { e.delete_selection(); e.put_word(w) }),
                    KeyboardEvent::Submit => e.edit(EditKind::Other, |e| { e.delete_selection(); rich::submit(e) }),
                    KeyboardEvent::Delete { .. } if selected => e.edit(EditKind::Other, |e| { e.delete_selection(); }),
                    KeyboardEvent::Delete { dir: LinearDir::Forward, .. } => e.edit(EditKind::Delete, rich::delete_forward),
                    KeyboardEvent::Delete { .. } => e.edit(EditKind::Delete, rich::delete_backward),
                    KeyboardEvent::Move { dir, .. } if selected => {
                        let r = e.selection().unwrap();
                        e.cursor = if dir == LinearDir::Backward { r.start } else { r.end };
                        e.anchor = None;
                    },
                    KeyboardEvent::Move { dir: LinearDir::Backward, .. } => rich::move_backward(e),
                    KeyboardEvent::Move { dir: LinearDir::Forward, .. } => rich::move_forward(e),
                    KeyboardEvent::Partial(_) => return,
                }
                if selected {
                    self.edit_changed(rq, context);
                    return;
                }
                self.after_edit(before, hub, rq, context);
                self.word_changed(Some(rq));
            },
            Screen::List(ls) => {
                let Some(q) = ls.query.as_mut() else { return };
                match evt {
                    KeyboardEvent::Append(c) => q.insert(c),
                    KeyboardEvent::Word(ref w) => q.put_word(w),
                    KeyboardEvent::Delete { dir: LinearDir::Backward, .. } => q.delete_backward(),
                    KeyboardEvent::Delete { dir: LinearDir::Forward, .. } => q.delete_forward(),
                    KeyboardEvent::Move { dir: LinearDir::Backward, .. } => q.move_backward(),
                    KeyboardEvent::Move { dir: LinearDir::Forward, .. } => q.move_forward(),
                    KeyboardEvent::Submit => {
                        self.hide_keyboard();
                        self.full_refresh(rq);
                        return;
                    },
                    KeyboardEvent::Partial(_) => return,
                }
                self.page = 0;
                let area = rect![regions.body.min.x, regions.header.min.y, regions.body.max.x, regions.body.max.y];
                rq.add(RenderData::no_wait(self.id, area, UpdateMode::Gui));
                self.word_changed(Some(rq));
            },
            Screen::View(_) => (),
        }
    }

    // ---------------------------------------------------------------- rendering: list

    /// The header of every screen: back (or home), a title or the search field, icons.
    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, header: Rectangle) {
        let field = self.search_field(fonts);
        let subtitle = if field.is_some() { String::new() } else { self.header_subtitle() };
        self.header().subtitle(&subtitle).draw(fb, fonts, &header);
        if let Some(field) = field {
            rounded(fb, &field, px(14.0), GRAY13, None);
            draw_icon(fb, "search", px(40.0), pt!(field.min.x + px(42.0), field.center().y), GRAY06);
            let st = sans(UI_SIZE);
            let m = metrics(fonts, &st);
            let x = field.min.x + px(82.0);
            let baseline = field.min.y + (field.height() as i32 + m.x_height) / 2;
            let empty = String::new();
            let text = self.query().map_or(&empty, |q| &q.text);
            let cursor = self.query().map_or(0, |q| q.cursor);
            let count = format!("{} found", self.shown().len());
            let small = sans(SMALL_SIZE);
            let cw = text_width(fonts, &small, &count);
            let max = field.max.x - px(24.0) - cw - px(20.0) - x;
            if text.is_empty() {
                draw_text(fb, fonts, &st, "Search", x, baseline, Some(max), GRAY06);
            }
            let w = draw_text(fb, fonts, &st, &text[..cursor], x, baseline, Some(max), BLACK);
            draw_text(fb, fonts, &st, &text[cursor..], x + w, baseline, Some(max - w), BLACK);
            if self.keyboard_top().is_some() {
                fb.draw_rectangle(&rect![x + w, baseline - m.ascender, x + w + px(3.0), baseline + px(8.0)], BLACK);
            }
            if !text.is_empty() {
                draw_label(fb, fonts, &small, &count, &field, field.max.x - px(24.0) - cw, GRAY06);
            }
        }
    }

    /// The filter chips: the chosen one filled (as Titos' tabs), the others outlined.
    fn render_filter_chips(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: Rectangle) {
        fb.draw_rectangle(&row, WHITE);
        for (r, _, text, selected) in self.filter_chips(fonts) {
            let radius = r.height() as i32 / 2;
            if selected {
                rounded(fb, &r, radius, GRAY13, None);
            } else {
                outline(fb, &r, radius, px(2.0).max(1), GRAY10);
            }
            let st = if selected { bold(CHIP_SIZE) } else { sans(CHIP_SIZE) };
            draw_centered(fb, fonts, &st, &text, &r, if selected { BLACK } else { GRAY04 });
        }
    }

    /// The header's subtitle: the number of notes, or when the note was edited (saved).
    fn header_subtitle(&self) -> String {
        match &self.screen {
            Screen::List(_) => self.current().len().to_string(),
            Screen::View(vs) => edited_time(&vs.path).map(|t| format!("Edited {}", t)).unwrap_or_default(),
            Screen::Edit(es) => edit_status(es),
        }
    }

    /// "‹  2 / 5  ›" at the bottom of the body, as on Titos' home screen.
    fn render_pager(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let (page, count) = self.page_info();
        if count > 1 {
            let text = format!("‹    {} / {}    ›", page + 1, count);
            draw_centered(fb, fonts, &sans(SMALL_SIZE), &text, &self.pager_rect(), GRAY07);
        }
    }

    /// A card's text, laid out and shaped once (until the note changes): what fits in `height`.
    fn card_layout(note: &Note, width: i32, height: i32, fonts: &mut Fonts) -> CardLayout {
        let pad = px(CARD_PAD);
        let max_w = width - 2 * pad;
        let dpi = CURRENT_DEVICE.dpi;

        let tm = metrics(fonts, &bold(CARD_TITLE_SIZE));
        let title_baseline = pad + tm.ascender;
        let pin_w = if note.pinned { px(48.0) } else { 0 };
        let title = font_from_style(fonts, &bold(CARD_TITLE_SIZE), dpi).plan(&note.title, Some(max_w - pin_w), None);

        // The body.
        let st = sans(CARD_SIZE);
        let m = metrics(fonts, &st);
        let bottom = height - px(CARD_FOOT) + px(6.0);
        let top = title_baseline + px(16.0);
        let max_lines = ((bottom - top) / m.line_height).max(0) as usize;
        let box_size = m.x_height * 3 / 2;
        // (x, prefix, text, task)
        let mut lines: Vec<(i32, Option<String>, String, Option<bool>)> = Vec::new();
        for (kind, text) in card_blocks(note) {
            if lines.len() > max_lines {
                break;
            }
            match kind {
                CardBlock::Task(done) => lines.push((box_size + px(18.0), None, text, Some(done))),
                CardBlock::Item(prefix) => {
                    let indent = text_width(fonts, &st, &prefix) + px(14.0);
                    for (k, l) in wrap_words(fonts, &st, &text, max_w - indent).into_iter().enumerate() {
                        lines.push((indent, (k == 0).then(|| prefix.clone()), l, None));
                    }
                },
                CardBlock::Text => {
                    for l in wrap_words(fonts, &st, &text, max_w) {
                        lines.push((0, None, l, None));
                    }
                },
            }
        }
        let truncated = lines.len() > max_lines;
        lines.truncate(max_lines);
        let count = lines.len();
        let font = font_from_style(fonts, &st, dpi);
        let lines = lines.into_iter().enumerate().map(|(k, (x, prefix, mut text, task))| {
            if truncated && k + 1 == count {
                text.push_str(" …");
            }
            let plan = font.plan(&text, Some(max_w - x), None);
            CardLine {
                baseline: top + k as i32 * m.line_height + m.ascender,
                x: pad + x,
                prefix: prefix.map(|p| font.plan(&p, None, None)),
                plan,
                task,
            }
        }).collect();

        let small = font_from_style(fonts, &sans(SMALL_SIZE), dpi);
        let date: ui::chrono::DateTime<ui::chrono::Local> = note.modified.into();
        let date = small.plan(date.format("%b %-d").to_string(), None, None);
        let progress = (note.tasks > 0).then(|| small.plan(format!("{}/{}", note.done, note.tasks), None, None));
        CardLayout { title, title_baseline, lines, date, progress, box_size, x_height: m.x_height }
    }

    /// The layouts of `items`' cards, from the cache (filled as needed).
    fn card_layouts(&self, items: &[Item], fonts: &mut Fonts) {
        let notes = self.current();
        let width = self.card_width();
        let mut cache = self.cards.borrow_mut();
        for item in items {
            if let Item::Card(i, r) = item {
                let note = &notes[*i];
                let height = r.height() as i32;
                let key = (card_hash(note), note.pinned, width, height);
                if cache.get(&note.path).is_none_or(|(k, _)| *k != key) {
                    cache.insert(note.path.clone(), (key, Self::card_layout(note, width, height, fonts)));
                }
            }
        }
    }

    /// Draws the cards in passes, one per font: changing a font's size costs.
    fn render_cards(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, items: &[Item]) {
        self.card_layouts(items, fonts);
        let notes = self.current();
        let cache = self.cards.borrow();
        let cards: Vec<(Rectangle, &Note, &CardLayout)> = items.iter().filter_map(|item| match item {
            Item::Card(i, r) => cache.get(&notes[*i].path).map(|(_, l)| (*r, &notes[*i], l)),
            _ => None,
        }).collect();
        let dpi = CURRENT_DEVICE.dpi;
        let pad = px(26.0);

        let mut lap = Lap::new();
        // Frames, pins, checkboxes and strike lines.
        for (r, note, l) in &cards {
            outline(fb, r, px(14.0), px(2.0).max(1), GRAY10);
            if note.pinned {
                draw_icon(fb, "pin", px(34.0), pt!(r.max.x - pad - px(14.0), r.min.y + pad + px(16.0)), GRAY06);
            }
            for line in &l.lines {
                if let Some(done) = line.task {
                    let y = r.min.y + line.baseline - l.x_height / 2 - l.box_size / 2;
                    draw_checkbox(fb, pt!(r.min.x + pad, y), l.box_size, done);
                    if done {
                        let x = r.min.x + line.x;
                        hline(fb, x, x + line.plan.width, r.min.y + line.baseline - l.x_height / 2, px(2.0), GRAY07);
                    }
                }
            }
        }
        lap.mark("  card frames");
        // Titles.
        let font = font_from_style(fonts, &bold(CARD_TITLE_SIZE), dpi);
        for (r, _, l) in &cards {
            font.render(fb, BLACK, &l.title, pt!(r.min.x + pad, r.min.y + l.title_baseline));
        }
        // Bodies.
        let font = font_from_style(fonts, &sans(CARD_SIZE), dpi);
        for (r, _, l) in &cards {
            for line in &l.lines {
                let color = if line.task == Some(true) { GRAY07 } else { GRAY04 };
                if let Some(prefix) = &line.prefix {
                    font.render(fb, GRAY04, prefix, pt!(r.min.x + pad, r.min.y + line.baseline));
                }
                font.render(fb, color, &line.plan, pt!(r.min.x + line.x, r.min.y + line.baseline));
            }
        }
        // Dates and ticked tasks.
        let font = font_from_style(fonts, &sans(SMALL_SIZE), dpi);
        for (r, note, l) in &cards {
            let baseline = r.max.y - px(26.0);
            font.render(fb, GRAY07, &l.date, pt!(r.min.x + pad, baseline));
            // The reminder, after the date (when it fits before the ticked tasks).
            if let Some(at) = self.reminder_of(&note.path) {
                let text = at.format("%-d %b %H:%M").to_string();
                let plan = font.plan(&text, None, None);
                let size = px(34.0);
                let x = r.min.x + pad + l.date.width + px(26.0);
                let end = l.progress.as_ref().map_or(r.max.x - pad, |p| r.max.x - pad - p.width - px(60.0));
                if x + size + px(10.0) + plan.width <= end {
                    let color = if at < Local::now().naive_local() { GRAY07 } else { BLACK };
                    draw_icon(fb, "clock", size, pt!(x + size / 2, baseline - l.x_height / 2), color);
                    font.render(fb, color, &plan, pt!(x + size + px(10.0), baseline));
                }
            }
            if let Some(progress) = &l.progress {
                let x = r.max.x - pad - progress.width;
                font.render(fb, GRAY07, progress, pt!(x, baseline));
                let size = px(34.0);
                draw_icon(fb, "square-check", size, pt!(x - px(10.0) - size / 2, baseline - l.x_height / 2), GRAY07);
            }
        }
        lap.mark("  card titles and bodies");
    }

    fn render_grid(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, body: Rectangle) {
        let pages = self.grid_pages();
        if self.shown().is_empty() {
            let msg = if self.query().is_some() {
                "No matching notes."
            } else {
                match self.tab {
                    Tab::All if self.filter != Filter::All => "No notes here.",
                    Tab::All => "No notes yet. Tap + to write one.",
                    Tab::Trash => "The trash is empty.",
                }
            };
            let r = rect![body.min.x, body.min.y, body.max.x, body.min.y + px(300.0)];
            draw_centered(fb, fonts, &sans(EMPTY_SIZE), msg, &r, GRAY07);
        }
        let items = pages.get(self.page).map(Vec::as_slice).unwrap_or(&[]);
        for item in items {
            if let Item::Section(title, y) = item {
                let st = bold(SMALL_SIZE);
                let m = metrics(fonts, &st);
                draw_text(fb, fonts, &st, title, body.min.x + px(MARGIN), y + px(SECTION_H) / 2 + m.x_height / 2,
                          None, GRAY06);
            }
        }
        self.render_cards(fb, fonts, items);
        self.render_pager(fb, fonts);
    }

    /// A menu, as Titos': rows of text, the current choice ticked.
    // ---------------------------------------------------------------- rendering: viewer, editor

    fn render_view(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, body: Rectangle, vs: &ViewState) {
        let pad = self.pad();
        let (start, end) = vs.pages[vs.page];
        let mut y = body.min.y + pad;
        let bm = metrics(fonts, &body_style());
        for line in &vs.lines[start..end] {
            let baseline = y + line.ascent;
            match &line.deco {
                Deco::None => (),
                Deco::Bullet(x) => {
                    let r = (bm.x_height / 4).max(px(5.0));
                    fb.draw_disk(pt!(*x + r, baseline - bm.x_height / 2), r, BLACK);
                },
                Deco::Number(x, label) => {
                    draw_text(fb, fonts, &body_style(), label, *x, baseline, None, BLACK);
                },
                Deco::Task { x, done } => {
                    let size = bm.x_height * 3 / 2 + px(4.0);
                    draw_checkbox(fb, pt!(*x, baseline - bm.x_height / 2 - size / 2), size, *done);
                },
                Deco::Quote => {
                    fb.draw_rectangle(&rect![body.min.x + pad, y, body.min.x + pad + px(6.0), y + line.height], GRAY08);
                },
                Deco::Rule => {
                    hline(fb, body.min.x + pad, body.max.x - pad, y + line.height / 2, px(2.0), GRAY08);
                },
                Deco::Code => {
                    fb.draw_rectangle(&rect![body.min.x + pad, y, body.max.x - pad, y + line.height], GRAY14);
                },
            }
            for run in &line.runs {
                let st = style(run.family, run.variant, run.size);
                let x = body.min.x + run.x;
                let w = draw_text(fb, fonts, &st, &run.text, x, baseline, None, run.color);
                let w = w - if run.text.ends_with(' ') { text_width(fonts, &st, " ") } else { 0 };
                if run.strike {
                    hline(fb, x, x + w, baseline - metrics(fonts, &st).x_height / 2 - px(1.0), px(2.5), run.color);
                }
                if run.underline {
                    hline(fb, x, x + w, baseline + px(6.0), px(2.5), run.color);
                }
            }
            y += line.height;
        }
        self.render_pager(fb, fonts);
    }

    /// The band of the body showing lines `first..last` (`last` past the end: down to the
    /// body's bottom; `first` at the top: from the body's top).
    fn editor_band(&self, first: usize, last: usize) -> Option<Rectangle> {
        let Screen::Edit(es) = &self.screen else { return None };
        let body = self.regions().body;
        let lines = &es.layout.lines;
        let y0 = body.min.y + px(TEXT_TOP) - lines.get(es.top)?.y;
        let top = if first <= es.top { body.min.y } else { (y0 + lines.get(first)?.y).min(body.max.y) };
        let bottom = match lines.get(last) {
            Some(l) => (y0 + l.y).min(body.max.y),
            None => body.max.y,
        };
        (top < bottom).then(|| rect![body.min.x, top, body.max.x, bottom])
    }

    /// `rect`, widened to whole editor lines, when it's a part of the editor's body.
    fn editor_snap(&self, rect: &Rectangle) -> Option<Rectangle> {
        let Screen::Edit(es) = &self.screen else { return None };
        let body = self.regions().body;
        if self.popup.is_some() || self.confirm.is_some() || !body.contains(rect) || *rect == body {
            return None;
        }
        let lines = &es.layout.lines;
        let y0 = body.min.y + px(TEXT_TOP) - lines.get(es.top)?.y;
        let first = (es.top..lines.len()).find(|&i| y0 + lines[i].y + lines[i].height > rect.min.y);
        let Some(first) = first else {
            return Some(rect![body.min.x, rect.min.y, body.max.x, body.max.y]);
        };
        let last = (first..lines.len()).find(|&i| y0 + lines[i].y >= rect.max.y).unwrap_or(lines.len());
        self.editor_band(first, last)
    }

    /// Titos' status bar: time, Wi-Fi and battery.
    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        widgets::draw_status_bar(fb, fonts, &r, &widgets::Status::now());
    }

    fn render_fmt_bar(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, footer: Rectangle) {
        fb.draw_rectangle(&footer, WHITE);
        hline(fb, footer.min.x, footer.max.x, footer.min.y, px(1.5).max(1), GRAY12);
        let letter = |variant| style(Family::SansSerif, variant, 90);
        let history = match &self.screen {
            Screen::Edit(es) => (es.editor.can_undo(), es.editor.can_redo()),
            _ => (false, false),
        };
        self.history_drawn.set(history);
        for (r, f) in self.fmt_buttons() {
            let c = r.center();
            let (text, st) = match f {
                Fmt::Undo | Fmt::Redo => {
                    // A thin line between formatting and history.
                    if f == Fmt::Undo {
                        fb.draw_rectangle(&rect![r.min.x - px(1.0), r.min.y + px(18.0), r.min.x + px(1.0), r.max.y - px(18.0)], GRAY10);
                    }
                    let on = if f == Fmt::Undo { history.0 } else { history.1 };
                    draw_icon(fb, if f == Fmt::Undo { "undo" } else { "redo" }, px(46.0), c, if on { BLACK } else { GRAY10 });
                    continue;
                },
                Fmt::Heading => ("H", letter(Variant::BOLD)),
                Fmt::Bold => ("B", letter(Variant::BOLD)),
                Fmt::Italic => ("I", letter(Variant::ITALIC)),
                Fmt::Strike => ("S", letter(Variant::REGULAR)),
                Fmt::Bullet | Fmt::Numbered | Fmt::Task => {
                    let icon = match f {
                        Fmt::Bullet => "list-ul",
                        Fmt::Numbered => "list-ordered",
                        _ => "square-check",
                    };
                    draw_icon(fb, icon, px(48.0), c, BLACK);
                    continue;
                },
            };
            let m = metrics(fonts, &st);
            let w = text_width(fonts, &st, text);
            let base = c.y + m.x_height * 3 / 4;
            draw_text(fb, fonts, &st, text, c.x - w / 2, base, None, BLACK);
            if f == Fmt::Strike {
                hline(fb, c.x - w / 2 - px(6.0), c.x + w / 2 + px(6.0), base - m.x_height * 3 / 4, px(3.0), BLACK);
            }
        }
    }

    fn render_editor(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, body: Rectangle, clip: Rectangle, es: &EditState) {
        let l = &es.layout;
        if l.lines.is_empty() {
            return;
        }
        let x0 = body.min.x + self.pad();
        let y0 = body.min.y + px(TEXT_TOP) - l.lines[es.top].y;
        let item = self.edit_geo().item;
        let features = editor_features();
        let dpi = CURRENT_DEVICE.dpi;
        let text = &es.editor.text;
        let bm = metrics(fonts, &body_style());
        for (i, line) in l.lines.iter().enumerate().skip(es.top) {
            let y = y0 + line.y;
            if y + line.height > body.max.y {
                break;
            }
            if y + line.height <= clip.min.y || y >= clip.max.y {
                continue;
            }
            let baseline = y + line.ascent;
            let p = &l.paras[line.para];
            let first = line.start == p.content;
            let zone = x0 + line.x - item;
            match p.kind {
                Kind::Title if p.content == p.end => {
                    draw_text(fb, fonts, &look_style(rich::base_look(Kind::Title)), "Title", x0, baseline, None, GRAY10);
                },
                Kind::Bullet if first => {
                    let (r, cx, cy) = (px(7.0), zone + px(18.0), baseline - bm.x_height / 2);
                    rounded(fb, &rect![cx - r, cy - r, cx + r + 1, cy + r + 1], r, BLACK, None);
                },
                Kind::Task(done) if first => {
                    let size = px(44.0);
                    draw_checkbox(fb, pt!(zone, baseline - bm.x_height / 2 - size / 2), size, done);
                },
                Kind::Numbered(n, sep) if first => {
                    draw_text(fb, fonts, &body_style(), &format!("{}{}", n, sep), zone, baseline, None, BLACK);
                },
                Kind::Quote => {
                    fb.draw_rectangle(&rect![x0 + px(4.0), y + px(4.0), x0 + px(10.0), y + line.height - px(4.0)], GRAY08);
                },
                _ => (),
            }
            if p.kind == Kind::Labels {
                self.render_chips(fb, fonts, es, i, pt!(x0 + line.x, y));
            } else {
                let done = p.kind == Kind::Task(true);
                for s in &l.segs[line.para] {
                    let (a, b) = (s.start.max(line.start), s.end.min(line.end));
                    if a >= b {
                        continue;
                    }
                    let x = x0 + line.x + l.offset(i, a);
                    let st = look_style(s.look);
                    let font = font_from_style(fonts, &st, dpi);
                    let plan = font.plan(&text[a..b], None, Some(&features));
                    let color = if s.look.marker { GRAY08 } else if done { GRAY07 } else { BLACK };
                    font.render(fb, color, &plan, pt!(x, baseline));
                    let xh = metrics(fonts, &st).x_height;
                    if (s.look.strike || done) && !s.look.marker {
                        hline(fb, x, x + plan.width, baseline - xh / 2 - px(1.0), px(2.5), color);
                    }
                    if s.look.underline && !s.look.marker {
                        hline(fb, x, x + plan.width, baseline + px(6.0), px(2.5), color);
                    }
                }
            }
            if let Some(sel) = es.editor.selection() {
                let (a, b) = (sel.start.max(line.start), sel.end.min(line.end));
                // A line wholly inside the selection shows a little past its end.
                let through = sel.end > line.end && sel.start <= line.end;
                if a < b || through {
                    let xa = x0 + line.x + l.offset(i, a);
                    let xb = x0 + line.x + l.offset(i, b) + if through { px(12.0) } else { 0 };
                    if xb > xa {
                        fb.invert_region(&rect![xa, y + px(2.0), xb, y + line.height - px(2.0)]);
                    }
                }
            } else if i == es.cursor_line && self.kbd.is_some() {
                let x = x0 + es.cursor_x;
                fb.draw_rectangle(&rect![x, y + px(8.0), x + px(3.0), y + line.height - px(6.0)], BLACK);
            }
        }
        // Scroll position, on the right edge.
        let avail = body.height() as i32 - 2 * px(TEXT_TOP);
        if l.height > avail {
            let thumb = (avail * avail / l.height).max(px(30.0));
            let max_y = l.height - avail;
            let top = body.min.y + px(TEXT_TOP) + (avail - thumb) * l.lines[es.top].y.min(max_y) / max_y.max(1);
            fb.draw_rectangle(&rect![body.max.x - px(10.0), top, body.max.x - px(4.0), top + thumb], GRAY08);
        }
    }

    /// The labels of line `i`, as chips, from `origin` (the line's top left corner).
    fn render_chips(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, es: &EditState, i: usize, origin: Point) {
        let l = &es.layout;
        let line = &l.lines[i];
        let geo = self.edit_geo();
        let st = look_style(rich::base_look(Kind::Labels));
        let m = metrics(fonts, &st);
        let chip_h = px(62.0);
        let cy = origin.y + line.height / 2;
        let text = &es.editor.text;
        let mut x = origin.x;
        let mut token: Option<(usize, i32)> = None;
        let widths: Vec<(usize, i32)> = l.widths[line.para].iter().copied().filter(|&(k, _)| k >= line.start && k < line.end).collect();
        let n = widths.len();
        for (k, &(idx, w)) in widths.iter().enumerate() {
            let space = text[idx..].starts_with(' ');
            if !space && token.is_none() {
                token = Some((idx, x));
            }
            x += w;
            let ends = k + 1 == n || text[widths[k + 1].0..].starts_with(' ');
            if let (Some((start, tx)), false, true) = (token, space, ends) {
                let end = idx + text[idx..].chars().next().map_or(0, char::len_utf8);
                let chip = rect![tx, cy - chip_h / 2, x, cy + chip_h / 2];
                rounded(fb, &chip, chip_h / 2, GRAY14, None);
                draw_text(fb, fonts, &st, &text[start..end], tx + geo.chip_pad, cy + m.x_height / 2, None, BLACK);
                token = None;
            }
        }
    }

    fn sections(&self) -> Vec<Rectangle> {
        let r = self.regions();
        let mut v = vec![r.status, r.header, r.body];
        v.extend(r.chips);
        v.extend(r.footer);
        v
    }
}

fn layout_markdown(text: &str, width: i32, pad: i32, fonts: &mut Fonts) -> Vec<VLine> {
    let mut lines = Vec::new();
    let body = metrics(fonts, &body_style());
    let em = body.em;
    for (bi, block) in markdown::parse(text).into_iter().enumerate() {
        let (size, base_variant, family) = match block.kind {
            BlockKind::Heading(1) => (BODY_SIZE * 3 / 2, Variant::BOLD, Family::SansSerif),
            BlockKind::Heading(2) => (BODY_SIZE * 13 / 10, Variant::BOLD, Family::SansSerif),
            BlockKind::Heading(_) => (BODY_SIZE * 23 / 20, Variant::BOLD, Family::SansSerif),
            BlockKind::Code => (BODY_SIZE * 9 / 10, Variant::REGULAR, Family::Monospace),
            BlockKind::Quote => (BODY_SIZE, Variant::ITALIC, Family::SansSerif),
            _ => (BODY_SIZE, Variant::REGULAR, Family::SansSerif),
        };
        match block.kind {
            BlockKind::Blank => {
                lines.push(VLine { height: body.line_height / 2, ascent: 0, runs: Vec::new(), deco: Deco::None, task: None });
                continue;
            },
            BlockKind::Rule => {
                lines.push(VLine { height: body.line_height, ascent: 0, runs: Vec::new(), deco: Deco::Rule, task: None });
                continue;
            },
            BlockKind::Heading(_) if bi > 0 => {
                lines.push(VLine { height: body.line_height / 3, ascent: 0, runs: Vec::new(), deco: Deco::None, task: None });
            },
            _ => (),
        }
        let indent = pad + block.indent as i32 * 2 * em;
        let marker = match &block.kind {
            BlockKind::Bullet => em * 3 / 2,
            BlockKind::Numbered(label) => (em * 3 / 2).max(text_width(fonts, &body_style(), label) + em / 2),
            BlockKind::Task { .. } => em * 3 / 2,
            BlockKind::Quote => em,
            BlockKind::Code => em / 2,
            _ => 0,
        };
        let x_start = indent + marker;
        let max_x = width - pad;
        let (done, task_line) = match block.kind {
            BlockKind::Task { done, line } => (done, Some(line)),
            _ => (false, None),
        };
        let color = if done { GRAY08 } else { BLACK };

        let mut runs: Vec<Run> = Vec::new();
        let mut block_lines: Vec<Vec<Run>> = Vec::new();
        let mut x = x_start;
        for span in &block.spans {
            let SpanStyle { bold, italic, code, strike, underline } = span.style;
            let mut variant = base_variant;
            if bold {
                variant |= Variant::BOLD;
            }
            if italic {
                variant ^= Variant::ITALIC;
            }
            let fam = if code { Family::Monospace } else { family };
            let st = style(fam, variant, size);
            for token in span.text.split_inclusive(' ') {
                let w = text_width(fonts, &st, token.trim_end_matches(' '));
                let full = text_width(fonts, &st, token);
                if x + w > max_x && x > x_start {
                    block_lines.push(std::mem::take(&mut runs));
                    x = x_start;
                }
                if w > max_x - x_start {
                    // A word longer than the line: cut it anywhere.
                    let mut piece = String::new();
                    for c in token.chars() {
                        piece.push(c);
                        if x + text_width(fonts, &st, &piece) > max_x && piece.chars().count() > 1 {
                            piece.pop();
                            runs.push(Run { x, text: std::mem::take(&mut piece), family: fam, variant, size, color, strike, underline });
                            block_lines.push(std::mem::take(&mut runs));
                            x = x_start;
                            piece.push(c);
                        }
                    }
                    let pw = text_width(fonts, &st, &piece);
                    runs.push(Run { x, text: piece, family: fam, variant, size, color, strike, underline });
                    x += pw;
                    continue;
                }
                match runs.last_mut() {
                    Some(last) if last.family == fam && last.variant == variant && last.strike == strike &&
                                  last.underline == underline => last.text.push_str(token),
                    _ => runs.push(Run { x, text: token.to_string(), family: fam, variant, size, color, strike, underline }),
                }
                x += full;
            }
        }
        block_lines.push(runs);

        for (li, runs) in block_lines.into_iter().enumerate() {
            let mut height = 0;
            let mut ascent = 0;
            for run in &runs {
                let m = metrics(fonts, &style(run.family, run.variant, run.size));
                height = height.max(m.line_height);
                ascent = ascent.max(m.ascender);
            }
            if runs.is_empty() {
                let m = metrics(fonts, &style(family, base_variant, size));
                height = m.line_height;
                ascent = m.ascender;
            }
            let deco = match (&block.kind, li) {
                (BlockKind::Bullet, 0) => Deco::Bullet(indent + em / 3),
                (BlockKind::Numbered(label), 0) => Deco::Number(indent, label.clone()),
                (BlockKind::Task { .. }, 0) => Deco::Task { x: indent, done },
                (BlockKind::Quote, _) => Deco::Quote,
                (BlockKind::Code, _) => Deco::Code,
                _ => Deco::None,
            };
            lines.push(VLine { height, ascent, runs, deco, task: task_line });
        }
    }
    lines
}

impl View for NotesApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(point)) => {
                self.handle_tap(point, hub, rq, context);
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(point, finger)) => {
                if self.popup.is_none() && self.confirm.is_none() {
                    if let Some(i) = self.kbd.as_ref().and_then(|k| k.key_at(point)) {
                        self.handle_kbd_key(i, true, hub, rq, context);
                        return true;
                    }
                }
                self.handle_hold(point, finger, rq, context);
                true
            },
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                if self.picker.is_some() {
                    let place = self.picker_place();
                    let r = match status {
                        FingerStatus::Down => self.picker.as_mut().and_then(|p| p.press(position, &mut context.fonts, place)),
                        FingerStatus::Up => self.picker.as_mut().and_then(|p| p.release(&mut context.fonts, place)),
                        _ => None,
                    };
                    if let Some(r) = r {
                        let mode = if status == FingerStatus::Down { UpdateMode::Fast } else { UpdateMode::Gui };
                        rq.add(RenderData::no_wait(self.id, r, mode));
                    }
                    return false;
                }
                if self.popup.is_some() || self.confirm.is_some() {
                    let place = self.confirm_place();
                    let r = match status {
                        FingerStatus::Down => self.popup.as_mut().and_then(|p| p.press(position))
                            .or_else(|| self.confirm.as_mut().and_then(|c| c.press(position, &mut context.fonts, place))),
                        FingerStatus::Up => self.popup.as_mut().and_then(|p| p.release())
                            .or_else(|| self.confirm.as_mut().and_then(|c| c.release(&mut context.fonts, place))),
                        _ => None,
                    };
                    if let Some(r) = r {
                        let mode = if status == FingerStatus::Down { UpdateMode::Fast } else { UpdateMode::Gui };
                        rq.add(RenderData::no_wait(self.id, r, mode));
                    }
                    return false;
                }
                // Selecting: the finger slides, then lifts.
                if let (Some((finger, ..)), Event::Device(DeviceEvent::Finger { id, .. })) = (self.drag, evt) {
                    if *id == finger {
                        match status {
                            FingerStatus::Motion => self.drag_selection(position, rq, context),
                            FingerStatus::Up => {
                                self.drag = None;
                                self.edit_changed(rq, context);
                                self.selection_menu(context);
                            },
                            _ => (),
                        }
                        return true;
                    }
                }
                let id = self.id;
                let Some(kbd) = self.kbd.as_mut() else { return false };
                match status {
                    FingerStatus::Down if kbd.rect.includes(position) => {
                        if let Some(i) = kbd.key_at(position) {
                            kbd.press(Some(i));
                            if kbd.pressed().is_some() {
                                let (rect, mode) = kbd.press_refresh(i);
                                rq.add(RenderData::no_wait(id, rect, mode));
                            }
                        }
                        true
                    },
                    FingerStatus::Up => {
                        if let Some(i) = kbd.release() {
                            rq.add(RenderData::no_wait(id, kbd.key_rect(i), UpdateMode::Gui));
                        }
                        false
                    },
                    _ => false,
                }
            },
            Event::Gesture(GestureEvent::Swipe { start, .. }) if self.kbd.as_ref().is_some_and(|k| k.rect.includes(start)) => true,
            Event::Gesture(GestureEvent::Swipe { dir, start, .. })
                if self.rect.includes(start) && self.confirm.is_none() && self.popup.is_none() => {
                let forward = match (&self.screen, dir) {
                    (Screen::Edit(_), Dir::North) => Some(true),
                    (Screen::Edit(_), Dir::South) => Some(false),
                    (Screen::Edit(_), _) => None,
                    (_, Dir::West) | (_, Dir::North) => Some(true),
                    (_, Dir::East) | (_, Dir::South) => Some(false),
                };
                if let Some(forward) = forward {
                    self.turn_page(forward, rq, context);
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                match code {
                    ButtonCode::Forward => self.turn_page(true, rq, context),
                    ButtonCode::Backward => self.turn_page(false, rq, context),
                    _ => return false,
                }
                true
            },
            Event::Keyboard(ref kbd) => {
                self.handle_keyboard(kbd.clone(), hub, rq, context);
                true
            },
            // Typing paused: redraw the typed lines in grays (they were drawn in black and
            // white for the fast waveform, so their edges change: a partial update does).
            Event::Update(UpdateMode::Gui) => {
                if self.last_key.is_some_and(|t| t.elapsed() >= TYPING_PAUSE - std::time::Duration::from_millis(50)) {
                    self.last_key = None;
                    let typed = self.typed.take();
                    if matches!(self.screen, Screen::Edit(_)) {
                        let rect = typed.unwrap_or_else(|| self.regions().body);
                        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Gui));
                        self.refresh_header(rq);
                    }
                }
                true
            },
            Event::Back => {
                if self.popup.take().is_some() || self.picker.take().is_some() {
                    self.full_refresh(rq);
                    return true;
                }
                if self.confirm.is_some() {
                    self.do_action(Action::Confirm(false), hub, rq, context);
                    return true;
                }
                match self.screen {
                    Screen::Edit(_) => self.do_action(Action::Done, hub, rq, context),
                    Screen::View(_) => self.open_list(rq),
                    // As the header's arrow: back to Titos.
                    Screen::List(_) => self.do_action(Action::Quit, hub, rq, context),
                }
                true
            },
            // Autosave every minute, and before sleeping.
            Event::ClockTick | Event::Suspend => {
                self.save_or_notify();
                rq.add(RenderData::no_wait(self.id, self.regions().status, UpdateMode::Gui));
                self.refresh_header(rq);
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let r = self.regions();
        let mut lap = Lap::new();
        if r.status.overlaps(&rect) {
            self.render_status(fb, fonts, r.status);
        }
        if r.header.overlaps(&rect) {
            self.render_header(fb, fonts, r.header);
            lap.mark("header");
        }
        if let Some(chips) = r.chips.filter(|c| c.overlaps(&rect)) {
            self.render_filter_chips(fb, fonts, chips);
        }
        if r.body.overlaps(&rect) {
            // Typing: only the editor rows asked for.
            let clip = self.editor_snap(&rect).unwrap_or(r.body);
            fb.draw_rectangle(&clip, WHITE);
            lap.mark("clear body");
            match &self.screen {
                Screen::List(_) => self.render_grid(fb, fonts, r.body),
                Screen::View(vs) => self.render_view(fb, fonts, r.body, vs),
                // While typing, the text is shown with the fast waveform: black and white.
                Screen::Edit(es) if self.last_key.is_some() => self.render_editor(&mut MonoFb(fb), fonts, r.body, clip, es),
                Screen::Edit(es) => self.render_editor(fb, fonts, r.body, clip, es),
            }
            lap.mark("body");
        }
        if let Some(footer) = r.footer.filter(|f| f.overlaps(&rect)) {
            self.render_fmt_bar(fb, fonts, footer);
        }
        if let Some(kbd) = self.kbd.as_ref().filter(|k| k.rect.overlaps(&rect)) {
            kbd.render(fb, fonts, rect);
        }
        if let Some(popup) = self.popup.as_ref().filter(|p| p.rect.overlaps(&rect)) {
            popup.render(fb, fonts);
        }
        if let Some(c) = self.confirm.as_ref().filter(|_| r.body.overlaps(&rect)) {
            c.render(fb, fonts, self.confirm_place());
        }
        if let Some(p) = self.picker.as_ref().filter(|_| r.body.overlaps(&rect)) {
            p.render(fb, fonts, self.picker_place());
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        if let Some(band) = self.editor_snap(rect) {
            return band;
        }
        // The sections drawn, and what was asked (a key of the keyboard).
        let mut covered: Option<Rectangle> = rect.intersection(&self.rect);
        for section in self.sections() {
            if section.overlaps(rect) {
                match covered.as_mut() {
                    Some(c) => c.absorb(&section),
                    None => covered = Some(section),
                }
            }
        }
        covered.unwrap_or(*rect)
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.rect = rect;
        // Menus are placed for the old size; the cards are laid out again.
        self.popup = None;
        self.drag = None;
        self.cards.borrow_mut().clear();
        let had_keyboard = self.keyboard_top().is_some();
        self.hide_keyboard();
        if had_keyboard {
            self.show_keyboard(context);
        }
        self.layout_editor(&mut context.fonts);
        self.layout_view(&mut context.fonts);
        if matches!(self.screen, Screen::List(_)) {
            self.page = self.page.min(self.grid_pages().len() - 1);
        }
        self.full_refresh(rq);
    }

    fn is_background(&self) -> bool {
        true
    }

    // Landscape too: a wider page to write on (Titos' rotation lock is followed).
    fn might_rotate(&self) -> bool {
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

impl ui::app::App for NotesApp {
    fn name(&self) -> &str {
        "Notes"
    }

    fn on_quit(&mut self) {
        self.save_or_rescue();
    }

    // Saved as when quitting; the menus closed, and the lines typed last no longer in the
    // fast black and white waveform: the redraw on waking is the whole screen in grays.
    fn on_sleep(&mut self) {
        self.save_or_rescue();
        self.popup = None;
        self.last_key = None;
        self.typed = None;
    }
}

/// The calendar's file (Calendar's, shared), where the notes' reminders are.
fn open_calendar() -> Calendar {
    let path = calendar_store::default_path();
    Calendar::open_or_keep(&path)
}

/// Where the notes live: `$NOTES_DIR`, or `default`.
pub fn notes_dir(default: &str) -> PathBuf {
    std::env::var_os("NOTES_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(default).to_path_buf())
}

/// Where a note goes that can't be saved in the notes' folder: `$NOTES_RESCUE`; on the Kindle
/// the big partition, or the memory when that's with the PC; else a folder here.
pub fn rescue_dirs() -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os("NOTES_RESCUE") {
        return vec![PathBuf::from(dir)];
    }
    if Path::new("/mnt/us").is_dir() {
        return vec![PathBuf::from("/mnt/us/notes-rescue"), PathBuf::from("/tmp/notes-rescue")];
    }
    vec![PathBuf::from("notes-rescue")]
}

// NOTES_TRACE: time the parts of a render.
struct Lap(Option<std::time::Instant>);

impl Lap {
    fn new() -> Lap {
        static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("NOTES_TRACE").is_some());
        Lap(TRACE.then(std::time::Instant::now))
    }

    fn mark(&mut self, what: &str) {
        if let Some(t) = self.0 {
            eprintln!("        {}: {:.1} ms", what, t.elapsed().as_secs_f64() * 1000.0);
            self.0 = Some(std::time::Instant::now());
        }
    }
}

fn card_hash(note: &Note) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = ui::fxhash::FxHasher::default();
    note.title.hash(&mut hasher);
    note.body.hash(&mut hasher);
    hasher.finish()
}

/// Advances and line heights of the editor's fonts, for `rich::layout`.
struct FontMeasure<'a> {
    fonts: &'a mut Fonts,
    advances: &'a mut FxHashMap<(Look, char), i32>,
}

impl rich::Measure for FontMeasure<'_> {
    fn advance(&mut self, look: Look, c: char) -> i32 {
        let fonts = &mut *self.fonts;
        *self.advances.entry((look, c)).or_insert_with(|| {
            let font = font_from_style(fonts, &look_style(look), CURRENT_DEVICE.dpi);
            let mut buf = [0u8; 4];
            font.plan(&*c.encode_utf8(&mut buf), None, Some(&editor_features())).width
        })
    }

    fn line(&mut self, size: Size) -> (i32, i32) {
        let m = metrics(self.fonts, &look_style(Look::new(size)));
        (m.ascender, m.line_height)
    }
}

fn look_style(look: Look) -> Style {
    if look.chip {
        return sans(UI_SIZE);
    }
    let size = match look.size {
        Size::Title => 124,
        Size::H1 => 110,
        Size::H2 => 96,
        Size::Body => BODY_SIZE,
    };
    if look.code {
        return style(Family::Monospace, Variant::REGULAR, size * 9 / 10);
    }
    let mut variant = Variant::REGULAR;
    if look.bold {
        variant |= Variant::BOLD;
    }
    if look.italic {
        variant |= Variant::ITALIC;
    }
    style(Family::SansSerif, variant, size)
}

fn edit_status(es: &EditState) -> String {
    match &es.saved {
        _ if es.editor.dirty => "Not saved yet".to_string(),
        Some(time) => format!("Saved {}", time),
        None => "New note".to_string(),
    }
}

fn modified(path: &Path) -> Option<ui::chrono::DateTime<ui::chrono::Local>> {
    Some(fs::metadata(path).and_then(|m| m.modified()).ok()?.into())
}

/// When the file was last written (HH:MM).
fn saved_time(path: &Path) -> Option<String> {
    Some(modified(path)?.format("%H:%M").to_string())
}

/// When the file was last written: "Dec 4, 21:55".
fn edited_time(path: &Path) -> Option<String> {
    Some(modified(path)?.format("%b %-d, %H:%M").to_string())
}

enum CardBlock {
    Text,
    // A bullet or numbered item, with its marker.
    Item(String),
    Task(bool),
}

/// What a card shows of a note's body: its non-empty blocks, without labels.
fn card_blocks(note: &Note) -> Vec<(CardBlock, String)> {
    markdown::parse(&note.body).into_iter().filter_map(|block| {
        let text: String = block.spans.iter().map(|s| s.text.as_str()).collect();
        let text = store::strip_labels(&text);
        let kind = match &block.kind {
            BlockKind::Blank | BlockKind::Rule => return None,
            BlockKind::Task { done, .. } => CardBlock::Task(*done),
            BlockKind::Bullet => CardBlock::Item("•".to_string()),
            BlockKind::Numbered(label) => CardBlock::Item(label.clone()),
            _ => CardBlock::Text,
        };
        (!text.is_empty()).then_some((kind, text))
    }).take(CARD_LINES).collect()
}

/// A card's height, from its text (up to `CARD_LINES` lines), so that two columns of
/// cards of different heights can be laid out without fonts: lines are counted with an
/// average advance, then the card shows what really fits.
fn card_height(note: &Note, width: i32) -> i32 {
    let em = |size: u32| size as f32 / 10.0 * 300.0 / 72.0;
    let (body, title) = (em(CARD_SIZE), em(CARD_TITLE_SIZE));
    let max_w = width as f32 * 300.0 / CURRENT_DEVICE.dpi as f32 - 2.0 * CARD_PAD;
    let wrapped = |text: &str, indent: f32| {
        let per_line = ((max_w - indent) / (body * 0.5)).max(1.0);
        (text.chars().count() as f32 * 1.1 / per_line).ceil() as usize
    };
    let lines: usize = card_blocks(note).iter().map(|(kind, text)| match kind {
        CardBlock::Task(_) => 1,
        CardBlock::Item(_) => wrapped(text, body * 1.3),
        CardBlock::Text => wrapped(text, 0.0),
    }).sum::<usize>().min(CARD_LINES);
    let h = CARD_PAD + title * 1.07 + 16.0 + lines as f32 * body * 1.362 + CARD_FOOT;
    px(h.max(CARD_MIN_H))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::{channel, Receiver};
    use ui::app::App;
    use ui::battery::FakeBattery;
    use ui::framebuffer::Pixmap;

    /// The app on a folder of its own, headless.
    struct Bench {
        dir: PathBuf,
        app: NotesApp,
        context: Context,
        hub: Hub,
        rx: Receiver<Event>,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let dir = std::env::temp_dir().join(format!("titos-notes-app-{}-{}", name, std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Bench::open(dir)
        }

        /// Notes started (again) on `dir`.
        fn open(dir: PathBuf) -> Bench {
            static ASSETS: std::sync::Once = std::sync::Once::new();
            ASSETS.call_once(|| {
                std::env::set_var("TITOS_CALENDAR", std::env::temp_dir().join("titos-notes-app-no-calendar.json"));
                std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")).unwrap();
            });
            let (w, h) = CURRENT_DEVICE.dims;
            let mut context = ui::app::build_context(Box::new(Pixmap::new(w, h, 1)), Box::new(FakeBattery::new())).unwrap();
            let (hub, rx) = channel();
            let app = NotesApp::new(Store::new(dir.join("data")).unwrap(), vec![dir.join("rescue")], &hub, &mut context);
            Bench { dir, app, context, hub, rx }
        }

        fn act(&mut self, action: Action) {
            self.app.do_action(action, &self.hub, &mut RenderQueue::new(), &mut self.context);
        }

        fn event(&mut self, evt: Event) {
            let mut bus = std::collections::VecDeque::new();
            self.app.handle_event(&evt, &self.hub, &mut bus, &mut RenderQueue::new(), &mut self.context);
        }

        fn write(&mut self, text: &str) {
            let Screen::Edit(es) = &mut self.app.screen else { panic!("not in the editor") };
            es.editor.edit(EditKind::Other, |e| e.insert_str(text));
        }

        /// The notes' folder takes no new file (as when the partition is full), or does again.
        fn full(&self, full: bool) {
            ui::testing::obey_permissions();
            fs::set_permissions(self.dir.join("data"), fs::Permissions::from_mode(if full { 0o555 } else { 0o755 })).ok();
        }

        fn messages(&self) -> Vec<String> {
            self.rx.try_iter().filter_map(|e| match e { Event::Notify(msg) => Some(msg), _ => None }).collect()
        }

        fn rescued(&self) -> usize {
            Rescue::list(&[self.dir.join("rescue")]).len()
        }

        fn note(&self, name: &str) -> String {
            fs::read_to_string(self.dir.join("data").join(name)).unwrap_or_default()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.full(false);
        }
    }

    fn clean(b: Bench) {
        b.full(false);
        fs::remove_dir_all(&b.dir).unwrap();
    }

    #[test]
    fn autosave_says_once_that_it_fails() {
        let mut b = Bench::new("autosave");
        b.act(Action::New);
        b.write("One");
        b.full(true);
        b.event(Event::ClockTick);
        assert_eq!(b.messages().len(), 1);
        b.event(Event::ClockTick);
        assert!(b.messages().is_empty());
        b.full(false);
        b.event(Event::ClockTick);
        assert_eq!(b.note("one.md"), "One");
        // Failing again: another streak, said again.
        b.write(" more");
        b.full(true);
        b.event(Event::ClockTick);
        assert_eq!(b.messages().len(), 1);
        assert_eq!(b.rescued(), 0);
        clean(b);
    }

    #[test]
    fn a_sleep_that_cant_save_keeps_a_copy_until_it_can() {
        let mut b = Bench::new("sleep");
        b.act(Action::New);
        b.write("One");
        b.full(true);
        b.app.on_sleep();
        b.write(" more");
        b.app.on_sleep();
        assert_eq!(b.messages().len(), 1);
        assert_eq!(b.rescued(), 1, "the last copy only");
        b.full(false);
        b.event(Event::ClockTick);
        assert_eq!(b.note("one-more.md"), "One more");
        assert_eq!(b.rescued(), 0);
        clean(b);
    }

    #[test]
    fn a_note_not_saved_at_quit_is_offered_at_the_next_start() {
        let mut b = Bench::new("quit");
        fs::write(b.dir.join("data/one.md"), "One").unwrap();
        b.app.open_file(&b.dir.join("data/one.md"), &mut b.context);
        b.write(" more");
        b.full(true);
        b.app.on_quit();
        assert_eq!(b.rescued(), 1);
        assert_eq!(b.note("one.md"), "One");

        // Not now: asked again at the next start.
        let mut b = Bench::open(b.dir.clone());
        assert!(b.app.confirm.is_some());
        b.event(Event::Back);
        assert!(b.app.confirm.as_ref().is_some_and(|c| c.action.1 == ConfirmKind::DiscardRescue));
        b.event(Event::Back);
        assert!(b.app.confirm.is_none());
        b.app.open_list(&mut RenderQueue::new());
        assert!(b.app.confirm.is_none());
        assert_eq!(b.rescued(), 1);

        // Still full: restored in the editor, the copy kept.
        b.full(true);
        let mut b = Bench::open(b.dir.clone());
        b.full(true);
        b.act(Action::Confirm(true));
        assert!(matches!(&b.app.screen, Screen::Edit(es) if es.editor.text == "One more" && es.editor.dirty));
        assert_eq!((b.messages().len(), b.rescued()), (1, 1));
        b.full(false);
        b.act(Action::Done);
        assert!(matches!(b.app.screen, Screen::View(_)));
        assert_eq!(b.note("one.md"), "One more");
        assert_eq!(b.rescued(), 0);
        let b = Bench::open(b.dir.clone());
        assert!(b.app.confirm.is_none());
        clean(b);
    }

    #[test]
    fn a_note_that_isnt_utf8_stays_in_the_viewer() {
        let mut b = Bench::new("latin1");
        let path = b.dir.join("data/old.txt");
        let bytes = b"caf\xe9\n- [ ] task\n";
        fs::write(&path, bytes).unwrap();
        b.app.open_view(path.clone(), 0, &mut RenderQueue::new(), &mut b.context);
        b.act(Action::Edit);
        assert!(matches!(b.app.screen, Screen::View(_)));
        assert_eq!(b.messages().len(), 1);
        // Ticking a box would save what's shown over it.
        let y = {
            let Screen::View(vs) = &b.app.screen else { unreachable!() };
            let before: i32 = vs.lines.iter().take_while(|l| l.task.is_none()).map(|l| l.height).sum();
            b.app.regions().body.min.y + b.app.pad() + before + px(10.0)
        };
        b.event(Event::Gesture(GestureEvent::Tap(pt!(300, y))));
        assert_eq!(b.messages().len(), 1);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        // From the File Manager.
        let mut b = Bench::open(b.dir.clone());
        b.app.open_file(&path, &mut b.context);
        assert!(matches!(b.app.screen, Screen::View(_)));
        assert_eq!(b.messages().len(), 1);
        clean(b);
    }

    #[test]
    fn the_trash_is_read_when_shown_and_emptied_when_asked() {
        let mut b = Bench::new("trash");
        for (name, text) in [("a.md", "A"), ("b.md", "B"), (".trash/c.md", "C"), (".trash/d.md", "D")] {
            fs::create_dir_all(b.dir.join("data/.trash")).unwrap();
            fs::write(b.dir.join("data").join(name), text).unwrap();
        }
        b.app.reload_notes();
        assert_eq!((b.app.active.len(), b.app.trashed.len(), b.app.trash_count), (2, 0, 2));
        b.act(Action::Tab(Tab::Trash));
        assert_eq!(b.app.trashed.len(), 2);
        b.act(Action::EmptyTrash);
        b.act(Action::Confirm(false));
        assert_eq!(b.app.trashed.len(), 2);
        b.act(Action::EmptyTrash);
        b.act(Action::Confirm(true));
        assert_eq!((b.app.trashed.len(), b.app.trash_count), (0, 0));
        assert_eq!(b.app.store.trash_count(), 0);
        b.act(Action::Tab(Tab::All));
        assert_eq!(b.app.active.len(), 2);
        clean(b);
    }

    #[test]
    fn an_unwanted_copy_is_deleted_when_asked() {
        let b = Bench::new("discard");
        for text in ["One", "Two"] {
            Rescue::write(&[b.dir.join("rescue")], None, text).unwrap();
        }
        let mut b = Bench::open(b.dir.clone());
        b.act(Action::Confirm(false));
        assert_eq!(b.rescued(), 2, "not yet");
        b.act(Action::Confirm(true));
        assert_eq!(b.rescued(), 1);
        // The other one is offered next, and kept.
        assert!(b.app.confirm.as_ref().is_some_and(|c| c.action.1 == ConfirmKind::Restore));
        b.act(Action::Confirm(false));
        b.act(Action::Confirm(false));
        assert!(b.app.confirm.is_none());
        assert_eq!(b.rescued(), 1);
        clean(b);
    }
}
