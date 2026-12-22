//! `titos.toml` as it is written: Titos' own schema, grouped as the Settings app is
//! (`[appearance]`, `[reading]`, `[light]`, `[night]`, `[rest]`, `[home]`, `[connections]`,
//! `[update]`).
//! [`Settings`] is read and written through it (`#[serde(from, into)]`), so the rest of the
//! code keeps its paths (`context.settings.reader.font_size`). The keys Settings, the Quick
//! Panel and the shell scripts edit directly are listed in `ui::titos_file`'s doc; keep them
//! in step.

use std::collections::HashMap;
use std::path::PathBuf;
use serde::{Serialize, Deserialize};
use crate::metadata::TextAlign;
use crate::frontlight::LightLevels;
use crate::warmth_schedule::WarmthSchedule;
use crate::night_schedule::NightSchedule;
use super::{Settings, ButtonScheme, RotationLock, FinishedAction, ButtonHoldSettings,
            ParagraphBreakerSettings, RefreshRatePair, TapZones, RefreshRateSettings, ReaderSettings, HomeSettings, HomeLayout,
            LibraryStyle,
            LibrarySettings, ImportSettings, BatterySettings, Intermissions, LightPreset};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct TitosToml {
    pub appearance: Appearance,
    pub reading: Reading,
    pub light: Light,
    pub night: NightSchedule,
    pub rest: Rest,
    pub home: Home,
    pub connections: Connections,
    pub update: crate::update::UpdateSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Appearance {
    /// Dark pages in the reader (white on black); the rest of Titos and the apps stay light.
    pub dark_mode: bool,
    /// The system font (`graphics::font::UiFont`'s keys).
    pub font: String,
    /// "default" (Titos' icons) or an icon pack's folder name.
    pub icons: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Reading {
    /// Which page-turn button turns forward: "natural" or "inverted".
    pub button_scheme: ButtonScheme,
    /// None: the screen follows the device. "portrait", "landscape" or "current".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation_lock: Option<RotationLock>,
    /// At the end of a book: "close" it or "notify".
    pub finished: FinishedAction,
    pub progress_line: bool,
    pub edge_light: bool,
    /// The folder of the user's fonts.
    pub font_folder: String,
    pub font_family: String,
    pub font_size: f32,
    pub min_font_size: f32,
    pub max_font_size: f32,
    pub text_align: TextAlign,
    pub margin_width: i32,
    pub min_margin_width: i32,
    pub max_margin_width: i32,
    pub line_height: f32,
    /// Lay books out with Titos' style only.
    pub ignore_book_css: bool,
    /// Where a web link tapped in a book is written (none: the link isn't followed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_links_file: Option<PathBuf>,
    pub button_hold: ButtonHoldSettings,
    /// How hard the Voyage's PagePress sensors must be pressed: deviced's `fsrkeypadPressure`,
    /// 0 (light), 1 (medium, Amazon's default) or 2 (firm). None: left as deviced has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_press: Option<u8>,
    pub line_breaking: ParagraphBreakerSettings,
    pub full_refresh: FullRefresh,
    pub touch: Touch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct FullRefresh {
    pub every: u8,
    pub every_dark: u8,
    /// Per kind of document (`epub`, `html`).
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub kinds: HashMap<String, RefreshRatePair>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Touch {
    /// The edges' and the corners' size for two-finger taps, relative to half the screen's
    /// smaller side.
    pub edge_width: f32,
    pub corner_width: f32,
    /// Where taps turn pages: "kindle" (the left quarter back, the rest forward, the top and
    /// bottom bands the bars) or "columns" (1/5 back, 3/5 the bars, 1/5 forward).
    pub tap_zones: TapZones,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Light {
    pub on: bool,
    /// In percent.
    pub intensity: f32,
    pub warmth: f32,
    pub warmth_schedule: WarmthSchedule,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<Preset>,
}

/// A light preset of the frontlight window: the levels for a time of day (or a level of
/// the light sensor).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Preset {
    /// "HH:MM".
    pub time: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light_sensor: Option<u16>,
    pub intensity: f32,
    pub warmth: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Rest {
    /// "logo:", "cover:", "cover-banner:", "highlight:", "clock:" or an image's path.
    pub sleep_screen: PathBuf,
    pub power_off_screen: PathBuf,
    /// Battery levels, in percent: a warning below the first, powered off below the second.
    pub battery_warning: f32,
    pub battery_power_off: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Home {
    pub layout: HomeLayout,
    /// "titos:", "none:" or a picture's path.
    pub picture: String,
    /// strftime formats of the clock and the date.
    pub time_format: String,
    pub date_format: String,
    /// The index of the library shown, in `libraries`.
    pub library: usize,
    /// The Library screen: "covers" or "list" (its own switch writes it).
    pub library_style: LibraryStyle,
    /// Fetch the feeds every few hours without being asked (the Feed's menu has the switch).
    pub feeds_auto_refresh: bool,
    /// In bytes.
    pub trash_size_limit: u64,
    /// The Kindle's name, on the Wibu banner in place of "Titos"; empty: "Titos".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<LibrarySettings>,
    pub import: ImportSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Connections {
    pub wifi: bool,
}

/// "HH:MM" → minutes of the day; 0 when it isn't one.
fn minutes(time: &str) -> u16 {
    let (h, m) = time.trim().split_once(':').unwrap_or(("0", "0"));
    match (h.parse::<u16>(), m.parse::<u16>()) {
        (Ok(h), Ok(m)) if h < 24 && m < 60 => h * 60 + m,
        _ => 0,
    }
}

impl From<Settings> for TitosToml {
    fn from(s: Settings) -> TitosToml {
        let r = s.reader;
        TitosToml {
            appearance: Appearance { dark_mode: s.inverted, font: s.ui_font, icons: s.icons },
            reading: Reading {
                button_scheme: s.button_scheme,
                rotation_lock: s.rotation_lock,
                finished: r.finished,
                progress_line: r.progress_line,
                edge_light: r.edge_light,
                font_folder: r.font_path,
                font_family: r.font_family,
                font_size: r.font_size,
                min_font_size: r.min_font_size,
                max_font_size: r.max_font_size,
                text_align: r.text_align,
                margin_width: r.margin_width,
                min_margin_width: r.min_margin_width,
                max_margin_width: r.max_margin_width,
                line_height: r.line_height,
                ignore_book_css: r.ignore_document_css,
                web_links_file: s.external_urls_queue,
                button_hold: r.button_hold,
                page_press: s.page_press,
                line_breaking: r.paragraph_breaker,
                full_refresh: FullRefresh {
                    every: r.refresh_rate.global.regular,
                    every_dark: r.refresh_rate.global.inverted,
                    kinds: r.refresh_rate.by_kind,
                },
                touch: Touch {
                    edge_width: r.strip_width,
                    corner_width: r.corner_width,
                    tap_zones: r.tap_zones,
                },
            },
            light: Light {
                on: s.frontlight,
                intensity: s.frontlight_levels.intensity,
                warmth: s.frontlight_levels.warmth,
                warmth_schedule: s.warmth_schedule,
                presets: s.frontlight_presets.iter().map(|p| Preset {
                    time: p.name(),
                    light_sensor: p.lightsensor_level,
                    intensity: p.frontlight_levels.intensity,
                    warmth: p.frontlight_levels.warmth,
                }).collect(),
            },
            night: s.night,
            rest: Rest {
                sleep_screen: s.intermissions.suspend,
                power_off_screen: s.intermissions.power_off,
                battery_warning: s.battery.warn,
                battery_power_off: s.battery.power_off,
            },
            home: Home {
                layout: s.home.layout,
                picture: s.home.picture,
                time_format: s.time_format,
                date_format: s.date_format,
                library: s.selected_library,
                library_style: s.home.library_style,
                feeds_auto_refresh: s.home.feeds_auto_refresh,
                trash_size_limit: s.home.max_trash_size,
                name: s.home.name,
                libraries: s.libraries,
                import: s.import,
            },
            connections: Connections { wifi: s.wifi },
            update: s.update,
        }
    }
}

impl From<TitosToml> for Settings {
    fn from(t: TitosToml) -> Settings {
        let r = t.reading;
        Settings {
            selected_library: t.home.library,
            frontlight: t.light.on,
            wifi: t.connections.wifi,
            inverted: t.appearance.dark_mode,
            ui_font: t.appearance.font,
            icons: t.appearance.icons,
            rotation_lock: r.rotation_lock,
            button_scheme: r.button_scheme,
            page_press: r.page_press,
            time_format: t.home.time_format,
            date_format: t.home.date_format,
            external_urls_queue: r.web_links_file,
            libraries: t.home.libraries,
            intermissions: Intermissions { suspend: moved(t.rest.sleep_screen), power_off: moved(t.rest.power_off_screen) },
            frontlight_presets: t.light.presets.iter().map(|p| LightPreset {
                timestamp: minutes(&p.time),
                lightsensor_level: p.light_sensor,
                frontlight_levels: LightLevels { intensity: p.intensity, warmth: p.warmth },
            }).collect(),
            home: HomeSettings { layout: t.home.layout, picture: ui::titos_file::moved_picture(&t.home.picture), max_trash_size: t.home.trash_size_limit,
                                 name: t.home.name.trim().to_string(), library_style: t.home.library_style,
                                 feeds_auto_refresh: t.home.feeds_auto_refresh },
            reader: ReaderSettings {
                finished: r.finished,
                strip_width: r.touch.edge_width,
                corner_width: r.touch.corner_width,
                font_path: r.font_folder,
                font_family: r.font_family,
                font_size: r.font_size,
                min_font_size: r.min_font_size,
                max_font_size: r.max_font_size,
                text_align: r.text_align,
                margin_width: r.margin_width,
                min_margin_width: r.min_margin_width,
                max_margin_width: r.max_margin_width,
                line_height: r.line_height,
                ignore_document_css: r.ignore_book_css,
                paragraph_breaker: r.line_breaking,
                refresh_rate: RefreshRateSettings {
                    global: RefreshRatePair { regular: r.full_refresh.every, inverted: r.full_refresh.every_dark },
                    by_kind: r.full_refresh.kinds,
                },
                progress_line: r.progress_line,
                button_hold: r.button_hold,
                edge_light: r.edge_light,
                tap_zones: r.touch.tap_zones,
            },
            import: t.home.import,
            battery: BatterySettings { warn: t.rest.battery_warning, power_off: t.rest.battery_power_off },
            frontlight_levels: LightLevels { intensity: t.light.intensity, warmth: t.light.warmth },
            warmth_schedule: t.light.warmth_schedule,
            night: t.night,
            update: t.update,
        }
    }
}

// Every group's defaults are Titos' (`Settings::default`), so a missing key or group reads
// as it always did.
impl Default for TitosToml {
    fn default() -> Self {
        Settings::default().into()
    }
}

macro_rules! default_from_settings {
    ($($t:ident => $field:ident),*) => {
        $(impl Default for $t {
            fn default() -> Self {
                TitosToml::default().$field
            }
        })*
    };
}

default_from_settings!(Appearance => appearance, Reading => reading, Light => light, Rest => rest,
                       Home => home, Connections => connections);

impl Default for FullRefresh {
    fn default() -> Self {
        Reading::default().full_refresh
    }
}

impl Default for Touch {
    fn default() -> Self {
        Reading::default().touch
    }
}

/// A sleep screen chosen before the pictures moved to `wallpapers/sleep/`: found there.
fn moved(path: PathBuf) -> PathBuf {
    PathBuf::from(ui::titos_file::moved_picture(&path.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titos-settings-file-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The contrib sample as it was before `titos.toml` (`Settings-sample.toml`), with the
    /// settings-data keys it lacked: migrated, Titos reads every value it had.
    const OLD_SAMPLE: &str = r#"
selected-library = 0
keyboard-layout = "English"
frontlight = true
wifi = false
inverted = false
button-scheme = "natural"
time-format = "%H:%M"
date-format = "%A, %B %-d, %Y"

[[libraries]]
name = "Documents"
path = "/mnt/us/documents"
mode = "database"
sort-method = "opened"
first-column = "title-and-author"
second-column = "progress"
thumbnail-previews = true

[intermissions]
suspend = "logo:"
power-off = "logo:"

[home]
address-bar = false
navigation-bar = true
max-levels = 3
max-trash-size = 33_554_432

[reader]
finished = "close"
south-east-corner = "go-to-page"
bottom-right-gesture = "toggle-dithered"
south-strip = "toggle-bars"
west-strip = "previous-page"
east-strip = "next-page"
strip-width = 0.6
corner-width = 0.4
font-path = "/mnt/us/fonts"
font-family = "Libertinus Serif"
font-size = 11.0
min-font-size = 5.5
max-font-size = 16.5
text-align = "left"
margin-width = 8
min-margin-width = 0
max-margin-width = 10
line-height = 1.2
continuous-fit-to-width = true
ignore-document-css = false
dithered-kinds = ["cbz", "jpg", "png", "jpeg"]

[reader.paragraph-breaker]
hyphen-penalty = 50
stretch-tolerance = 1.26

[reader.refresh-rate]
regular = 8
inverted = 2

[reader.button-hold]
top = "toggle-dark"
bottom = "toggle-bookmark"

[import]
startup-trigger = true
sync-metadata = true
metadata-kinds = ["epub"]
allowed-kinds = ["epub"]

[battery]
warn = 10.0
power-off = 3.0

[frontlight-levels]
intensity = 62.5
warmth = 16.666666
"#;

    #[test]
    fn old_files_migrate_with_their_values() {
        let dir = fixture_dir();
        fs::write(dir.join("Settings.toml"), OLD_SAMPLE).unwrap();
        let path = dir.join("titos.toml");
        assert_eq!(ui::titos_file::migrate(&path), Ok(true));
        let s: Settings = crate::helpers::load_toml(&path).unwrap();
        assert_eq!(s.selected_library, 0);
        assert!(s.frontlight && !s.wifi && !s.inverted);
        assert_eq!(s.button_scheme, ButtonScheme::Natural);
        assert_eq!(s.time_format, "%H:%M");
        assert_eq!(s.date_format, "%A, %B %-d, %Y");
        assert_eq!(s.libraries.len(), 1);
        assert_eq!(s.libraries[0].name, "Documents");
        assert_eq!(s.libraries[0].path, PathBuf::from("/mnt/us/documents"));
        assert_eq!(s.libraries[0].mode, super::super::LibraryMode::Database);
        assert_eq!(s.intermissions.suspend, PathBuf::from("logo:"));
        assert_eq!(s.home.max_trash_size, 33_554_432);
        let r = &s.reader;
        assert!(matches!(r.finished, FinishedAction::Close));
        assert_eq!((r.strip_width, r.corner_width), (0.6, 0.4));
        assert_eq!(r.font_path, "/mnt/us/fonts");
        assert_eq!(r.font_family, "Libertinus Serif");
        assert_eq!((r.font_size, r.min_font_size, r.max_font_size), (11.0, 5.5, 16.5));
        assert_eq!((r.margin_width, r.min_margin_width, r.max_margin_width), (8, 0, 10));
        assert_eq!(r.line_height, 1.2);
        assert!(!r.ignore_document_css);
        assert_eq!(r.paragraph_breaker.hyphen_penalty, 50);
        assert_eq!(r.paragraph_breaker.stretch_tolerance, 1.26);
        assert_eq!((r.refresh_rate.global.regular, r.refresh_rate.global.inverted), (8, 2));
        assert_eq!(r.button_hold, ButtonHoldSettings::default());
        assert!(s.import.startup_trigger && s.import.sync_metadata);
        assert!(s.import.allowed_kinds.contains("epub") && s.import.metadata_kinds.contains("epub"));
        assert_eq!((s.battery.warn, s.battery.power_off), (10.0, 3.0));
        assert_eq!(s.frontlight_levels.intensity, 62.5);
        assert_eq!(s.frontlight_levels.warmth, 16.666666);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn written_and_read_back_the_same() {
        let mut s = Settings::default();
        s.rotation_lock = Some(RotationLock::Current);
        s.external_urls_queue = Some(PathBuf::from("/mnt/us/links.txt"));
        s.frontlight_presets.push(LightPreset { timestamp: 7 * 60 + 5, lightsensor_level: Some(3),
                                                frontlight_levels: LightLevels { intensity: 20.0, warmth: 4.0 } });
        s.reader.refresh_rate.by_kind.insert("epub".to_string(), RefreshRatePair { regular: 3, inverted: 2 });
        s.night.dark = true;
        s.warmth_schedule.enabled = true;
        let text = toml::to_string(&s).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let mut groups: Vec<&str> = table.keys().map(String::as_str).collect();
        groups.sort();
        assert_eq!(groups, ["appearance", "connections", "home", "light", "night", "reading", "rest", "update"]);
        assert_eq!(table["light"]["presets"][0]["time"].as_str(), Some("07:05"));
        assert_eq!(table["reading"]["full-refresh"]["kinds"]["epub"]["every-dark"].as_integer(), Some(2));
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(toml::to_string(&back).unwrap(), text);
        assert_eq!(back.frontlight_presets[0].timestamp, 7 * 60 + 5);
        assert_eq!(back.rotation_lock, Some(RotationLock::Current));
    }

    /// `contrib/titos-sample.toml` has every key Titos writes, no other, each with its default.
    #[test]
    fn the_sample_is_the_defaults() {
        let sample: toml::Table = toml::from_str(include_str!("../../contrib/titos-sample.toml")).unwrap();
        let defaults: toml::Table = toml::from_str(&toml::to_string(&Settings::default()).unwrap()).unwrap();
        assert_eq!(sample, defaults);
    }

    #[test]
    fn the_library_style_is_kept() {
        let mut s = Settings::default();
        assert_eq!(s.home.library_style, LibraryStyle::Covers);
        s.home.library_style = LibraryStyle::List;
        let text = toml::to_string(&s).unwrap();
        assert!(text.contains("library-style = \"list\""));
        let back: Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.home.library_style, LibraryStyle::List);
    }

    #[test]
    fn missing_keys_are_titos_defaults() {
        let s: Settings = toml::from_str("[reading]\nfont-size = 13.0\n").unwrap();
        let d = Settings::default();
        assert_eq!(s.reader.font_size, 13.0);
        assert_eq!(s.reader.line_height, d.reader.line_height);
        assert_eq!(s.reader.refresh_rate.global.inverted, d.reader.refresh_rate.global.inverted);
        assert_eq!(s.libraries.len(), d.libraries.len());
        assert_eq!(s.time_format, d.time_format);
        assert!(s.frontlight);
    }

    #[test]
    fn page_press_is_kept() {
        // Set by the Settings app: Titos must write it back when it saves.
        let s: Settings = toml::from_str("[reading]\npage-press = 0\n").unwrap();
        assert_eq!(s.page_press, Some(0));
        let text = toml::to_string(&s).unwrap();
        let again: Settings = toml::from_str(&text).unwrap();
        assert_eq!(again.page_press, Some(0));
        // Unset: left out, so deviced keeps its own.
        assert!(!toml::to_string(&Settings::default()).unwrap().contains("page-press"));
    }

    /// A file written before the reader's bent swipes went: its key is read past, and gone
    /// at the next save.
    #[test]
    fn a_removed_key_is_read_past() {
        let s: Settings = toml::from_str("[reading.touch]\nbottom-right-gesture = \"toggle-inverted\"\ncorner-width = 0.3\n").unwrap();
        assert_eq!(s.reader.corner_width, 0.3);
        assert!(!toml::to_string(&s).unwrap().contains("bottom-right-gesture"));
    }
}
