//! The root view: a stack of pages, each a list of rows (links, switches, choices made in
//! place, information). Every page has Titos' chrome: the status bar, then a header with
//! the way back and the page's title.
//!
//! The main page sees the device (a status card: battery, storage, connections) and leads
//! to six groups: Home, Reading, Light and night, Resting, Connections, This Kindle. The
//! Quick Panel changes things now (brightness, warmth, Wi-Fi, dark mode); Settings sets
//! the habits: schedules, defaults, rules.
//!
//! The device is read when a page opens, on threads (a `Probe` for each thing that takes a
//! command): the page is drawn at once with what's known, or says it's checking. What's read
//! comes back through `Event::Reseed`, as do the slow things (the main page's overview, Wi-Fi
//! scan, disk usage, time sync, connecting). Only files are read on the UI thread. The rows
//! of each page: `pages`; drawing them: `draw`.

mod draw;
mod pages;
mod rhythm;
mod segmented;
mod status_card;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use ui::color::{GRAY06, WHITE, BLACK};
use ui::extras::{self, ExtraKind};
use ui::context::Context;
use ui::device::CURRENT_DEVICE;
use ui::font::{Fonts, UiFont};
use ui::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use ui::geom::{Dir, LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use ui::view::{Bus, Event, Hub, Id, KeyboardEvent, RenderData, RenderQueue, View, ID_FEEDER};
use ui::{pt, rect};
use ui::kbd::{Enter, Kbd, Mode, Out};
use crate::ui::*;
use crate::conf::{TitosConf, BUTTON_HOLD_ACTIONS};
use crate::sys::{self, Battery, BtDevice, BtStatus, Light, Network, Profile, WifiStatus, LEVEL_MAX};
use crate::power::{self, PowerConf, Sleep};
use crate::backup;
use ui::overlay::TextField;
use ui::{adblock, ai};
use segmented::Segmented;
pub use draw::render_sleep;

// Text sizes, in tenths of a point.
const STATUS_SIZE: u32 = 66;
const HEADING_SIZE: u32 = 120;
const MAIN_TITLE_SIZE: u32 = 88;
const TITLE_SIZE: u32 = 80;
const CHOICE_SIZE: u32 = 80;
const SUB_SIZE: u32 = 64;

// Geometry, in pixels at 300 DPI.
// The rows (links, switches, choices, information) are ui crate's `ListRow`: the same
// margin, icon column and heights for the custom rows here.
const MARGIN: f32 = LIST_MARGIN;
const ICON: f32 = 60.0;
// Where the text of a row with an icon starts, from the margin.
const TEXT_X: f32 = 112.0;
const MAIN_ROW: f32 = LIST_ROW_BIG_HEIGHT;
/// A list of links a little too long for the screen gets lower rows rather than a second
/// sheet (the main page, This Kindle): all of them down to this share of their height...
const UNIFORM_FIT: f32 = 0.85;
/// ... else the links alone, down to this share: 0.75, a big row (180 px) as high as a plain
/// one; the main page on the Voyage's 1448 px needs 0.77.
const MIN_FIT: f32 = 0.75;
const ROW: f32 = LIST_ROW_HEIGHT;
const ROW_SUB: f32 = LIST_ROW_SUB_HEIGHT;
const SECTION_H: f32 = 92.0;
const NET_ROW: f32 = 116.0;
const INFO_ROW: f32 = 112.0;
const PAGER_H: f32 = 72.0;
const PICTURE_ROW: f32 = 264.0;
// The thumbnails of the pictures: the screen's shape.
const THUMB_H: f32 = 224.0;

/// The apps and their folders (for sizes): name, icon, program, data.
const APPS: &[(&str, &str, &str, &str)] = &[
    ("Titos Reader", "book-open", "/var/local/titos", "/mnt/us/documents"),
    ("Notes", "notebook-pen", "/var/local/notes", "/var/local/notes/data"),
    ("RSS Feed", "rss", "", "/var/local/titos/feeds"),
    ("Audiobooks", "headphones", "/var/local/audiobooks", ""),
    ("Calculator", "calculator", "/var/local/calculator", ""),
    ("Calendar", "calendar", "/var/local/calendar", "/var/local/calendar/data"),
    ("Files", "folder-open", "/var/local/file-manager", ""),
    ("Flashcards", "flashcards", "/var/local/flashcards", "/mnt/us/flashcards"),
    ("Sudoku", "sudoku", "/var/local/sudoku", ""),
    ("Wi-Fi Transfer", "upload", "/var/local/wifi-transfer", ""),
    ("Settings", "settings", "/var/local/settings", ""),
];

/// Caches that come back by themselves: book thumbnails, feed thumbnails, old logs.
const CACHES: &[&str] = &[
    "/mnt/us/documents/.thumbnail-previews",
    "/var/local/titos/feeds/thumbs",
    "/var/local/titos/archive.log",
    "/var/local/notes/archive.log",
    "/var/local/settings/archive.log",
];

const SLEEP_CHOICES: &[u32] = &[2, 5, 10, 15, 30, 60];
/// Titos' home layouts (`home.layout`): key, name, what it shows.
const LAYOUTS: &[(&str, &str, &str)] = ui::home_layout::BUILT_IN;
/// The height of a layout's sketch in the preview.
const SKETCH_H: f32 = 1000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Page {
    Main,
    // The six groups (Appearance, below, is the first).
    Reading,
    Light,
    Resting,
    Connections,
    Kindle,
    // Reading: what holding the upper (true) or the lower page-turn button does; Explain's
    // providers, one of them; the web pages Titos opens (ad blocking).
    ButtonHold(bool),
    Ai,
    AiProvider(AiForm),
    Browser,
    // Light and night: the warmth schedule's times (0: warmer from, 1: warmest at, 2: back
    // to normal at), its warmth at night; the night's start (0) and morning (1).
    ScheduleTime(u8),
    ScheduleTarget,
    NightTime(u8),
    // Resting: the sleep screen (false) or the deep sleep one (true: powered off).
    AutoSleep,
    Wallpaper(bool),
    WifiIdle,
    // The battery, and what it lost while asleep (power-watch's battery.log).
    Battery,
    // Appearance: Home's picture (Default, None or Pictures, then the pictures to choose
    // from), the system font, the icon pack. Each page offers the catalog's others too.
    HomePicture,
    HomePictures,
    // The Kindle's name, on the Wibu banner.
    Name(NameForm),
    SystemFont,
    IconPack,
    // Extras (docs/titos/EXTRAS.md): what was downloaded, to update or remove. Downloading is
    // on each thing's own page (Themes, Home layout, Icons, pictures; fonts in the reader).
    Extras,
    // Themes: choose one (it sets several things at once), or go back to one's own settings.
    Themes,
    // What Titos looks like (a group of the main page): the theme, then each thing it sets,
    // one by one, the name on Home, Extras.
    Appearance,
    // The home layouts, sketched: Titos', downloaded, the catalog's; one of them large.
    Layouts,
    LayoutPreview(String),
    Apps,
    App(usize),
    // Connections.
    Network,
    NetworkInfo,
    Saved,
    Join(Entry),
    Bluetooth,
    // A paired device, by address.
    BtDevice(String),
    Ssh,
    // This Kindle.
    Storage,
    DateTime,
    TimeZone,
    About,
}

impl Page {
    fn title(&self) -> &'static str {
        match self {
            Page::Main => "Settings",
            Page::Reading => "Reading",
            Page::Light => "Light and night",
            Page::Resting => "Resting",
            Page::Connections => "Connections",
            Page::Kindle => "This Kindle",
            Page::ButtonHold(true) => "Upper button held",
            Page::ButtonHold(false) => "Lower button held",
            Page::Ai => "Explain",
            Page::AiProvider(f) => ai::provider(f.id).map_or("AI", |p| p.name),
            Page::Browser => "Web pages",
            Page::ScheduleTime(0) => "Warmer from",
            Page::ScheduleTime(1) => "Warmest at",
            Page::ScheduleTime(_) => "Back to normal at",
            Page::ScheduleTarget => "Warmth at night",
            Page::NightTime(0) => "Night from",
            Page::NightTime(_) => "Morning at",
            Page::AutoSleep => "Auto sleep",
            Page::Wallpaper(false) => "Sleep screen",
            Page::Wallpaper(true) => "Deep sleep screen",
            Page::WifiIdle => "Wi-Fi off when idle",
            Page::Battery => "Battery",
            Page::HomePicture => "Home picture",
            Page::HomePictures => "Pictures",
            Page::SystemFont => "System font",
            Page::IconPack => "Icons",
            Page::Extras => "Extras",
            Page::Themes => "Themes",
            Page::Appearance => "Appearance",
            Page::Layouts => "Home layout",
            Page::LayoutPreview(_) => "Layout preview",
            Page::Apps => "Applications",
            Page::App(i) => APPS[*i].0,
            Page::Network => "Wi-Fi",
            Page::NetworkInfo => "Connection",
            Page::Saved => "Saved networks",
            Page::Join(e) if e.ask_name => "Other network",
            Page::Join(_) => "Join network",
            Page::Name(_) => "Kindle's name",
            Page::Bluetooth => "Bluetooth",
            Page::BtDevice(_) => "Device",
            Page::Ssh => "SSH",
            Page::Storage => "Storage",
            Page::DateTime => "Date and time",
            Page::TimeZone => "Time zone",
            Page::About => "About",
        }
    }
}

/// The form to join a network: its name (for a hidden one) and password.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    pub ask_name: bool,
    pub name: TextField,
    pub secured: bool,
    pub password: TextField,
    // 0: the name, 1: the password.
    pub focus: usize,
    pub show: bool,
    pub error: Option<String>,
}

/// The Kindle's name being typed (`home.name`): Wibu's banner writes it beside the logo,
/// in place of "Titos". The globe key switches Telex, for a Vietnamese name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NameForm {
    pub text: TextField,
    pub telex: bool,
}

/// A provider's settings being edited: its API key, model and (for a server of one's own)
/// address.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AiForm {
    pub id: &'static str,
    pub key: TextField,
    pub model: TextField,
    pub url: TextField,
    // 0: the key, 1: the model, 2: the address.
    pub focus: usize,
    pub show: bool,
    // What saving or testing said.
    pub status: Option<String>,
    pub testing: bool,
}

impl AiForm {
    fn new(config: &ai::Config, id: &'static str) -> AiForm {
        let c = config.get(id);
        let p = ai::provider(id);
        let model = if c.model.is_empty() { p.map_or("", |p| p.model).to_string() } else { c.model };
        AiForm { id, key: TextField::new(&c.api_key), model: TextField::new(&model), url: TextField::new(&c.api_url),
                 ..Default::default() }
    }

    fn fields(&self) -> usize {
        if self.id == "custom" { 3 } else { 2 }
    }

    fn field(&mut self) -> &mut TextField {
        match self.focus {
            0 => &mut self.key,
            1 => &mut self.model,
            _ => &mut self.url,
        }
    }

    /// What the form says, for `ai.toml`: the default model left out.
    fn conf(&self, old: &ai::ProviderConf) -> ai::ProviderConf {
        let default = ai::provider(self.id).map_or("", |p| p.model);
        let model = self.model.text.trim();
        ai::ProviderConf {
            api_key: self.key.text.trim().to_string(),
            model: if model == default { String::new() } else { model.to_string() },
            // The address of a provider is kept as it was (a proxy set in the file).
            api_url: if self.id == "custom" { self.url.text.trim().to_string() } else { old.api_url.clone() },
        }
    }
}

/// Settings → This Kindle → Software update: Titos reads this when it starts again
/// (home::update::MENU_REQUEST): "check" or "previous".
const TITOS_UPDATE_REQUEST: &str = "/tmp/titos_software_update";

#[derive(Debug, Clone, Copy, PartialEq)]
enum UpdateRequest {
    Check,
}

/// "Titos 0.1.0 (build 377)", from Titos' VERSION file ("Titos" alone without one).
fn titos_version() -> String {
    std::fs::read_to_string("/var/local/titos/VERSION").ok()
        .and_then(|v| {
            let mut w = v.split_whitespace();
            Some(format!("Titos {} (build {})", w.next()?, w.next()?))
        })
        .unwrap_or_else(|| "Titos".to_string())
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Open(Page),
    // Pages opened one on another: from the status card, a page inside a group.
    OpenPath(Vec<Page>),
    ToggleWifi,
    ToggleBluetooth,
    BtScan,
    BtPair(String, String),
    BtConnect(String),
    BtDisconnect(String),
    BtForget(String, String),
    ToggleAutoBrightness,
    SetUsbSsh(bool),
    ToggleAutostart,
    Unavailable(&'static str),
    SetClock24(bool),
    Connect(String),
    Join(String, bool),
    Forget(i64, String),
    Rescan,
    SetOrientation(Option<&'static str>),
    SetButtons(bool),
    SetButtonHold(bool, &'static str),
    SetPagePress(u8),
    SetFinished(bool),
    SetTapZones(bool),
    SetSleep(u32),
    SetWifiIdle(u32),
    ToggleWifiSleep,
    Backup,
    SetWallpaper(bool, String),
    SleepNow,
    // Uses a layout, downloading it first when it isn't here.
    UseLayout(String),
    SetHomePicture(String),
    // The name's page: show the keyboard, keep the name, go back to "Titos".
    NameFocus,
    NameSave,
    NameReset,
    SetUiFont(UiFont),
    SetIcons(String),
    // Extras: download (or update) a pack of the catalog, take one away, look at the catalog
    // again (when it couldn't be read), update every pack the catalog has news of.
    ExtraInstall(String),
    ExtraRemove(String),
    ExtrasRefresh,
    ExtrasUpdateAll,
    // Use a downloaded theme (asked first), or go back to the settings from before themes.
    ApplyTheme(String),
    NoTheme,
    ClearCache,
    SyncTime,
    SetZone(&'static str),
    RestartTitos,
    // Software update in Titos (its home::update): asked through TITOS_UPDATE_REQUEST, then back to Titos.
    TitosUpdate(UpdateRequest),
    Reboot,
    // The form: focus a field, show the password, connect.
    Focus(usize),
    ShowPassword,
    Submit,
    // Explain, web pages.
    OpenAi(&'static str),
    UseAi(&'static str),
    AiFocus(usize),
    AiShowKey,
    AiSave,
    AiTest,
    AiRemoveKey,
    ToggleAdblock,
    UpdateAdblock,
    // Light and night.
    ToggleWarmthSchedule,
    SetScheduleTime(u8, String),
    SetScheduleTarget(u32),
    ToggleNightDark,
    ToggleNightWifi,
    SetNightTime(u8, String),
}

enum Kind {
    Nav { icon: &'static str, title: String, sub: Option<String>, value: Option<String>, chevron: bool, big: bool, dim: bool },
    Toggle { icon: &'static str, title: String, sub: Option<String>, on: bool },
    // A choice of two to four made in place (`segmented`), an action for each.
    Choice { icon: &'static str, title: String, sub: Option<String>, options: Vec<String>, actions: Vec<Action>, chosen: usize },
    // The main page's card (`status_card`).
    Status,
    // Light and night's strip (`rhythm`).
    Rhythm,
    // A quiet line with an icon: where else to go.
    Hint { icon: &'static str, text: String },
    Section(String),
    Current { essid: String, state: String },
    Net { essid: String, secured: bool, signal: u32, signal_max: u32 },
    Info { label: String, value: String },
    Radio { title: String, sub: Option<String>, on: bool },
    // A pack of the extras: chosen or not (a ring, when it can be), and a button beside it
    // (Download, Update, Remove) with its own action.
    Pack { title: String, sub: String, on: Option<bool>, button: Option<(String, Action)>, dim: bool },
    // A home layout: its sketch (none: it can't be read), chosen or not, a button.
    Layout { sketch: Option<ui::home_layout::Layout>, title: String, sub: String, on: Option<bool>, button: Option<(String, Action)> },
    // A layout's sketch, large.
    Sketch(Option<ui::home_layout::Layout>),
    // A picture to sleep on, with its thumbnail.
    Picture { path: PathBuf, title: String, sub: String, on: bool },
    Storage,
    Text(String),
    Field { label: String, text: TextField, focused: bool, secret: bool, show: bool },
    Button { title: String },
    // A line of a log, in monospace.
}

struct Row {
    kind: Kind,
    action: Option<Action>,
    // No separator below.
    last: bool,
}

impl Row {
    fn new(kind: Kind, action: Option<Action>) -> Row {
        Row { kind, action, last: false }
    }
}

fn nav(icon: &'static str, title: &str, sub: Option<String>, value: Option<String>, action: Action) -> Row {
    Row::new(Kind::Nav { icon, title: title.to_string(), sub, value, chevron: true, big: false, dim: false }, Some(action))
}

fn toggle(icon: &'static str, title: &str, sub: Option<&str>, on: bool, action: Action) -> Row {
    Row::new(Kind::Toggle { icon, title: title.to_string(), sub: sub.map(str::to_string), on }, Some(action))
}

fn choice(icon: &'static str, title: &str, sub: Option<&str>, options: &[(&str, Action)], chosen: usize) -> Row {
    Row::new(Kind::Choice { icon, title: title.to_string(), sub: sub.map(str::to_string),
                            options: options.iter().map(|(o, _)| o.to_string()).collect(),
                            actions: options.iter().map(|(_, a)| a.clone()).collect(), chosen }, None)
}

fn info(label: &str, value: impl Into<String>) -> Row {
    Row::new(Kind::Info { label: label.to_string(), value: value.into() }, None)
}

fn radio(title: &str, on: bool, action: Action) -> Row {
    Row::new(Kind::Radio { title: title.to_string(), sub: None, on }, Some(action))
}

fn section(title: impl Into<String>) -> Row {
    Row::new(Kind::Section(title.into()), None)
}

/// What a theme sets, in a few words: "Wibu layout, Wibu icons, Noto Serif for menus".
fn theme_summary(t: &extras::Theme, installed: &extras::Registry) -> String {
    let s = &t.settings;
    let mut parts = Vec::new();
    if let Some(l) = &s.layout {
        parts.push(format!("{} layout", layout_name(l, installed)));
    }
    if let Some(i) = &s.icons {
        parts.push(if i == ui::titos_file::DEFAULT_ICON_PACK { "Titos' icons".to_string() } else { format!("{} icons", capitalized(i)) });
    }
    if let Some(f) = &s.system_font {
        parts.push(format!("{} for menus", UiFont::from_key(f).name()));
    }
    match s.home_picture.as_deref() {
        Some("titos:") => parts.push("Titos' drawing on Home".to_string()),
        Some("none:") => parts.push("a plain Home".to_string()),
        Some(_) => parts.push("a home picture".to_string()),
        None => (),
    }
    match s.sleep_screen.as_deref() {
        Some("logo:") => parts.push("the logo to sleep".to_string()),
        Some("cover:") => parts.push("the book's cover to sleep".to_string()),
        Some(_) => parts.push("a sleep screen".to_string()),
        None => (),
    }
    if parts.is_empty() { "nothing".to_string() } else { parts.join(", ") }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The label of a held button's action (`conf::BUTTON_HOLD_ACTIONS`).
fn button_hold_label(key: &str) -> &'static str {
    BUTTON_HOLD_ACTIONS.iter().find(|(k, _)| *k == key).map_or("Nothing", |(_, label)| label)
}

/// Titos' percents → powerd's levels (0 to `LEVEL_MAX`).
fn percent_to_level(percent: f32) -> u32 {
    (percent.clamp(0.0, 100.0) / 100.0 * LEVEL_MAX as f32).round() as u32
}

#[derive(Debug, Clone, Default)]
struct Storage {
    total: u64,
    used: u64,
    free: u64,
    documents: u64,
    apps: u64,
    system: Option<sys::Usage>,
}

/// What the main page shows, read on a thread: a dozen lipc calls on the Kindle.
struct Overview {
    battery: Battery,
    sleeps: Vec<Sleep>,
    wifi: WifiStatus,
    bt: BtStatus,
    light: Light,
    sleep_secs: u32,
    power: PowerConf,
    usb_ssh: bool,
    usage: Option<sys::Usage>,
}

fn overview() -> Overview {
    Overview {
        battery: sys::battery(),
        sleeps: power::load_sleeps(),
        wifi: sys::wifi_status(),
        bt: sys::bt_status(),
        light: sys::light(),
        sleep_secs: sys::screensaver_timeout(),
        power: PowerConf::load(),
        usb_ssh: sys::usb_ssh(),
        usage: quick_usage(),
    }
}

/// What of the device a page reads, on a thread (lipc calls and commands): one each, so that
/// a service that hangs holds up only its own line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Probe {
    Light,
    SleepTimeout,
    Battery,
    Wifi,
    Bt,
    Paired,
    // The cable: SSH or drive, and drive mode now.
    Usb,
    // The SSH server and the Wi-Fi address.
    Ssh,
    // Titos opens when the Kindle starts.
    Autostart,
    Profiles,
    Connection,
    Offset,
    Mac,
}

/// What a `Probe` found.
enum Reading {
    Light(Light),
    SleepTimeout(u32),
    Battery(Battery),
    Wifi(WifiStatus),
    Bt(BtStatus),
    Paired(Vec<BtDevice>),
    Usb { ssh: bool, drive: bool },
    Ssh { running: bool, ip: Option<String> },
    Autostart(bool),
    Profiles(Vec<Profile>),
    Connection(Vec<(String, String)>),
    Offset(i32),
    Mac(Option<String>),
}

fn read(probe: Probe) -> Reading {
    match probe {
        Probe::Light => Reading::Light(sys::light()),
        Probe::SleepTimeout => Reading::SleepTimeout(sys::screensaver_timeout()),
        Probe::Battery => Reading::Battery(sys::battery()),
        Probe::Wifi => Reading::Wifi(sys::wifi_status()),
        Probe::Bt => Reading::Bt(sys::bt_status()),
        Probe::Paired => Reading::Paired(sys::bt_paired()),
        Probe::Usb => Reading::Usb { ssh: sys::usb_ssh(), drive: sys::usb_drive_mode() },
        Probe::Ssh => Reading::Ssh { running: sys::ssh_running(), ip: sys::ip_address() },
        Probe::Autostart => Reading::Autostart(sys::autostart()),
        Probe::Profiles => Reading::Profiles(sys::profiles()),
        Probe::Connection => Reading::Connection(sys::connection_info()),
        Probe::Offset => Reading::Offset(sys::current_offset()),
        Probe::Mac => Reading::Mac(sys::mac_address()),
    }
}

/// Puts `new` in `old`: whether it says something else.
fn put<T: PartialEq>(old: &mut T, new: T) -> bool {
    let changed = *old != new;
    *old = new;
    changed
}

/// What background jobs bring back.
enum Done {
    // With `Data::changes` as it was when the reading started.
    Overview(u32, Box<Overview>),
    Read(Probe, u32, Box<Reading>),
    // `add_network`'s answer.
    Joined(String, Result<(), String>),
    /// What wifid settled on; after the switch was tapped, which tap (`wifi_switching`).
    Wifi(WifiStatus, Option<u32>),
    Scan(WifiStatus, Vec<Network>, Vec<Profile>),
    Storage(Storage),
    Sizes(Vec<(u64, u64)>, u64),
    Notify(String),
    UsbSsh(Result<bool, String>),
    // Asked to open at startup (true) or not, and how it went.
    Autostart(bool, Result<(), String>),
    JoinFailed(String),
    Light(Light),
    // The radio switched (or not), then what it shows.
    BtSwitched(Result<Option<String>, String>, BtStatus, Vec<BtDevice>),
    BtScan(Vec<BtDevice>),
    // A device connected, paired or forgotten: the message, then what it shows.
    Bt(String, BtStatus, Vec<BtDevice>),
    Backup(Result<backup::Made, String>),
    // The provider tested, and what it said.
    AiTested(&'static str, Result<String, String>),
    // The filter lists downloaded: when, and how many rules.
    Adblock(Result<(i64, usize), String>),
    // None: not looked for, Wi-Fi isn't connected.
    Catalog(Option<Result<extras::Catalog, String>>),
    // A pack downloaded and installed (its id, name), or why not.
    // For a theme: the packs it needed and didn't get.
    ExtraInstalled(String, String, Result<Vec<String>, String>),
}

#[derive(Default)]
struct Data {
    // The probes under way, and those that have answered at least once.
    probing: HashSet<Probe>,
    known: HashSet<Probe>,
    // How many times the device was changed: a reading started before the last change is
    // out of date, and read again.
    changes: u32,
    // Look for networks, Bluetooth devices, once the page knows the radio is on.
    scan_wanted: bool,
    bt_scan_wanted: bool,
    joining: bool,
    mac: Option<String>,
    // When the overview came back (the main page's card); loading it.
    overview_at: Option<Instant>,
    overview_loading: bool,
    // `/mnt/us`, measured quickly (df).
    usage: Option<sys::Usage>,
    light: Light,
    wifi: WifiStatus,
    networks: Vec<Network>,
    scanning: bool,
    profiles: Vec<Profile>,
    connection: Vec<(String, String)>,
    battery: Battery,
    sleep_secs: u32,
    storage: Option<Storage>,
    // Program and data sizes of the apps.
    sizes: Option<Vec<(u64, u64)>>,
    cache: Option<u64>,
    zone: String,
    offset: i32,
    ssh: bool,
    ip: Option<String>,
    usb_drive: bool,
    // The USB cable carries SSH, not the drive (Titos' usb-ssh.sh); switching it.
    usb_ssh: bool,
    usb_switching: bool,
    /// Wi-Fi is being switched (the tap's `changes`): wifid may still say what it was, so
    /// only what its watcher settles on is taken.
    wifi_switching: Option<u32>,
    // Titos opens by itself when the Kindle starts; changing it.
    autostart: bool,
    autostart_switching: bool,
    syncing: bool,
    connecting: Option<String>,
    bt: BtStatus,
    bt_paired: Vec<BtDevice>,
    bt_found: Vec<BtDevice>,
    bt_scanning: bool,
    // Turning the radio on (true) or off (false).
    bt_switching: Option<bool>,
    // The address of the device being paired, connected or forgotten.
    bt_busy: Option<String>,
    // The pictures of the page's folder (sleep screens or home screen), with their sizes.
    pictures: Vec<(PathBuf, u64)>,
    // The icon packs found (`Page::IconPack`).
    icon_packs: Vec<String>,
    power: PowerConf,
    sleeps: Vec<Sleep>,
    backing_up: bool,
    // The backups on the drive, newest first.
    backups: Vec<(PathBuf, u64)>,
    ai: ai::Config,
    adblock: adblock::Config,
    // When the filter lists were downloaded, and their rules.
    adblock_data: Option<(i64, usize)>,
    adblock_updating: bool,
    // Extras: the catalog (as last downloaded), what's installed, looking for the catalog,
    // what that said when it failed, the packs being downloaded.
    catalog: Option<extras::Catalog>,
    installed: extras::Registry,
    catalog_loading: bool,
    catalog_error: Option<String>,
    installing: Vec<String>,
    // The installed themes, read (their names in the registry).
    themes: Vec<(String, extras::Theme)>,
    // A theme or a layout to use once it (and what it needs) is downloaded.
    apply_after: Option<String>,
    // The downloaded layouts that can be read, by id.
    layouts: Vec<(String, ui::home_layout::Layout)>,
    // The packs copied to the Kindle by hand (not downloaded here): there, without Download.
    by_hand: Vec<String>,
}

type Confirm = ui::widgets::Dialog<Action>;

pub struct SettingsApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    conf: TitosConf,
    stack: Vec<Page>,
    // The page of rows shown, when they don't fit on the screen.
    sheet: usize,
    data: Data,
    confirm: Option<Confirm>,
    kbd: Option<Kbd>,
    /// The finger is on the header's home/back button.
    back_pressed: bool,
    jobs: Arc<Mutex<Vec<Done>>>,
    // From `start`: for what has no hub at hand (waking up).
    hub: Option<Hub>,
    // A job changed the page: the header too must be drawn again.
    repaint: bool,
    // Decoded once: a photo takes a while on the Kindle.
    thumbs: Mutex<HashMap<PathBuf, Option<Pixmap>>>,
    // Told once that Titos' settings can't be saved.
    save_warned: bool,
}

impl SettingsApp {
    /// Settings on its main page. Call [`SettingsApp::start`] once the app's events flow, so
    /// that the status card fills in.
    pub fn new(rect: Rectangle, conf: TitosConf) -> SettingsApp {
        let mut app = SettingsApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            conf,
            stack: vec![Page::Main],
            sheet: 0,
            data: Data::default(),
            confirm: None,
            kbd: None,
            back_pressed: false,
            jobs: Arc::new(Mutex::new(Vec::new())),
            hub: None,
            repaint: false,
            thumbs: Mutex::new(HashMap::new()),
            save_warned: false,
        };
        app.load_main_files();
        // Left by an older installer, that asked here. Not on the Paperwhite 12, whose root file
        // system isn't written unasked: the switch is in This Kindle.
        if sys::take_welcome() && !CURRENT_DEVICE.is_mtk() {
            sys::set_autostart(true).ok();
        }
        app
    }

    /// Reads the device for the main page, on a thread.
    pub fn start(&mut self, hub: &Hub) {
        self.hub = Some(hub.clone());
        self.load(hub);
    }

    pub fn save(&mut self) {
        self.conf.save().ok();
    }

    /// Saves Titos' settings; when that fails, says so (once).
    fn save_conf(&mut self, hub: &Hub) {
        if let Err(e) = self.conf.save() {
            if !self.save_warned {
                self.save_warned = true;
                hub.send(Event::Notify(e)).ok();
            }
        }
    }

    /// What to show while sleeping: "logo:", "cover:" or a picture.
    pub fn sleep_wallpaper(&self) -> String {
        self.conf.wallpaper(false)
    }

    fn page(&self) -> &Page {
        self.stack.last().unwrap_or(&Page::Main)
    }

    fn status_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(STATUS_BAR_HEIGHT)]
    }

    fn header_rect(&self) -> Rectangle {
        let top = self.rect.min.y + px(STATUS_BAR_HEIGHT);
        rect![self.rect.min.x, top, self.rect.max.x, top + px(HEADER_HEIGHT)]
    }

    fn body_rect(&self) -> Rectangle {
        let bottom = self.kbd.as_ref().map_or(self.rect.max.y, |k| k.rect.min.y);
        rect![self.rect.min.x, self.header_rect().max.y, self.rect.max.x, bottom]
    }

    /// The page's title, home on the main page (leaves Settings), a back arrow below it.
    fn header(&self) -> Header<'_> {
        Header::new(self.page().title())
            .lead(if self.stack.len() <= 1 { "home-o" } else { "arrow-left" })
            .pressed(self.back_pressed.then_some(HeaderHit::Lead))
    }

    fn back_hit(&self, fonts: &mut Fonts, p: Point) -> bool {
        self.header().hit(fonts, &self.header_rect(), p) == Some(HeaderHit::Lead)
    }

    fn back_rect(&self, fonts: &mut Fonts) -> Rectangle {
        self.header().hit_rect(fonts, &self.header_rect(), HeaderHit::Lead)
    }

    // ------------------------------------------------------------ Jobs

    fn spawn<F: FnOnce() -> Done + Send + 'static>(&self, hub: &Hub, job: F) {
        let jobs = Arc::clone(&self.jobs);
        let hub = hub.clone();
        thread::spawn(move || {
            let done = job();
            if let Ok(mut jobs) = jobs.lock() {
                jobs.push(done);
            }
            hub.send(Event::Reseed).ok();
        });
    }

    fn probe(&mut self, hub: &Hub, probes: &[Probe]) {
        for &probe in probes {
            if self.data.probing.insert(probe) {
                let at = self.data.changes;
                self.spawn(hub, move || Done::Read(probe, at, Box::new(read(probe))));
            }
        }
    }

    fn read_overview(&mut self, hub: &Hub) {
        if !self.data.overview_loading {
            self.data.overview_loading = true;
            let at = self.data.changes;
            self.spawn(hub, move || Done::Overview(at, Box::new(overview())));
        }
    }

    /// Puts a reading where the pages look for it: whether the page has something new to say.
    fn apply_reading(&mut self, probe: Probe, reading: Reading) -> bool {
        let d = &mut self.data;
        let first = d.known.insert(probe);
        let changed = match reading {
            Reading::Light(v) => put(&mut d.light, v),
            Reading::SleepTimeout(v) => put(&mut d.sleep_secs, v),
            Reading::Battery(v) => put(&mut d.battery, v),
            Reading::Wifi(v) => d.wifi_switching.is_none() && put(&mut d.wifi, v),
            // While switching, the radio is neither on nor off yet.
            Reading::Bt(v) => d.bt_switching.is_none() && put(&mut d.bt, v),
            Reading::Paired(v) => d.bt_switching.is_none() && put(&mut d.bt_paired, v),
            Reading::Usb { ssh, drive } => {
                let changed = put(&mut d.usb_drive, drive);
                (!d.usb_switching && put(&mut d.usb_ssh, ssh)) || changed
            },
            Reading::Ssh { running, ip } => {
                let changed = put(&mut d.ssh, running);
                put(&mut d.ip, ip) || changed
            },
            Reading::Autostart(v) => !d.autostart_switching && put(&mut d.autostart, v),
            Reading::Profiles(v) => put(&mut d.profiles, v),
            Reading::Connection(v) => put(&mut d.connection, v),
            Reading::Offset(v) => put(&mut d.offset, v),
            Reading::Mac(v) => put(&mut d.mac, v),
        };
        first || changed
    }

    /// The scans a page asked for, once it knows the radio is on. "Off" from before doesn't
    /// settle it while a reading is under way.
    fn start_wanted_scans(&mut self, hub: &Hub) {
        let settled = |d: &Data, probe, on| d.known.contains(&probe) && (on || !d.probing.contains(&probe));
        if self.data.scan_wanted && *self.page() == Page::Network && settled(&self.data, Probe::Wifi, self.data.wifi.enabled) {
            self.data.scan_wanted = false;
            if self.data.wifi.enabled {
                self.scan(hub);
            }
        }
        if self.data.bt_scan_wanted && *self.page() == Page::Bluetooth && settled(&self.data, Probe::Bt, self.data.bt.on) {
            self.data.bt_scan_wanted = false;
            self.bt_scan(hub);
        }
    }

    /// Turns Wi-Fi on or off. When wifid refuses, the switch stays as it was.
    fn toggle_wifi(&mut self, hub: &Hub) {
        let on = !self.data.wifi.enabled;
        if !sys::set_wifi(on) {
            hub.send(Event::Notify(format!("Couldn't turn Wi-Fi {}.", if on { "on" } else { "off" }))).ok();
            return;
        }
        self.data.changes += 1;
        self.data.wifi_switching = Some(self.data.changes);
        // Titos applies `wifi` from its settings when it starts again.
        self.conf.set_wifi(on);
        self.save_conf(hub);
        self.data.wifi.enabled = on;
        if !on {
            self.data.wifi = WifiStatus { enabled: false, state: "NA".to_string(), ..Default::default() };
            self.data.networks.clear();
        }
        self.watch_wifi(hub, 20, None, Some(on));
    }

    /// Titos opens when the Kindle starts, or no longer. On a thread: a script, which may write
    /// the root file system.
    fn toggle_autostart(&mut self, hub: &Hub) {
        if self.data.autostart_switching {
            return;
        }
        let on = !self.data.autostart;
        self.data.autostart_switching = true;
        self.data.changes += 1;
        self.spawn(hub, move || Done::Autostart(on, sys::set_autostart(on)));
    }

    fn set_sleep(&mut self, secs: u32, hub: &Hub) {
        if sys::set_screensaver_timeout(secs) {
            self.data.changes += 1;
            self.data.sleep_secs = secs;
        } else {
            hub.send(Event::Notify("Couldn't change when the Kindle sleeps.".to_string())).ok();
        }
    }

    fn toggle_auto_brightness(&mut self, hub: &Hub) {
        let on = !self.data.light.auto;
        if !sys::set_auto_brightness(on) {
            hub.send(Event::Notify("Couldn't change auto brightness.".to_string())).ok();
            return;
        }
        self.data.changes += 1;
        self.data.light.auto = on;
        if on {
            // powerd moves the light within a second or two: see where it went.
            self.spawn(hub, || {
                thread::sleep(Duration::from_millis(2500));
                Done::Light(sys::light())
            });
        }
    }

    fn scan(&mut self, hub: &Hub) {
        if self.data.scanning {
            return;
        }
        self.data.scanning = true;
        self.spawn(hub, || {
            sys::start_scan();
            // wifid needs a few seconds; what it already knows comes first.
            thread::sleep(Duration::from_secs(if sys::fake() { 1 } else { 4 }));
            Done::Scan(sys::wifi_status(), sys::scan_results(), sys::profiles())
        });
    }

    /// Polls wifid until it settles (connected, or off), up to `secs` seconds.
    /// `on`: Wi-Fi just switched to that (`None`: joining `want`). Turned on, wifid may still
    /// say off at the first look: that isn't settled (the switch flipped back to Off).
    fn watch_wifi(&self, hub: &Hub, secs: u64, want: Option<String>, on: Option<bool>) {
        let switch = on.and(self.data.wifi_switching);
        self.spawn(hub, move || {
            let start = Instant::now();
            loop {
                thread::sleep(Duration::from_millis(1000));
                let status = sys::wifi_status();
                let settled = match &want {
                    Some(name) => status.connected() && status.essid.as_deref() == Some(name.as_str()),
                    None if on == Some(true) => status.enabled && (status.connected() || status.state == "READY"),
                    None => status.connected() || !status.enabled || status.state == "READY",
                };
                if settled || start.elapsed() > Duration::from_secs(secs) {
                    if let Some(name) = want.filter(|_| !status.connected()) {
                        return Done::JoinFailed(format!("Couldn't connect to {}.", name));
                    }
                    return Done::Wifi(status, switch);
                }
            }
        });
    }

    fn bt_scan(&mut self, hub: &Hub) {
        if self.data.bt_scanning || !self.data.bt.on {
            return;
        }
        self.data.bt_scanning = true;
        self.spawn(hub, || Done::BtScan(sys::bt_scan()));
    }

    /// Runs a slow Bluetooth step on a thread; its message comes back as a notification.
    fn bt_job<F: FnOnce() -> String + Send + 'static>(&mut self, address: String, hub: &Hub, job: F) {
        self.data.bt_busy = Some(address);
        self.data.changes += 1;
        self.spawn(hub, move || {
            let msg = job();
            Done::Bt(msg, sys::bt_status(), sys::bt_paired())
        });
    }

    fn bt_forget(&mut self, address: String, hub: &Hub) {
        if self.data.bt_busy.is_none() {
            self.bt_job(address.clone(), hub, move || {
                if sys::bt_forget(&address) { "Device forgotten.".to_string() } else { "Bluetooth refused to forget it.".to_string() }
            });
        }
    }

    fn finish_jobs(&mut self, hub: &Hub) -> bool {
        let done: Vec<Done> = self.jobs.lock().map(|mut j| j.drain(..).collect()).unwrap_or_default();
        // Something to draw again.
        let mut any = false;
        for d in done {
            any |= !matches!(d, Done::Read(..));
            match d {
                Done::Overview(at, o) => {
                    let o = *o;
                    self.data.overview_loading = false;
                    if at != self.data.changes {
                        self.read_overview(hub);
                        continue;
                    }
                    self.data.known.extend([Probe::Light, Probe::SleepTimeout, Probe::Battery, Probe::Wifi, Probe::Bt, Probe::Usb]);
                    self.data.overview_at = Some(Instant::now());
                    self.data.battery = o.battery;
                    self.data.sleeps = o.sleeps;
                    if self.data.wifi_switching.is_none() {
                        self.data.wifi = o.wifi;
                    }
                    if self.data.bt_switching.is_none() {
                        self.data.bt = o.bt;
                    }
                    self.data.light = o.light;
                    self.data.sleep_secs = o.sleep_secs;
                    self.data.power = o.power;
                    if !self.data.usb_switching {
                        self.data.usb_ssh = o.usb_ssh;
                    }
                    self.data.usage = o.usage;
                },
                Done::Read(probe, at, reading) => {
                    self.data.probing.remove(&probe);
                    if at != self.data.changes {
                        self.probe(hub, &[probe]);
                        continue;
                    }
                    any |= self.apply_reading(probe, *reading);
                },
                Done::Joined(essid, result) => {
                    self.data.joining = false;
                    self.data.changes += 1;
                    // The form it came from, if it's still there.
                    let form = matches!(self.stack.last(), Some(Page::Join(e)) if e.name.text.trim() == essid);
                    match result {
                        Ok(()) => {
                            if form {
                                self.stack.pop();
                                self.kbd = None;
                                self.sheet = 0;
                                self.repaint = true;
                            }
                            self.data.connecting = Some(essid.clone());
                            self.watch_wifi(hub, 30, Some(essid), None);
                        },
                        Err(e) => {
                            self.data.connecting = None;
                            match self.stack.last_mut() {
                                Some(Page::Join(entry)) if form => entry.error = Some(e),
                                _ => { hub.send(Event::Notify(e)).ok(); },
                            }
                        },
                    }
                },
                Done::Wifi(status, switch) => {
                    // A later tap is still settling, or this is from an earlier one.
                    if switch != self.data.wifi_switching {
                        continue;
                    }
                    self.data.wifi_switching = None;
                    self.data.changes += 1;
                    self.data.known.insert(Probe::Wifi);
                    if let Some(name) = self.data.connecting.take() {
                        if status.connected() {
                            hub.send(Event::Notify(format!("Connected to {}.", name))).ok();
                        }
                    }
                    // On, and nothing listed yet: look for the networks (the switch already says
                    // on when this comes, so "was off" never held).
                    let rescan = status.enabled && self.data.networks.is_empty() && !self.data.scanning;
                    self.data.wifi = status;
                    if rescan && *self.page() == Page::Network {
                        self.scan(hub);
                    }
                },
                Done::Scan(status, networks, profiles) => {
                    self.data.known.extend([Probe::Wifi, Probe::Profiles]);
                    self.data.scanning = false;
                    if self.data.wifi_switching.is_none() {
                        self.data.wifi = status;
                    }
                    self.data.networks = networks;
                    self.data.profiles = profiles;
                },
                Done::Storage(s) => {
                    self.data.usage = Some(sys::Usage { total: s.total, used: s.used, free: s.free });
                    self.data.storage = Some(s);
                },
                Done::Light(l) => self.data.light = l,
                Done::Sizes(sizes, cache) => {
                    self.data.sizes = Some(sizes);
                    self.data.cache = Some(cache);
                },
                Done::Notify(msg) => {
                    self.data.syncing = false;
                    hub.send(Event::Notify(msg)).ok();
                },
                Done::UsbSsh(result) => {
                    self.data.usb_switching = false;
                    self.data.changes += 1;
                    if let Ok(ssh) = result {
                        self.data.usb_ssh = ssh;
                    }
                    self.probe(hub, &[Probe::Usb]);
                    let msg = match result {
                        Ok(true) => "USB: SSH (192.168.15.244, port 22).".to_string(),
                        Ok(false) => "USB: drive mode.".to_string(),
                        Err(e) => e,
                    };
                    hub.send(Event::Notify(msg)).ok();
                },
                Done::Autostart(on, result) => {
                    self.data.autostart_switching = false;
                    self.data.changes += 1;
                    match result {
                        Ok(()) => self.data.autostart = on,
                        Err(e) => { hub.send(Event::Notify(e)).ok(); },
                    }
                    self.probe(hub, &[Probe::Autostart]);
                },
                Done::AiTested(id, result) => {
                    if let Some(Page::AiProvider(f)) = self.stack.last_mut().filter(|p| matches!(p, Page::AiProvider(f) if f.id == id)) {
                        f.testing = false;
                        f.status = Some(match result {
                            Ok(answer) => format!("It works. The AI says: “{}”", answer.lines().next().unwrap_or("").trim()),
                            Err(e) => format!("It doesn't work: {}", e),
                        });
                    }
                },
                Done::Adblock(result) => {
                    self.data.adblock_updating = false;
                    match result {
                        Ok((when, rules)) => {
                            self.data.adblock_data = Some((when, rules));
                            hub.send(Event::Notify(format!("Filter lists updated: {} rules.", group_digits(rules)))).ok();
                        },
                        Err(e) => { hub.send(Event::Notify(format!("Can't update the filter lists: {}", e))).ok(); },
                    }
                },
                Done::JoinFailed(msg) => {
                    self.data.connecting = None;
                    self.data.changes += 1;
                    self.probe(hub, &[Probe::Wifi]);
                    hub.send(Event::Notify(msg)).ok();
                },
                Done::BtSwitched(result, status, paired) => {
                    let on = self.data.bt_switching.take().unwrap_or(status.on);
                    let msg = match result {
                        Ok(Some(name)) => Some(format!("Connected to {}.", name)),
                        Ok(None) if on && status.on => Some("Bluetooth on.".to_string()),
                        Ok(None) => None,
                        Err(e) => Some(e),
                    };
                    if let Some(msg) = msg {
                        hub.send(Event::Notify(msg)).ok();
                    }
                    self.data.changes += 1;
                    self.data.known.extend([Probe::Bt, Probe::Paired]);
                    self.data.bt = status;
                    self.data.bt_paired = paired;
                    self.data.bt_found.clear();
                    if self.data.bt.on && *self.page() == Page::Bluetooth {
                        self.bt_scan(hub);
                    }
                },
                Done::BtScan(found) => {
                    self.data.bt_scanning = false;
                    self.data.bt_found = found;
                },
                Done::Bt(msg, status, paired) => {
                    self.data.bt_busy = None;
                    self.data.changes += 1;
                    self.data.known.extend([Probe::Bt, Probe::Paired]);
                    self.data.bt = status;
                    self.data.bt_found.retain(|f| !paired.iter().any(|p| p.address == f.address));
                    self.data.bt_paired = paired;
                    // A forgotten device has no page any more.
                    if let Some(Page::BtDevice(address)) = self.stack.last() {
                        if !self.data.bt_paired.iter().any(|d| &d.address == address) {
                            self.stack.pop();
                            self.sheet = 0;
                            self.repaint = true;
                        }
                    }
                    hub.send(Event::Notify(msg)).ok();
                },
                Done::Catalog(result) => {
                    self.data.catalog_loading = false;
                    match result {
                        Some(Ok(c)) => {
                            self.data.catalog = Some(c);
                            self.data.catalog_error = None;
                        },
                        Some(Err(e)) => self.data.catalog_error = Some(e),
                        None => (),
                    }
                },
                Done::ExtraInstalled(id, name, result) => {
                    self.data.installing.retain(|i| i != &id);
                    self.read_installed();
                    match self.page() {
                        Page::IconPack => self.data.icon_packs = ui::titos_file::icon_packs_in(&sys::icon_packs_dir()),
                        Page::Wallpaper(_) => self.data.pictures = sys::pictures(false),
                        Page::HomePicture | Page::HomePictures => self.data.pictures = sys::pictures(true),
                        _ => (),
                    }
                    let apply = self.data.apply_after.as_ref() == Some(&id);
                    if apply {
                        self.data.apply_after = None;
                    }
                    let kind = self.data.installed.get(&id).map(|p| p.kind);
                    let in_use = self.conf.theme().as_ref() == Some(&id);
                    match result {
                        // The theme tapped, or the one in use updated: applied with what's there
                        // now, which says what's missing, if anything. Never downloads again.
                        Ok(_) if kind == Some(ExtraKind::Themes) && (apply || in_use) => self.apply_theme(&id, false, hub),
                        Ok(missing) if !missing.is_empty() => {
                            hub.send(Event::Notify(format!("{} is here, without {}.", name, missing.join(", ")))).ok();
                        },
                        Ok(_) if apply && kind == Some(ExtraKind::Layouts) => {
                            self.conf.set_home_layout(&id);
                            self.save_conf(hub);
                            hub.send(Event::Notify(format!("{} is on. Titos shows it when you leave Settings.", name))).ok();
                        },
                        Ok(_) => { hub.send(Event::Notify(format!("{} is ready.", name))).ok(); },
                        Err(e) if apply => { hub.send(Event::Notify(format!("{} isn't on: {}", name, e))).ok(); },
                        Err(e) => { hub.send(Event::Notify(format!("{}: {}", name, e))).ok(); },
                    }
                },
                Done::Backup(result) => {
                    self.data.backing_up = false;
                    self.data.backups = backup::existing();
                    let msg = match result {
                        Ok(m) => format!("Backup saved: {} ({}).", m.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
                                         sys::human_size(m.size)),
                        Err(e) => format!("Backup failed. {}", e),
                    };
                    hub.send(Event::Notify(msg)).ok();
                },
            }
        }
        self.start_wanted_scans(hub);
        any
    }

    // ------------------------------------------------------------ Pages

    /// The main page's files: quick to read, no process to start.
    fn load_main_files(&mut self) {
        let dir = self.conf.dir();
        self.data.ai = ai::Config::load(&dir);
        self.data.backups = backup::existing();
    }

    /// Reads what the page shows: its files now, the device on threads.
    fn load(&mut self, hub: &Hub) {
        let page = self.page().clone();
        match page {
            Page::Main => {
                self.load_main_files();
                self.read_overview(hub);
            },
            Page::Reading => {
                let dir = self.conf.dir();
                self.data.ai = ai::Config::load(&dir);
                self.data.adblock = adblock::Config::load(&dir);
            },
            Page::Light => self.probe(hub, &[Probe::Light]),
            Page::Resting | Page::Battery => {
                self.data.power = PowerConf::load();
                self.data.sleeps = power::load_sleeps();
                self.probe(hub, &[Probe::Battery, Probe::SleepTimeout]);
            },
            Page::Connections => self.probe(hub, &[Probe::Wifi, Probe::Bt, Probe::Usb, Probe::Ssh]),
            Page::Network => {
                self.data.scan_wanted = true;
                self.probe(hub, &[Probe::Wifi]);
                self.start_wanted_scans(hub);
            },
            Page::NetworkInfo => self.probe(hub, &[Probe::Wifi, Probe::Connection]),
            Page::Bluetooth | Page::BtDevice(_) => {
                self.probe(hub, &[Probe::Bt, Probe::Paired]);
                if page == Page::Bluetooth && self.data.bt_found.is_empty() {
                    self.data.bt_scan_wanted = true;
                    self.start_wanted_scans(hub);
                }
            },
            Page::Saved => self.probe(hub, &[Probe::Profiles, Probe::Wifi]),
            Page::WifiIdle => self.data.power = PowerConf::load(),
            Page::AutoSleep => self.probe(hub, &[Probe::SleepTimeout]),
            Page::Ai | Page::AiProvider(_) => self.data.ai = ai::Config::load(&self.conf.dir()),
            Page::Browser => {
                let dir = self.conf.dir();
                self.data.adblock = adblock::Config::load(&dir);
                if !self.data.adblock_updating {
                    self.data.adblock_data = adblock::Filters::load(&dir).map(|f| (f.updated, f.rules()));
                }
            },
            Page::Wallpaper(_) => {
                self.data.pictures = sys::pictures(false);
                self.load_extras(hub, false);
            },
            Page::HomePicture | Page::HomePictures => {
                self.data.pictures = sys::pictures(true);
                self.load_extras(hub, false);
            },
            Page::IconPack => {
                self.data.icon_packs = ui::titos_file::icon_packs_in(&sys::icon_packs_dir());
                self.load_extras(hub, false);
            },
            Page::Extras | Page::Themes | Page::Appearance | Page::Layouts | Page::LayoutPreview(_) => self.load_extras(hub, false),
            Page::Storage | Page::Apps | Page::App(_) => {
                if self.data.storage.is_none() || page == Page::Storage {
                    self.spawn(hub, || Done::Storage(storage()));
                }
                if self.data.sizes.is_none() || page == Page::Storage {
                    self.spawn(hub, || Done::Sizes(app_sizes(), cache_size()));
                }
            },
            Page::Kindle | Page::DateTime | Page::TimeZone => {
                self.data.zone = sys::time_zone();
                self.probe(hub, &[Probe::Offset]);
                if page == Page::Kindle {
                    self.probe(hub, &[Probe::Autostart]);
                }
                self.data.backups = backup::existing();
                if page == Page::Kindle && self.data.storage.is_none() {
                    self.spawn(hub, || Done::Storage(storage()));
                }
            },
            Page::Ssh | Page::About => {
                self.probe(hub, &[Probe::Usb, Probe::Ssh, Probe::Battery, Probe::Wifi]);
                if page == Page::About {
                    self.probe(hub, &[Probe::Mac]);
                }
                if self.data.storage.is_none() {
                    self.spawn(hub, || Done::Storage(storage()));
                }
            },
            Page::ButtonHold(_) | Page::ScheduleTime(_) | Page::ScheduleTarget | Page::NightTime(_) | Page::Join(_)
            | Page::SystemFont | Page::Name(_) => (),
        }
    }

    // ------------------------------------------------------------ Extras

    fn extras_places(&self) -> extras::Places {
        sys::extras_places(self.conf.font_folder())
    }

    /// What's installed, the catalog as last downloaded; downloads it again when it's old
    /// (and Wi-Fi is connected) or when `force`d (then Wi-Fi is turned on for it).
    fn load_extras(&mut self, hub: &Hub, force: bool) {
        let places = self.extras_places();
        let build = sys::titos_build();
        self.read_installed();
        let url = self.conf.extras_catalog();
        if self.data.catalog.is_none() {
            self.data.catalog = extras::cached(&places, &url, build);
        }
        if url.trim().is_empty() || self.data.catalog_loading {
            return;
        }
        let now = ui::chrono::Utc::now().timestamp();
        let stale = self.data.catalog.as_ref().is_none_or(|c| c.stale(now));
        if !force && !stale {
            return;
        }
        self.data.catalog_loading = true;
        self.spawn(hub, move || {
            if force {
                ui::net::ensure_online(ui::net::WAIT);
            } else if !sys::fake() && !sys::wifi_status().connected() {
                return Done::Catalog(None);
            }
            Done::Catalog(Some(extras::refresh(&places, &url, build)))
        });
    }

    fn install_extra(&mut self, id: String, hub: &Hub) {
        let Some(catalog) = self.data.catalog.clone() else { return };
        let Some(pack) = catalog.get(&id).cloned() else { return };
        if self.data.installing.contains(&id) {
            return;
        }
        self.data.installing.push(id.clone());
        let places = self.extras_places();
        self.spawn(hub, move || {
            ui::net::ensure_online(ui::net::WAIT);
            Done::ExtraInstalled(id, pack.name.clone(), extras::install_with_requires(&places, &catalog.packs, &pack))
        });
    }

    /// The downloaded packs the catalog has another version of.
    fn updates(&self) -> Vec<String> {
        let Some(c) = &self.data.catalog else { return Vec::new() };
        self.data.installed.packs.iter()
            .filter(|i| c.get(&i.id).is_some_and(|p| extras::status(&self.data.installed, p) == extras::Status::Update))
            .map(|i| i.id.clone()).collect()
    }

    /// What's on the Kindle: downloaded here (the registry) or copied by hand.
    fn read_installed(&mut self) {
        let places = self.extras_places();
        self.data.installed = extras::Registry::load(&places);
        self.data.by_hand = ExtraKind::ALL.iter()
            .flat_map(|&k| extras::by_hand(&places, &self.data.installed, k)).collect();
        self.data.themes = self.read_themes();
        self.data.layouts = self.read_layouts();
    }

    /// Pack `id` is on the Kindle, downloaded or copied by hand (`extras::present`: the one
    /// answer every page and the themes use).
    fn here(&self, id: &str) -> bool {
        let kind = self.data.catalog.as_ref().and_then(|c| c.get(id)).map(|p| p.kind);
        extras::present(&self.extras_places(), &self.data.installed, kind, id)
    }

    /// A pack's name: as downloaded, else as the catalog has it, else its id.
    fn pack_name(&self, id: &str) -> String {
        self.data.installed.get(id).map(|p| p.name.clone())
            .or_else(|| self.data.catalog.as_ref().and_then(|c| c.get(id)).map(|p| p.name.clone()))
            .unwrap_or_else(|| id.to_string())
    }

    /// The ids of the packs of `kind` here: downloaded, then copied by hand.
    fn here_of(&self, kind: ExtraKind) -> Vec<String> {
        let places = self.extras_places();
        self.data.installed.packs.iter().filter(|p| p.kind == kind).map(|p| p.id.clone())
            .chain(self.data.by_hand.iter().filter(|id| extras::on_kindle(&places, kind, id)).cloned())
            .collect()
    }

    /// The installed themes that can be read, by name.
    fn read_themes(&self) -> Vec<(String, extras::Theme)> {
        let places = self.extras_places();
        let mut themes: Vec<(String, extras::Theme)> = self.here_of(ExtraKind::Themes).into_iter()
            .filter_map(|id| Some((id.clone(), extras::theme(&places, &id).ok()?)))
            .collect();
        themes.sort_by_key(|(id, _)| self.data.installed.get(id).map_or(id.to_lowercase(), |p| p.name.to_lowercase()));
        themes
    }

    /// The downloaded layouts that can be read, by name.
    fn read_layouts(&self) -> Vec<(String, ui::home_layout::Layout)> {
        let dir = self.extras_places().layouts();
        let mut layouts: Vec<(String, ui::home_layout::Layout)> = self.here_of(ExtraKind::Layouts).into_iter()
            .filter_map(|id| Some((id.clone(), ui::home_layout::load_from(&dir, &id)?)))
            .collect();
        layouts.sort_by_key(|(_, l)| l.name.to_lowercase());
        layouts
    }

    /// Uses theme `id`: the settings from before themes are kept the first time, to put back.
    /// `download`: the packs it needs that aren't on the Kindle are downloaded first (with the
    /// theme, which is applied once they're in). Only a tap asks for that; once downloaded, the
    /// theme is applied with what's there, never downloaded again: one round, whatever happens.
    fn apply_theme(&mut self, id: &str, download: bool, hub: &Hub) {
        let places = self.extras_places();
        let name = self.pack_name(id);
        let theme = match extras::theme(&places, id) {
            Ok(t) => t,
            Err(e) => {
                hub.send(Event::Notify(format!("{}: {}", name, e))).ok();
                return;
            },
        };
        let missing: Vec<String> = theme.requires.iter().filter(|r| !self.here(r)).cloned().collect();
        if !missing.is_empty() && download {
            // On its way already (tapped again): it's applied when it's in.
            if self.data.installing.contains(&id.to_string()) {
                self.data.apply_after = Some(id.to_string());
                return;
            }
            if self.data.catalog.as_ref().is_some_and(|c| c.get(id).is_some()) {
                self.data.apply_after = Some(id.to_string());
                self.install_extra(id.to_string(), hub);
                let what: Vec<String> = missing.iter().map(|r| self.pack_name(r)).collect();
                hub.send(Event::Notify(format!("Downloading {} for {}…", what.join(", "), name))).ok();
                return;
            }
        }
        if self.conf.theme().is_none() {
            let before = toml::to_string(&self.conf.theme_values()).unwrap_or_default();
            if let Err(e) = std::fs::create_dir_all(&places.state).and_then(|_| ui::titos_file::write_atomic(&places.before_theme(), before.as_bytes())) {
                hub.send(Event::Notify(format!("Can't keep your settings to put them back: {}.", e))).ok();
                return;
            }
        }
        let first = self.conf.theme().is_none();
        self.conf.apply_theme(id, &theme.settings);
        self.save_conf(hub);
        let msg = if missing.is_empty() {
            let back = if first { " Titos' own look puts your settings back." } else { "" };
            format!("{} is on. Titos shows it when you leave Settings.{}", name, back)
        } else {
            let what: Vec<String> = missing.iter().map(|r| self.pack_name(r)).collect();
            format!("{} is on, without {} (not on the Kindle, not downloaded).", name, what.join(", "))
        };
        hub.send(Event::Notify(msg)).ok();
    }

    /// Back to the settings from before themes.
    fn no_theme(&mut self, hub: &Hub) {
        let places = self.extras_places();
        let before: toml::Table = std::fs::read_to_string(places.before_theme()).ok()
            .and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
        self.conf.restore_theme_values(&before);
        self.save_conf(hub);
        std::fs::remove_file(places.before_theme()).ok();
    }

    fn open(&mut self, page: Page, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let join = matches!(page, Page::Join(_) | Page::Name(_));
        self.stack.push(page);
        if join {
            self.show_keyboard();
        }
        self.sheet = 0;
        self.load(hub);
        // Long lists of choices open on the chosen one.
        let (sheets, _) = self.layout(&mut context.fonts);
        if let Some(i) = sheets.iter().position(|s| s.iter().any(|(_, r)| matches!(r.kind, Kind::Radio { on: true, .. } | Kind::Picture { on: true, .. } | Kind::Pack { on: Some(true), .. }
                                                                                       | Kind::Layout { on: Some(true), .. }))) {
            self.sheet = i;
        }
        self.refresh_all(rq, context);
    }

    fn back(&mut self, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.stack.len() <= 1 {
            self.save_conf(hub);
            hub.send(Event::Quit).ok();
            return;
        }
        if let Some(Page::Join(_) | Page::AiProvider(_) | Page::Name(_)) = self.stack.pop() {
            self.kbd = None;
        }
        self.sheet = 0;
        self.save_conf(hub);
        self.load(hub);
        self.refresh_all(rq, context);
    }

    fn show_keyboard(&mut self) {
        if self.kbd.is_none() {
            let kbd = Kbd::new(Kbd::bottom_of(self.rect), Mode::Name);
            self.kbd = Some(match self.stack.last() {
                Some(Page::Name(f)) => kbd.with_telex(f.telex),
                _ => kbd,
            });
        }
        self.sync_enter();
    }

    /// The return key goes to the password ("Next") or connects ("Join").
    fn sync_enter(&mut self) {
        let enter = match self.stack.last() {
            Some(Page::Join(e)) => Enter::Label(if e.focus == 0 && e.secured { "Next" } else { "Join" }),
            Some(Page::AiProvider(f)) => Enter::Label(if f.focus + 1 < f.fields() { "Next" } else { "Done" }),
            Some(Page::Name(_)) => Enter::Label("Save"),
            _ => return,
        };
        if let Some(kbd) = self.kbd.as_mut() {
            kbd.set_enter(enter);
        }
    }

    fn refresh_all(&self, rq: &mut RenderQueue, _context: &mut Context) {
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn refresh_body(&self, rq: &mut RenderQueue) {
        rq.add(RenderData::new(self.id, self.body_rect(), UpdateMode::Gui));
    }

    /// Saves `ai.toml`; says so when it can't.
    fn save_ai(&mut self, hub: &Hub) -> bool {
        match self.data.ai.save(&self.conf.dir()) {
            Ok(()) => true,
            Err(e) => {
                hub.send(Event::Notify(e)).ok();
                false
            },
        }
    }

    fn save_adblock(&mut self, hub: &Hub) {
        if let Err(e) = self.data.adblock.save(&self.conf.dir()) {
            hub.send(Event::Notify(e)).ok();
        }
    }

    fn update_adblock(&mut self, hub: &Hub) {
        if self.data.adblock_updating {
            return;
        }
        self.data.adblock_updating = true;
        let dir = self.conf.dir();
        self.spawn(hub, move || Done::Adblock(adblock::update(&dir).map(|f| (f.updated, f.rules()))));
    }

    /// The rows on sheets that fit the body, with their rectangles.
    fn layout(&self, fonts: &mut Fonts) -> (Vec<Vec<(Rectangle, Row)>>, bool) {
        let body = self.body_rect();
        let rows = self.rows();
        let mut heights: Vec<i32> = rows.iter().map(|r| self.row_height(r, fonts)).collect();
        let top = body.min.y + px(8.0);
        let room = body.max.y - top;
        let mut total: i32 = heights.iter().sum();
        // Too long for that (the Voyage's 1448 px): only the links get lower, the card's insides
        // are drawn at fixed offsets.
        let flex: i32 = rows.iter().zip(&heights).filter(|(r, _)| matches!(r.kind, Kind::Nav { .. })).map(|(_, h)| *h).sum();
        let fixed = total - flex;
        let fitting = matches!(self.page(), Page::Main | Page::Kindle) && total > room;
        if fitting && total as f32 * UNIFORM_FIT <= room as f32 {
            // A little too long (the Oasis): every row a little lower.
            heights.iter_mut().for_each(|h| *h = *h * room / total);
            total = heights.iter().sum();
        } else if fitting && flex > 0 && (fixed as f32 + flex as f32 * MIN_FIT) <= room as f32 {
            for (r, h) in rows.iter().zip(heights.iter_mut()) {
                if matches!(r.kind, Kind::Nav { .. }) {
                    *h = *h * (room - fixed) / flex;
                }
            }
            total = heights.iter().sum();
        }
        // A layout's sketch gets smaller rather than push its button to a second sheet (the
        // Voyage's 1448 px), down to 60 %.
        if total > room {
            if let Some(i) = rows.iter().position(|r| matches!(r.kind, Kind::Sketch(_))) {
                let cut = (total - room).min(heights[i] * 2 / 5);
                heights[i] -= cut;
                total -= cut;
            }
        }
        let paged = top + total > body.max.y;
        let bottom = if paged { body.max.y - px(PAGER_H) } else { body.max.y };
        let mut groups: Vec<Vec<(i32, Row)>> = vec![Vec::new()];
        let mut y = top;
        let after: Vec<i32> = heights.iter().skip(1).copied().collect();
        let pairs: Vec<(Row, i32)> = rows.into_iter().zip(heights).collect();
        for (i, (row, h)) in pairs.into_iter().enumerate() {
            // A section's title doesn't end a sheet: it goes with its first row (whose height
            // counts, not `ROW`: a row with a subtitle left the title alone at the bottom).
            let next = if matches!(row.kind, Kind::Section(_)) { after.get(i).copied().unwrap_or(0) } else { 0 };
            if y + h + next > bottom && !groups.last().unwrap().is_empty() {
                groups.push(Vec::new());
                y = top;
            }
            groups.last_mut().unwrap().push((h, row));
            y += h;
        }
        let sheets = groups.into_iter().map(|g| {
            let mut y = top;
            g.into_iter().map(|(h, row)| {
                let r = rect![body.min.x, y, body.max.x, y + h];
                y += h;
                (r, row)
            }).collect()
        }).collect();
        (sheets, paged)
    }

    // ------------------------------------------------------------ Actions

    fn act(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        match action {
            Action::Open(page) => self.open(page, hub, rq, context),
            Action::OpenPath(mut pages) => {
                let Some(last) = pages.pop() else { return };
                // The pages under it are read when the way back reaches them.
                self.stack.extend(pages);
                self.open(last, hub, rq, context);
            },
            Action::ToggleWifi => {
                self.toggle_wifi(hub);
                self.refresh_body(rq);
            },
            Action::Unavailable(msg) => { hub.send(Event::Notify(msg.to_string())).ok(); },
            Action::ToggleBluetooth => {
                if self.data.bt_switching.is_some() || self.data.bt_busy.is_some() {
                    return;
                }
                let on = !self.data.bt.on;
                self.data.bt_switching = Some(on);
                self.data.changes += 1;
                self.data.bt_found.clear();
                self.data.bt_scanning = false;
                self.spawn(hub, move || {
                    let result = sys::bt_set(on);
                    Done::BtSwitched(result, sys::bt_status(), sys::bt_paired())
                });
                self.refresh_body(rq);
            },
            Action::BtScan => {
                self.data.bt_found.clear();
                self.bt_scan(hub);
                self.refresh_body(rq);
            },
            Action::BtPair(address, name) => {
                if self.data.bt_busy.is_none() {
                    self.bt_job(address.clone(), hub, move || match sys::bt_pair(&address, &name) {
                        Ok(n) => format!("Paired and connected to {}.", n),
                        Err(e) => e,
                    });
                    self.refresh_body(rq);
                }
            },
            Action::BtConnect(address) => {
                if self.data.bt_busy.is_none() {
                    self.bt_job(address.clone(), hub, move || match sys::bt_connect(&address) {
                        Ok(n) => format!("Connected to {}.", n),
                        Err(e) => e,
                    });
                    self.refresh_body(rq);
                }
            },
            Action::BtDisconnect(address) => {
                if self.data.bt_busy.is_none() {
                    self.bt_job(address.clone(), hub, move || {
                        sys::bt_disconnect(&address);
                        thread::sleep(Duration::from_secs(if sys::fake() { 0 } else { 2 }));
                        "Disconnected.".to_string()
                    });
                    self.refresh_body(rq);
                }
            },
            Action::BtForget(address, name) => {
                if name.is_empty() {
                    self.bt_forget(address, hub);
                } else {
                    self.confirm = Some(Confirm::new(format!("Forget {}?", name), "To use it again, put it in pairing mode and pair it from this page.".to_string(), "Forget".to_string(), Action::BtForget(address, String::new())));
                }
                self.refresh_body(rq);
            },
            Action::ToggleAutoBrightness => {
                self.toggle_auto_brightness(hub);
                self.refresh_body(rq);
            },
            Action::SetOrientation(lock) => {
                self.conf.set_rotation_lock(lock);
                self.refresh_body(rq);
            },
            Action::SetButtons(inv) => {
                self.conf.set_buttons_inverted(inv);
                self.refresh_body(rq);
            },
            Action::SetButtonHold(top, action) => {
                self.conf.set_button_hold(top, action);
                self.refresh_body(rq);
            },
            Action::SetPagePress(level) => {
                self.conf.set_page_press(level);
                // Now, to try it here; Titos sets it again at each start.
                if !sys::set_page_press(level) {
                    eprintln!("Can't set the page press force to {}.", level);
                }
                self.refresh_body(rq);
            },
            Action::SetFinished(closes) => {
                self.conf.set_finished_closes(closes);
                self.refresh_body(rq);
            },
            Action::SetTapZones(kindle) => {
                self.conf.set_tap_zones_kindle(kindle);
                self.refresh_body(rq);
            },
            Action::SetClock24(on) => {
                self.conf.set_clock_24h(on);
                // Saved now: the status bar (`Status::now`) reads it from Titos' settings.
                self.save_conf(hub);
                rq.add(RenderData::new(self.id, self.status_rect(), UpdateMode::Gui));
                self.refresh_body(rq);
            },
            Action::Connect(essid) => {
                if sys::connect(&essid) {
                    self.data.changes += 1;
                    self.data.connecting = Some(essid.clone());
                    self.watch_wifi(hub, 25, Some(essid), None);
                } else {
                    hub.send(Event::Notify(format!("Can't connect to {}.", essid))).ok();
                }
                self.refresh_body(rq);
            },
            Action::Join(essid, secured) => {
                if secured {
                    self.open(Page::Join(Entry { name: TextField::new(&essid), secured: true, focus: 1, ..Default::default() }), hub, rq, context);
                } else {
                    self.join(essid, None, hub, rq);
                }
            },
            Action::Forget(netid, essid) => {
                self.confirm = Some(Confirm::new(format!("Forget {}?", essid), "Its password is removed from the Kindle.".to_string(), "Forget".to_string(), Action::Forget(netid, String::new())));
                if !essid.is_empty() {
                    self.refresh_body(rq);
                }
            },
            Action::Rescan => {
                self.scan(hub);
                self.refresh_body(rq);
            },
            Action::SetSleep(secs) => {
                self.set_sleep(secs, hub);
                self.refresh_body(rq);
            },
            Action::SetWifiIdle(min) => {
                self.data.power.idle_min = min;
                if let Err(e) = self.data.power.save() {
                    hub.send(Event::Notify(e)).ok();
                }
                self.refresh_body(rq);
            },
            Action::ToggleWifiSleep => {
                self.data.power.off_on_sleep = !self.data.power.off_on_sleep;
                if let Err(e) = self.data.power.save() {
                    hub.send(Event::Notify(e)).ok();
                }
                self.refresh_body(rq);
            },
            Action::Backup => {
                if !self.data.backing_up {
                    self.data.backing_up = true;
                    self.spawn(hub, || Done::Backup(backup::run()));
                    self.refresh_body(rq);
                }
            },
            Action::SetWallpaper(deep, value) => {
                self.conf.set_wallpaper(deep, &value);
                self.refresh_body(rq);
            },

            Action::SleepNow => {
                self.save_conf(hub);
                sys::sleep_now();
            },
            Action::ToggleWarmthSchedule => {
                let on = !self.conf.warmth_schedule();
                self.conf.set_warmth_schedule(on);
                self.refresh_body(rq);
            },
            Action::SetScheduleTime(which, time) => {
                self.conf.set_warmth_schedule_time(which, &time);
                self.refresh_body(rq);
            },
            Action::SetScheduleTarget(level) => {
                self.conf.set_warmth_schedule_target(level as f32 * 100.0 / LEVEL_MAX as f32);
                self.refresh_body(rq);
            },
            Action::ToggleNightDark => {
                let on = !self.conf.night_dark();
                self.conf.set_night_dark(on);
                self.refresh_body(rq);
            },
            Action::ToggleNightWifi => {
                let on = !self.conf.night_wifi_off();
                self.conf.set_night_wifi_off(on);
                self.refresh_body(rq);
            },
            Action::SetNightTime(which, time) => {
                self.conf.set_night_time(which, &time);
                self.refresh_body(rq);
            },
            Action::UseLayout(id) => {
                let here = LAYOUTS.iter().any(|l| l.0 == id) || self.data.layouts.iter().any(|(i, _)| i == &id);
                if here {
                    self.conf.set_home_layout(&id);
                    hub.send(Event::Notify(format!("{}: Titos shows it when you leave Settings.", layout_name(&id, &self.data.installed)))).ok();
                    self.back(hub, rq, context);
                } else {
                    self.data.apply_after = Some(id.clone());
                    self.install_extra(id, hub);
                    self.refresh_body(rq);
                }
            },
            Action::SetHomePicture(value) => {
                self.conf.set_home_picture(&value);
                self.refresh_body(rq);
            },
            Action::NameFocus => {
                self.show_keyboard();
                self.refresh_all(rq, context);
            },
            Action::NameSave | Action::NameReset => {
                let Some(Page::Name(f)) = self.stack.last() else { return };
                let name = if action == Action::NameReset { String::new() } else { f.text.text.trim().to_string() };
                self.conf.set_home_name(&name);
                // Back to Appearance, which says the name; Home shows it once Settings is left.
                self.back(hub, rq, context);
            },
            Action::SetUiFont(font) => {
                self.conf.set_ui_font(font);
                self.refresh_body(rq);
            },
            Action::SetIcons(pack) => {
                self.conf.set_icons(&pack);
                self.refresh_body(rq);
            },
            Action::ExtraInstall(id) => {
                self.install_extra(id, hub);
                self.refresh_body(rq);
            },
            Action::ExtraRemove(id) => {
                let name = self.data.installed.get(&id).map_or(id.clone(), |p| p.name.clone());
                self.confirm = Some(Confirm::new(format!("Remove {}?", name),
                    "Its files are deleted from the Kindle. You can download it again later.".to_string(),
                    "Remove".to_string(), Action::ExtraRemove(id)));
                self.refresh_body(rq);
            },
            Action::ExtrasRefresh => {
                self.load_extras(hub, true);
                self.refresh_body(rq);
            },
            Action::ExtrasUpdateAll => {
                for id in self.updates() {
                    self.install_extra(id, hub);
                }
                self.refresh_body(rq);
            },
            // Straight away, like a layout: Titos' own look puts the settings from before back.
            Action::ApplyTheme(id) => {
                if self.conf.theme().as_ref() != Some(&id) {
                    self.apply_theme(&id, true, hub);
                }
                self.refresh_body(rq);
            },
            Action::NoTheme => {
                if self.conf.theme().is_some() {
                    self.no_theme(hub);
                    hub.send(Event::Notify("Your own settings are back. Titos shows them when you leave Settings.".to_string())).ok();
                }
                self.refresh_body(rq);
            },
            Action::ClearCache => {
                self.confirm = Some(Confirm::new("Clear cache?".to_string(), "Book and feed thumbnails are made again when needed. Books, notes and saved articles stay.".to_string(), "Clear".to_string(), Action::ClearCache));
                self.refresh_body(rq);
            },
            Action::SetUsbSsh(on) => {
                if !self.data.usb_switching && on != self.data.usb_ssh {
                    self.data.usb_switching = true;
                    self.data.changes += 1;
                    self.spawn(hub, move || Done::UsbSsh(sys::set_usb_ssh(on).map(|()| on)));
                    self.refresh_body(rq);
                }
            },
            // The Paperwhite 12's system partition is written the first time: asked first.
            Action::ToggleAutostart => {
                if !self.data.autostart && CURRENT_DEVICE.is_mtk() {
                    self.confirm = Some(Confirm::new("Open Titos at startup?".to_string(),
                        "The first time, this writes a small file to the Kindle's system partition. Keep the Kindle on its charger, and don't turn it off meanwhile.".to_string(),
                        "Turn on".to_string(), Action::ToggleAutostart));
                } else {
                    self.toggle_autostart(hub);
                }
                self.refresh_body(rq);
            },
            Action::SyncTime => {
                if !self.data.syncing {
                    self.data.syncing = true;
                    self.spawn(hub, || Done::Notify(match sys::sync_time() {
                        Ok(()) => format!("Time synced: {}.", ui::chrono::Local::now().format("%H:%M:%S")),
                        Err(e) => e,
                    }));
                    self.refresh_body(rq);
                }
            },
            Action::SetZone(name) => {
                match sys::set_time_zone(name) {
                    Ok(()) => {
                        self.data.changes += 1;
                        self.data.zone = name.to_string();
                        self.data.offset = sys::current_offset();
                        hub.send(Event::Notify("Time zone set: Titos shows it when it starts again.".to_string())).ok();
                    },
                    Err(e) => { hub.send(Event::Notify(e)).ok(); },
                }
                self.refresh_body(rq);
            },
            Action::RestartTitos => {
                self.save_conf(hub);
                hub.send(Event::Quit).ok();
            },
            // Titos looks for the update (or asks about the previous version) as it starts again.
            Action::TitosUpdate(request) => {
                let word = match request { UpdateRequest::Check => "check" };
                match std::fs::write(TITOS_UPDATE_REQUEST, word) {
                    Ok(()) => {
                        self.save_conf(hub);
                        hub.send(Event::Quit).ok();
                    },
                    Err(e) => { hub.send(Event::Notify(format!("Can't ask Titos: {}.", e))).ok(); },
                }
            },
            Action::Reboot => {
                self.confirm = Some(Confirm::new("Restart the Kindle?".to_string(), "It takes about a minute, then Titos opens again.".to_string(), "Restart".to_string(), Action::Reboot));
                self.refresh_body(rq);
            },
            Action::Focus(i) => {
                if let Some(Page::Join(e)) = self.stack.last_mut() {
                    e.focus = i;
                }
                self.show_keyboard();
                self.refresh_all(rq, context);
            },
            Action::OpenAi(id) => {
                self.data.ai = ai::Config::load(&self.conf.dir());
                let form = AiForm::new(&self.data.ai, id);
                self.open(Page::AiProvider(form), hub, rq, context);
            },
            Action::UseAi(id) => {
                self.data.ai.provider = id.to_string();
                if self.save_ai(hub) {
                    hub.send(Event::Notify(format!("Explain now asks {}.", ai::provider(id).map_or(id, |p| p.name)))).ok();
                }
                self.refresh_body(rq);
            },
            Action::AiFocus(i) => {
                if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                    f.focus = i;
                }
                self.show_keyboard();
                // The sheet with the field.
                let (sheets, _) = self.layout(&mut context.fonts);
                if let Some(n) = sheets.iter().position(|s| s.iter().any(|(_, r)| matches!(r.kind, Kind::Field { focused: true, .. }))) {
                    self.sheet = n;
                }
                self.refresh_all(rq, context);
            },
            Action::AiShowKey => {
                if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                    f.show = !f.show;
                }
                self.refresh_body(rq);
            },
            Action::AiSave => {
                let Some(Page::AiProvider(f)) = self.stack.last().cloned() else { return };
                let old = self.data.ai.get(f.id);
                self.data.ai.set(f.id, f.conf(&old));
                let usable = self.data.ai.has_key(f.id) || (f.id == "custom" && !f.url.text.trim().is_empty());
                if usable {
                    self.data.ai.provider = f.id.to_string();
                }
                if self.save_ai(hub) {
                    let status = if usable { "Saved. Explain asks this provider." } else { "Saved. Add a key to use it." };
                    if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                        f.status = Some(status.to_string());
                    }
                    self.kbd = None;
                }
                self.refresh_all(rq, context);
            },
            Action::AiTest => {
                let Some(Page::AiProvider(f)) = self.stack.last().cloned() else { return };
                if f.testing {
                    return;
                }
                // The form as it is, saved or not.
                let mut config = self.data.ai.clone();
                config.set(f.id, f.conf(&self.data.ai.get(f.id)));
                let Some(resolved) = config.resolved(f.id) else { return };
                if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                    f.testing = true;
                    f.status = Some("Asking…".to_string());
                }
                let id = f.id;
                self.spawn(hub, move || Done::AiTested(id, ai::test(&resolved)));
                self.refresh_body(rq);
            },
            Action::AiRemoveKey => {
                let Some(Page::AiProvider(f)) = self.stack.last() else { return };
                let name = ai::provider(f.id).map_or("", |p| p.name);
                self.confirm = Some(Confirm::new(format!("Remove the key of {}?", name),
                                                 "It's deleted from the Kindle. Explain can't ask this provider until you add one again.".to_string(),
                                                 "Remove".to_string(), Action::AiRemoveKey));
                self.refresh_body(rq);
            },
            Action::ToggleAdblock => {
                self.data.adblock.enabled = !self.data.adblock.enabled;
                self.save_adblock(hub);
                // Nothing to block with yet: the lists come first.
                if self.data.adblock.enabled && self.data.adblock_data.is_none() {
                    self.update_adblock(hub);
                }
                self.refresh_body(rq);
            },
            Action::UpdateAdblock => {
                self.update_adblock(hub);
                self.refresh_body(rq);
            },
            Action::ShowPassword => {
                if let Some(Page::Join(e)) = self.stack.last_mut() {
                    e.show = !e.show;
                }
                self.refresh_body(rq);
            },
            Action::Submit => {
                let Some(Page::Join(e)) = self.stack.last().cloned() else { return };
                let name = e.name.text.trim().to_string();
                let error = if name.is_empty() {
                    Some("Enter the network's name.")
                } else if e.secured && e.password.text.chars().count() < 8 {
                    Some("A Wi-Fi password has at least 8 characters.")
                } else {
                    None
                };
                if let Some(err) = error {
                    if let Some(Page::Join(e)) = self.stack.last_mut() {
                        e.error = Some(err.to_string());
                    }
                    self.refresh_body(rq);
                    return;
                }
                let password = e.secured.then_some(e.password.text.clone());
                self.join(name, password, hub, rq);
            },
        }
    }

    /// Runs the action of the confirmation dialog.
    fn confirmed(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue) {
        match action {
            Action::Forget(netid, _) => {
                if sys::forget(netid) {
                    self.data.changes += 1;
                    self.data.profiles.retain(|p| p.netid != netid);
                    self.probe(hub, &[Probe::Profiles, Probe::Wifi]);
                } else {
                    hub.send(Event::Notify("wifid refused to forget it.".to_string())).ok();
                }
            },
            Action::ClearCache => {
                // The Kindle's paths: in the emulator, nothing is deleted on the PC.
                for path in CACHES.iter().filter(|_| !sys::fake()) {
                    if Path::new(path).is_dir() {
                        sys::remove_dir_contents(path);
                    } else {
                        std::fs::remove_file(path).ok();
                    }
                }
                hub.send(Event::Notify("Cache cleared.".to_string())).ok();
                self.data.cache = None;
                self.spawn(hub, || Done::Sizes(app_sizes(), cache_size()));
                self.spawn(hub, || Done::Storage(storage()));
            },
            Action::BtForget(address, _) => self.bt_forget(address, hub),
            Action::ToggleAutostart => self.toggle_autostart(hub),
            Action::ExtraRemove(id) => {
                // The theme in use: the settings from before it come back first.
                if self.conf.theme().as_ref() == Some(&id) {
                    self.no_theme(hub);
                }
                let places = self.extras_places();
                let installed = extras::Registry::load(&places);
                let was = installed.get(&id).cloned();
                match extras::remove(&places, &id) {
                    Ok(()) => {
                        // A pack in use goes back to Titos' own.
                        if was.as_ref().is_some_and(|p| p.kind == ExtraKind::Icons) && self.conf.icons() == id {
                            self.conf.set_icons(ui::titos_file::DEFAULT_ICON_PACK);
                            self.save_conf(hub);
                        }
                        if was.as_ref().is_some_and(|p| p.kind == ExtraKind::Layouts) && self.conf.home_layout() == id {
                            self.conf.set_home_layout("classic");
                            self.save_conf(hub);
                        }
                        hub.send(Event::Notify(format!("{} removed.", was.map_or(id, |p| p.name)))).ok();
                    },
                    Err(e) => { hub.send(Event::Notify(e)).ok(); },
                }
                self.read_installed();
                self.data.icon_packs = ui::titos_file::icon_packs_in(&sys::icon_packs_dir());
            },
            Action::AiRemoveKey => {
                if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                    let id = f.id;
                    f.key = TextField::default();
                    let mut conf = self.data.ai.get(id);
                    conf.api_key.clear();
                    self.data.ai.set(id, conf);
                    if self.save_ai(hub) {
                        if let Some(Page::AiProvider(f)) = self.stack.last_mut() {
                            f.status = Some("Key removed.".to_string());
                        }
                    }
                }
            },
            Action::Reboot => {
                self.save_conf(hub);
                if sys::fake() {
                    hub.send(Event::Notify("(Emulator: no reboot.)".to_string())).ok();
                } else {
                    sys::reboot();
                }
            },
            _ => (),
        }
        self.refresh_body(rq);
    }

    /// Saves and connects to a network, on a thread (`Done::Joined`).
    fn join(&mut self, essid: String, password: Option<String>, hub: &Hub, rq: &mut RenderQueue) {
        if self.data.joining {
            return;
        }
        self.data.joining = true;
        self.data.changes += 1;
        if !matches!(self.stack.last(), Some(Page::Join(_))) {
            self.data.connecting = Some(essid.clone());
        }
        self.spawn(hub, move || {
            let result = sys::add_network(&essid, password.as_deref());
            Done::Joined(essid, result)
        });
        self.refresh_body(rq);
    }

    // ------------------------------------------------------------ Input

    /// What a tap on `row` (in `r`) does: its action, or the part of it tapped.
    fn row_action(&self, row: Row, r: &Rectangle, point: Point, fonts: &mut Fonts) -> Option<Action> {
        match row.kind {
            Kind::Status => {
                let [battery, storage, line] = status_card::zones(r);
                if battery.includes(point) {
                    Some(Action::OpenPath(vec![Page::Resting, Page::Battery]))
                } else if storage.includes(point) {
                    Some(Action::OpenPath(vec![Page::Kindle, Page::Storage]))
                } else if line.includes(point) {
                    Some(Action::Open(Page::Connections))
                } else {
                    None
                }
            },
            Kind::Choice { title, sub, options, mut actions, chosen, .. } => {
                let g = draw::choice_geometry(fonts, r, &title, sub.is_some(), &options);
                let i = Segmented { options: &options, chosen }.hit(&g.control, r, point)?;
                (i != chosen && i < actions.len()).then(|| actions.swap_remove(i))
            },
            Kind::Pack { button: Some((label, action)), on, .. } | Kind::Layout { button: Some((label, action)), on, .. } => {
                let b = draw::pack_button(fonts, r, &label, on.is_some());
                if rect![b.min.x - px(24.0), r.min.y, b.max.x + px(24.0), r.max.y].includes(point) {
                    Some(action)
                } else {
                    row.action
                }
            },
            _ => row.action,
        }
    }

    fn handle_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(confirm) = self.confirm.take() {
            match confirm.hit(point, &mut context.fonts, self.confirm_place()) {
                DialogHit::Ok => self.confirmed(confirm.action, hub, rq),
                DialogHit::Inside | DialogHit::Field => self.confirm = Some(confirm),
                DialogHit::Cancel | DialogHit::Outside => self.refresh_body(rq),
            }
            return;
        }
        if let Some(kbd) = self.kbd.as_mut() {
            if kbd.rect.includes(point) {
                let Some(i) = kbd.key_at(point) else { return };
                self.kbd_key(i, false, hub, rq, context);
                return;
            }
        }
        if self.back_hit(&mut context.fonts, point) {
            self.back(hub, rq, context);
            return;
        }
        if self.status_rect().includes(point) || self.header_rect().includes(point) {
            return;
        }
        let (sheets, paged) = self.layout(&mut context.fonts);
        let sheet = self.sheet.min(sheets.len() - 1);
        if paged {
            let body = self.body_rect();
            let pager = rect![body.min.x, body.max.y - px(PAGER_H), body.max.x, body.max.y];
            if pager.includes(point) {
                let forward = point.x > pager.center().x;
                self.turn(forward, sheets.len(), rq);
                return;
            }
        }
        let hit = sheets.into_iter().nth(sheet).and_then(|rows| rows.into_iter().find(|(r, _)| r.includes(point)));
        if let Some((r, row)) = hit {
            if let Some(action) = self.row_action(row, &r, point, &mut context.fonts) {
                self.act(action, hub, rq, context);
            }
        }
    }

    /// A key tapped, or held (`hold`: backspace keeps deleting, others type).
    fn kbd_key(&mut self, i: usize, hold: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let once = kbd.shift_once();
        let out = if hold { kbd.hold(i, hub) } else { kbd.tap(i) };
        let kb_rect = kbd.rect;
        // A one-letter shift was used: the letters go back to lower case.
        if once && !kbd.shift_once() {
            rq.add(RenderData::new(self.id, kb_rect, UpdateMode::Gui));
        }
        self.key(out, kb_rect, hub, rq, context);
    }

    fn key(&mut self, out: Out, kb_rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(Page::AiProvider(_)) = self.stack.last() {
            return self.ai_key(out, kb_rect, hub, rq, context);
        }
        if let Some(Page::Name(_)) = self.stack.last() {
            return self.name_key(out, kb_rect, hub, rq, context);
        }
        let Some(Page::Join(e)) = self.stack.last_mut() else { return };
        let field = if e.focus == 0 && e.ask_name { &mut e.name } else { &mut e.password };
        match out {
            Out::Text(c) => field.insert(c, false),
            Out::Backspace => field.backspace(),
            Out::Left => field.left(),
            Out::Right => field.right(),
            Out::Return => {
                if e.focus == 0 && e.secured {
                    e.focus = 1;
                    self.sync_enter();
                    if let Some(kbd) = self.kbd.as_ref() {
                        rq.add(RenderData::new(self.id, kbd.enter_rect(), UpdateMode::Gui));
                    }
                    self.refresh_body(rq);
                    return;
                } else {
                    return self.act(Action::Submit, hub, rq, context);
                }
            },
            Out::Hide => {
                self.kbd = None;
                return self.refresh_all(rq, context);
            },
            Out::Redraw => {
                rq.add(RenderData::new(self.id, kb_rect, UpdateMode::Gui));
                return;
            },
            Out::Globe | Out::Suggestion(_) | Out::Nothing => return,
        }
        e.error = None;
        self.refresh_body(rq);
    }

    fn name_key(&mut self, out: Out, kb_rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(Page::Name(f)) = self.stack.last_mut() else { return };
        match out {
            Out::Text(c) => f.text.insert(c, f.telex),
            Out::Backspace => f.text.backspace(),
            Out::Left => f.text.left(),
            Out::Right => f.text.right(),
            Out::Return => return self.act(Action::NameSave, hub, rq, context),
            Out::Globe => {
                f.telex = !f.telex;
                let on = f.telex;
                if let Some(kbd) = self.kbd.as_mut() {
                    kbd.set_telex(on);
                }
                rq.add(RenderData::new(self.id, kb_rect, UpdateMode::Gui));
                return;
            },
            Out::Hide => {
                self.kbd = None;
                return self.refresh_all(rq, context);
            },
            Out::Redraw => {
                rq.add(RenderData::new(self.id, kb_rect, UpdateMode::Gui));
                return;
            },
            Out::Suggestion(_) | Out::Nothing => return,
        }
        self.refresh_body(rq);
    }

    fn ai_key(&mut self, out: Out, kb_rect: Rectangle, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let Some(Page::AiProvider(f)) = self.stack.last_mut() else { return };
        match out {
            Out::Text(c) => f.field().insert(c, false),
            Out::Backspace => f.field().backspace(),
            Out::Left => f.field().left(),
            Out::Right => f.field().right(),
            Out::Return => {
                if f.focus + 1 < f.fields() {
                    let next = f.focus + 1;
                    return self.act(Action::AiFocus(next), hub, rq, context);
                }
                self.kbd = None;
                return self.refresh_all(rq, context);
            },
            Out::Hide => {
                self.kbd = None;
                return self.refresh_all(rq, context);
            },
            Out::Redraw => {
                rq.add(RenderData::new(self.id, kb_rect, UpdateMode::Gui));
                return;
            },
            Out::Globe | Out::Suggestion(_) | Out::Nothing => return,
        }
        self.refresh_body(rq);
    }

    fn turn(&mut self, forward: bool, count: usize, rq: &mut RenderQueue) {
        let next = if forward { self.sheet + 1 } else { self.sheet.wrapping_sub(1) };
        if next < count {
            self.sheet = next;
            self.refresh_body(rq);
        }
    }

    // ------------------------------------------------------------ Drawing

    fn confirm_place(&self) -> Place {
        Place::Center(rect![self.rect.min.x, self.body_rect().min.y, self.rect.max.x, self.body_rect().max.y])
    }
}

fn clock(h24: bool, now: &ui::chrono::DateTime<ui::chrono::Local>) -> String {
    now.format(if h24 { "%H:%M" } else { "%-I:%M %p" }).to_string()
}

fn minutes(secs: u32) -> String {
    if secs == 0 {
        "Never".to_string()
    } else if secs.is_multiple_of(60) {
        format!("{} minutes", secs / 60)
    } else {
        format!("{} s", secs)
    }
}

fn battery_state(b: &Battery) -> String {
    match b.status.as_str() {
        "Charging" => "Charging".to_string(),
        "Full" if b.usb => "Charged".to_string(),
        "Full" | "Not charging" => "Not charging".to_string(),
        "Discharging" => "On battery".to_string(),
        "" => "?".to_string(),
        other => other.to_string(),
    }
}

/// The sleep screens of Titos' `view::intermission` besides the logo and the cover: value,
/// title, what it shows.
const SMART_SLEEP_SCREENS: [(&str, &str, &str); 3] = [
    ("cover-banner:", "Book cover with progress", "The cover, with % read, time left and your streak"),
    ("highlight:", "Random highlight", "A passage you highlighted, from any book"),
    ("clock:", "Desk clock", "The day, calendar, today's goal and pinned notes"),
];

/// "logo:", "cover:" and the like, rather than a picture's path.
fn is_special_wallpaper(value: &str) -> bool {
    value == "logo:" || value == "cover:" || SMART_SLEEP_SCREENS.iter().any(|(v, _, _)| *v == value)
}

fn wallpaper_name(value: &str) -> String {
    if let Some((_, title, _)) = SMART_SLEEP_SCREENS.iter().find(|(v, _, _)| *v == value) {
        return title.to_string();
    }
    match value {
        "cover:" => "Book cover".to_string(),
        "logo:" => "Titos logo".to_string(),
        _ => "Your picture".to_string(),
    }
}

/// A picture's file name made readable ("a_clean-line_art" → "a clean line art"), for the line
/// under its row; `None` for the screens Titos draws itself.
fn picture_name(value: &str) -> Option<String> {
    if value.ends_with(':') {
        return None;
    }
    let stem = Path::new(value).file_stem()?.to_string_lossy().replace(['_', '-'], " ");
    let stem = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    (!stem.is_empty()).then_some(stem)
}

fn home_picture_name(value: &str) -> &'static str {
    match value {
        "titos:" => "Default",
        "none:" => "None",
        _ => "Your picture",
    }
}

/// The icon pack's name as shown: "Default", or its folder's.
fn icons_name(pack: &str) -> &str {
    if pack == ui::titos_file::DEFAULT_ICON_PACK { "Default" } else { pack }
}

/// The home screen's pictures' folder as the PC shows it: `wallpapers/home`.
fn home_pictures_folder() -> String {
    format!("{}/{}", Path::new(sys::WALLPAPERS).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
            sys::picture_subdir(true))
}

/// `1 picture`, `3 pictures`.
fn plural(n: usize, word: &str) -> String {
    format!("{} {}{}", n, word, if n == 1 { "" } else { "s" })
}

/// A layout's name: Titos' own, else the downloaded pack's, else its id.
fn layout_name(key: &str, installed: &extras::Registry) -> String {
    LAYOUTS.iter().find(|l| l.0 == key).map(|l| l.1.to_string())
        .or_else(|| installed.get(key).map(|p| p.name.clone()))
        .unwrap_or_else(|| capitalized(key))
}

/// `52,431`.
fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `updated today`, `updated 08/12/2026`.
fn date_label(secs: i64) -> String {
    let Some(when) = ui::chrono::TimeZone::timestamp_opt(&ui::chrono::Local, secs, 0).single() else { return String::new() };
    if when.date_naive() == ui::chrono::Local::now().date_naive() {
        format!("updated today at {}", when.format("%H:%M"))
    } else {
        format!("updated {}", when.format("%d/%m/%Y"))
    }
}

fn city(zone: &str) -> String {
    let name = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
    if zone == "Asia/Ho_Chi_Minh" { "Ho Chi Minh City".to_string() } else { name }
}

/// What the USB cable carries.
fn usb_mode(ssh: bool) -> &'static str {
    if ssh { "SSH over USB" } else { "File transfer (USB drive)" }
}

fn zone_label(zone: &str, offset: i32) -> String {
    format!("{} · {}", sys::offset_label(offset), city(zone))
}

fn installed_apps() -> Vec<usize> {
    (0..APPS.len()).filter(|&i| {
        let (_, _, program, data) = APPS[i];
        sys::fake() || Path::new(if program.is_empty() { data } else { program }).exists()
    }).collect()
}

/// `/mnt/us`'s size, used and free: one `df`, for the main page's card.
fn quick_usage() -> Option<sys::Usage> {
    if sys::fake() {
        let s = storage();
        return Some(sys::Usage { total: s.total, used: s.used, free: s.free });
    }
    sys::usage("/mnt/us")
}

fn storage() -> Storage {
    if sys::fake() {
        let gb = 1_000_000_000u64;
        return Storage { total: 6 * gb + 300_000_000, used: 1_400_000_000, free: 4_900_000_000, documents: 920_000_000,
                         apps: 210_000_000, system: Some(sys::Usage { total: 243_000_000, used: 107_000_000, free: 122_000_000 }) };
    }
    let u = sys::usage("/mnt/us").unwrap_or_default();
    Storage {
        total: u.total,
        used: u.used,
        free: u.free,
        documents: sys::du("/mnt/us/documents"),
        apps: sys::du("/mnt/us/jobman") + sys::du("/mnt/us/extensions"),
        system: sys::usage("/var/local"),
    }
}

fn app_sizes() -> Vec<(u64, u64)> {
    APPS.iter().map(|&(_, _, program, data)| {
        if sys::fake() {
            return (if program.is_empty() { 0 } else { 21_000_000 }, if data.is_empty() { 0 } else { 3_400_000 });
        }
        let p = if program.is_empty() { 0 } else { sys::du(program) };
        let d = if data.is_empty() { 0 } else { sys::du(data) };
        // An app whose data is inside its folder.
        (if data.starts_with(program) && !program.is_empty() { p.saturating_sub(d) } else { p }, d)
    }).collect()
}

fn cache_size() -> u64 {
    if sys::fake() {
        return 23_400_000;
    }
    CACHES.iter().map(|p| sys::du(p)).sum()
}

impl View for SettingsApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            // The Quick Panel wrote Titos' settings (Wi-Fi, the light): our copy
            // would undo that at its next save.
            Event::TitosSettings => {
                self.conf.reload();
                // What the main page says may have changed with it (Wi-Fi, auto brightness).
                if *self.page() == Page::Main {
                    self.load(hub);
                }
                self.refresh_all(rq, context);
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(point, _))
                if self.confirm.is_none() && self.kbd.as_ref().is_some_and(|k| k.key_at(point).is_some()) => {
                if let Some(i) = self.kbd.as_ref().and_then(|k| k.key_at(point)) {
                    self.kbd_key(i, true, hub, rq, context);
                }
                true
            },
            Event::Gesture(GestureEvent::Tap(point)) => {
                self.handle_tap(point, hub, rq, context);
                true
            },
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                let place = self.confirm_place();
                if let Some(c) = self.confirm.as_mut() {
                    let r = match status {
                        FingerStatus::Down => c.press(position, &mut context.fonts, place),
                        FingerStatus::Up => c.release(&mut context.fonts, place),
                        _ => None,
                    };
                    if let Some(r) = r {
                        let mode = if status == FingerStatus::Down { UpdateMode::Fast } else { UpdateMode::Gui };
                        rq.add(RenderData::new(self.id, r, mode));
                    }
                    return false;
                }
                if let Some(kbd) = self.kbd.as_mut() {
                    let id = self.id;
                    match status {
                        FingerStatus::Down if kbd.rect.includes(position) => {
                            if let Some(i) = kbd.key_at(position) {
                                kbd.press(Some(i));
                                if kbd.pressed().is_some() {
                                    let (rect, mode) = kbd.press_refresh(i);
                                    rq.add(RenderData::no_wait(id, rect, mode));
                                }
                            }
                            return true;
                        },
                        FingerStatus::Up => {
                            if let Some(i) = kbd.release() {
                                rq.add(RenderData::no_wait(id, kbd.key_rect(i), UpdateMode::Gui));
                            }
                        },
                        _ => (),
                    }
                }
                match status {
                    FingerStatus::Down if self.back_hit(&mut context.fonts, position) => {
                        self.back_pressed = true;
                        rq.add(RenderData::no_wait(self.id, self.back_rect(&mut context.fonts), UpdateMode::Fast));
                    },
                    FingerStatus::Up if self.back_pressed => {
                        self.back_pressed = false;
                        rq.add(RenderData::no_wait(self.id, self.back_rect(&mut context.fonts), UpdateMode::Gui));
                    },
                    _ => (),
                }
                false
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.rect.includes(start) => {
                // A question is up: answered first (the page changed under it, and its
                // answer then did nothing).
                if self.confirm.is_some() {
                    return true;
                }
                if self.kbd.as_ref().is_some_and(|k| k.rect.includes(start)) {
                    return true;
                }
                let count = self.layout(&mut context.fonts).0.len();
                match dir {
                    Dir::West | Dir::North => self.turn(true, count, rq),
                    Dir::East if start.x < self.rect.min.x + px(200.0) => self.back(hub, rq, context),
                    Dir::East | Dir::South => self.turn(false, count, rq),
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                if self.confirm.is_some() {
                    return true;
                }
                let count = self.layout(&mut context.fonts).0.len();
                match code {
                    ButtonCode::Forward => self.turn(true, count, rq),
                    ButtonCode::Backward => self.turn(false, count, rq),
                    _ => return false,
                }
                true
            },
            Event::Keyboard(KeyboardEvent::Append(c)) => {
                if let Some(kbd) = self.kbd.as_ref() {
                    let r = kbd.rect;
                    self.key(Out::Text(c), r, hub, rq, context);
                }
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { dir: LinearDir::Backward, .. }) => {
                if let Some(kbd) = self.kbd.as_ref() {
                    let r = kbd.rect;
                    self.key(Out::Backspace, r, hub, rq, context);
                }
                true
            },
            Event::Keyboard(KeyboardEvent::Submit) => {
                if let Some(kbd) = self.kbd.as_ref() {
                    let r = kbd.rect;
                    self.key(Out::Return, r, hub, rq, context);
                }
                true
            },
            Event::Back => {
                if self.confirm.take().is_some() {
                    self.refresh_body(rq);
                } else {
                    self.back(hub, rq, context);
                }
                true
            },
            Event::Reseed => {
                if self.finish_jobs(hub) {
                    if std::mem::take(&mut self.repaint) {
                        self.refresh_all(rq, context);
                    } else {
                        self.refresh_body(rq);
                    }
                }
                true
            },
            Event::Device(DeviceEvent::NetUp) | Event::Device(DeviceEvent::NetDown) => {
                match self.page() {
                    Page::Network | Page::Connections => self.probe(hub, &[Probe::Wifi]),
                    Page::NetworkInfo => self.probe(hub, &[Probe::Wifi, Probe::Connection]),
                    Page::Main => self.load(hub),
                    _ => (),
                }
                rq.add(RenderData::no_wait(self.id, self.status_rect(), UpdateMode::Gui));
                false
            },
            Event::ClockTick => {
                rq.add(RenderData::no_wait(self.id, self.status_rect(), UpdateMode::Gui));
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let status = self.status_rect();
        if status.overlaps(&rect) {
            draw_status_bar(fb, fonts, &status, &Status::now());
        }
        let header = self.header_rect();
        if header.overlaps(&rect) {
            self.header().draw(fb, fonts, &header);
        }
        let body = self.body_rect();
        if body.overlaps(&rect) {
            if let Some(clip) = body.intersection(&rect) {
                fb.draw_rectangle(&clip, WHITE);
            }
            let (sheets, paged) = self.layout(fonts);
            let sheet = self.sheet.min(sheets.len() - 1);
            for (r, row) in &sheets[sheet] {
                if r.overlaps(&rect) {
                    self.render_row(fb, fonts, *r, row);
                }
            }
            if paged {
                let pager = rect![body.min.x, body.max.y - px(PAGER_H), body.max.x, body.max.y];
                let text = format!("{} / {}", sheet + 1, sheets.len());
                draw_centered(fb, fonts, &sans(SUB_SIZE), &text, &pager, GRAY06);
                if sheet > 0 {
                    draw_icon(fb, "chevron-left", px(44.0), pt!(pager.center().x - px(130.0), pager.center().y), BLACK);
                }
                if sheet + 1 < sheets.len() {
                    draw_icon(fb, "chevron-right", px(44.0), pt!(pager.center().x + px(130.0), pager.center().y), BLACK);
                }
            }
            if let Some(c) = &self.confirm {
                c.render(fb, fonts, self.confirm_place());
            }
        }
        if let Some(kbd) = self.kbd.as_ref().filter(|k| k.rect.overlaps(&rect)) {
            kbd.render(fb, fonts, rect);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.rect = rect;
        if self.kbd.take().is_some() {
            self.show_keyboard();
        }
        self.refresh_all(rq, context);
    }

    fn is_background(&self) -> bool {
        true
    }

    fn might_rotate(&self) -> bool {
        false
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

impl ui::app::App for SettingsApp {
    fn name(&self) -> &str {
        "Settings"
    }

    fn on_quit(&mut self) {
        self.save();
    }

    // Saved as when quitting, and a question asked is dropped: it would come back on waking
    // over a state that may have changed meanwhile.
    fn on_sleep(&mut self) {
        self.save();
        self.confirm = None;
    }

    // Wi-Fi may have been turned off while asleep ("Wi-Fi off while asleep", the night): the
    // pages show what is now, not what was.
    fn on_wake(&mut self) {
        let Some(hub) = self.hub.clone() else { return };
        if matches!(self.page(), Page::Network | Page::NetworkInfo | Page::Connections) {
            self.probe(&hub, &[Probe::Wifi]);
        }
        // The battery as it is after the night, not as it was when the Kindle went to sleep.
        if matches!(self.page(), Page::Main | Page::Resting | Page::Battery) {
            self.probe(&hub, &[Probe::Battery]);
            if !matches!(self.page(), Page::Main) {
                self.data.sleeps = power::load_sleeps();
            }
        }
    }

    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        render_sleep(fb, fonts, &self.sleep_wallpaper());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_screen_names_stay_short() {
        let file = "/mnt/us/wallpapers/a_clean_black-and-white__line_art.png";
        assert_eq!(wallpaper_name(file), "Your picture");
        assert_eq!(picture_name(file).as_deref(), Some("a clean black and white line art"));
        assert_eq!(wallpaper_name("cover:"), "Book cover");
        assert_eq!(home_picture_name("none:"), "None");
        assert_eq!(home_picture_name("titos:"), "Default");
        assert_eq!(plural(1, "picture"), "1 picture");
        assert_eq!(plural(3, "icon"), "3 icons");
        assert_eq!(icons_name("default"), "Default");
        assert_eq!(home_picture_name(file), "Your picture");
        assert_eq!(picture_name("logo:"), None);
    }

    // The emulator's device is one for the whole process.
    static DEVICE: Mutex<()> = Mutex::new(());

    fn app() -> (SettingsApp, Hub, std::sync::mpsc::Receiver<Event>, std::sync::MutexGuard<'static, ()>) {
        let device = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        sys::set_fake(true);
        sys::set_fake_refuses(false);
        let dir = std::env::temp_dir().join(format!("settings-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conf = TitosConf::load(&dir.join("titos.toml"));
        let (hub, events) = std::sync::mpsc::channel();
        (SettingsApp::new(rect![0, 0, 1264, 1680], conf), hub, events, device)
    }

    fn notices(events: &std::sync::mpsc::Receiver<Event>) -> Vec<String> {
        events.try_iter().filter_map(|e| if let Event::Notify(m) = e { Some(m) } else { None }).collect()
    }

    /// Waits for the next job and takes it in.
    fn finish(app: &mut SettingsApp, hub: &Hub, events: &std::sync::mpsc::Receiver<Event>) -> bool {
        while !matches!(events.recv_timeout(Duration::from_secs(10)).unwrap(), Event::Reseed) {}
        app.finish_jobs(hub)
    }

    #[test]
    fn a_refused_change_leaves_what_was_shown() {
        let (mut app, hub, events, _device) = app();
        app.data.wifi = sys::wifi_status();
        app.data.sleep_secs = sys::screensaver_timeout();
        app.data.light = sys::light();
        let (wifi, sleep, light) = (app.data.wifi.clone(), app.data.sleep_secs, app.data.light);
        sys::set_fake_refuses(true);
        app.toggle_wifi(&hub);
        app.set_sleep(sleep + 60, &hub);
        app.toggle_auto_brightness(&hub);
        sys::set_fake_refuses(false);
        assert_eq!((app.data.wifi.clone(), app.data.sleep_secs, app.data.light), (wifi, sleep, light));
        assert_eq!(notices(&events).len(), 3);
    }

    #[test]
    fn opening_at_startup_is_switched_on_a_thread() {
        let (mut app, hub, events, _device) = app();
        app.stack.push(Page::Kindle);
        let row = |app: &SettingsApp| app.rows().into_iter().find_map(|r| match r.kind {
            Kind::Toggle { ref title, on, .. } if title == "Open at startup" => Some((on, r.action == Some(Action::ToggleAutostart))),
            _ => None,
        });
        // Not read yet: no switch to tap.
        assert_eq!(row(&app), None);
        app.apply_reading(Probe::Autostart, Reading::Autostart(false));
        assert_eq!(row(&app), Some((false, true)));
        app.toggle_autostart(&hub);
        // Changing: a second tap does nothing, a reading from before isn't taken.
        assert_eq!(row(&app), Some((false, false)));
        assert!(!app.apply_reading(Probe::Autostart, Reading::Autostart(true)));
        finish(&mut app, &hub, &events);
        assert!(sys::autostart());
        assert_eq!(row(&app), Some((true, true)));
        // Refused (no charger): it stays as it was, and that's said.
        finish(&mut app, &hub, &events);
        sys::set_fake_refuses(true);
        app.toggle_autostart(&hub);
        let mut said = Vec::new();
        while app.data.autostart_switching {
            match events.recv_timeout(Duration::from_secs(10)).unwrap() {
                Event::Reseed => { app.finish_jobs(&hub); },
                Event::Notify(m) => said.push(m),
                _ => (),
            }
        }
        sys::set_fake_refuses(false);
        said.extend(notices(&events));
        assert_eq!(row(&app), Some((true, true)));
        assert!(said.iter().any(|m| m.contains("charger")), "{:?}", said);
        sys::set_autostart(false).unwrap();
    }

    #[test]
    fn a_switching_wifi_keeps_what_was_tapped() {
        let (mut app, hub, events, _device) = app();
        app.data.wifi = sys::wifi_status();
        app.data.known.insert(Probe::Wifi);
        let before = app.data.wifi.clone();
        app.toggle_wifi(&hub);
        // wifid still says what it was: not taken while it switches.
        assert!(!app.apply_reading(Probe::Wifi, Reading::Wifi(before)));
        assert!(!app.data.wifi.enabled);
        // The watcher of that tap settles it.
        finish(&mut app, &hub, &events);
        assert!(app.data.wifi_switching.is_none() && !app.data.wifi.enabled);
        app.toggle_wifi(&hub);
        finish(&mut app, &hub, &events);
        assert!(app.data.wifi_switching.is_none() && app.data.wifi.enabled);
    }

    #[test]
    fn what_is_not_read_yet_cannot_be_changed() {
        let (mut app, _hub, _events, _device) = app();
        let offers = |app: &SettingsApp| app.rows().iter().any(|row| {
            let changes = |a: &Action| matches!(a, Action::SetSleep(_) | Action::SetUsbSsh(_));
            match &row.kind {
                Kind::Choice { actions, .. } => actions.iter().any(changes),
                _ => row.action.as_ref().is_some_and(changes),
            }
        });
        for (page, probe) in [(Page::AutoSleep, Probe::SleepTimeout), (Page::Connections, Probe::Usb)] {
            app.stack.push(page);
            assert!(!offers(&app));
            app.data.known.insert(probe);
            assert!(offers(&app));
        }
    }

    #[test]
    fn a_scan_waits_for_the_fresh_reading() {
        let (mut app, hub, events, _device) = app();
        // Known off from before, on by now.
        app.data.known.insert(Probe::Wifi);
        app.stack.push(Page::Network);
        app.load(&hub);
        assert!(!app.data.scanning);
        finish(&mut app, &hub, &events);
        assert!(app.data.scanning);
        finish(&mut app, &hub, &events);
        assert!(!app.data.networks.is_empty());
    }

    #[test]
    fn a_page_reads_the_device_on_threads() {
        let (mut app, hub, events, _device) = app();
        app.stack.push(Page::Connections);
        app.load(&hub);
        // Nothing read yet: the page says so rather than "Off".
        assert!(app.data.known.is_empty());
        for _ in 0..4 {
            finish(&mut app, &hub, &events);
        }
        assert!(app.data.wifi.enabled && app.data.ssh && app.data.known.contains(&Probe::Bt));
        // Read again, the same: nothing to draw.
        app.probe(&hub, &[Probe::Wifi]);
        assert!(!finish(&mut app, &hub, &events));
        // A reading from before a change is dropped, and read again.
        app.probe(&hub, &[Probe::SleepTimeout]);
        app.set_sleep(1234, &hub);
        app.data.sleep_secs = 0;
        finish(&mut app, &hub, &events);
        assert_eq!(app.data.sleep_secs, 0);
        finish(&mut app, &hub, &events);
        assert_eq!(app.data.sleep_secs, 1234);
    }
}
