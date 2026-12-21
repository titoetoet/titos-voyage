mod preset;
mod file;

use std::env;
use std::ops::Index;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use fxhash::FxHashSet;
use serde::{Serialize, Deserialize};
use anyhow::{Context as _, Error};
use crate::metadata::{SortMethod, TextAlign};
use crate::frontlight::LightLevels;
use crate::input::ButtonCode;
use crate::warmth_schedule::WarmthSchedule;
use crate::night_schedule::NightSchedule;

pub use self::preset::{LightPreset, guess_frontlight};
pub use self::file::TitosToml;

/// Titos' settings file, `titos.toml` in Titos' folder (`/var/local/titos`): the schema is
/// [`TitosToml`]; the path rule and the migration from Plato's `Settings.toml` are
/// `ui::titos_file`'s.
pub const SETTINGS_PATH: &str = ui::titos_file::FILE_NAME;
pub const DEFAULT_FONT_PATH: &str = "/mnt/us/fonts";
// Titos targets the Kindle first: `/mnt/us` is the user storage (`/mnt/onboard` on Kobo).
pub const INTERNAL_CARD_ROOT: &str = "/mnt/us";
pub const LOGO_SPECIAL_PATH: &str = "logo:";
pub const COVER_SPECIAL_PATH: &str = "cover:";
// Sleep screen only (`view::intermission`): the cover with % read, time left and streak,
// a random highlight of the library, a desk clock.
pub const COVER_BANNER_SPECIAL_PATH: &str = "cover-banner:";
pub const HIGHLIGHT_SPECIAL_PATH: &str = "highlight:";
pub const CLOCK_SPECIAL_PATH: &str = "clock:";
pub use document::config::{DEFAULT_FONT_SIZE, DEFAULT_MARGIN_WIDTH, DEFAULT_LINE_HEIGHT, DEFAULT_FONT_FAMILY,
                           DEFAULT_TEXT_ALIGN, HYPHEN_PENALTY, STRETCH_TOLERANCE};
// Titos: reading fonts shipped in `fonts/`, offered next to the ones in `font_path`.
pub const BUNDLED_FONT_FAMILIES: [&str; 3] = [DEFAULT_FONT_FAMILY, "Noto Serif", "Noto Sans"];
const BUNDLED_FONTS_DIR: &str = "fonts";

/// Where Titos' settings are: `$TITOS_SETTINGS` (a `Settings.toml` there means the
/// `titos.toml` next to it), or `titos.toml` in the current folder.
pub fn settings_path() -> PathBuf {
    ui::titos_file::path_or(Path::new(SETTINGS_PATH))
}

/// Titos' settings: an old `Settings.toml` next to the file is migrated first; no file, the
/// defaults.
pub fn load_settings() -> Result<Settings, Error> {
    let path = settings_path();
    if let Err(e) = ui::titos_file::migrate(&path) {
        eprintln!("{}.", e);
    }
    if path.exists() {
        crate::helpers::load_toml::<Settings, _>(&path).context("can't load settings")
    } else {
        Ok(Settings::default())
    }
}

/// Writes Titos' settings to [`settings_path`], atomically (`ui::titos_file::write_atomic`:
/// the old file or the new one, never half of one).
pub fn save_settings(settings: &Settings) -> Result<(), Error> {
    let path = settings_path();
    let text = toml::to_string(settings).context("can't convert the settings to TOML")?;
    ui::titos_file::write_atomic(&path, text.as_bytes())
        .with_context(|| format!("can't write {}", path.display()))
}

/// Where to look for the files of a font family.
pub fn font_search_path<'a>(family: &str, font_path: &'a str) -> &'a str {
    if BUNDLED_FONT_FAMILIES.contains(&family) {
        BUNDLED_FONTS_DIR
    } else {
        font_path
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RotationLock {
    Landscape,
    Portrait,
    Current,
}

pub use platform::input::ButtonScheme;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IntermKind {
    Suspend,
    PowerOff,
}

impl IntermKind {
    pub fn text(&self) -> &str {
        match self {
            IntermKind::Suspend => "Sleeping",
            IntermKind::PowerOff => "Powered off",
        }
    }
}

/// The sleep screens (`[rest]` `sleep-screen`, `power-off-screen`).
#[derive(Debug, Clone)]
pub struct Intermissions {
    pub suspend: PathBuf,
    pub power_off: PathBuf,
}

impl Index<IntermKind> for Intermissions {
    type Output = PathBuf;

    fn index(&self, key: IntermKind) -> &Self::Output {
        match key {
            IntermKind::Suspend => &self.suspend,
            IntermKind::PowerOff => &self.power_off,
        }
    }
}

/// Titos' settings, as the code uses them. Read from and written to `titos.toml` through
/// [`TitosToml`] (grouped as the Settings app is); the comments say where each one is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "TitosToml", into = "TitosToml")]
pub struct Settings {
    /// `home.library`: the index of the library shown.
    pub selected_library: usize,
    /// `light.on`.
    pub frontlight: bool,
    /// `connections.wifi`.
    pub wifi: bool,
    /// `appearance.dark-mode`: dark pages, in the reader only (`view::reader::follow_dark`).
    pub inverted: bool,
    /// `appearance.font`: the system font (read by `ui::widgets::ui_font`).
    pub ui_font: String,
    /// `appearance.icons`: the icon pack (read by `ui::widgets::icon_path`).
    pub icons: String,
    /// `reading.rotation-lock`.
    pub rotation_lock: Option<RotationLock>,
    /// `reading.button-scheme`.
    pub button_scheme: ButtonScheme,
    /// `reading.page-press`: the Voyage's PagePress force (`kindle::set_page_press`).
    pub page_press: Option<u8>,
    /// `home.time-format`, `home.date-format`.
    pub time_format: String,
    pub date_format: String,
    /// `reading.web-links-file`: a web link tapped in a book is added to this file.
    pub external_urls_queue: Option<PathBuf>,
    /// `[[home.libraries]]`.
    pub libraries: Vec<LibrarySettings>,
    /// `rest.sleep-screen`, `rest.power-off-screen`.
    pub intermissions: Intermissions,
    /// `[[light.presets]]`.
    pub frontlight_presets: Vec<LightPreset>,
    /// `[home]`.
    pub home: HomeSettings,
    /// `[reading]`.
    pub reader: ReaderSettings,
    /// `[home.import]`.
    pub import: ImportSettings,
    /// `rest.battery-warning`, `rest.battery-power-off`.
    pub battery: BatterySettings,
    /// `light.intensity`, `light.warmth`.
    pub frontlight_levels: LightLevels,
    /// `[light.warmth-schedule]`.
    pub warmth_schedule: WarmthSchedule,
    /// `[night]`.
    pub night: NightSchedule,
    /// `[update]`.
    pub update: crate::update::UpdateSettings,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LibraryMode {
    Database,
    Filesystem,
}

/// `[[home.libraries]]` `name`, `path`, `mode`, `sort`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct LibrarySettings {
    pub name: String,
    pub path: PathBuf,
    pub mode: LibraryMode,
    #[serde(rename = "sort")]
    pub sort_method: SortMethod,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        LibrarySettings {
            name: "Unnamed".to_string(),
            path: env::current_dir().ok()
                      .unwrap_or_else(|| PathBuf::from("/")),
            mode: LibraryMode::Database,
            sort_method: SortMethod::Opened,
        }
    }
}

/// `[home.import]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ImportSettings {
    /// `at-start`: look for new books when Titos starts.
    #[serde(rename = "at-start")]
    pub startup_trigger: bool,
    /// When a book changes, read its metadata again.
    pub sync_metadata: bool,
    /// The kinds of the books whose metadata is read.
    pub metadata_kinds: FxHashSet<String>,
    /// `kinds`: the kinds of the files imported.
    #[serde(rename = "kinds")]
    pub allowed_kinds: FxHashSet<String>,
}

/// The layout of the home screen (`[home] layout = "dashboard"`): "classic" (Titos' code), or
/// a layout described by a file, Titos' ("dashboard", "wibu") or a downloaded one
/// (`ui::home_layout`, docs/titos/LAYOUTS.md).
pub type HomeLayout = String;

#[derive(Debug, Clone)]
pub struct HomeSettings {
    /// How the home screen is laid out (`home.layout`).
    pub layout: HomeLayout,
    /// The picture behind the home screen (`home.picture`): "titos:" (Titos' drawings),
    /// "none:" (plain white) or the path of a picture of the user's.
    pub picture: String,
    /// The trash's size limit, in bytes (`home.trash-size-limit`): past it, the oldest
    /// books in it go for good.
    pub max_trash_size: u64,
    /// The Kindle's name (`home.name`), written by the Wibu banner in place of "Titos"
    /// (the logo stays); empty: "Titos".
    pub name: String,
}


/// A full refresh of the screen every so many page turns (`[reading.full-refresh]`
/// `every`, `every-dark`), per kind of document in `kinds`.
#[derive(Debug, Clone)]
pub struct RefreshRateSettings {
    pub global: RefreshRatePair,
    pub by_kind: HashMap<String, RefreshRatePair>,
}

/// Every `regular` page turns, every `inverted` in dark mode. Zero: never.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshRatePair {
    #[serde(rename = "every")]
    pub regular: u8,
    #[serde(rename = "every-dark")]
    pub inverted: u8,
}

/// `[reading]`.
#[derive(Debug, Clone)]
pub struct ReaderSettings {
    pub finished: FinishedAction,
    /// `reading.touch.bottom-right-gesture`.
    pub bottom_right_gesture: BottomRightGestureAction,
    /// `reading.touch.edge-width`, `corner-width`: the touch regions of two-finger taps,
    /// relative to half the screen's smaller side.
    pub strip_width: f32,
    pub corner_width: f32,
    /// `font-folder`.
    pub font_path: String,
    pub font_family: String,
    pub font_size: f32,
    pub min_font_size: f32,
    pub max_font_size: f32,
    pub text_align: TextAlign,
    pub margin_width: i32,
    pub min_margin_width: i32,
    pub max_margin_width: i32,
    pub line_height: f32,
    /// `ignore-book-css`.
    pub ignore_document_css: bool,
    /// `[reading.line-breaking]`.
    pub paragraph_breaker: ParagraphBreakerSettings,
    /// `[reading.full-refresh]`.
    pub refresh_rate: RefreshRateSettings,
    /// A thin line at the bottom of the page shows how far into the book it is (Aa →
    /// Layout → Progress), drawn with the page.
    pub progress_line: bool,
    /// What holding a page-turn button does (`[reading.button-hold]`).
    pub button_hold: ButtonHoldSettings,
    /// A finger sliding up or down the page's left edge sets the brightness, the right
    /// edge the warmth (the Light sheet's "Edge swipe").
    pub edge_light: bool,
    /// What a tap on the page does, by where it lands (`reading.touch.tap-zones`).
    pub tap_zones: TapZones,
}

/// The regions of the page a tap turns pages in, or shows the bars (`reading.touch.tap-zones`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TapZones {
    /// As on a Kindle: a band along the top (and the bottom) shows the bars, the left quarter
    /// goes back a page, the rest of the page forward: one hand holding the Kindle turns
    /// pages with a thumb anywhere.
    Kindle,
    /// Three columns, 1/5, 3/5 and 1/5 of the width: back, the bars, forward. Two taps on a
    /// word in the middle select its sentence.
    Columns,
}

/// Where a tap on the page lands, for `TapZones`.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TapZone {
    Previous,
    Next,
    Bars,
}

impl TapZones {
    /// The zone of a tap at (`x`, `y`) on a page `width` by `height`.
    pub fn zone(self, x: i32, y: i32, width: i32, height: i32) -> TapZone {
        match self {
            TapZones::Kindle => {
                if 8 * y < height || 10 * y >= 9 * height {
                    TapZone::Bars
                } else if 4 * x < width {
                    TapZone::Previous
                } else {
                    TapZone::Next
                }
            },
            TapZones::Columns => {
                if 5 * x < width {
                    TapZone::Previous
                } else if 5 * x >= 4 * width {
                    TapZone::Next
                } else {
                    TapZone::Bars
                }
            },
        }
    }
}

/// What a page-turn button does when it's held (`gesture::BUTTON_HOLD_DELAY`) rather than
/// pressed, per button as the reader holds the Kindle: `top` is the upper one, whichever
/// way the screen is turned (Titos swaps the buttons with the rotation) and whichever page
/// it turns (`button-scheme`). Settings → Reading → Buttons.
#[derive(Debug, Copy, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ButtonHoldSettings {
    pub top: ButtonHoldAction,
    pub bottom: ButtonHoldAction,
}

impl Default for ButtonHoldSettings {
    fn default() -> Self {
        ButtonHoldSettings { top: ButtonHoldAction::ToggleDark, bottom: ButtonHoldAction::ToggleBookmark }
    }
}

/// In portrait with the `natural` scheme, the upper button turns back (Settings →
/// Page-turn buttons → Standard: "Upper button: previous page").
const TOP_BUTTON_NATURAL: ButtonCode = ButtonCode::Backward;

impl ButtonHoldSettings {
    /// The action of holding `code` (the page it turns: `Forward` or `Backward`).
    /// `None` for the other buttons.
    pub fn action(&self, code: ButtonCode, scheme: ButtonScheme) -> Option<ButtonHoldAction> {
        let top = match scheme {
            ButtonScheme::Natural => TOP_BUTTON_NATURAL,
            ButtonScheme::Inverted => match TOP_BUTTON_NATURAL {
                ButtonCode::Forward => ButtonCode::Backward,
                _ => ButtonCode::Forward,
            },
        };
        match code {
            ButtonCode::Forward | ButtonCode::Backward if code == top => Some(self.top),
            ButtonCode::Forward | ButtonCode::Backward => Some(self.bottom),
            _ => None,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ButtonHoldAction {
    /// Nothing: a held button turns the page like a pressed one.
    None,
    ToggleDark,
    ToggleFrontlight,
    ToggleBookmark,
    /// A full refresh of the screen (clears e-ink ghosting).
    Refresh,
    /// Touches are ignored until it's held again (the buttons still work).
    TouchLock,
    /// The next chapter with the button that turns forward, the previous one with the other.
    Chapter,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ParagraphBreakerSettings {
    pub hyphen_penalty: i32,
    pub stretch_tolerance: f32,
}

#[derive(Debug, Clone)]
pub struct BatterySettings {
    pub warn: f32,
    pub power_off: f32,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinishedAction {
    Notify,
    Close,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BottomRightGestureAction {
    ToggleDithered,
    ToggleInverted,
}

impl Default for RefreshRateSettings {
    fn default() -> Self {
        RefreshRateSettings {
            // Dark pages ghost more than light ones, but a full refresh every other page
            // flashes the whole screen too often: every sixth.
            global: RefreshRatePair { regular: 8, inverted: 6 },
            by_kind: HashMap::new(),
        }
    }
}

impl Default for HomeSettings {
    fn default() -> Self {
        HomeSettings {
            layout: "classic".to_string(),
            picture: "titos:".to_string(),
            max_trash_size: 32 * (1 << 20),
            name: String::new(),
        }
    }
}

impl Default for ParagraphBreakerSettings {
    fn default() -> Self {
        ParagraphBreakerSettings {
            hyphen_penalty: HYPHEN_PENALTY,
            stretch_tolerance: STRETCH_TOLERANCE,
        }
    }
}

impl Default for ReaderSettings {
    fn default() -> Self {
        ReaderSettings {
            finished: FinishedAction::Notify,
            bottom_right_gesture: BottomRightGestureAction::ToggleDithered,
            strip_width: 0.6,
            corner_width: 0.4,
            font_path: DEFAULT_FONT_PATH.to_string(),
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            font_size: DEFAULT_FONT_SIZE,
            min_font_size: DEFAULT_FONT_SIZE / 2.0,
            max_font_size: 28.0,
            text_align: DEFAULT_TEXT_ALIGN,
            margin_width: DEFAULT_MARGIN_WIDTH,
            min_margin_width: DEFAULT_MARGIN_WIDTH.saturating_sub(8),
            max_margin_width: DEFAULT_MARGIN_WIDTH.saturating_add(2),
            line_height: DEFAULT_LINE_HEIGHT,
            ignore_document_css: false,
            paragraph_breaker: ParagraphBreakerSettings::default(),
            refresh_rate: RefreshRateSettings::default(),
            progress_line: false,
            button_hold: ButtonHoldSettings::default(),
            edge_light: true,
            tap_zones: TapZones::Kindle,
        }
    }
}

impl Default for ImportSettings {
    fn default() -> Self {
        ImportSettings {
            startup_trigger: true,
            sync_metadata: true,
            metadata_kinds: ["epub"].iter().map(|k| k.to_string()).collect(),
            // Titos only reads EPUB.
            allowed_kinds: ["epub"].iter().map(|k| k.to_string()).collect(),
        }
    }
}

impl Default for BatterySettings {
    fn default() -> Self {
        BatterySettings {
            warn: 10.0,
            power_off: 3.0,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            selected_library: 0,
            libraries: vec![
                LibrarySettings {
                    name: "Documents".to_string(),
                    path: PathBuf::from(INTERNAL_CARD_ROOT).join("documents"),
                    .. Default::default()
                },
            ],
            external_urls_queue: None,
            frontlight: true,
            wifi: false,
            inverted: false,
            ui_font: crate::font::UiFont::default().key().to_string(),
            icons: ::ui::titos_file::DEFAULT_ICON_PACK.to_string(),
            rotation_lock: None,
            button_scheme: ButtonScheme::Natural,
            page_press: None,
            time_format: "%-I:%M %p".to_string(),
            date_format: "%A, %B %-d, %Y".to_string(),
            intermissions: Intermissions {
                suspend: PathBuf::from(LOGO_SPECIAL_PATH),
                power_off: PathBuf::from(LOGO_SPECIAL_PATH),
            },
            home: HomeSettings::default(),
            reader: ReaderSettings::default(),
            import: ImportSettings::default(),
            battery: BatterySettings::default(),
            frontlight_levels: LightLevels::default(),
            frontlight_presets: Vec::new(),
            warmth_schedule: WarmthSchedule::default(),
            night: NightSchedule::default(),
            update: crate::update::UpdateSettings::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_zones() {
        // The Oasis' page and the Voyage's, both ways: the zones are fractions of the page.
        for (w, h) in [(1264, 1680), (1680, 1264), (1072, 1448), (1448, 1072)] {
            let k = TapZones::Kindle;
            // The left quarter back, the rest forward: the middle of the page too.
            assert_eq!(k.zone(100, h / 2, w, h), TapZone::Previous);
            assert_eq!(k.zone(w / 2, h / 2, w, h), TapZone::Next);
            assert_eq!(k.zone(w - 60, h / 2, w, h), TapZone::Next);
            // The top and bottom bands: the bars.
            assert_eq!(k.zone(w / 2, 100, w, h), TapZone::Bars);
            assert_eq!(k.zone(100, h - 80, w, h), TapZone::Bars);
            let c = TapZones::Columns;
            assert_eq!(c.zone(100, h / 2, w, h), TapZone::Previous);
            assert_eq!(c.zone(w / 2, h / 2, w, h), TapZone::Bars);
            assert_eq!(c.zone(w - 60, 100, w, h), TapZone::Next);
        }
        // Left out of the file: like a Kindle.
        assert_eq!(ReaderSettings::default().tap_zones, TapZones::Kindle);
    }

    #[test]
    fn button_hold_follows_the_scheme() {
        let holds = ButtonHoldSettings::default();
        assert_eq!(holds.action(TOP_BUTTON_NATURAL, ButtonScheme::Natural), Some(ButtonHoldAction::ToggleDark));
        let bottom = if TOP_BUTTON_NATURAL == ButtonCode::Forward { ButtonCode::Backward } else { ButtonCode::Forward };
        assert_eq!(holds.action(bottom, ButtonScheme::Natural), Some(ButtonHoldAction::ToggleBookmark));
        // Swapped buttons: the upper one turns the other way, and is still the upper one.
        assert_eq!(holds.action(bottom, ButtonScheme::Inverted), Some(ButtonHoldAction::ToggleDark));
        assert_eq!(holds.action(TOP_BUTTON_NATURAL, ButtonScheme::Inverted), Some(ButtonHoldAction::ToggleBookmark));
        assert_eq!(holds.action(ButtonCode::Power, ButtonScheme::Natural), None);
    }

    #[test]
    fn button_hold_reads_and_defaults() {
        let settings: Settings = toml::from_str("[reading.button-hold]\ntop = \"touch-lock\"\n").unwrap();
        assert_eq!(settings.reader.button_hold.top, ButtonHoldAction::TouchLock);
        assert_eq!(settings.reader.button_hold.bottom, ButtonHoldAction::ToggleBookmark);
        let settings: Settings = toml::from_str("").unwrap();
        assert_eq!(settings.reader.button_hold, ButtonHoldSettings::default());
    }
}
