//! Titos' `titos.toml` (schema and path in `ui::titos_file`), edited as a TOML table: the
//! keys Settings knows are changed, everything else stays as it is. Settings runs while Titos is stopped (Titos saves its
//! settings when it quits and reads them when it starts again), so they don't race.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use toml::{Table, Value};
use ui::font::UiFont;

/// What a theme may set (`ui::extras::ThemeSettings`), in titos.toml. A theme's `reading-font`
/// and `dark-mode` are left alone: the book font and dark pages are the reader's.
const THEME_KEYS: &[&[&str]] = &[
    &["home", "layout"], &["appearance", "icons"], &["appearance", "font"],
    &["home", "picture"], &["rest", "sleep-screen"],
];

pub use ui::titos_file::write_atomic;

/// What a held page-turn button can do: Titos' `ButtonHoldAction`, and its label.
pub const BUTTON_HOLD_ACTIONS: &[(&str, &str)] = &[
    ("none", "Nothing (turn the page)"),
    ("toggle-dark", "Dark pages"),
    ("toggle-frontlight", "Frontlight on/off"),
    ("toggle-bookmark", "Add/remove bookmark"),
    ("refresh", "Full screen refresh"),
    ("touch-lock", "Lock the touch screen"),
    ("chapter", "Next/previous chapter"),
];

fn button_hold_key(top: bool) -> &'static str {
    if top { "top" } else { "bottom" }
}

fn sleep_screen_key(deep: bool) -> &'static str {
    if deep { "power-off-screen" } else { "sleep-screen" }
}

const WARMTH_SCHEDULE_TIMES: [(&str, &str); 3] = [("start", "20:00"), ("end", "23:00"), ("morning", "07:00")];

pub struct TitosConf {
    path: PathBuf,
    table: Table,
    dirty: bool,
    /// The changes not saved yet, in order (a key and its value, `None`: removed): played
    /// again over the file when another process changed it (`reload`).
    pending: Vec<(Vec<String>, Option<Value>)>,
    /// Why the file couldn't be read or parsed. Then it's never written: the table is
    /// empty (defaults), and saving it would wipe Titos' settings.
    load_error: Option<String>,
}

/// Where Titos' settings are: `$TITOS_SETTINGS`, or `default` (a `Settings.toml` in either
/// means the `titos.toml` next to it, `ui::titos_file::resolve`).
pub fn conf_path(default: &str) -> PathBuf {
    ui::titos_file::resolve(ui::titos_file::path_or(Path::new(default)))
}

impl TitosConf {
    /// Titos' folder: where its other files are (`ai.toml`, `adblock.toml`).
    pub fn dir(&self) -> PathBuf {
        self.path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf()
    }

    /// A missing file is fine (Titos fills in its defaults); a file that can't be read or
    /// parsed is kept as it is, and `save` refuses to replace it. An old `Settings.toml`
    /// next to a missing file is migrated first (`ui::titos_file::migrate`).
    pub fn load(path: &Path) -> TitosConf {
        if let Err(e) = ui::titos_file::migrate(path) {
            eprintln!("{}.", e);
        }
        let (table, load_error) = match fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Table>(&text) {
                Ok(table) => (table, None),
                Err(e) => (Table::new(), Some(format!("Can't parse {}: {}", path.display(), e))),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => (Table::new(), None),
            Err(e) => (Table::new(), Some(format!("Can't read {}: {}", path.display(), e))),
        };
        if let Some(e) = &load_error {
            eprintln!("{}. Titos' settings won't be saved.", e);
        }
        TitosConf { path: path.to_path_buf(), table, dirty: false, pending: Vec::new(), load_error }
    }

    /// Reads the file again: another process changed it (the Quick Panel, `Event::TitosSettings`).
    /// The changes not saved yet are made again over it, and still to save. (They used to be
    /// saved first, with the whole table as read before: what the other process had just
    /// written, the light or Wi-Fi, was lost.)
    pub fn reload(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        *self = TitosConf::load(&self.path);
        for (keys, value) in pending {
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            match value {
                Some(value) => self.set(&keys, value),
                None => self.remove(&keys),
            }
        }
    }

    /// Why Titos' settings couldn't be loaded (and so won't be saved).
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Writes the changes, if any. Never when the file failed to load: the user's file
    /// stays as it is.
    pub fn save(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(e) = &self.load_error {
            let msg = format!("{}: not saved.", e);
            eprintln!("{}", msg);
            return Err(msg);
        }
        let text = toml::to_string(&self.table).map_err(|e| format!("Can't serialize Titos' settings: {}.", e))?;
        write_atomic(&self.path, text.as_bytes())
            .map_err(|e| format!("Can't write {}: {}.", self.path.display(), e))
            .inspect_err(|e| eprintln!("{}", e))?;
        self.dirty = false;
        self.pending.clear();
        Ok(())
    }

    fn get(&self, keys: &[&str]) -> Option<&Value> {
        let mut table = &self.table;
        for (i, key) in keys.iter().enumerate() {
            let value = table.get(*key)?;
            if i + 1 == keys.len() {
                return Some(value);
            }
            table = value.as_table()?;
        }
        None
    }

    fn set(&mut self, keys: &[&str], value: Value) {
        let mut table = &mut self.table;
        for key in &keys[..keys.len() - 1] {
            let entry = table.entry(key.to_string()).or_insert_with(|| Value::Table(Table::new()));
            if !entry.is_table() {
                *entry = Value::Table(Table::new());
            }
            table = entry.as_table_mut().unwrap();
        }
        let last = keys[keys.len() - 1].to_string();
        if table.get(&last) != Some(&value) {
            table.insert(last, value.clone());
            self.dirty = true;
            self.pending.push((keys.iter().map(|k| k.to_string()).collect(), Some(value)));
        }
    }

    fn remove(&mut self, keys: &[&str]) {
        let mut table = &mut self.table;
        for key in &keys[..keys.len() - 1] {
            match table.get_mut(*key).and_then(Value::as_table_mut) {
                Some(t) => table = t,
                None => return,
            }
        }
        if table.remove(keys[keys.len() - 1]).is_some() {
            self.dirty = true;
            self.pending.push((keys.iter().map(|k| k.to_string()).collect(), None));
        }
    }

    fn bool(&self, keys: &[&str], default: bool) -> bool {
        self.get(keys).and_then(Value::as_bool).unwrap_or(default)
    }

    fn str(&self, keys: &[&str]) -> Option<&str> {
        self.get(keys).and_then(Value::as_str)
    }

    fn float(&self, keys: &[&str]) -> Option<f64> {
        self.get(keys).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
    }

    // ------------------------------------------------------------ The settings

    /// Dark pages in the reader (the screen inverted while a book is open; Titos' other
    /// screens and the apps stay black on white).
    pub fn inverted(&self) -> bool {
        self.bool(&["appearance", "dark-mode"], false)
    }

    pub fn set_inverted(&mut self, on: bool) {
        self.set(&["appearance", "dark-mode"], Value::Boolean(on));
    }

    /// The system font of Titos and every app (`appearance.font`).
    pub fn ui_font(&self) -> UiFont {
        self.str(&["appearance", "font"]).map(UiFont::from_key).unwrap_or_default()
    }

    pub fn set_ui_font(&mut self, font: UiFont) {
        self.set(&["appearance", "font"], Value::String(font.key().to_string()));
    }

    /// The icon pack (`appearance.icons`): "default" (Titos' icons) or a pack's folder name.
    pub fn icons(&self) -> String {
        self.str(&["appearance", "icons"]).filter(|s| !s.is_empty()).unwrap_or(ui::titos_file::DEFAULT_ICON_PACK).to_string()
    }

    pub fn set_icons(&mut self, pack: &str) {
        self.set(&["appearance", "icons"], Value::String(pack.to_string()));
    }

    /// Where the extras' catalog is (`[extras] catalog`; empty: no downloads).
    pub fn extras_catalog(&self) -> String {
        self.str(&["extras", "catalog"]).unwrap_or(ui::extras::DEFAULT_CATALOG).to_string()
    }

    // ------------------------------------------------------------ Themes

    /// The theme in use (`appearance.theme`, an extras' theme id), if any.
    pub fn theme(&self) -> Option<String> {
        self.str(&["appearance", "theme"]).filter(|s| !s.is_empty()).map(str::to_string)
    }

    /// The settings a theme sets, as they are now (to put back later): `"group.key"` → value,
    /// the unset ones left out.
    pub fn theme_values(&self) -> Table {
        THEME_KEYS.iter().filter_map(|keys| Some((keys.join("."), self.get(keys)?.clone()))).collect()
    }

    /// Puts back what [`TitosConf::theme_values`] kept, and says no theme is in use.
    pub fn restore_theme_values(&mut self, before: &Table) {
        for keys in THEME_KEYS {
            match before.get(&keys.join(".")) {
                Some(v) => self.set(keys, v.clone()),
                None => self.remove(keys),
            }
        }
        self.remove(&["appearance", "theme"]);
    }

    /// Sets what theme `id` sets, and that it's in use.
    pub fn apply_theme(&mut self, id: &str, s: &ui::extras::ThemeSettings) {
        let string = |v: &String| Value::String(v.clone());
        // Not the book font nor dark pages: those are the reader's, chosen while reading.
        let pairs: [(&[&str], Option<Value>); 5] = [
            (&["home", "layout"], s.layout.as_ref().map(string)),
            (&["appearance", "icons"], s.icons.as_ref().map(string)),
            (&["appearance", "font"], s.system_font.as_ref().map(|f| Value::String(UiFont::from_key(f).key().to_string()))),
            (&["home", "picture"], s.home_picture.as_ref().map(string)),
            (&["rest", "sleep-screen"], s.sleep_screen.as_ref().map(string)),
        ];
        for (keys, value) in pairs {
            if let Some(v) = value {
                self.set(keys, v);
            }
        }
        self.set(&["appearance", "theme"], Value::String(id.to_string()));
    }

    /// Whether something theme `s` sets was changed since (the theme's name then says so).
    pub fn differs_from_theme(&self, s: &ui::extras::ThemeSettings) -> bool {
        let differs = |keys: &[&str], want: Option<Value>| want.is_some_and(|w| self.get(keys) != Some(&w));
        let string = |v: &String| Value::String(v.clone());
        differs(&["home", "layout"], s.layout.as_ref().map(string))
            || differs(&["appearance", "icons"], s.icons.as_ref().map(string))
            || s.system_font.as_ref().is_some_and(|f| UiFont::from_key(f).key() != self.ui_font().key())
            || differs(&["home", "picture"], s.home_picture.as_ref().map(string))
            || differs(&["rest", "sleep-screen"], s.sleep_screen.as_ref().map(string))
    }

    /// The font books are read in (`reading.font-family`).
    pub fn reading_font(&self) -> Option<String> {
        self.str(&["reading", "font-family"]).filter(|s| !s.is_empty()).map(str::to_string)
    }

    /// The reader's fonts' folder, where downloaded fonts go.
    pub fn font_folder(&self) -> Option<String> {
        self.str(&["reading", "font-folder"]).filter(|s| !s.is_empty()).map(str::to_string)
    }

    /// `None`: follow the accelerometer. Otherwise "portrait", "landscape" or "current".
    pub fn rotation_lock(&self) -> Option<String> {
        self.str(&["reading", "rotation-lock"]).map(str::to_string)
    }

    pub fn set_rotation_lock(&mut self, lock: Option<&str>) {
        match lock {
            Some(l) => self.set(&["reading", "rotation-lock"], Value::String(l.to_string())),
            None => self.remove(&["reading", "rotation-lock"]),
        }
    }

    /// The page turn buttons swapped ("inverted") or not ("natural").
    pub fn buttons_inverted(&self) -> bool {
        self.str(&["reading", "button-scheme"]) == Some("inverted")
    }

    pub fn set_buttons_inverted(&mut self, on: bool) {
        self.set(&["reading", "button-scheme"], Value::String(if on { "inverted" } else { "natural" }.to_string()));
    }

    /// What holding the upper (`top`) or the lower page-turn button does in the reader:
    /// one of `BUTTON_HOLD_ACTIONS`' keys (`[reading.button-hold]`, Titos' defaults when
    /// unset).
    pub fn button_hold(&self, top: bool) -> &str {
        self.str(&["reading", "button-hold", button_hold_key(top)])
            .unwrap_or(if top { "toggle-dark" } else { "toggle-bookmark" })
    }

    pub fn set_button_hold(&mut self, top: bool, action: &str) {
        self.set(&["reading", "button-hold", button_hold_key(top)], Value::String(action.to_string()));
    }

    /// How hard the Voyage's PagePress sensors must be pressed (`reading.page-press`): 0
    /// (light), 1 (medium, Amazon's default) or 2 (firm). Titos sets it again at each start.
    pub fn page_press(&self) -> u8 {
        self.get(&["reading", "page-press"]).and_then(Value::as_integer).map_or(1, |l| l.clamp(0, 2) as u8)
    }

    pub fn set_page_press(&mut self, level: u8) {
        self.set(&["reading", "page-press"], Value::Integer(level.min(2) as i64));
    }

    pub fn set_wifi(&mut self, on: bool) {
        self.set(&["connections", "wifi"], Value::Boolean(on));
    }

    pub fn clock_24h(&self) -> bool {
        // Titos' default is 12-hour (`%-I:%M %p`).
        self.str(&["home", "time-format"]).is_some_and(|f| !f.contains("%p"))
    }

    pub fn set_clock_24h(&mut self, on: bool) {
        self.set(&["home", "time-format"], Value::String(if on { "%H:%M" } else { "%-I:%M %p" }.to_string()));
    }

    /// The screen shown while sleeping (`deep`: powered off): "logo:", "cover:" or the
    /// path of an image (Titos' `rest.sleep-screen` and `rest.power-off-screen`).
    pub fn wallpaper(&self, deep: bool) -> String {
        ui::titos_file::moved_picture(self.str(&["rest", sleep_screen_key(deep)]).unwrap_or("logo:"))
    }

    pub fn set_wallpaper(&mut self, deep: bool, value: &str) {
        self.set(&["rest", sleep_screen_key(deep)], Value::String(value.to_string()));
    }

    /// The picture behind Titos' home screen (`home.picture`): "titos:" (Titos' drawings),
    /// "none:" or the path of an image.
    pub fn home_picture(&self) -> String {
        ui::titos_file::moved_picture(self.str(&["home", "picture"]).unwrap_or("titos:"))
    }

    pub fn set_home_picture(&mut self, value: &str) {
        self.set(&["home", "picture"], Value::String(value.to_string()));
    }

    /// The Kindle's name (`home.name`), on the Wibu banner in place of "Titos"; empty: "Titos".
    pub fn home_name(&self) -> String {
        self.str(&["home", "name"]).unwrap_or("").trim().to_string()
    }

    pub fn set_home_name(&mut self, name: &str) {
        self.set(&["home", "name"], Value::String(name.trim().to_string()));
    }

    /// How Titos' home screen is laid out: "classic", "dashboard" or "wibu" (`home.layout`).
    pub fn home_layout(&self) -> String {
        self.str(&["home", "layout"]).unwrap_or("classic").to_string()
    }

    pub fn set_home_layout(&mut self, layout: &str) {
        self.set(&["home", "layout"], Value::String(layout.to_string()));
    }

    /// The levels Titos sets when it starts, in percent: kept in step with powerd's.
    pub fn set_light_levels(&mut self, intensity: f32, warmth: f32) {
        self.set(&["light", "on"], Value::Boolean(intensity > 0.0));
        let round = |v: f32| ((v as f64) * 1e4).round() / 1e4;
        self.set(&["light", "intensity"], Value::Float(round(intensity)));
        self.set(&["light", "warmth"], Value::Float(round(warmth)));
    }

    // The warmth schedule (Titos' `light.warmth-schedule`): warmer from `start` to `end`, back to
    // 0 at `morning`.

    pub fn warmth_schedule(&self) -> bool {
        self.bool(&["light", "warmth-schedule", "enabled"], false)
    }

    pub fn set_warmth_schedule(&mut self, on: bool) {
        self.set(&["light", "warmth-schedule", "enabled"], Value::Boolean(on));
        self.reset_warmth_schedule_state();
    }

    /// 0: start, 1: end, 2: morning, as "HH:MM".
    pub fn warmth_schedule_time(&self, which: u8) -> String {
        let (key, default) = WARMTH_SCHEDULE_TIMES[which.min(2) as usize];
        self.str(&["light", "warmth-schedule", key]).unwrap_or(default).to_string()
    }

    pub fn set_warmth_schedule_time(&mut self, which: u8, time: &str) {
        let (key, _) = WARMTH_SCHEDULE_TIMES[which.min(2) as usize];
        self.set(&["light", "warmth-schedule", key], Value::String(time.to_string()));
        self.reset_warmth_schedule_state();
    }

    /// The warmth at night, in percent.
    pub fn warmth_schedule_target(&self) -> f32 {
        self.float(&["light", "warmth-schedule", "target"]).unwrap_or(50.0) as f32
    }

    pub fn set_warmth_schedule_target(&mut self, percent: f32) {
        let round = |v: f32| ((v as f64) * 1e4).round() / 1e4;
        self.set(&["light", "warmth-schedule", "target"], Value::Float(round(percent)));
        self.reset_warmth_schedule_state();
    }

    /// The night (`[night]`): dark mode and/or Wi-Fi off from `start` to `morning`.
    pub fn night_dark(&self) -> bool {
        self.bool(&["night", "dark"], false)
    }

    pub fn set_night_dark(&mut self, on: bool) {
        self.set(&["night", "dark"], Value::Boolean(on));
    }

    pub fn night_wifi_off(&self) -> bool {
        self.bool(&["night", "wifi-off"], false)
    }

    pub fn set_night_wifi_off(&mut self, on: bool) {
        self.set(&["night", "wifi-off"], Value::Boolean(on));
    }

    /// 0: start (default 22:00), 1: morning (default 07:00), as "HH:MM".
    pub fn night_time(&self, which: u8) -> String {
        let (key, default) = if which == 0 { ("start", "22:00") } else { ("morning", "07:00") };
        self.str(&["night", key]).unwrap_or(default).to_string()
    }

    pub fn set_night_time(&mut self, which: u8, time: &str) {
        let key = if which == 0 { "start" } else { "morning" };
        self.set(&["night", key], Value::String(time.to_string()));
    }

    /// When a book is finished: close it (true) or only say so (false, the default).
    pub fn finished_closes(&self) -> bool {
        self.str(&["reading", "finished"]) == Some("close")
    }

    /// Taps on the page as on a Kindle (true, the default: the left quarter back, the rest
    /// forward, the top and bottom bands the bars) or in three columns (false).
    pub fn tap_zones_kindle(&self) -> bool {
        self.str(&["reading", "touch", "tap-zones"]) != Some("columns")
    }

    pub fn set_tap_zones_kindle(&mut self, on: bool) {
        self.set(&["reading", "touch", "tap-zones"], Value::String(if on { "kindle" } else { "columns" }.to_string()));
    }

    pub fn set_finished_closes(&mut self, on: bool) {
        self.set(&["reading", "finished"], Value::String(if on { "close" } else { "notify" }.to_string()));
    }

    /// A schedule changed here starts afresh: no pause, no level to compare with.
    fn reset_warmth_schedule_state(&mut self) {
        self.remove(&["light", "warmth-schedule", "applied"]);
        self.remove(&["light", "warmth-schedule", "paused"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_other_keys() {
        let dir = std::env::temp_dir().join(format!("settings-conf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("titos.toml");
        fs::write(&path, "[connections]\nwifi = true\n\n[home]\ntime-format = \"%-I:%M %p\"\n\n\
                          [reading]\nrotation-lock = \"current\"\nbutton-scheme = \"natural\"\nfont-size = 11.0\n\n\
                          [reading.full-refresh]\nevery = 8\nevery-dark = 2\n").unwrap();
        let mut conf = TitosConf::load(&path);
        assert!(!conf.clock_24h());
        assert_eq!(conf.rotation_lock().as_deref(), Some("current"));
        conf.set_clock_24h(true);
        conf.set_rotation_lock(None);
        conf.set_buttons_inverted(true);
        conf.set_wallpaper(false, "cover:");
        conf.set_wallpaper(true, "/mnt/us/wallpapers/sea.png");
        conf.set_light_levels(50.0, 25.0);
        assert_eq!(conf.home_layout(), "classic");
        conf.set_home_layout("dashboard");
        assert_eq!(conf.home_picture(), "titos:");
        conf.set_home_picture("none:");
        assert_eq!(conf.ui_font(), UiFont::NotoSans);
        assert_eq!(conf.icons(), "default");
        conf.set_ui_font(UiFont::Libertinus);
        conf.set_icons("line");
        assert_eq!(conf.button_hold(true), "toggle-dark");
        assert_eq!(conf.button_hold(false), "toggle-bookmark");
        conf.set_button_hold(false, "refresh");
        conf.save().unwrap();
        let conf = TitosConf::load(&path);
        assert!(conf.clock_24h());
        assert_eq!(conf.rotation_lock(), None);
        assert!(conf.buttons_inverted());
        assert_eq!(conf.wallpaper(false), "cover:");
        assert_eq!(conf.wallpaper(true), "/mnt/us/wallpapers/sea.png");
        assert_eq!(conf.home_picture(), "none:");
        assert_eq!(conf.ui_font(), UiFont::Libertinus);
        assert_eq!(conf.icons(), "line");
        assert_eq!(conf.home_layout(), "dashboard");
        assert_eq!(conf.button_hold(true), "toggle-dark");
        assert_eq!(conf.button_hold(false), "refresh");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("wifi = true"));
        assert!(text.contains("every-dark = 2"));
        fs::remove_dir_all(&dir).ok();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("settings-conf-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn malformed_file_is_never_overwritten() {
        let dir = scratch("malformed");
        let path = dir.join("titos.toml");
        let original = "[appearance]\ndark-mode = true\n[[home.libraries\nname = \"Books\"\n";
        fs::write(&path, original).unwrap();
        let mut conf = TitosConf::load(&path);
        assert!(conf.load_error().is_some());
        conf.set_clock_24h(true);
        conf.set_light_levels(50.0, 25.0);
        assert!(conf.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        // No temporary file left behind.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        let dir = scratch("unreadable");
        // A directory where the file should be: reading fails, but not with NotFound.
        let path = dir.join("titos.toml");
        fs::create_dir(&path).unwrap();
        let mut conf = TitosConf::load(&path);
        assert!(conf.load_error().is_some());
        conf.set_inverted(true);
        assert!(conf.save().is_err());
        assert!(path.is_dir());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reload_sees_what_another_process_wrote() {
        let dir = scratch("reload");
        let path = dir.join("titos.toml");
        fs::write(&path, "[appearance]\ndark-mode = false\n").unwrap();
        let mut conf = TitosConf::load(&path);
        // The Quick Panel of another app turns dark mode on.
        fs::write(&path, "[appearance]\ndark-mode = true\n").unwrap();
        conf.reload();
        assert!(conf.inverted());
        conf.set_clock_24h(true);
        conf.save().unwrap();
        assert!(TitosConf::load(&path).inverted());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_created() {
        let dir = scratch("missing");
        let path = dir.join("titos.toml");
        let mut conf = TitosConf::load(&path);
        assert!(conf.load_error().is_none());
        conf.set_inverted(true);
        conf.save().unwrap();
        assert!(TitosConf::load(&path).inverted());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unknown_keys_survive_a_save() {
        let dir = scratch("unknown");
        let path = dir.join("titos.toml");
        fs::write(&path, "future-key = \"keep me\"\n\n[home]\nlibrary = 1\n\n\
                          [[home.libraries]]\nname = \"On Board\"\npath = \"/mnt/us/documents\"\n\n\
                          [[home.libraries]]\nname = \"Feeds\"\npath = \"/mnt/us/feeds\"\n\n\
                          [light]\nintensity = 10.0\nwarmth = 5.0\n\n\
                          [reading]\nfont-size = 11.0\nfuture-reading-key = [1, 2, 3]\n").unwrap();
        let mut conf = TitosConf::load(&path);
        conf.set_button_hold(true, "refresh");
        conf.set_light_levels(40.0, 20.0);
        conf.save().unwrap();
        let table: Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(table["home"]["library"].as_integer(), Some(1));
        assert_eq!(table["future-key"].as_str(), Some("keep me"));
        let libraries = table["home"]["libraries"].as_array().unwrap();
        assert_eq!(libraries.len(), 2);
        assert_eq!(libraries[1]["path"].as_str(), Some("/mnt/us/feeds"));
        assert_eq!(table["reading"]["future-reading-key"].as_array().map(Vec::len), Some(3));
        assert_eq!(table["reading"]["font-size"].as_float(), Some(11.0));
        assert!(table["reading"]["button-hold"].is_table());
        assert_eq!(table["light"]["intensity"].as_float(), Some(40.0));
        assert_eq!(table["light"]["on"].as_bool(), Some(true));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn warmth_schedule_changes_clear_its_state() {
        let dir = scratch("warmth");
        let path = dir.join("titos.toml");
        fs::write(&path, "[light.warmth-schedule]\nenabled = true\nstart = \"21:00\"\napplied = 6\n\
                          paused = \"2026-12-08T20:00:00\"\n").unwrap();
        let mut conf = TitosConf::load(&path);
        assert!(conf.warmth_schedule());
        assert_eq!(conf.warmth_schedule_time(0), "21:00");
        assert_eq!(conf.warmth_schedule_time(2), "07:00");
        assert_eq!(conf.warmth_schedule_target(), 50.0);
        conf.set_warmth_schedule_time(1, "23:30");
        conf.save().unwrap();
        let table: Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let schedule = table["light"]["warmth-schedule"].as_table().unwrap();
        assert_eq!(schedule["end"].as_str(), Some("23:30"));
        assert!(!schedule.contains_key("applied") && !schedule.contains_key("paused"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_old_settings_file_is_migrated_on_load() {
        let dir = scratch("migrate");
        let path = dir.join("titos.toml");
        fs::write(dir.join("Settings.toml"), "inverted = true\ntime-format = \"%H:%M\"\nbutton-scheme = \"inverted\"\n\
                                              [intermissions]\nsuspend = \"cover:\"\npower-off = \"logo:\"\n\
                                              [reader]\nfinished = \"notify\"\n\
                                              [frontlight-levels]\nintensity = 30.0\nwarmth = 10.0\n").unwrap();
        let mut conf = TitosConf::load(&path);
        assert!(path.exists() && dir.join("Settings.toml.old").exists() && !dir.join("Settings.toml").exists());
        assert!(conf.inverted());
        assert!(conf.clock_24h());
        assert!(conf.buttons_inverted());
        assert_eq!(conf.wallpaper(false), "cover:");
        assert!(!conf.finished_closes());
        conf.set_inverted(false);
        conf.save().unwrap();
        let table: Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(table["light"]["intensity"].as_float(), Some(30.0));
        assert_eq!(table["appearance"]["dark-mode"].as_bool(), Some(false));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn conf_path_names_the_new_file() {
        assert_eq!(conf_path("/var/local/titos/Settings.toml"), PathBuf::from("/var/local/titos/titos.toml"));
        assert_eq!(conf_path("settings-data/titos.toml"), PathBuf::from("settings-data/titos.toml"));
    }

    #[test]
    fn atomic_write_replaces_and_cleans_up() {
        let dir = scratch("atomic");
        let path = dir.join("titos.toml");
        fs::write(&path, "old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        // A failed write (no such directory) leaves nothing behind.
        assert!(write_atomic(&dir.join("nope/titos.toml"), b"x").is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_theme_and_back() {
        let dir = std::env::temp_dir().join(format!("settings-theme-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("titos.toml");
        fs::write(&path, "[home]\nlayout = \"dashboard\"\n[appearance]\nicons = \"mine\"\n").unwrap();
        let mut conf = TitosConf::load(&path);
        let before = conf.theme_values();
        let s = ui::extras::ThemeSettings { layout: Some("wibu".into()), icons: Some("wibu".into()), reading_font: Some("Literata".into()),
                                            dark_mode: Some(true), ..Default::default() };
        conf.apply_theme("cozy", &s);
        assert_eq!(conf.home_layout(), "wibu");
        assert_eq!(conf.icons(), "wibu");
        // The reader's own: neither the book font nor dark pages come with a theme.
        assert!(!conf.inverted());
        assert_eq!(conf.str(&["reading", "font-family"]), None);
        assert!(!conf.differs_from_theme(&s));
        assert_eq!(conf.theme().as_deref(), Some("cozy"));
        conf.restore_theme_values(&before);
        assert_eq!(conf.home_layout(), "dashboard");
        assert_eq!(conf.icons(), "mine");
        assert!(!conf.inverted());
        assert_eq!(conf.str(&["reading", "font-family"]), None);
        assert_eq!(conf.theme(), None);
    }
}
