//! Titos' settings file, `titos.toml`: where it is, how it's written, and the one-time move
//! from Plato's `Settings.toml` schema.
//!
//! # Where
//!
//! On the Kindle `/var/local/titos/titos.toml` (Titos runs in `/var/local/titos` and reads
//! `titos.toml` there). `$TITOS_SETTINGS` overrides it, for Titos and every app. The rule: the
//! variable names the settings file; if that file is called `Settings.toml` (the old name, as
//! scripts and habits still say), the file used is `titos.toml` in the same folder, and that
//! `Settings.toml` is what gets migrated ([`resolve`]).
//!
//! # The schema
//!
//! Grouped as the Settings app is:
//!
//! - `[appearance]` `dark-mode`, `font` (the system font: `graphics::font::UiFont`'s keys),
//!   `icons` (`default` or an icon pack's folder name, [`ICON_PACKS_DIR`])
//! - `[reading]` `button-scheme`, `rotation-lock`, `finished`, `progress-line`, `edge-light`,
//!   `font-folder`, `font-family`, `font-size`, `min-font-size`, `max-font-size`,
//!   `text-align`, `margin-width`, `min-margin-width`, `max-margin-width`, `line-height`,
//!   `ignore-book-css`, `web-links-file`, `page-press` (the Voyage's PagePress force: 0, 1 or
//!   2); `[reading.button-hold]` `top`, `bottom`;
//!   `[reading.line-breaking]` `hyphen-penalty`, `stretch-tolerance`;
//!   `[reading.full-refresh]` `every`, `every-dark`, `[reading.full-refresh.kinds.<kind>]`;
//!   `[reading.touch]` `edge-width`, `corner-width`, `tap-zones`
//! - `[light]` `on`, `intensity`, `warmth`; `[light.warmth-schedule]`; `[[light.presets]]`
//!   `time`, `light-sensor`, `intensity`, `warmth`
//! - `[night]` `dark`, `wifi-off`, `start`, `morning`
//! - `[rest]` `sleep-screen`, `power-off-screen`, `battery-warning`, `battery-power-off`
//! - `[home]` `layout`, `picture`, `time-format`, `date-format`, `library`, `trash-size-limit`;
//!   `[[home.libraries]]` `name`, `path`, `mode`, `sort`; `[home.import]` `at-start`,
//!   `sync-metadata`, `metadata-kinds`, `kinds`
//! - `[connections]` `wifi`
//!
//! # Migration
//!
//! Once, before the file is first read ([`migrate`]): if `titos.toml` is missing and a
//! `Settings.toml` is next to it, the old file is read, its keys moved to their new places
//! ([`migrate_table`]), `titos.toml` written (atomically), and the old file renamed
//! `Settings.toml.old` (kept, never deleted). Every old key that does something keeps its
//! value; Plato's keys that do nothing on this device are dropped ([`DEAD_KEYS`]); keys this
//! code doesn't know at all stay where they were.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// The settings file's name.
pub const FILE_NAME: &str = "titos.toml";
/// Plato's, the old one: migrated next to itself.
pub const OLD_FILE_NAME: &str = "Settings.toml";
/// What the old file becomes once migrated.
pub const OLD_KEPT_NAME: &str = "Settings.toml.old";
/// On the Kindle.
pub const KINDLE_PATH: &str = "/var/local/titos/titos.toml";
/// The environment variable that overrides the path.
pub const ENV: &str = "TITOS_SETTINGS";

/// The pictures' folder on the Kindle (copied there over USB): `home/` holds those behind
/// the home screen, `sleep/` the sleep screens.
pub const PICTURES_DIR: &str = "/mnt/us/wallpapers";
/// Its subfolders, by purpose.
pub const PICTURE_SUBDIRS: [&str; 2] = ["home", "sleep"];

/// The icon packs' folder on the Kindle (copied there over USB): a pack is a folder of
/// `ui-<name>.svg` files named as Titos' (`assets/icons`); an icon a pack lacks is Titos'.
/// `$TITOS_ICON_PACKS` overrides it.
pub const ICON_PACKS_DIR: &str = "/mnt/us/icons";
/// `appearance.icons` for Titos' own icons.
pub const DEFAULT_ICON_PACK: &str = "default";

/// The icon packs' folder: [`ICON_PACKS_DIR`], or `$TITOS_ICON_PACKS`.
pub fn icon_packs_dir() -> PathBuf {
    std::env::var_os("TITOS_ICON_PACKS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(ICON_PACKS_DIR))
}

/// The icon packs found in `dir`, by name: its folders holding at least one `ui-*.svg`.
pub fn icon_packs_in(dir: &Path) -> Vec<String> {
    let mut packs: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|name| !name.starts_with('.') && name != DEFAULT_ICON_PACK)
        .filter(|name| fs::read_dir(dir.join(name)).into_iter().flatten().flatten().any(|f| {
            let n = f.file_name();
            let n = n.to_string_lossy();
            n.starts_with("ui-") && n.ends_with(".svg")
        }))
        .collect();
    packs.sort_by_key(|n| n.to_lowercase());
    packs
}

/// Where the home screen's pictures were for a day (2026-12-10), before `wallpapers/home`.
const OLD_HOME_PICTURES_DIR: &str = "/mnt/us/home-pictures";

/// A picture setting (`home.picture`, `rest.sleep-screen`…) as it is now: a picture chosen
/// when they all sat in `wallpapers/` itself (or in `home-pictures/`), and since moved to
/// one of its subfolders, is found there. Anything else is returned as it is.
pub fn moved_picture(value: &str) -> String {
    moved_picture_in(Path::new(PICTURES_DIR), &[Path::new(OLD_HOME_PICTURES_DIR)], value)
}

fn moved_picture_in(dir: &Path, old_dirs: &[&Path], value: &str) -> String {
    let path = Path::new(value);
    let parent = path.parent();
    if (parent == Some(dir) || parent.is_some_and(|p| old_dirs.contains(&p))) && !path.exists() {
        if let Some(name) = path.file_name() {
            if let Some(found) = PICTURE_SUBDIRS.iter().map(|sub| dir.join(sub).join(name)).find(|p| p.exists()) {
                return found.to_string_lossy().into_owned();
            }
        }
    }
    value.to_string()
}

/// A path given for the settings: a `Settings.toml` means the `titos.toml` beside it.
pub fn resolve(path: PathBuf) -> PathBuf {
    if path.file_name().is_some_and(|n| n == OLD_FILE_NAME) {
        path.with_file_name(FILE_NAME)
    } else {
        path
    }
}

/// `$TITOS_SETTINGS` (resolved), or `default`.
pub fn path_or(default: &Path) -> PathBuf {
    std::env::var_os(ENV).map(|p| resolve(PathBuf::from(p))).unwrap_or_else(|| default.to_path_buf())
}

/// Replaces `path` with `data` so that it's either the old file or the new one, never a
/// truncated one: a temporary file next to it, flushed to the disk, renamed over it, and
/// the directory flushed too so the rename survives a power cut. The new file keeps the
/// old one's mode, owner and group (the Amazon UI, running as `framework`, must still be
/// able to rewrite the files it owns, such as the time zone).
/// Copies the file at `path`, which couldn't be read or parsed, to `<name>.bad-<seconds>` next to
/// it, before it's written over: what it held can still be recovered by hand.
pub fn keep_aside(path: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = path.with_file_name(format!("{}.bad-{}", name, secs));
    fs::copy(path, &aside)?;
    Ok(aside)
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "no file name"))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);
    let result = (|| {
        let mut file = File::create(&tmp)?;
        if let Ok(meta) = fs::metadata(path) {
            use std::os::unix::fs::MetadataExt;
            file.set_permissions(meta.permissions()).ok();
            std::os::unix::fs::fchown(&file, Some(meta.uid()), Some(meta.gid())).ok();
        }
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        // Not every file system can open a directory to flush it: best effort.
        if let Ok(d) = File::open(dir) {
            d.sync_all().ok();
        }
        Ok(())
    })();
    if result.is_err() {
        fs::remove_file(&tmp).ok();
    }
    result
}

/// Moves the `Settings.toml` next to `path` to `path` (the new schema) if `path` doesn't
/// exist yet: `Ok(true)` when it did. A missing old file is `Ok(false)`. An old file that
/// can't be parsed is left as it is (an error: Titos then starts with its defaults and
/// writes `titos.toml`, the old file still there to fix by hand).
pub fn migrate(path: &Path) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    let old = path.with_file_name(OLD_FILE_NAME);
    let text = match fs::read_to_string(&old) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("Can't read {}: {}", old.display(), e)),
    };
    let table = toml::from_str::<Table>(&text).map_err(|e| format!("Can't parse {}: {}", old.display(), e))?;
    let new = toml::to_string(&migrate_table(&table)).map_err(|e| format!("Can't serialize the settings: {}", e))?;
    // Another process may have migrated it in the meantime: never overwrite.
    if path.exists() {
        return Ok(false);
    }
    write_atomic(path, new.as_bytes()).map_err(|e| format!("Can't write {}: {}", path.display(), e))?;
    match fs::rename(&old, old.with_file_name(OLD_KEPT_NAME)) {
        Ok(()) => (),
        // Renamed by another process migrating at the same time.
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => eprintln!("Can't rename {}: {}.", old.display(), e),
    }
    eprintln!("Settings: {} moved to {} (the old file is kept as {}).",
              old.display(), path.display(), OLD_KEPT_NAME);
    Ok(true)
}

/// Plato's keys that do nothing in Titos (dotted paths of the old file): never read, or
/// features this device doesn't have. Dropped by the migration. A library's own dead keys
/// are in [`DEAD_LIBRARY_KEYS`].
pub const DEAD_KEYS: &[&str] = &[
    // Plato's keyboard (Titos' is `ui::kbd`), sleep cover, Kobo sharing, its own timers
    // (powerd suspends the Kindle), Plato's dictionary, sketch and calculator apps.
    "keyboard-layout", "sleep-cover", "auto-share", "auto-suspend", "auto-power-off",
    "dictionary", "sketch", "calculator",
    // Plato's home: the address and navigation bars, gone with its home screen.
    "home.address-bar", "home.navigation-bar", "home.max-levels",
    // Tap actions nothing reads (the reader's taps are fixed), the bent swipe into the
    // bottom right corner (the reader answers no bent swipe), PDF/comic-only options.
    "reader.south-east-corner", "reader.south-strip", "reader.west-strip", "reader.east-strip",
    "reader.bottom-right-gesture",
    "reader.continuous-fit-to-width", "reader.dithered-kinds",
    // Kobo's USB share.
    "import.unshare-trigger",
];

/// A library's keys that do nothing: Plato's home columns, thumbnails and hooks.
pub const DEAD_LIBRARY_KEYS: &[&str] = &["first-column", "second-column", "thumbnail-previews", "hooks"];

/// Old path → new path (dotted). A table's entry (`reader` → `reading`) moves the keys of
/// that table no other entry names, unknown ones included.
const MOVES: &[(&str, &str)] = &[
    ("inverted", "appearance.dark-mode"),
    ("rotation-lock", "reading.rotation-lock"),
    ("button-scheme", "reading.button-scheme"),
    ("external-urls-queue", "reading.web-links-file"),
    ("reader", "reading"),
    ("reader.font-path", "reading.font-folder"),
    ("reader.ignore-document-css", "reading.ignore-book-css"),
    ("reader.paragraph-breaker", "reading.line-breaking"),
    ("reader.refresh-rate.regular", "reading.full-refresh.every"),
    ("reader.refresh-rate.inverted", "reading.full-refresh.every-dark"),
    ("reader.strip-width", "reading.touch.edge-width"),
    ("reader.corner-width", "reading.touch.corner-width"),
    ("frontlight", "light.on"),
    ("frontlight-levels", "light"),
    ("warmth-schedule", "light.warmth-schedule"),
    ("intermissions.suspend", "rest.sleep-screen"),
    ("intermissions.power-off", "rest.power-off-screen"),
    ("intermissions", "rest"),
    ("battery.warn", "rest.battery-warning"),
    ("battery.power-off", "rest.battery-power-off"),
    ("battery", "rest"),
    ("selected-library", "home.library"),
    ("time-format", "home.time-format"),
    ("date-format", "home.date-format"),
    ("home.max-trash-size", "home.trash-size-limit"),
    ("import", "home.import"),
    ("import.startup-trigger", "home.import.at-start"),
    ("import.allowed-kinds", "home.import.kinds"),
    ("wifi", "connections.wifi"),
];

/// The old file's table in the new schema (see the module's doc).
pub fn migrate_table(old: &Table) -> Table {
    let mut new = Table::new();
    for (key, value) in old {
        move_value(&mut new, key, value);
    }
    new
}

fn move_value(new: &mut Table, path: &str, value: &Value) {
    if DEAD_KEYS.contains(&path) {
        return;
    }
    match (path, value) {
        ("libraries", Value::Array(libraries)) => {
            let libraries = libraries.iter().map(|l| match l {
                Value::Table(t) => Value::Table(migrate_library(t)),
                other => other.clone(),
            }).collect();
            insert(new, "home.libraries", Value::Array(libraries));
        },
        ("frontlight-presets", Value::Array(presets)) => {
            let presets = presets.iter().map(|p| match p {
                Value::Table(t) => Value::Table(migrate_preset(t)),
                other => other.clone(),
            }).collect();
            insert(new, "light.presets", Value::Array(presets));
        },
        // Every other table of the refresh rates is a document kind's pair.
        (p, Value::Table(pair)) if p.starts_with("reader.refresh-rate.") => {
            let kind = &p["reader.refresh-rate.".len()..];
            for (k, v) in pair {
                let k = match k.as_str() {
                    "regular" => "every",
                    "inverted" => "every-dark",
                    k => k,
                };
                insert(new, &format!("reading.full-refresh.kinds.{}.{}", kind, k), v.clone());
            }
        },
        (_, Value::Table(table)) => {
            for (key, value) in table {
                move_value(new, &format!("{}.{}", path, key), value);
            }
        },
        _ => insert(new, &new_path(path), value.clone()),
    }
}

/// Where `path` (a leaf of the old file) goes: the longest entry of `MOVES` that is it or
/// one of its tables, unchanged when none is.
fn new_path(path: &str) -> String {
    let mut best: Option<(&str, &str)> = None;
    for &(old, new) in MOVES {
        let matches = path == old || path.strip_prefix(old).is_some_and(|r| r.starts_with('.'));
        if matches && best.is_none_or(|(b, _)| old.len() > b.len()) {
            best = Some((old, new));
        }
    }
    match best {
        Some((old, new)) => format!("{}{}", new, &path[old.len()..]),
        None => path.to_string(),
    }
}

fn migrate_library(old: &Table) -> Table {
    let mut new = Table::new();
    for (key, value) in old {
        if DEAD_LIBRARY_KEYS.contains(&key.as_str()) {
            continue;
        }
        let key = if key == "sort-method" { "sort" } else { key.as_str() };
        new.insert(key.to_string(), value.clone());
    }
    new
}

/// A light preset: `timestamp` (minutes of the day) → `time` ("HH:MM"), `lightsensorLevel`
/// → `light-sensor`, `frontlightLevels` → `intensity` and `warmth`.
fn migrate_preset(old: &Table) -> Table {
    let mut new = Table::new();
    for (key, value) in old {
        match (key.as_str(), value) {
            ("timestamp", Value::Integer(m)) => {
                new.insert("time".to_string(), Value::String(format!("{:02}:{:02}", m / 60, m % 60)));
            },
            ("lightsensorLevel", v) => { new.insert("light-sensor".to_string(), v.clone()); },
            ("frontlightLevels", Value::Table(levels)) => {
                for (k, v) in levels {
                    new.insert(k.clone(), v.clone());
                }
            },
            (k, v) => { new.insert(k.to_string(), v.clone()); },
        }
    }
    new
}

fn insert(table: &mut Table, path: &str, value: Value) {
    let keys: Vec<&str> = path.split('.').collect();
    let (last, parents) = keys.split_last().expect("a key");
    let mut t = table;
    for k in parents {
        let entry = t.entry(k.to_string()).or_insert_with(|| Value::Table(Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(Table::new());
        }
        t = entry.as_table_mut().expect("a table");
    }
    t.insert(last.to_string(), value);
}

#[cfg(test)]
mod tests {
    #[test]
    fn moved_pictures_are_found_in_their_subfolder() {
        let dir = std::env::temp_dir().join(format!("titos-moved-{}", std::process::id()));
        fs::create_dir_all(dir.join("sleep")).unwrap();
        fs::write(dir.join("sleep/sea.png"), b"x").unwrap();
        fs::write(dir.join("kept.png"), b"x").unwrap();
        let old = std::env::temp_dir().join("titos-moved-old");
        let s = |v: &str| moved_picture_in(&dir, &[old.as_path()], v);
        let from_old = old.join("sea.png").to_string_lossy().into_owned();
        assert_eq!(s(&from_old), dir.join("sleep/sea.png").to_string_lossy());
        let flat = dir.join("sea.png").to_string_lossy().into_owned();
        assert_eq!(s(&flat), dir.join("sleep/sea.png").to_string_lossy());
        let kept = dir.join("kept.png").to_string_lossy().into_owned();
        assert_eq!(s(&kept), kept);
        let gone = dir.join("gone.png").to_string_lossy().into_owned();
        assert_eq!(s(&gone), gone);
        assert_eq!(s("cover:"), "cover:");
        fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    /// Every key of the old files: `apps/settings/settings-data/Settings.toml`,
    /// `apps/home/contrib/Settings-sample.toml` (as it was), Titos' emulator settings and
    /// what Titos wrote since (warmth schedule, night, button holds, presets), with a few
    /// Plato leftovers and a key nobody knows.
    const OLD: &str = r#"
selected-library = 1
keyboard-layout = "English"
frontlight = true
wifi = true
inverted = true
rotation-lock = "current"
button-scheme = "inverted"
time-format = "%H:%M"
date-format = "%A, %B %-d, %Y"
external-urls-queue = "/mnt/us/urls.txt"
auto-suspend = 30.0
sleep-cover = true
future-key = "keep me"

[[libraries]]
name = "Example"
path = "/mnt/us/documents"
mode = "database"
sort-method = "opened"
first-column = "title-and-author"
second-column = "progress"
thumbnail-previews = true

[[libraries]]
name = "Feeds"
path = "/mnt/us/feeds"
mode = "filesystem"
sort-method = "added"

[[frontlight-presets]]
timestamp = 450
lightsensorLevel = 12
frontlightLevels = { intensity = 20.0, warmth = 5.0 }

[intermissions]
suspend = "cover:"
power-off = "/mnt/us/off.png"

[home]
layout = "dashboard"
address-bar = false
navigation-bar = true
max-levels = 3
max-trash-size = 33554432

[reader]
finished = "notify"
south-east-corner = "go-to-page"
bottom-right-gesture = "toggle-inverted"
south-strip = "toggle-bars"
west-strip = "previous-page"
east-strip = "next-page"
strip-width = 0.5
corner-width = 0.3
font-path = "/mnt/us/fonts"
font-family = "Noto Serif"
font-size = 12.5
min-font-size = 5.5
max-font-size = 16.5
text-align = "justify"
margin-width = 6
min-margin-width = 0
max-margin-width = 10
line-height = 1.3
continuous-fit-to-width = true
ignore-document-css = true
dithered-kinds = ["cbz", "jpg", "png", "jpeg"]
progress-line = true
edge-light = false

[reader.paragraph-breaker]
hyphen-penalty = 60
stretch-tolerance = 1.3

[reader.refresh-rate]
regular = 9
inverted = 2

[reader.refresh-rate.epub]
regular = 4
inverted = 3

[reader.button-hold]
top = "touch-lock"
bottom = "refresh"

[import]
startup-trigger = false
sync-metadata = false
metadata-kinds = ["epub"]
allowed-kinds = ["epub", "html"]
unshare-trigger = true

[battery]
warn = 12.0
power-off = 4.0

[frontlight-levels]
intensity = 62.5
warmth = 16.666666

[warmth-schedule]
enabled = true
start = "21:00"
end = "23:30"
morning = "06:30"
target = 40.0
applied = 6
paused = "2026-12-08T20:00:00"

[night]
dark = true
wifi-off = true
start = "22:30"
morning = "07:15"

[dictionary]
font-size = 11.0
"#;

    fn get<'a>(t: &'a Table, path: &str) -> Option<&'a Value> {
        let mut keys = path.split('.').peekable();
        let mut t = t;
        while let Some(k) = keys.next() {
            let v = t.get(k)?;
            if keys.peek().is_none() {
                return Some(v);
            }
            t = v.as_table()?;
        }
        None
    }

    #[test]
    fn every_old_key_lands_with_its_value() {
        let old: Table = toml::from_str(OLD).unwrap();
        let new = migrate_table(&old);
        let s = |p: &str| get(&new, p).and_then(Value::as_str).unwrap_or_else(|| panic!("{}", p)).to_string();
        let b = |p: &str| get(&new, p).and_then(Value::as_bool).unwrap_or_else(|| panic!("{}", p));
        let f = |p: &str| get(&new, p).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)))
            .unwrap_or_else(|| panic!("{}", p));
        assert!(b("appearance.dark-mode"));
        assert!(b("connections.wifi"));
        assert!(b("light.on"));
        assert_eq!(f("light.intensity"), 62.5);
        assert_eq!(f("light.warmth"), 16.666666);
        assert_eq!(s("reading.rotation-lock"), "current");
        assert_eq!(s("reading.button-scheme"), "inverted");
        assert_eq!(s("reading.web-links-file"), "/mnt/us/urls.txt");
        assert_eq!(s("reading.finished"), "notify");
        assert!(get(&new, "reading.touch.bottom-right-gesture").is_none() &&
                get(&new, "reading.bottom-right-gesture").is_none());
        assert_eq!(f("reading.touch.edge-width"), 0.5);
        assert_eq!(f("reading.touch.corner-width"), 0.3);
        assert_eq!(s("reading.font-folder"), "/mnt/us/fonts");
        assert_eq!(s("reading.font-family"), "Noto Serif");
        assert_eq!(f("reading.font-size"), 12.5);
        assert_eq!(f("reading.min-font-size"), 5.5);
        assert_eq!(f("reading.max-font-size"), 16.5);
        assert_eq!(s("reading.text-align"), "justify");
        assert_eq!(f("reading.margin-width"), 6.0);
        assert_eq!(f("reading.min-margin-width"), 0.0);
        assert_eq!(f("reading.max-margin-width"), 10.0);
        assert_eq!(f("reading.line-height"), 1.3);
        assert!(b("reading.ignore-book-css"));
        assert!(b("reading.progress-line"));
        assert!(!b("reading.edge-light"));
        assert_eq!(f("reading.line-breaking.hyphen-penalty"), 60.0);
        assert_eq!(f("reading.line-breaking.stretch-tolerance"), 1.3);
        assert_eq!(f("reading.full-refresh.every"), 9.0);
        assert_eq!(f("reading.full-refresh.every-dark"), 2.0);
        assert_eq!(f("reading.full-refresh.kinds.epub.every"), 4.0);
        assert_eq!(f("reading.full-refresh.kinds.epub.every-dark"), 3.0);
        assert_eq!(s("reading.button-hold.top"), "touch-lock");
        assert_eq!(s("reading.button-hold.bottom"), "refresh");
        assert_eq!(s("rest.sleep-screen"), "cover:");
        assert_eq!(s("rest.power-off-screen"), "/mnt/us/off.png");
        assert_eq!(f("rest.battery-warning"), 12.0);
        assert_eq!(f("rest.battery-power-off"), 4.0);
        assert_eq!(s("home.layout"), "dashboard");
        assert_eq!(s("home.time-format"), "%H:%M");
        assert_eq!(s("home.date-format"), "%A, %B %-d, %Y");
        assert_eq!(f("home.library"), 1.0);
        assert_eq!(f("home.trash-size-limit"), 33554432.0);
        assert!(!b("home.import.at-start"));
        assert!(!b("home.import.sync-metadata"));
        assert_eq!(get(&new, "home.import.metadata-kinds").and_then(Value::as_array).map(Vec::len), Some(1));
        assert_eq!(get(&new, "home.import.kinds").and_then(Value::as_array).map(Vec::len), Some(2));
        let libraries = get(&new, "home.libraries").and_then(Value::as_array).unwrap();
        assert_eq!(libraries.len(), 2);
        let mut lib: Vec<&str> = libraries[0].as_table().unwrap().keys().map(String::as_str).collect();
        lib.sort();
        assert_eq!(lib, ["mode", "name", "path", "sort"]);
        assert_eq!(libraries[1]["sort"].as_str(), Some("added"));
        assert_eq!(libraries[1]["path"].as_str(), Some("/mnt/us/feeds"));
        let presets = get(&new, "light.presets").and_then(Value::as_array).unwrap();
        assert_eq!(presets[0]["time"].as_str(), Some("07:30"));
        assert_eq!(presets[0]["light-sensor"].as_integer(), Some(12));
        assert_eq!(presets[0]["intensity"].as_float(), Some(20.0));
        assert_eq!(presets[0]["warmth"].as_float(), Some(5.0));
        assert!(b("light.warmth-schedule.enabled"));
        assert_eq!(s("light.warmth-schedule.start"), "21:00");
        assert_eq!(s("light.warmth-schedule.end"), "23:30");
        assert_eq!(s("light.warmth-schedule.morning"), "06:30");
        assert_eq!(f("light.warmth-schedule.target"), 40.0);
        assert_eq!(f("light.warmth-schedule.applied"), 6.0);
        assert_eq!(s("light.warmth-schedule.paused"), "2026-12-08T20:00:00");
        assert!(b("night.dark"));
        assert!(b("night.wifi-off"));
        assert_eq!(s("night.start"), "22:30");
        assert_eq!(s("night.morning"), "07:15");
        // Unknown: kept where it was.
        assert_eq!(s("future-key"), "keep me");
        // Dead: gone.
        let mut top: Vec<&str> = new.keys().map(String::as_str).collect();
        top.sort();
        assert_eq!(top, ["appearance", "connections", "future-key", "home", "light", "night", "reading", "rest"]);
        let reading = new["reading"].as_table().unwrap();
        for dead in ["south-east-corner", "south-strip", "west-strip", "east-strip", "continuous-fit-to-width",
                     "dithered-kinds", "paragraph-breaker", "refresh-rate", "font-path"] {
            assert!(!reading.contains_key(dead), "{}", dead);
        }
        assert!(!new["home"].as_table().unwrap().contains_key("max-levels"));
        assert!(!new["home"]["import"].as_table().unwrap().contains_key("unshare-trigger"));
    }

    #[test]
    fn paths() {
        assert_eq!(resolve(PathBuf::from("/a/Settings.toml")), PathBuf::from("/a/titos.toml"));
        assert_eq!(resolve(PathBuf::from("Settings.toml")), PathBuf::from("titos.toml"));
        assert_eq!(resolve(PathBuf::from("/a/mine.toml")), PathBuf::from("/a/mine.toml"));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titos-file-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn migrates_once_and_keeps_the_old_file() {
        let dir = scratch("migrate");
        let path = dir.join(FILE_NAME);
        fs::write(dir.join(OLD_FILE_NAME), OLD).unwrap();
        assert_eq!(migrate(&path), Ok(true));
        assert!(!dir.join(OLD_FILE_NAME).exists());
        assert_eq!(fs::read_to_string(dir.join(OLD_KEPT_NAME)).unwrap(), OLD);
        let new: Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(new, migrate_table(&toml::from_str(OLD).unwrap()));
        // Once: a Settings.toml back again isn't read.
        fs::write(dir.join(OLD_FILE_NAME), "wifi = false\n").unwrap();
        assert_eq!(migrate(&path), Ok(false));
        assert_eq!(get(&toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap(), "connections.wifi"),
                   Some(&Value::Boolean(true)));
        // No temporary file left.
        let mut names: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [OLD_FILE_NAME, OLD_KEPT_NAME, FILE_NAME]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nothing_to_migrate_or_a_broken_old_file() {
        let dir = scratch("nothing");
        let path = dir.join(FILE_NAME);
        assert_eq!(migrate(&path), Ok(false));
        assert!(!path.exists());
        fs::write(dir.join(OLD_FILE_NAME), "[libraries\n").unwrap();
        assert!(migrate(&path).is_err());
        assert!(!path.exists());
        assert!(dir.join(OLD_FILE_NAME).exists());
        fs::remove_dir_all(&dir).ok();
    }
}
