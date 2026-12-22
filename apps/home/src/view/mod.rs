//! Views are organized as a tree. A view might receive / send events and render itself.
//!
//! The z-level of the n-th child of a view is less or equal to the z-level of its n+1-th child.
//!
//! Events travel from the root to the leaves, only the leaf views will handle the root events, but
//! any view can send events to its parent. From the events it receives from its children, a view
//! resends the ones it doesn't handle to its own parent. Hence an event sent from a child might
//! bubble up to the root. If it reaches the root without being captured by any view, then it will
//! be written to the main event channel and will be sent to every leaf in one of the next loop
//! iterations.

pub mod common;
pub mod filler;
pub mod icon;
pub mod label;
pub mod button;
pub mod slider;
pub mod input_field;
pub mod page_label;
pub mod named_input;
pub mod search_bar;
pub mod dialog;
pub mod notification;
pub mod intermission;
pub mod frontlight;
pub mod presets_list;
pub mod preset;
pub mod menu;
pub mod menu_entry;
pub mod keyboard;
pub mod home;
pub mod reader;
pub mod explain;
pub mod footnote;
pub mod picture;
pub mod search;
/// Titos' widgets (status bar, Header, Menu, Dialog, text), shared with the apps.
pub use ::ui::widgets as ui;

use std::ops::{Deref, DerefMut};
use std::time::{Instant, Duration};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::mpsc::Sender;
use std::sync::atomic::{AtomicU64, Ordering};
use std::collections::VecDeque;
use std::fmt::{self, Debug};
use fxhash::FxHashMap;
use downcast_rs::{Downcast, impl_downcast};
use crate::font::Fonts;
use crate::color::Color;
use crate::document::book::{Pos, Target};
use crate::settings::{ButtonScheme, RotationLock};
use crate::metadata::{Info, SortMethod, TextAlign, SimpleStatus};
use crate::geom::{LinearDir, CycleDir, Rectangle, Boundary};
use crate::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use crate::input::{DeviceEvent, FingerStatus};
use crate::gesture::GestureEvent;
use crate::context::Context;

// Border thicknesses in pixels, at 300 DPI.
pub const THICKNESS_SMALL: f32 = 1.0;
pub const THICKNESS_MEDIUM: f32 = 2.0;
pub const THICKNESS_LARGE: f32 = 3.0;

// Border radii in pixels, at 300 DPI.
pub const BORDER_RADIUS_MEDIUM: f32 = 9.0;
pub const BORDER_RADIUS_LARGE: f32 = 12.0;

// Big and small bar heights in pixels, at 300 DPI.
// On the *Aura ONE*, the height is exactly `2 * sb + 10 * bb`.
pub const SMALL_BAR_HEIGHT: f32 = 121.0;
pub const BIG_BAR_HEIGHT: f32 = 163.0;

pub const CLOSE_IGNITION_DELAY: Duration = Duration::from_millis(150);

pub type Bus = VecDeque<Event>;
pub type Hub = Sender<Event>;

pub trait View: Downcast {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool;
    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts);
    fn rect(&self) -> &Rectangle;
    fn rect_mut(&mut self) -> &mut Rectangle;
    fn children(&self) -> &Vec<Box<dyn View>>;
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>>;
    fn id(&self) -> Id;

    fn render_rect(&self, _rect: &Rectangle) -> Rectangle {
        *self.rect()
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        *self.rect_mut() = rect;
    }

    fn child(&self, index: usize) -> &dyn View {
        self.children()[index].as_ref()
    }

    fn child_mut(&mut self, index: usize) -> &mut dyn View {
        self.children_mut()[index].as_mut()
    }

    fn len(&self) -> usize {
        self.children().len()
    }

    fn might_skip(&self, _evt: &Event) -> bool {
        false
    }

    fn might_rotate(&self) -> bool {
        true
    }

    fn is_background(&self) -> bool {
        false
    }

    fn view_id(&self) -> Option<ViewId> {
        None
    }
}

impl_downcast!(View);

impl Debug for Box<dyn View> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Box<dyn View>")
    }
}

// We start delivering events from the highest z-level to prevent views from capturing
// gestures that occurred in higher views.
// The consistency must also be ensured by the views: popups, for example, need to
// capture any tap gesture with a touch point inside their rectangle.
// A child can send events to the main channel through the *hub* or communicate with its parent through the *bus*.
// A view that wants to render can write to the rendering queue.
pub fn handle_event(view: &mut dyn View, evt: &Event, hub: &Hub, parent_bus: &mut Bus,
                    rq: &mut RenderQueue, context: &mut Context) -> bool {
    if view.len() > 0 {
        let mut captured = false;

        if view.might_skip(evt) {
            return captured;
        }

        let mut child_bus: Bus = VecDeque::with_capacity(1);

        for i in (0..view.len()).rev() {
            if handle_event(view.child_mut(i), evt, hub, &mut child_bus, rq, context) {
                captured = true;
                break;
            }
        }

        let mut temp_bus: Bus = VecDeque::with_capacity(1);

        child_bus.retain(|child_evt| !view.handle_event(child_evt, hub, &mut temp_bus, rq, context));

        parent_bus.append(&mut child_bus);
        parent_bus.append(&mut temp_bus);

        captured || view.handle_event(evt, hub, parent_bus, rq, context)
    } else {
        view.handle_event(evt, hub, parent_bus, rq, context)
    }
}

// We render from bottom to top. For a view to render it has to either appear in `ids` or intersect
// one of the rectangles in `bgs`. When we're about to render a view, if `wait` is true, we'll wait
// for all the updates in `updating` that intersect with the view.
// TITOS_TRACE: log slow renders.
static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TITOS_TRACE").is_some());

pub fn render(view: &dyn View, wait: bool, ids: &FxHashMap<Id, Vec<Rectangle>>, rects: &mut Vec<Rectangle>,
              bgs: &mut Vec<Rectangle>, fb: &mut dyn Framebuffer, fonts: &mut Fonts, updating: &mut Vec<UpdateData>) {
    let mut render_rects = Vec::new();

    if view.len() == 0 || view.is_background() {
        for rect in ids.get(&view.id()).cloned().into_iter().flatten()
                       .chain(rects.iter().filter_map(|r| r.intersection(view.rect())))
                       .chain(bgs.iter().filter_map(|r| r.intersection(view.rect()))) {
            let render_rect = view.render_rect(&rect);

            if wait {
                updating.retain(|update| {
                    let overlaps = render_rect.overlaps(&update.rect);
                    if overlaps && !update.has_completed() {
                        fb.wait(update.token)
                          .map_err(|e| eprintln!("Can't wait for {}, {}: {:#}",
                                                 update.token, update.rect, e))
                          .ok();
                    }
                    !overlaps
                });
            }

            let started = std::time::Instant::now();
            view.render(fb, rect, fonts);
            if *TRACE && started.elapsed().as_millis() >= 15 {
                eprintln!("      render {} ms: view {} {}", started.elapsed().as_millis(), view.id(), rect);
            }
            render_rects.push(render_rect);

            // Most views can't render a subrectangle of themselves.
            if *view.rect() == render_rect {
                break;
            }
        }
    } else {
        bgs.extend(ids.get(&view.id()).cloned().into_iter().flatten());
    }

    // Merge the contiguous zones to avoid having to schedule lots of small frambuffer updates.
    for rect in render_rects.into_iter() {
        if rects.is_empty() {
            rects.push(rect);
        } else {
            if let Some(last) = rects.last_mut() {
                if rect.extends(last) {
                    last.absorb(&rect);
                    let mut i = rects.len();
                    while i > 1 && rects[i-1].extends(&rects[i-2]) {
                        if let Some(rect) = rects.pop() {
                            if let Some(last) = rects.last_mut() {
                                last.absorb(&rect);
                            }
                        }
                        i -= 1;
                    }
                } else {
                    let mut i = rects.len();
                    while i > 0 && !rects[i-1].contains(&rect) {
                        i -= 1;
                    }
                    if i == 0 {
                        rects.push(rect);
                    }
                }
            }
        }
    }

    for i in 0..view.len() {
        render(view.child(i), wait, ids, rects, bgs, fb, fonts, updating);
    }
}

#[inline]
pub fn process_render_queue(view: &dyn View, rq: &mut RenderQueue, context: &mut Context, updating: &mut Vec<UpdateData>) {
    // Updates old enough to be done don't need a wait any more.
    updating.retain(|update| !update.has_completed());
    for ((mode, wait), pairs) in rq.drain(..) {
        let mut ids = FxHashMap::default();
        let mut rects = Vec::new();
        let mut bgs = Vec::new();

        for (id, rect) in pairs.into_iter().rev() {
            if let Some(id) = id {
                ids.entry(id).or_insert_with(Vec::new).push(rect);
            } else {
                bgs.push(rect);
            }
        }

        let started = Instant::now();
        render(view, wait, &ids, &mut rects, &mut bgs,
               context.fb.as_mut(), &mut context.fonts, updating);
        if *TRACE {
            eprintln!("      render pass {:?}: {} ms, {} rects", mode, started.elapsed().as_millis(), rects.len());
        }

        for rect in rects {
            let started = Instant::now();
            let result = context.fb.update(&rect, mode);
            if *TRACE {
                eprintln!("      update {} {:?}: {} ms", rect, mode, started.elapsed().as_millis());
            }
            match result {
                Ok(token) => { updating.push(UpdateData { token, rect, time: Instant::now()}); },
                Err(err) => { eprintln!("Can't update {}: {:#}.", rect, err); },
            }
        }
    }
}

#[inline]
pub fn wait_for_all(updating: &mut Vec<UpdateData>, context: &mut Context) {
    for update in updating.drain(..) {
        if update.has_completed() {
            continue;
        }
        context.fb.wait(update.token)
               .map_err(|e| eprintln!("Can't wait for {}, {}: {:#}",
                                      update.token, update.rect, e))
               .ok();
    }
}

/// The main loop's next event. A finger moving sends a report every few milliseconds, far
/// faster than an e-ink update (A2 ~100 ms, a gray one 250 ms and more) and so than the
/// loop, which waits for the previous update under a rectangle before drawing it again:
/// handled one by one, the reports piled up and a drag (a selection, a slider, the edge
/// light) lagged further and further behind the finger. The moves of the same finger that
/// wait in a row are taken as one, the last; the first other event is `held` for next time.
/// The gesture recognizer, ahead of the loop, still gets every point.
pub fn next_event(rx: &std::sync::mpsc::Receiver<Event>, held: &mut Option<Event>) -> Option<Event> {
    let mut evt = match held.take() {
        Some(evt) => evt,
        None => rx.recv().ok()?,
    };
    while let Event::Device(DeviceEvent::Finger { status: FingerStatus::Motion, id, .. }) = evt {
        match rx.try_recv() {
            Ok(next @ Event::Device(DeviceEvent::Finger { status: FingerStatus::Motion, id: next_id, .. })) if next_id == id => {
                evt = next;
            },
            Ok(next) => {
                *held = Some(next);
                break;
            },
            Err(_) => break,
        }
    }
    Some(evt)
}

#[derive(Debug, Clone)]
pub enum Event {
    Device(DeviceEvent),
    Gesture(GestureEvent),
    Keyboard(KeyboardEvent),
    // The focused field's letters before its cursor, for the keyboard's suggestions.
    TypedWord(String),
    Open(Box<Info>),
    OpenHtml(String, Option<String>),
    /// Titos: the next feed article, in place of the one in the reader (no Home in between).
    ReplaceHtml(String),
    /// Titos: a tap on a word, `reader::DOUBLE_TAP_DELAY` ago, with no second one: the
    /// reader acts on it now (the number tells which tap).
    TapTimeout(u32),
    /// A web page to load in the background (`reader::open_url`), then open in a new reader.
    OpenUrl(String, WebMode),
    /// A web page loaded whole (`web::fetch_page`): its `index.html`, assets beside it.
    OpenWebPage(PathBuf),
    /// The global search screen (`view::search`), with this query.
    OpenSearch(String),
    /// A page rendered ahead, for the reader's cache (taken out by the reader).
    /// Titos: the reader's layout epoch it was rendered in, the page, its pixmap.
    StorePixmap(usize, usize, Arc<Mutex<Option<Pixmap>>>),
    // Titos: the page after one, found away from the main thread, for the reader's Bilingual
    // mode (the reader's layout, the page, the next one).
    NextPage(usize, usize, usize),
    Update(UpdateMode),
    RefreshBookPreview(PathBuf, Option<PathBuf>),
    Notify(String),
    Page(CycleDir),
    ResultsPage(CycleDir),
    GoTo(usize),
    GoToTarget(Target),
    ResultsGoTo(usize),
    Chapter(CycleDir),
    SelectDirectory(PathBuf),
    ToggleSelectDirectory(PathBuf),
    NavigationBarResized(i32),
    Focus(Option<ViewId>),
    Select(EntryId),
    // The OK of a confirmation dialog (`ViewId::ConfirmDialog`) for this entry.
    Confirmed(EntryId),
    // Software updates (`crate::update::Updater`): a check or a download done in the background.
    SoftwareUpdate(crate::update::UpdateEvent),
    // The keyboard's hide key.
    HideKeyboard,
    PropagateSelect(EntryId),
    EditLanguages,
    Define(String),
    Submit(ViewId, String),
    Slider(SliderId, f32, FingerStatus),
    ToggleNear(ViewId, Rectangle),
    ToggleInputHistoryMenu(ViewId, Rectangle),
    ToggleBookMenu(Rectangle, usize),
    TogglePresetMenu(Rectangle, usize),
    SubMenu(Rectangle, Vec<EntryKind>),
    History(CycleDir, bool),
    Toggle(ViewId),
    Show(ViewId),
    Close(ViewId),
    CloseSub(ViewId),
    Search(String),
    /// Titos: the search it's for, the page, the match.
    SearchResult(usize, usize, Vec<Boundary>),
    FetcherAddDocument(u32, Box<Info>),
    FetcherRemoveDocument(u32, PathBuf),
    FetcherSearch {
        id: u32,
        path: Option<PathBuf>,
        query: Option<String>,
        sort_by: Option<(SortMethod, bool)>,
    },
    CheckFetcher(u32),
    /// Titos: the search that ended.
    EndOfSearch(usize),
    Finished,
    ClockTick,
    BatteryTick,
    /// The global search has read the notes and the saved articles.
    SearchIndexed,
    /// The picture on the whole screen (`picture::Picture`) has been read or zoomed.
    PictureReady,
    ToggleFrontlight,
    /// The touch lock (`input::set_touch_locked`) on or off: a reusable action (the Quick
    /// Panel, the reader's More menu, a button held).
    ToggleTouchLock,
    SetTouchLock(bool),
    Load(PathBuf),
    LoadPreset(usize),
    Scroll(i32),
    Save,
    Guess,
    CheckBattery,
    SetWifi(bool),
    Suspend,
    Validate,
    Cancel,
    Reseed,
    Home(home::Action),
    // Titos: the reader's toolbar and reading settings.
    Reading(reader::chrome::Action),
    // Titos: the AI explanation of a selection (request id, answer or error).
    Explained(u64, Result<String, String>),
    // Titos: a page's translation for the reader's Bilingual mode (generation, location,
    // a translation per paragraph or an error).
    Translated(u64, usize, Result<Vec<String>, crate::translate::Failure>),
    Back,
    Quit,
    WakeUp,
}

impl From<DeviceEvent> for Event {
    fn from(evt: DeviceEvent) -> Event {
        Event::Device(evt)
    }
}

impl From<GestureEvent> for Event {
    fn from(evt: GestureEvent) -> Event {
        Event::Gesture(evt)
    }
}

impl From<KeyboardEvent> for Event {
    fn from(evt: KeyboardEvent) -> Event {
        Event::Keyboard(evt)
    }
}

#[cfg(feature = "emulator")]
impl ::ui::emulator::ScriptEvent for Event {
    fn back() -> Event {
        Event::Back
    }

    fn rotate(n: i8) -> Option<Event> {
        Some(Event::Select(EntryId::Rotate(n)))
    }

    fn notify(text: String) -> Option<Event> {
        Some(Event::Notify(text))
    }
}

#[derive(Debug, Copy, Clone, Hash, Eq, PartialEq)]
pub enum ViewId {
    Home,
    Reader,
    SortMenu,
    MainMenu,
    TitleMenu,
    SelectionMenu,
    Explain,
    Footnote,
    PictureZoom,
    AnnotationMenu,
    BatteryMenu,
    ClockMenu,
    SearchTargetMenu,
    InputHistoryMenu,
    Frontlight,
    FontSizeMenu,
    TextAlignMenu,
    FontFamilyMenu,
    MarginWidthMenu,
    ContrastExponentMenu,
    ContrastGrayMenu,
    LineHeightMenu,
    DirectoryMenu,
    BookMenu,
    LibraryMenu,
    PageMenu,
    PresetMenu,
    SearchMenu,
    RenameDocument,
    RenameDocumentInput,
    GoToPage,
    GoToPageInput,
    GoToResultsPage,
    GoToResultsPageInput,
    NamePage,
    NamePageInput,
    EditNote,
    EditNoteInput,
    EditLanguages,
    EditLanguagesInput,
    HomeSearchInput,
    ReaderSearchInput,
    SearchBar,
    QuickPanel,
    ReadingSettings,
    FeedsMenu,
    AddFeed,
    AddFeedInput,
    ReadingMenu,
    DisplayMenu,
    AddressBar,
    AddressBarInput,
    Keyboard,
    AboutDialog,
    ConfirmDialog,
    TopBottomBars,
    TableOfContents,
    MessageNotif(Id),
    SubMenu(u8),
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum SliderId {
    FontSize,
    LightIntensity,
    LightWarmth,
    ContrastExponent,
    ContrastGray,
}

impl SliderId {
    pub fn label(self) -> String {
        match self {
            SliderId::LightIntensity => "Intensity".to_string(),
            SliderId::LightWarmth => "Warmth".to_string(),
            SliderId::FontSize => "Font Size".to_string(),
            SliderId::ContrastExponent => "Contrast Exponent".to_string(),
            SliderId::ContrastGray => "Contrast Gray".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Align {
    Left(i32),
    Right(i32),
    Center,
}

impl Align {
    #[inline]
    pub fn offset(&self, width: i32, container_width: i32) -> i32 {
        match *self {
            Align::Left(dx) => dx,
            Align::Right(dx) => container_width - width - dx,
            Align::Center => (container_width - width) / 2,
        }
    }
}

pub use ::ui::view::{KeyboardEvent, TextKind};

#[derive(Debug, Clone)]
pub enum EntryKind {
    Message(String, Option<String>),
    Command(String, EntryId),
    CheckBox(String, EntryId, bool),
    RadioButton(String, EntryId, bool),
    SubMenu(String, Vec<EntryKind>),
    More(Vec<EntryKind>),
    Separator,
}

/// How a web page shows in the reader: the page as its site made it, or its article only.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum WebMode {
    FullPage,
    ReaderView,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum EntryId {
    About,
    SystemInfo,
    // Software updates (`crate::update::Updater`): the menu's entries, then their dialogs' OKs.
    SoftwareUpdate,
    PreviousVersion,
    DownloadUpdate,
    InstallUpdate,
    RollBack,
    LoadLibrary(usize),
    Load(PathBuf),
    Flush,
    Save,
    Import,
    CleanUp,
    Sort(SortMethod),
    /// The search screen's order: the most recent first if true, the best match otherwise.
    SearchOrder(bool),
    ReverseOrder,
    EmptyTrash,
    Rename(PathBuf),
    Remove(PathBuf),
    CopyTo(PathBuf, usize),
    MoveTo(PathBuf, usize),
    AddDirectory(PathBuf),
    SelectDirectory(PathBuf),
    ToggleSelectDirectory(PathBuf),
    SetStatus(PathBuf, SimpleStatus),
    SetFavorite(PathBuf, bool),
    SearchAuthor(String),
    RemovePreset(usize),
    SetPageName,
    RemovePageName,
    HighlightSelection,
    AnnotateSelection,
    SearchForSelection,
    ExplainSelection,
    /// Titos: the selected word in the dictionaries (`Reader::look_up_selection`).
    LookUpSelection,
    RemoveAnnotation([Pos; 2]),
    EditAnnotationNote([Pos; 2]),
    RemoveAnnotationNote([Pos; 2]),
    GoTo(usize),
    GoToSelectedPageName,
    SearchDirection(LinearDir),
    SetButtonScheme(ButtonScheme),
    SetFontFamily(String),
    /// A book font of the extras' catalog, by id: downloaded, then used (`reader::font_extras`).
    DownloadFont(String),
    SetFontSize(i32),
    SetTextAlign(TextAlign),
    SetMarginWidth(i32),
    SetLineHeight(i32),
    SetContrastExponent(i32),
    SetContrastGray(i32),
    SetRotationLock(Option<RotationLock>),
    SetSearchTarget(Option<String>),
    SetInputText(ViewId, String),
    ToggleShowHidden,
    ToggleFuzzy,
    ToggleInverted,
    ToggleDithered,
    /// The reader's More menu: the touch lock on.
    LockTouch,
    ToggleBilingual,
    ToggleWifi,
    Rotate(i8),
    SetPenSize(i32),
    SetPenColor(Color),
    TogglePenDynamism,
    ReloadDictionaries,
    New,
    /// Reader: the selection appended to the book's note in Notes (`crossapp`).
    SendSelectionToNotes,
    /// Reader: the selection copied for Notes' Paste (`crossapp::copy_for_notes`).
    CopySelection,
    /// Open this note in Notes (the hand-off: `notes --open <path>`).
    OpenNote(PathBuf),
    Refresh,
    /// Titos: a full refresh every N page turns while reading (0: never), the reader's More.
    SetRefreshRate(u8),
    /// The reader's "Go to page…".
    GoToPage,
    ShowFrontlight,
    TakeScreenshot,
    Reboot,
    // Tools → SSH USB: the USB cable carries SSH (USB networking), or only charges.
    ToggleUsbSsh,
    // Tools → SSH Wi-Fi: SSH reachable over Wi-Fi too (key-only), `usb-ssh.sh wifi on|off`.
    ToggleWifiSsh,
    // Tools → USB Drive: the drive to the computer (`usb-ssh.sh drive`), from SSH over USB or
    // charging. Shown only while the cable is in and doesn't carry the drive.
    UsbDrive,
    // Quit and let `titos.sh` run `apps/<name>.sh`, then start Titos again.
    LaunchApp(String),
    // Feeds (home screen).
    FeedToggleSaved(String),
    FeedToggleRead(String),
    /// The Feed's menu: fetch the feeds without being asked, or not (`home.feeds-auto-refresh`).
    FeedToggleAuto,
    // The article's web page, whole, in the reader.
    FeedFullPage(String),
    // The reader's More: the page shown, the other way (`Full page` / `Reader view`).
    WebMode(WebMode),
    FeedMarkAllRead,
    FeedAdd,
    FeedRemove(String),
    FeedAddCategory(String),
    FeedRemoveCategory(String),
    SearchBooks,
    Quit,
}

impl EntryKind {
    pub fn is_separator(&self) -> bool {
        matches!(*self, EntryKind::Separator)
    }

    pub fn text(&self) -> &str {
        match *self {
            EntryKind::Message(ref s, ..) |
            EntryKind::Command(ref s, ..) |
            EntryKind::CheckBox(ref s, ..) |
            EntryKind::RadioButton(ref s, ..) |
            EntryKind::SubMenu(ref s, ..) => s,
            EntryKind::More(..) => "More",
            _ => "",
        }
    }

    pub fn get(&self) -> Option<bool> {
        match *self {
            EntryKind::CheckBox(_, _, v) |
            EntryKind::RadioButton(_, _, v) => Some(v),
            _ => None,
        }
    }

    pub fn set(&mut self, value: bool) {
        match *self {
            EntryKind::CheckBox(_, _, ref mut v) |
            EntryKind::RadioButton(_, _, ref mut v) => *v = value,
            _ => (),
        }
    }
}

pub struct RenderData {
    pub id: Option<Id>,
    pub rect: Rectangle,
    pub mode: UpdateMode,
    pub wait: bool,
}

impl RenderData {
    pub fn new(id: Id, rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: Some(id),
            rect,
            mode,
            wait: true,
        }
    }

    pub fn no_wait(id: Id, rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: Some(id),
            rect,
            mode,
            wait: false,
        }
    }

    pub fn expose(rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: None,
            rect,
            mode,
            wait: true,
        }
    }
}

pub struct UpdateData {
    pub token: u32,
    pub time: Instant,
    pub rect: Rectangle,
}

// Longer than a full GC16 refresh: past it, an update is taken as done without asking.
pub const MAX_UPDATE_DELAY: Duration = Duration::from_millis(1000);

impl UpdateData {
    pub fn has_completed(&self) -> bool {
        self.time.elapsed() >= MAX_UPDATE_DELAY
    }
}

// By mode and wait, in the order they were first added: the updates go out in that order
// (a map gave them in any order, a Gui before or after a Partial of the same frame).
type RQ = Vec<((UpdateMode, bool), Vec<(Option<Id>, Rectangle)>)>;
pub struct RenderQueue(RQ);

impl RenderQueue {
    pub fn new() -> RenderQueue {
        RenderQueue(Vec::new())
    }

    pub fn add(&mut self, data: RenderData) {
        let key = (data.mode, data.wait);
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, pairs)) => pairs.push((data.id, data.rect)),
            None => self.0.push((key, vec![(data.id, data.rect)])),
        }
    }
}

impl Default for RenderQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for RenderQueue {
    type Target = RQ;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for RenderQueue {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub static ID_FEEDER: IdFeeder = IdFeeder::new(1);
pub struct IdFeeder(AtomicU64);
pub type Id = u64;

impl IdFeeder {
    pub const fn new(id: Id) -> Self {
        IdFeeder(AtomicU64::new(id))
    }

    pub fn next(&self) -> Id {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use crate::geom::Point;

    fn finger(status: FingerStatus, id: i32, x: i32) -> Event {
        Event::Device(DeviceEvent::Finger { id, time: 0.0, status, position: Point::new(x, 0) })
    }

    fn x_of(evt: &Event) -> i32 {
        match evt {
            Event::Device(DeviceEvent::Finger { position, .. }) => position.x,
            _ => -1,
        }
    }

    #[test]
    fn waiting_moves_are_one() {
        let (tx, rx) = mpsc::channel();
        for evt in [finger(FingerStatus::Down, 0, 0),
                    finger(FingerStatus::Motion, 0, 1), finger(FingerStatus::Motion, 0, 2),
                    finger(FingerStatus::Motion, 0, 3), finger(FingerStatus::Motion, 1, 4),
                    finger(FingerStatus::Motion, 0, 5), finger(FingerStatus::Up, 0, 6)] {
            tx.send(evt).unwrap();
        }
        drop(tx);
        let mut held = None;
        let mut seen = Vec::new();
        while let Some(evt) = next_event(&rx, &mut held) {
            seen.push(x_of(&evt));
        }
        // The Down, the last of finger 0's three moves, finger 1's, finger 0's, the Up.
        assert_eq!(seen, vec![0, 3, 4, 5, 6]);
    }
}
