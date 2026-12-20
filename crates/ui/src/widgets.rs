//! Drawing kit shared by Titos' screens (home, reader chrome) and the apps built on
//! the ui crate (Notes, Calculator, Settings…): sizes at 300 DPI, text styles, text, icons,
//! lines, rounded boxes, and the chrome at the top of every screen: the status bar
//! ([`draw_status_bar`], [`Status::now`]) then the header ([`Header`]), and the bottom bar
//! ([`BottomNav`]) for those that want one.
//!
//! Icons are `icons/ui-<name>.svg`, relative to the working directory: Titos' set
//! (`assets/icons`), which `deploy/app-dist.sh` copies next to the apps; their emulators,
//! started anywhere, fall back to it in the source tree. An icon pack chosen in Settings
//! (`appearance.icons`, [`titos_file::ICON_PACKS_DIR`]) is looked in first ([`icon_path`]).

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use chrono::{DateTime, Local};
use crate::titos_file;
use fxhash::FxHashMap;
use crate::color::{Color, BLACK, WHITE, GRAY03, GRAY05, GRAY06, GRAY08, GRAY09, GRAY10, GRAY12, GRAY13};
use crate::device::CURRENT_DEVICE;
use crate::image::Image;
use crate::font::{font_from_style, Family, Font, Fonts, RenderPlan, Style, Variant};
use crate::framebuffer::{Framebuffer, Pixmap};
use crate::geom::{BorderSpec, CornerSpec, Point, Rectangle};
use crate::unit::scale_by_dpi;
pub use crate::overlay::{draw_button, draw_card, Dialog, DialogHit, DialogRects, Menu, MenuHit, MenuItem, Place, TextField};
pub use crate::list::{draw_check, draw_checkbox, draw_radio, draw_section, draw_switch, Control, Lead, ListRow, ListRowLayout, RowSize, Separator,
                      LIST_MARGIN, LIST_ROW_HEIGHT, LIST_ROW_SUB_HEIGHT, LIST_ROW_BIG_HEIGHT, LIST_ROW_SMALL_HEIGHT,
                      LIST_TITLE_STYLE, LIST_CHOICE_STYLE, LIST_SUBTITLE_STYLE, LIST_VALUE_STYLE, LIST_SECTION_STYLE};

// ------------------------------------------------------------------ Sizes and styles

/// Pixels at 300 DPI, scaled to the device.
#[inline]
pub fn px(v: f32) -> i32 {
    scale_by_dpi(v, CURRENT_DEVICE.dpi) as i32
}

/// A text style, its size in tenths of a point (fonts expect 1/64th of a point).
pub const fn style(family: Family, variant: Variant, tenth_points: u32) -> Style {
    Style { family, variant, size: tenth_points * 64 / 10 }
}

pub const fn sans(tenth_points: u32) -> Style {
    style(Family::SansSerif, Variant::REGULAR, tenth_points)
}

pub const fn bold(tenth_points: u32) -> Style {
    style(Family::SansSerif, Variant::BOLD, tenth_points)
}

pub fn font<'a>(fonts: &'a mut Fonts, style: &Style) -> &'a mut Font {
    font_from_style(fonts, style, CURRENT_DEVICE.dpi)
}

#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    pub ascender: i32,
    pub line_height: i32,
    pub x_height: i32,
    pub cap_height: i32,
    pub em: i32,
}

thread_local! {
    static METRICS: RefCell<FxHashMap<(u8, u8, u32), Metrics>> = RefCell::new(FxHashMap::default());
    // Failures are kept too: a missing icon is reported once, not on every redraw.
    static ICONS: RefCell<FxHashMap<(String, i32), Option<Pixmap>>> = RefCell::new(FxHashMap::default());
}

fn style_key(style: &Style) -> (u8, u8, u32) {
    let family = match style.family {
        Family::SansSerif => 0,
        Family::Serif => 1,
        Family::Monospace => 2,
        Family::Keyboard => 3,
        Family::Display => 4,
    };
    (family, style.variant.bits(), style.size)
}

/// Font metrics, cached: asking a font for another size (`set_size`) costs a reshaping.
pub fn metrics(fonts: &mut Fonts, style: &Style) -> Metrics {
    let key = style_key(style);
    if let Some(m) = METRICS.with(|c| c.borrow().get(&key).copied()) {
        return m;
    }
    let f = font(fonts, style);
    let m = Metrics {
        ascender: f.ascender(),
        line_height: f.line_height(),
        x_height: f.x_heights.0 as i32,
        cap_height: f.x_heights.1 as i32,
        em: f.em() as i32,
    };
    METRICS.with(|c| c.borrow_mut().insert(key, m));
    m
}

// ------------------------------------------------------------------ Text

pub fn text_width(fonts: &mut Fonts, style: &Style, text: &str) -> i32 {
    font(fonts, style).plan(text, None, None).width
}

/// The x of each character boundary of `text` (`chars + 1` values), shaped once.
pub fn char_offsets(fonts: &mut Fonts, style: &Style, text: &str) -> Vec<i32> {
    font(fonts, style).plan(text, None, None).char_offsets(text)
}

/// Renders `text` with its baseline at `baseline`, starting at `x`, cropped with an
/// ellipsis to `max_width`. Returns the drawn width.
pub fn draw_text(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str,
                 x: i32, baseline: i32, max_width: Option<i32>, color: Color) -> i32 {
    let font = font(fonts, style);
    let mut plan = font.plan(text, None, None);
    if let Some(mw) = max_width {
        font.crop_right(&mut plan, mw);
    }
    font.render(fb, color, &plan, pt!(x, baseline));
    plan.width
}

/// Renders `text` so that its right edge is at `x_right`. Returns the drawn width.
pub fn draw_text_right(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str,
                       x_right: i32, baseline: i32, color: Color) -> i32 {
    let font = font(fonts, style);
    let plan = font.plan(text, None, None);
    font.render(fb, color, &plan, pt!(x_right - plan.width, baseline));
    plan.width
}

/// Renders `text` horizontally centered on `cx`. Returns the drawn width.
pub fn draw_text_centered(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str,
                          cx: i32, baseline: i32, color: Color) -> i32 {
    let font = font(fonts, style);
    let plan = font.plan(text, None, None);
    font.render(fb, color, &plan, pt!(cx - plan.width / 2, baseline));
    plan.width
}

/// Baseline that vertically centers capital letters in `rect`.
pub fn centered_baseline(fonts: &mut Fonts, style: &Style, rect: &Rectangle) -> i32 {
    rect.min.y + (rect.height() as i32 + metrics(fonts, style).cap_height) / 2
}

/// Text vertically centered in `rect` (on its x-height), from `x`, cropped at the
/// rectangle's right edge. Returns the drawn width.
pub fn draw_label(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str,
                  rect: &Rectangle, x: i32, color: Color) -> i32 {
    let m = metrics(fonts, style);
    let baseline = rect.min.y + (rect.height() as i32 + m.x_height) / 2;
    draw_text(fb, fonts, style, text, x, baseline, Some(rect.max.x - x), color)
}

/// Text centered in `rect`, both ways.
pub fn draw_centered(fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, text: &str,
                     rect: &Rectangle, color: Color) {
    // Shaped once (it was measured, then shaped again to draw).
    let m = metrics(fonts, style);
    let baseline = rect.min.y + (rect.height() as i32 + m.x_height) / 2;
    let font = font(fonts, style);
    let mut plan = font.plan(text, None, None);
    font.crop_right(&mut plan, rect.width() as i32);
    font.render(fb, color, &plan, pt!(rect.center().x - plan.width / 2, baseline));
}

/// Greedy word wrapping of `text` into lines at most `max_width` wide.
pub fn wrap_words(fonts: &mut Fonts, style: &Style, text: &str, max_width: i32) -> Vec<String> {
    let font = font(fonts, style);
    let space = font.plan(" ", None, None).width;
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut width = 0;
    for word in text.split_whitespace() {
        let w = font.plan(word, None, None).width;
        if !line.is_empty() && width + space + w > max_width {
            lines.push(std::mem::take(&mut line));
            width = 0;
        }
        if !line.is_empty() {
            line.push(' ');
            width += space;
        }
        line.push_str(word);
        width += w;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Splits `text` in at most `max_lines` lines no wider than `width`.
pub fn wrap_text(font: &mut Font, text: &str, width: i32, max_lines: usize) -> Vec<RenderPlan> {
    let mut lines = Vec::new();
    let mut plan = font.plan(text, None, None);
    while lines.len() + 1 < max_lines && plan.width > width {
        let (index, usable_width) = font.cut_point(&plan, width);
        if index == 0 {
            break;
        }
        let mut rest = plan.split_off(index, usable_width);
        font.trim_left(&mut rest);
        lines.push(plan);
        plan = rest;
    }
    font.crop_right(&mut plan, width);
    lines.push(plan);
    lines
}

// ------------------------------------------------------------------ Shapes

pub fn hline(fb: &mut dyn Framebuffer, x0: i32, x1: i32, y: i32, thickness: i32, color: Color) {
    fb.draw_rectangle(&rect![x0, y, x1, y + thickness], color);
}

pub fn vline(fb: &mut dyn Framebuffer, x: i32, y0: i32, y1: i32, thickness: i32, color: Color) {
    fb.draw_rectangle(&rect![x, y0, x + thickness, y1], color);
}

pub fn rounded(fb: &mut dyn Framebuffer, rect: &Rectangle, radius: i32, fill: Color, border: Option<(i32, Color)>) {
    let corners = CornerSpec::Uniform(radius.min(rect.height() as i32 / 2));
    match border {
        Some((thickness, color)) => fb.draw_rounded_rectangle_with_border(rect, &corners,
                                        &BorderSpec { thickness: thickness as u16, color }, &fill),
        None => fb.draw_rounded_rectangle(rect, &corners, fill),
    }
}

pub fn disk(fb: &mut dyn Framebuffer, center: Point, radius: i32, fill: Color, border: Option<(i32, Color)>) {
    let rect = rect![center - pt!(radius), center + pt!(radius)];
    rounded(fb, &rect, radius, fill, border);
}

/// The outline of a rounded rectangle, over what's already drawn. Much faster than
/// `draw_rounded_rectangle_with_border`, which computes every pixel of the rectangle:
/// here the edges are plain rectangles, only the corners are antialiased.
pub fn outline(fb: &mut dyn Framebuffer, r: &Rectangle, radius: i32, thickness: i32, color: Color) {
    let (w, h) = (r.width() as i32, r.height() as i32);
    let radius = radius.min(w / 2).min(h / 2);
    let t = thickness;
    fb.draw_rectangle(&rect![r.min.x + radius, r.min.y, r.max.x - radius, r.min.y + t], color);
    fb.draw_rectangle(&rect![r.min.x + radius, r.max.y - t, r.max.x - radius, r.max.y], color);
    fb.draw_rectangle(&rect![r.min.x, r.min.y + radius, r.min.x + t, r.max.y - radius], color);
    fb.draw_rectangle(&rect![r.max.x - t, r.min.y + radius, r.max.x, r.max.y - radius], color);
    let (rf, tf) = (radius as f32, t as f32);
    let corners = [
        (r.min.x, r.min.y, r.min.x + radius, r.min.y + radius),
        (r.max.x - radius, r.min.y, r.max.x - radius, r.min.y + radius),
        (r.min.x, r.max.y - radius, r.min.x + radius, r.max.y - radius),
        (r.max.x - radius, r.max.y - radius, r.max.x - radius, r.max.y - radius),
    ];
    for (x0, y0, cx, cy) in corners {
        for y in y0.max(0)..y0 + radius {
            for x in x0.max(0)..x0 + radius {
                let (dx, dy) = (x as f32 + 0.5 - cx as f32, y as f32 + 0.5 - cy as f32);
                let d = (dx * dx + dy * dy).sqrt();
                let alpha = (rf - d + 0.5).clamp(0.0, 1.0) - (rf - tf - d + 0.5).clamp(0.0, 1.0);
                if alpha > 0.0 {
                    fb.set_blended_pixel(x as u32, y as u32, color, alpha);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ Icons

/// The icon pack chosen (`appearance.icons`), read once: its folder, `None` for Titos' own icons.
fn icon_pack() -> Option<&'static Path> {
    static PACK: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PACK.get_or_init(|| {
        let name = titos_setting(&["appearance", "icons"])?.as_str()?.to_string();
        if name.is_empty() || name == titos_file::DEFAULT_ICON_PACK || name.contains('/') {
            return None;
        }
        Some(titos_file::icon_packs_dir().join(name))
    }).as_deref()
}

/// The system font chosen in Settings (`appearance.font`).
pub fn ui_font() -> crate::font::UiFont {
    titos_setting(&["appearance", "font"]).and_then(|v| v.as_str().map(crate::font::UiFont::from_key)).unwrap_or_default()
}

/// The file of the icon `file` (`ui-wifi.svg`): the chosen icon pack's when it has it,
/// else Titos' (`icons/`; in the emulators, the source tree's when that's missing).
pub fn icon_path(file: &str) -> PathBuf {
    if let Some(path) = icon_pack().map(|dir| dir.join(file)).filter(|p| p.exists()) {
        return path;
    }
    let path = Path::new("icons").join(file);
    #[cfg(feature = "emulator")]
    let path = if path.exists() { path } else { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons").join(file) };
    path
}

/// Draws the icon `name` (`icons/ui-<name>.svg`), `size` pixels wide, centered on `center`.
/// Rasterized icons are cached per size.
pub fn draw_icon(fb: &mut dyn Framebuffer, name: &str, size: i32, center: Point, color: Color) {
    ICONS.with(|icons| {
        let mut icons = icons.borrow_mut();
        let pixmap = icons.entry((name.to_string(), size)).or_insert_with(|| {
            let path = icon_path(&format!("ui-{}.svg", name));
            let pixmap = Image::open(&path).and_then(|img| {
                let (w, h) = img.dims();
                img.pixmap(size as f32 / w.max(h), 1)
            });
            if pixmap.is_none() {
                eprintln!("Can't load icon {}.", path.display());
            }
            pixmap
        });
        if let Some(pixmap) = pixmap {
            let pt = center - pt!(pixmap.width as i32 / 2, pixmap.height as i32 / 2);
            fb.draw_blended_pixmap(pixmap, pt, color);
        }
    });
}

// ------------------------------------------------------------------ Status bar

/// Height of the status bar, at 300 DPI.
pub const STATUS_BAR_HEIGHT: f32 = 72.0;
pub const STATUS_STYLE: Style = sans(66);
pub const STATUS_BOLD_STYLE: Style = bold(66);
/// The percentage inside the battery.
const BATTERY_STYLE: Style = bold(46);

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Wifi {
    Disabled,
    Enabled,
    Online,
}

/// What the status bar shows.
pub struct Status<'a> {
    pub time: DateTime<Local>,
    pub time_format: Cow<'a, str>,
    /// In percent, `None` when unknown (an empty battery is drawn).
    pub capacity: Option<f32>,
    pub charging: bool,
    pub wifi: Wifi,
    /// The network's name. Not drawn any more: the Wi-Fi icon says connected or not.
    pub essid: &'a str,
}

// (battery, charger): the Oasis' MAX77796, else the Paperwhite 12's BD71827 (whose battery
// says Charging itself, and whose `bd71827_ac` is the USB cable). The first battery that exists.
const POWER_SUPPLIES: [(&str, &str); 2] = [
    ("/sys/class/power_supply/max77796-battery", "/sys/class/power_supply/max77796-charger"),
    ("/sys/class/power_supply/bd71827_bat", "/sys/class/power_supply/bd71827_ac"),
];
// The Voyage's MAX77696 ("wario" driver, as platform's battery/kindle.rs): the level, maybe with a
// "%" after it, and whether it charges, 0 or 1.
const WARIO_CAPACITY: &str = "/sys/devices/system/wario_battery/wario_battery0/battery_capacity";
const WARIO_CHARGING: &str = "/sys/devices/system/wario_charger/wario_charger0/charging";

fn power_supply() -> (&'static str, &'static str) {
    POWER_SUPPLIES.iter().copied().find(|(b, _)| Path::new(b).exists()).unwrap_or(POWER_SUPPLIES[0])
}

// A battery level, "85" or "85%": its first number, at most 100 (a full battery still charging
// says more).
fn parse_level(value: &str) -> Option<f32> {
    let digits: String = value.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<f32>().ok().map(|level| level.min(100.0))
}
const WIFI_DIR: &str = "/sys/class/net/wlan0";
/// The clock's format the user chose (Settings → Date & time → 24-hour clock): Titos'
/// `home.time-format` in its `titos.toml`, read again only when the file changes (its time
/// is checked at each call: a change made by Settings shows at once). 24 hours when unknown.
pub fn time_format() -> String {
    static CACHE: std::sync::Mutex<Option<(Option<std::time::SystemTime>, String)>> = std::sync::Mutex::new(None);
    let modified = std::fs::metadata(titos_settings_path()).and_then(|m| m.modified()).ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((m, format)) = cache.as_ref() {
        if *m == modified && modified.is_some() {
            return format.clone();
        }
    }
    let format = titos_setting(&["home", "time-format"])
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|f| !f.is_empty())
        // Titos' default (`settings/mod.rs`).
        .unwrap_or_else(|| "%-I:%M %p".to_string());
    *cache = Some((modified, format.clone()));
    format
}

/// Titos' `titos.toml` ([`titos_file`]): `$TITOS_SETTINGS`, `/var/local/titos/titos.toml`, or
/// in the emulators Titos' emulator settings (`apps/home/emulator-data`). An old
/// `Settings.toml` there is migrated first.
pub fn titos_settings_path() -> PathBuf {
    let path = std::env::var_os(titos_file::ENV).map(|p| titos_file::resolve(PathBuf::from(p)))
        .unwrap_or_else(|| {
            let kindle = Path::new(titos_file::KINDLE_PATH);
            let on_kindle = kindle.exists() || kindle.with_file_name(titos_file::OLD_FILE_NAME).exists();
            if cfg!(feature = "emulator") && !on_kindle {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/home/emulator-data").join(titos_file::FILE_NAME)
            } else {
                kindle.to_path_buf()
            }
        });
    if !path.exists() {
        if let Err(e) = titos_file::migrate(&path) {
            eprintln!("{}.", e);
        }
    }
    path
}

/// A value of Titos' `titos.toml` (`["light", "intensity"]`), read now.
pub fn titos_setting(key: &[&str]) -> Option<toml::Value> {
    let table = std::fs::read_to_string(titos_settings_path()).ok()
        .and_then(|s| toml::from_str::<toml::Table>(&s).ok())?;
    let (last, path) = key.split_last()?;
    let mut t = &table;
    for k in path {
        t = t.get(*k)?.as_table()?;
    }
    t.get(*last).cloned()
}

/// Changes a few values of Titos' `titos.toml`, the rest as it is (the apps run while
/// Titos is stopped: it reads them when it starts again). Refuses to touch a file that
/// can't be parsed. Written next to it, then renamed over it.
pub fn set_titos_settings(edits: &[(&[&str], toml::Value)]) -> Result<(), String> {
    let edits: Vec<(&[&str], Option<toml::Value>)> = edits.iter().map(|(k, v)| (*k, Some(v.clone()))).collect();
    edit_titos_settings(&edits)
}

/// Removes a value of Titos' `titos.toml` (Titos then takes its default), as
/// [`set_titos_settings`] changes one.
pub fn remove_titos_setting(key: &[&str]) -> Result<(), String> {
    edit_titos_settings(&[(key, None)])
}

// `None`: the key goes.
fn edit_titos_settings(edits: &[(&[&str], Option<toml::Value>)]) -> Result<(), String> {
    let path = titos_settings_path();
    let mut table = match std::fs::read_to_string(&path) {
        Ok(s) => toml::from_str::<toml::Table>(&s).map_err(|e| format!("Can't parse {}: {}", path.display(), e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(e) => return Err(format!("Can't read {}: {}", path.display(), e)),
    };
    for (key, value) in edits {
        let Some((last, parents)) = key.split_last() else { continue };
        let mut t = &mut table;
        for k in parents {
            let entry = t.entry(k.to_string()).or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if !entry.is_table() {
                *entry = toml::Value::Table(toml::Table::new());
            }
            t = entry.as_table_mut().expect("a table");
        }
        match value {
            Some(value) => { t.insert(last.to_string(), value.clone()); },
            None => { t.remove(*last); },
        }
    }
    let text = toml::to_string(&table).map_err(|e| format!("Can't write the settings: {}", e))?;
    titos_file::write_atomic(&path, text.as_bytes()).map_err(|e| format!("Can't save {}: {}", path.display(), e))
}

impl Status<'static> {
    /// What the apps' status bars show, read now: the time in the user's format
    /// ([`time_format`]), the battery (sysfs) and Wi-Fi: online when `wlan0` is up, on but
    /// not connected when the interface exists (wifid powers it with Wi-Fi), off otherwise.
    pub fn now() -> Status<'static> {
        let read = |path: &str| std::fs::read_to_string(path).ok().map(|s| s.trim().to_string());
        let (battery, charger) = power_supply();
        let capacity = read(&format!("{}/capacity", battery)).as_deref().and_then(parse_level)
            .or_else(|| read(WARIO_CAPACITY).as_deref().and_then(parse_level))
            // The PC has no Kindle battery: show the emulator a plausible one.
            .or(cfg!(feature = "emulator").then_some(80.0));
        let charging = [format!("{}/status", battery), format!("{}/status", charger)].iter()
            .any(|p| read(p).is_some_and(|s| s == "Charging"))
            || read(WARIO_CHARGING).is_some_and(|s| s == "1");
        let wifi = if read(&format!("{}/operstate", WIFI_DIR)).is_some_and(|s| s == "up") || cfg!(feature = "emulator") {
            Wifi::Online
        } else if Path::new(WIFI_DIR).exists() {
            Wifi::Enabled
        } else {
            Wifi::Disabled
        };
        Status { time: Local::now(), time_format: time_format().into(), capacity, charging, wifi, essid: "" }
    }
}

/// Whether an SSH client is connected: an established TCP connection on local port 22
/// (`/proc/net/tcp` and `tcp6`: local address `…:0016`, state `01`). Read at each draw.
/// With the USB cable out, a session over it (local address 192.168.15.x, `xx0FA8C0` in the
/// table) is dead even though it still reads ESTABLISHED: nothing told the Kindle it ended, and
/// it stays so until dropbear's keepalive gives up (usb-ssh.sh, -K), the icon with it.
pub fn ssh_connected() -> bool {
    let cable = usb_cable_in();
    ["/proc/net/tcp", "/proc/net/tcp6"].iter().any(|path| {
        std::fs::read_to_string(path).is_ok_and(|table| table.lines().skip(1).any(|line| {
            let mut cols = line.split_whitespace().skip(1);
            let local = cols.next().unwrap_or("");
            let state = cols.nth(1).unwrap_or("");
            local.ends_with(":0016") && state == "01" && (cable || !local.ends_with("0FA8C0:0016"))
        }))
    })
}

/// The USB cable is in, as usb-ssh.sh's `cable` reads it (any of the charger's `pluggedin`,
/// `present` or `online` at 1). Without the charger (the emulator): in.
fn usb_cable_in() -> bool {
    let dir = Path::new(power_supply().1);
    if !dir.exists() {
        return true;
    }
    ["pluggedin", "present", "online"].iter()
        .any(|f| std::fs::read_to_string(dir.join(f)).is_ok_and(|v| v.trim() == "1"))
}

/// `scripts/usb-ssh.sh <args>` prints 1: `status` (the USB cable carries SSH) or `wifi status`
/// (SSH open over Wi-Fi).
pub fn usb_ssh_says_on(args: &[&str]) -> bool {
    // Titos has it next to it; the apps ask Titos' copy (no link to it in their folder).
    let script = ["scripts/usb-ssh.sh", "/var/local/titos/scripts/usb-ssh.sh"].into_iter()
        .find(|p| Path::new(p).exists()).unwrap_or("scripts/usb-ssh.sh");
    std::process::Command::new(script).args(args).output().ok()
        .is_some_and(|out| out.status.success() && out.stdout.starts_with(b"1"))
}

/// Which SSH is on, for the status bar: over the USB cable, over Wi-Fi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SshModes {
    pub usb: bool,
    pub wifi: bool,
}

// The last answer and when: each status bar draw would otherwise run the script twice.
static SSH_MODES: std::sync::Mutex<Option<(std::time::Instant, SshModes)>> = std::sync::Mutex::new(None);
// Whether a thread is asking the script.
static SSH_MODES_ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SSH_MODES_TTL: std::time::Duration = std::time::Duration::from_secs(20);

/// What `scripts/usb-ssh.sh status` and `wifi status` say (volumd's `useUsbForNetwork`; the
/// choice file and the firewall rule), so that an icon goes away however its SSH was turned
/// off: Tools, Settings, the script over SSH, drive mode. The script is asked in the
/// background (the drawing doesn't wait for two processes, the first frame either): the last
/// answer is returned at once, none at first, and the next draw shows the change (the status
/// bar is redrawn at each clock tick). Right after `forget_ssh_modes` it is asked at once.
pub fn ssh_modes() -> SshModes {
    use std::sync::atomic::Ordering;
    let ask = || SshModes { usb: usb_ssh_says_on(&["status"]), wifi: usb_ssh_says_on(&["wifi", "status"]) };
    let ask_in_background = || if !SSH_MODES_ASKING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(move || {
            let modes = ask();
            *SSH_MODES.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), modes));
            SSH_MODES_ASKING.store(false, Ordering::Release);
        });
    };
    let cached = *SSH_MODES.lock().unwrap_or_else(|e| e.into_inner());
    match cached {
        // Just switched (`forget_ssh_modes`): the icon must follow at once.
        None if SSH_MODES_FORGOTTEN.swap(false, Ordering::AcqRel) => {
            let modes = ask();
            *SSH_MODES.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), modes));
            modes
        },
        // The first frame of an app doesn't wait for two runs of the script (~100 ms on the
        // Kindle): no SSH icon until the answer, drawn at the next status bar redraw.
        None => {
            ask_in_background();
            SshModes::default()
        },
        Some((at, modes)) => {
            if at.elapsed() >= SSH_MODES_TTL {
                ask_in_background();
            }
            modes
        },
    }
}

// Set by `forget_ssh_modes`: the next `ssh_modes` asks right away.
static SSH_MODES_FORGOTTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After Titos switches an SSH mode: the next draw asks the script again, and waits for it.
pub fn forget_ssh_modes() {
    *SSH_MODES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    SSH_MODES_FORGOTTEN.store(true, std::sync::atomic::Ordering::Release);
}

/// Audio playing in the background (Audiobooks), shown in the middle of every status bar
/// and driven from the Quick Panel ([`crate::quick_panel`]). The player writes it, in `/tmp`
/// so that a reboot forgets it: its pid, the app to open on a tap (`apps/<app>.sh`), an icon
/// and the text, one per line; then `key=value` lines that older readers skip:
/// `state=playing|paused`, `position=` and `duration=` (seconds, in the chapter),
/// `sleep=<minutes>:<seconds left>` or `sleep=chapter` (the sleep timer). Read at each draw;
/// ignored once the pid is gone (a crash leaves the file behind). `$TITOS_NOW_PLAYING`
/// overrides the path (emulator tests).
pub const NOW_PLAYING: &str = "/tmp/now_playing";

/// Where the now playing file is: `$TITOS_NOW_PLAYING`, or [`NOW_PLAYING`].
pub fn now_playing_path() -> PathBuf {
    std::env::var_os("TITOS_NOW_PLAYING").map_or_else(|| PathBuf::from(NOW_PLAYING), PathBuf::from)
}

/// The player's control channel: a FIFO next to the now playing file (`/tmp/now_playing.ctl`).
/// One command per line: `toggle`, `play`, `pause`, `back <secs>`, `forward <secs>`,
/// `sleep <minutes>|chapter|off`, `open <path>`.
pub fn now_playing_control_path() -> PathBuf {
    let mut path = now_playing_path().into_os_string();
    path.push(".ctl");
    path.into()
}

/// The sleep timer of what plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepTimer {
    /// Set for `minutes`, `left` seconds to go.
    Minutes { minutes: u32, left: u32 },
    EndOfChapter,
}

/// The sleep timer choices, in the order a tap on the Quick Panel's button goes through
/// them (after the last one: off).
pub const SLEEP_CHOICES: [Option<u32>; 4] = [Some(15), Some(30), Some(45), None];

#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub app: String,
    pub icon: String,
    pub text: String,
    /// Playing, or paused (still there to resume).
    pub playing: bool,
    /// Seconds into the chapter, and its length.
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub sleep: Option<SleepTimer>,
    /// The process that wrote it.
    pub pid: u32,
}

impl NowPlaying {
    pub fn new(app: &str, icon: &str, text: &str) -> NowPlaying {
        NowPlaying { app: app.to_string(), icon: icon.to_string(), text: text.to_string(), playing: true,
                     position: None, duration: None, sleep: None, pid: std::process::id() }
    }

    /// The file's content.
    pub fn serialize(&self) -> String {
        let mut s = format!("{}\n{}\n{}\n{}\nstate={}\n", self.pid, self.app, self.icon, self.text.replace('\n', " "),
                            if self.playing { "playing" } else { "paused" });
        if let Some(p) = self.position {
            s.push_str(&format!("position={:.0}\n", p));
        }
        if let Some(d) = self.duration {
            s.push_str(&format!("duration={:.0}\n", d));
        }
        match self.sleep {
            Some(SleepTimer::Minutes { minutes, left }) => s.push_str(&format!("sleep={}:{}\n", minutes, left)),
            Some(SleepTimer::EndOfChapter) => s.push_str("sleep=chapter\n"),
            None => (),
        }
        s
    }

    /// Reads a file's content (the four lines of the first version are enough).
    pub fn parse(content: &str) -> Option<NowPlaying> {
        let mut lines = content.lines();
        let pid = lines.next()?.trim().parse::<u32>().ok()?;
        let app = lines.next()?.trim().to_string();
        let icon = lines.next()?.trim().to_string();
        let text = lines.next()?.trim().to_string();
        let mut np = NowPlaying { app, icon, text, playing: true, position: None, duration: None, sleep: None, pid };
        for line in lines {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "state" => np.playing = value != "paused",
                "position" => np.position = value.parse().ok(),
                "duration" => np.duration = value.parse().ok(),
                "sleep" if value == "chapter" => np.sleep = Some(SleepTimer::EndOfChapter),
                "sleep" => {
                    np.sleep = value.split_once(':').and_then(|(m, l)| {
                        Some(SleepTimer::Minutes { minutes: m.parse().ok()?, left: l.parse().ok()? })
                    });
                },
                _ => (),
            }
        }
        Some(np)
    }

    /// The sleep timer command a tap on the Quick Panel's button sends: the next choice of
    /// [`SLEEP_CHOICES`] after the current one, then end of chapter, then off.
    pub fn next_sleep_command(&self) -> String {
        match self.sleep {
            None => format!("sleep {}", SLEEP_CHOICES[0].unwrap_or(15)),
            Some(SleepTimer::EndOfChapter) => "sleep off".to_string(),
            Some(SleepTimer::Minutes { minutes, .. }) => {
                let i = SLEEP_CHOICES.iter().position(|c| *c == Some(minutes)).map_or(0, |i| i + 1);
                match SLEEP_CHOICES.get(i).copied().flatten() {
                    Some(m) => format!("sleep {}", m),
                    None => "sleep chapter".to_string(),
                }
            },
        }
    }

    /// What the sleep timer button says: "Sleep", "12 min", "Chapter".
    pub fn sleep_label(&self) -> String {
        match self.sleep {
            None => "Sleep".to_string(),
            Some(SleepTimer::EndOfChapter) => "Chapter".to_string(),
            Some(SleepTimer::Minutes { left, .. }) => format!("{} min", left.div_ceil(60).max(1)),
        }
    }
}

/// What plays in the background, if its player is still there.
pub fn now_playing() -> Option<NowPlaying> {
    let content = std::fs::read_to_string(now_playing_path()).ok()?;
    let np = NowPlaying::parse(&content)?;
    Path::new("/proc").join(np.pid.to_string()).exists().then_some(np)
}

/// Writes (`Some`) or removes (`None`) what the status bars show as playing. Removing only
/// removes this process's own file.
pub fn publish_now_playing(now: Option<&NowPlaying>) {
    let path = now_playing_path();
    match now {
        Some(np) => {
            let mut tmp = path.clone().into_os_string();
            tmp.push(format!(".{}", std::process::id()));
            if std::fs::write(&tmp, np.serialize()).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
                std::fs::remove_file(&tmp).ok();
            }
        },
        None => {
            let ours = std::fs::read_to_string(&path).ok().and_then(|c| NowPlaying::parse(&c))
                .is_some_and(|np| np.pid == std::process::id());
            if ours {
                std::fs::remove_file(&path).ok();
            }
        },
    }
}

/// Sends a command to the player ([`now_playing_control_path`]); false when no player
/// listens. Never blocks.
pub fn now_playing_command(command: &str) -> bool {
    send_command(&now_playing_control_path(), command)
}

fn send_command(path: &Path, command: &str) -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // Non-blocking: fails at once (ENXIO) when nobody has the FIFO open for reading.
    let file = std::fs::OpenOptions::new().write(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
        .open(path);
    match file {
        Ok(mut f) => f.write_all(format!("{}\n", command.trim()).as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// The player's side of [`now_playing_command`]: creates the FIFO and calls `on_command`
/// with each line, from a thread that sleeps in `read` until one comes (no polling).
pub fn listen_now_playing_commands<F: Fn(String) + Send + 'static>(on_command: F) -> std::io::Result<()> {
    listen_commands(&now_playing_control_path(), on_command)
}

fn listen_commands<F: Fn(String) + Send + 'static>(path: &Path, on_command: F) -> std::io::Result<()> {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::FileTypeExt;
    let is_fifo = std::fs::metadata(path).is_ok_and(|m| m.file_type().is_fifo());
    if !is_fifo {
        std::fs::remove_file(path).ok();
        nix::unistd::mkfifo(path, nix::sys::stat::Mode::from_bits_truncate(0o622)).map_err(std::io::Error::from)?;
    }
    // Read and write: the FIFO always has a reader (writers don't fail between two
    // commands) and a writer (no end of file to reopen it after).
    let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    std::thread::Builder::new().name("now-playing-commands".into()).spawn(move || {
        for line in BufReader::new(file).lines() {
            match line {
                Ok(line) if !line.trim().is_empty() => on_command(line.trim().to_string()),
                Ok(_) => (),
                Err(_) => break,
            }
        }
    })?;
    Ok(())
}

/// Where the now playing label sits in a status bar `r`: its middle part, between the time
/// and the icons (a tap there opens the player).
pub fn now_playing_area(r: &Rectangle) -> Rectangle {
    let side = px(380.0).min(r.width() as i32 / 3);
    rect![r.min.x + side, r.min.y, r.max.x - side, r.max.y]
}

/// The status bar at the top of the screens: the time on the left; what plays in the
/// background ([`now_playing`]) in the middle; SSH, Wi-Fi and the battery (its percentage
/// inside) on the right; a thin line below.
pub fn draw_status_bar(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, status: &Status) {
    fb.draw_rectangle(r, WHITE);
    let margin = px(44.0);
    let line = px(1.5).max(1);
    let content = rect![r.min.x, r.min.y, r.max.x, r.max.y - line];
    let baseline = centered_baseline(fonts, &STATUS_STYLE, &content);

    // Time, on the left.
    let time = status.time.format(&status.time_format).to_string();
    draw_text(fb, fonts, &STATUS_BOLD_STYLE, &time, r.min.x + margin, baseline, None, BLACK);

    // The icons share one height, one center line and one gap, the battery's outline included.
    let cap = metrics(fonts, &STATUS_STYLE).cap_height;
    let h = cap + px(12.0);
    let cy = baseline - cap / 2;
    let gap = px(28.0);
    let mut x = r.max.x - margin;

    // Battery: an outline with the percentage inside (after a bolt when charging), terminal.
    let label = status.capacity.map(|c| format!("{}", c.round().clamp(0.0, 100.0) as i32));
    let label_w = label.as_deref().map_or(0, |l| text_width(fonts, &BATTERY_STYLE, l));
    let bolt = px(24.0);
    let pad = px(10.0);
    let content_w = label_w + if status.charging { bolt + if label.is_some() { px(2.0) } else { 0 } } else { 0 };
    let (bw, tip) = ((content_w + 2 * pad).max(h * 3 / 2), px(4.0));
    let body = rect![x - tip - bw, cy - h / 2, x - tip, cy + h - h / 2];
    let thickness = px(3.0);
    outline(fb, &body, px(6.0), thickness, BLACK);
    fb.draw_rectangle(&rect![body.max.x, body.min.y + h / 4, body.max.x + tip, body.max.y - h / 4], BLACK);
    let mut cx = body.center().x - content_w / 2;
    if status.charging {
        draw_icon(fb, "bolt", bolt, pt!(cx + bolt / 2, cy), BLACK);
        cx += content_w - label_w;
    }
    if let Some(label) = label.as_deref() {
        let inner_baseline = cy + (metrics(fonts, &BATTERY_STYLE).cap_height + 1) / 2;
        draw_text(fb, fonts, &BATTERY_STYLE, label, cx, inner_baseline, None, BLACK);
    }
    x = body.min.x - gap;

    // An icon whose drawing (strokes included) covers `width` × `height` of its 24-unit box,
    // around `center_y`: scaled to the common height, right edge at `x`. Returns its width.
    let status_icon = |fb: &mut dyn Framebuffer, name: &str, x: i32, width: f32, height: f32, center_y: f32| {
        let scale = h as f32 / height;
        let size = (24.0 * scale).round() as i32;
        let w = (width * scale).round() as i32;
        draw_icon(fb, name, size, pt!(x - w / 2, cy - ((center_y - 12.0) * scale).round() as i32), BLACK);
        w
    };

    // Wi-Fi: the icon alone (its arcs span 22.4 × 17.4 units, centered 0.5 unit low).
    if status.wifi != Wifi::Disabled {
        let name = if status.wifi == Wifi::Online { "wifi" } else { "wifi-off" };
        x -= status_icon(fb, name, x, 22.4, 17.4, 12.5) + gap;
    }

    // SSH, one icon per way in, as in Tools: over Wi-Fi (arcs and a prompt, 21.8 × 17.3 units,
    // centered 0.7 unit low), over the USB cable (a plug with a prompt, 15.8 × 21.8). With
    // neither on but someone logged in anyway (Jobman's emergency SSH), a terminal (19.8 × 17.8).
    let ssh = ssh_modes();
    if ssh.wifi {
        x -= status_icon(fb, "ssh-wifi", x, 21.8, 17.3, 12.7) + gap;
    }
    if ssh.usb {
        x -= status_icon(fb, "ssh-usb", x, 15.8, 21.8, 12.0) + gap;
    }
    if !ssh.usb && !ssh.wifi && ssh_connected() {
        status_icon(fb, "terminal", x, 19.8, 17.8, 12.0);
    }

    // Now playing: the app's icon and the text, centered, cropped to the middle part.
    if let Some(np) = now_playing().filter(|np| np.pid != std::process::id()) {
        let area = now_playing_area(r);
        let icon = h + px(8.0);
        let gap = px(14.0);
        let text_w = text_width(fonts, &STATUS_STYLE, &np.text).min(area.width() as i32 - icon - gap).max(0);
        let left = area.center().x - (icon + gap + text_w) / 2;
        // Paused (from a Quick Panel, in the background): a pause sign rather than the app.
        draw_icon(fb, if np.playing { &np.icon } else { "pause" }, icon, pt!(left + icon / 2, cy), BLACK);
        draw_text(fb, fonts, &STATUS_STYLE, &np.text, left + icon + gap, baseline, Some(text_w), BLACK);
    }

    hline(fb, r.min.x, r.max.x, r.max.y - line, line, GRAY12);
}

// ------------------------------------------------------------------ Header

/// Height of the header under the status bar, at 300 DPI.
pub const HEADER_HEIGHT: f32 = 132.0;
/// The header's side margin: its first and last icons line up with it.
pub const HEADER_MARGIN: f32 = 40.0;
pub const HEADER_TITLE_STYLE: Style = bold(98);
pub const HEADER_SUBTITLE_STYLE: Style = sans(62);
const HEADER_BUTTON: f32 = 100.0;
const HEADER_ICON: f32 = 58.0;
const HEADER_CHIP_STYLE: Style = bold(60);
const HEADER_TAB_STYLE: Style = sans(64);
const HEADER_TAB_ACTIVE_STYLE: Style = bold(64);
const HEADER_BADGE_STYLE: Style = bold(44);

/// Something on the right side of a [`Header`].
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderItem<'a> {
    /// An icon button (`icons/ui-<name>.svg`).
    Icon(&'a str),
    /// An icon button with a count in a black badge on its corner (hidden at 0).
    Badge(&'a str, usize),
    /// A text pill: a choice (black when `active`) or a toggle showing its state (DEG/RAD).
    Chip { label: &'a str, active: bool },
    /// A tab: an icon and a label in a pill, black when `active`.
    Tab { icon: &'a str, label: &'a str, active: bool },
}

/// Where a tap fell in a [`Header`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum HeaderHit {
    /// The button on the left (home, back, close).
    Lead,
    /// The right side's item at this index (in [`Header::items`] order).
    Item(usize),
}

/// Where a [`Header`]'s parts go, for drawing in them (a search field over the title)
/// and to anchor menus to the buttons.
#[derive(Debug, Clone)]
pub struct HeaderLayout {
    pub lead: Option<Rectangle>,
    /// Between the lead button and the items: the title and the subtitle.
    pub title: Rectangle,
    pub items: Vec<Rectangle>,
}

/// The header of every app screen, under the status bar: a button on the left (home to
/// leave the app, a back arrow inside it), the title and a grey subtitle, then icons,
/// chips or tabs on the right; a thin grey line below. Built at each use from the app's
/// state, so that the layout, the hit test and the drawing agree:
///
/// ```ignore
/// let header = Header::new("Calculator").lead("home").item(HeaderItem::Icon("trash"));
/// match header.hit(fonts, &r, point) { Some(HeaderHit::Lead) => quit(), … }
/// header.draw(fb, fonts, &r);
/// ```
#[derive(Debug, Clone, Default)]
pub struct Header<'a> {
    pub lead: Option<&'a str>,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub items: Vec<HeaderItem<'a>>,
    /// Drawn inverted while the finger is on it.
    pub pressed: Option<HeaderHit>,
}

impl<'a> Header<'a> {
    pub fn new(title: &'a str) -> Header<'a> {
        Header { title, ..Default::default() }
    }

    pub fn lead(mut self, icon: &'a str) -> Self {
        self.lead = Some(icon);
        self
    }

    pub fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = subtitle;
        self
    }

    pub fn item(mut self, item: HeaderItem<'a>) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = HeaderItem<'a>>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn pressed(mut self, pressed: Option<HeaderHit>) -> Self {
        self.pressed = pressed;
        self
    }

    fn item_width(fonts: &mut Fonts, item: &HeaderItem) -> i32 {
        match item {
            HeaderItem::Icon(_) | HeaderItem::Badge(..) => px(HEADER_BUTTON),
            HeaderItem::Chip { label, .. } => (text_width(fonts, &HEADER_CHIP_STYLE, label) + px(56.0)).max(px(130.0)),
            HeaderItem::Tab { label, .. } =>
                px(28.0) * 2 + px(44.0) + px(14.0) + text_width(fonts, &HEADER_TAB_ACTIVE_STYLE, label),
        }
    }

    fn item_height(item: &HeaderItem) -> i32 {
        match item {
            HeaderItem::Icon(_) | HeaderItem::Badge(..) => px(HEADER_BUTTON),
            HeaderItem::Chip { .. } => px(72.0),
            HeaderItem::Tab { .. } => px(84.0),
        }
    }

    pub fn layout(&self, fonts: &mut Fonts, r: &Rectangle) -> HeaderLayout {
        let cy = r.center().y;
        let b = px(HEADER_BUTTON);
        // Icons are centered in their buttons: the icon, not the button, lines up with the margin.
        let inset = px(HEADER_MARGIN) - (b - px(HEADER_ICON)) / 2;
        let lead = self.lead.map(|_| rect![r.min.x + inset, cy - b / 2, r.min.x + inset + b, cy + b / 2]);
        let mut x = r.max.x;
        let mut items = vec![Rectangle::default(); self.items.len()];
        for (i, item) in self.items.iter().enumerate().rev() {
            let text = !matches!(item, HeaderItem::Icon(_) | HeaderItem::Badge(..));
            // The last item lines up with the margin.
            if i + 1 == self.items.len() {
                x -= if text { px(HEADER_MARGIN) } else { inset };
            } else {
                x -= if text { px(14.0) } else { px(6.0) };
            }
            let (w, h) = (Self::item_width(fonts, item), Self::item_height(item));
            items[i] = rect![x - w, cy - h / 2, x, cy + h - h / 2];
            x -= w;
        }
        let x0 = lead.map_or(r.min.x + px(HEADER_MARGIN), |l| l.max.x + px(18.0));
        let x1 = items.first().map_or(r.max.x - px(HEADER_MARGIN), |i| i.min.x - px(20.0));
        HeaderLayout { lead, title: rect![x0, r.min.y, x1.max(x0), r.max.y], items }
    }

    pub fn hit(&self, fonts: &mut Fonts, r: &Rectangle, p: Point) -> Option<HeaderHit> {
        if !r.includes(p) {
            return None;
        }
        let l = self.layout(fonts, r);
        // The lead button reaches the screen's edge and the title: an easy target.
        if let Some(lead) = l.lead {
            if p.x < lead.max.x + px(10.0) {
                return Some(HeaderHit::Lead);
            }
        }
        l.items.iter().position(|i| i.includes(p)).map(HeaderHit::Item)
    }

    /// Where a hit is, to refresh it or anchor a menu below it.
    pub fn hit_rect(&self, fonts: &mut Fonts, r: &Rectangle, hit: HeaderHit) -> Rectangle {
        let l = self.layout(fonts, r);
        match hit {
            HeaderHit::Lead => l.lead.unwrap_or(*r),
            HeaderHit::Item(i) => l.items.get(i).copied().unwrap_or(*r),
        }
    }

    /// Draws the whole header in `r`. With an empty title, the title's place is left
    /// white for the app (e.g. a search field in `layout().title`).
    pub fn draw(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) {
        fb.draw_rectangle(r, WHITE);
        let l = self.layout(fonts, r);
        let button = |fb: &mut dyn Framebuffer, rect: &Rectangle, icon: &str, pressed: bool| {
            if pressed {
                rounded(fb, rect, rect.height() as i32 / 2, BLACK, None);
            }
            draw_icon(fb, icon, px(HEADER_ICON), rect.center(), if pressed { WHITE } else { BLACK });
        };
        if let (Some(icon), Some(rect)) = (self.lead, l.lead) {
            button(fb, &rect, icon, self.pressed == Some(HeaderHit::Lead));
        }
        for (i, (item, rect)) in self.items.iter().zip(&l.items).enumerate() {
            let pressed = self.pressed == Some(HeaderHit::Item(i));
            match item {
                HeaderItem::Icon(icon) => button(fb, rect, icon, pressed),
                HeaderItem::Badge(icon, count) => {
                    button(fb, rect, icon, pressed);
                    if *count > 0 {
                        draw_badge(fb, fonts, rect.center() + pt!(px(HEADER_ICON) / 2, -px(HEADER_ICON) / 2 + px(4.0)), *count);
                    }
                },
                HeaderItem::Chip { label, active } => {
                    let radius = rect.height() as i32 / 2;
                    let black = *active || pressed;
                    rounded(fb, rect, radius, if black { BLACK } else { WHITE }, None);
                    if !black {
                        outline(fb, rect, radius, px(3.0), GRAY08);
                    }
                    draw_centered(fb, fonts, &HEADER_CHIP_STYLE, label, rect, if black { WHITE } else { BLACK });
                },
                HeaderItem::Tab { icon, label, active } => {
                    let black = *active || pressed;
                    let color = if black { WHITE } else { BLACK };
                    if black {
                        rounded(fb, rect, px(26.0), BLACK, None);
                    }
                    let ix = rect.min.x + px(28.0) + px(22.0);
                    draw_icon(fb, icon, px(44.0), pt!(ix, rect.center().y), color);
                    let style = if *active { HEADER_TAB_ACTIVE_STYLE } else { HEADER_TAB_STYLE };
                    draw_label(fb, fonts, &style, label, rect, ix + px(22.0) + px(14.0), color);
                },
            }
        }
        let t = l.title;
        let baseline = centered_baseline(fonts, &HEADER_TITLE_STYLE, &t);
        let mut x = t.min.x;
        if !self.title.is_empty() {
            x += draw_text(fb, fonts, &HEADER_TITLE_STYLE, self.title, x, baseline, Some(t.max.x - x), BLACK) + px(20.0);
        }
        if !self.subtitle.is_empty() && t.max.x - x > px(60.0) {
            draw_text(fb, fonts, &HEADER_SUBTITLE_STYLE, self.subtitle, x, baseline, Some(t.max.x - x), GRAY06);
        }
        let line = px(2.0).max(1);
        hline(fb, r.min.x + px(HEADER_MARGIN), r.max.x - px(HEADER_MARGIN), r.max.y - line, line, GRAY10);
    }
}

/// A count in a black pill ringed with white, centered on `center` (99+ above 99).
pub fn draw_badge(fb: &mut dyn Framebuffer, fonts: &mut Fonts, center: Point, count: usize) {
    let text = if count > 99 { "99+".to_string() } else { count.to_string() };
    let h = px(36.0);
    let w = (text_width(fonts, &HEADER_BADGE_STYLE, &text) + px(20.0)).max(h);
    let r = rect![center.x - w / 2, center.y - h / 2, center.x - w / 2 + w, center.y - h / 2 + h];
    let ring = px(3.0);
    rounded(fb, &rect![r.min.x - ring, r.min.y - ring, r.max.x + ring, r.max.y + ring], h / 2 + ring, WHITE, None);
    rounded(fb, &r, h / 2, BLACK, None);
    draw_centered(fb, fonts, &HEADER_BADGE_STYLE, &text, &r, WHITE);
}

// ------------------------------------------------------------------ Bottom navigation

/// Height of the bottom bar, at 300 DPI.
pub const BOTTOM_NAV_HEIGHT: f32 = 172.0;
const NAV_LABEL_STYLE: Style = sans(64);
const NAV_LABEL_ACTIVE_STYLE: Style = bold(64);

/// An item of a [`BottomNav`]: its label and icon (`active_icon` when selected, if any).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct NavItem<'a> {
    pub label: &'a str,
    pub icon: &'a str,
    pub active_icon: Option<&'a str>,
}

/// Titos' tabs: Applications · (Home) · Feeds, as their screens are called. Apps showing Titos' bottom bar use them with
/// [`open_titos`].
pub const TITOS_NAV: [NavItem<'static>; 3] = [
    NavItem { label: "Applications", icon: "grid", active_icon: None },
    NavItem { label: "Home", icon: "home-o", active_icon: Some("home") },
    NavItem { label: "Feeds", icon: "rss", active_icon: None },
];
pub const TITOS_NAV_APPS: usize = 0;
pub const TITOS_NAV_HOME: usize = 1;
pub const TITOS_NAV_FEEDS: usize = 2;

/// Where Titos reads, when it starts, which tab to open (`apps`, `home`, `feeds`).
pub const TITOS_OPEN_MODE: &str = "/tmp/titos-open-mode";

/// From an app: asks Titos, started again by `titos.sh` once the app quits, to open the tab
/// `index` of [`TITOS_NAV`]. The app quits next.
pub fn open_titos(index: usize) {
    let mode = match index {
        TITOS_NAV_APPS => "apps",
        TITOS_NAV_FEEDS => "feeds",
        _ => "home",
    };
    if let Err(e) = std::fs::write(TITOS_OPEN_MODE, mode) {
        eprintln!("Can't write {}: {:#}.", TITOS_OPEN_MODE, e);
    }
}

/// In Titos, at start: the tab an app asked for ([`open_titos`]), forgotten once read.
pub fn take_titos_open_mode() -> Option<usize> {
    let mode = std::fs::read_to_string(TITOS_OPEN_MODE).ok()?;
    std::fs::remove_file(TITOS_OPEN_MODE).ok();
    match mode.trim() {
        "apps" => Some(TITOS_NAV_APPS),
        "feeds" => Some(TITOS_NAV_FEEDS),
        "home" => Some(TITOS_NAV_HOME),
        _ => None,
    }
}

/// The floating pill bar at the bottom of the screen, centered and no wider than its items
/// need. The item `raised`, if any, sits in a circle sticking out above the pill (Titos'
/// Home); the others share the pill's halves. The selected item is bold, with a short line
/// under its label. A tap gives an item's index ([`BottomNav::hit`]): what it does is the
/// app's business. The `action`, if any, is a round button of its own on the right, drawn
/// to be seen (Titos' search, [`BottomNav::hits_action`]).
#[derive(Debug, Clone)]
pub struct BottomNav<'a> {
    pub items: &'a [NavItem<'a>],
    pub raised: Option<usize>,
    pub active: Option<usize>,
    /// The icon of the round button on the right.
    pub action: Option<&'a str>,
    /// Icons without their labels (Titos' Home): larger, the selected one underlined.
    pub icons_only: bool,
}

/// The width of the pill per item.
const NAV_ITEM_WIDTH: f32 = 240.0;
/// The bar's round button (Titos' search) and its icon.
const ACTION_SIZE: f32 = 104.0;
const ACTION_ICON: f32 = 50.0;

impl<'a> BottomNav<'a> {
    pub fn new(items: &'a [NavItem<'a>]) -> BottomNav<'a> {
        BottomNav { items, raised: None, active: None, action: None, icons_only: false }
    }

    /// Titos' bar, `active` selected.
    pub fn titos(active: Option<usize>) -> BottomNav<'static> {
        BottomNav { items: &TITOS_NAV, raised: Some(TITOS_NAV_HOME), active, action: None, icons_only: false }
    }

    /// Without the labels: the icons alone, larger.
    pub fn icons_only(mut self) -> Self {
        self.icons_only = true;
        self
    }

    /// With a round button on the right showing `icon`.
    pub fn action(mut self, icon: Option<&'a str>) -> Self {
        self.action = icon;
        self
    }

    pub fn raised(mut self, index: usize) -> Self {
        self.raised = Some(index);
        self
    }

    pub fn active(mut self, active: Option<usize>) -> Self {
        self.active = active;
        self
    }

    /// The pill: lower than the bar's area, the raised circle sticks out above it.
    fn pill(&self, r: &Rectangle) -> Rectangle {
        let mx = px(26.0);
        let w = (px(NAV_ITEM_WIDTH) * self.items.len() as i32).min(r.width() as i32 - 2 * mx);
        let x0 = r.center().x - w / 2;
        rect![x0, r.min.y + px(40.0), x0 + w, r.max.y - px(14.0)]
    }

    /// Where the pill is in `r`: what's left of it is free (Wibu's corner drawing).
    pub fn pill_rect(&self, r: &Rectangle) -> Rectangle {
        self.pill(r)
    }

    /// The round button on the right, floating: its center where a 128 px button as far
    /// from the bottom of the screen as from its right edge has it, a little smaller.
    pub fn action_rect(&self, r: &Rectangle) -> Option<Rectangle> {
        self.action?;
        let margin = px(40.0);
        let room = r.height() as i32 - margin;
        let place = px(128.0).min(room);
        let c = pt!(r.max.x - margin - place / 2, r.max.y - margin - place / 2);
        let d = px(ACTION_SIZE).min(place);
        Some(rect![c.x - d / 2, c.y - d / 2, c.x - d / 2 + d, c.y - d / 2 + d])
    }

    /// Whether `p` is on the round button (or near it, for a finger).
    pub fn hits_action(&self, r: &Rectangle, p: Point) -> bool {
        let pad = px(16.0);
        self.action_rect(r).is_some_and(|a| rect![a.min.x - pad, r.min.y, r.max.x, r.max.y].includes(p))
    }

    fn circle(&self, r: &Rectangle) -> Rectangle {
        let bar = self.pill(r);
        let d = px(150.0).min(r.height() as i32 - px(8.0));
        let cx = r.center().x;
        let bottom = bar.max.y + px(2.0);
        rect![cx - d / 2, bottom - d, cx + d / 2, bottom]
    }

    /// Where the item `index` is, to anchor a menu to it.
    pub fn item_rect(&self, r: &Rectangle, index: usize) -> Rectangle {
        let bar = self.pill(r);
        let n = self.items.len();
        let Some(raised) = self.raised else {
            let w = bar.width() as i32 / n.max(1) as i32;
            let x = bar.min.x + index as i32 * w;
            return rect![x, bar.min.y, x + w, bar.max.y];
        };
        let circle = self.circle(r);
        let gap = px(30.0);
        if index == raised {
            return rect![circle.min.x - gap, r.min.y, circle.max.x + gap, bar.max.y];
        }
        let (x0, x1, slots, slot) = if index < raised {
            (bar.min.x, circle.min.x - gap, raised, index)
        } else {
            (circle.max.x + gap, bar.max.x, n - raised - 1, index - raised - 1)
        };
        let w = (x1 - x0) / slots.max(1) as i32;
        let x = x0 + slot as i32 * w;
        rect![x, bar.min.y, x + w, bar.max.y]
    }

    pub fn hit(&self, r: &Rectangle, p: Point) -> Option<usize> {
        if !r.includes(p) {
            return None;
        }
        (0..self.items.len()).find(|&i| self.item_rect(r, i).includes(p))
    }

    pub fn draw(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) {
        fb.draw_rectangle(r, WHITE);
        self.draw_over(fb, fonts, r);
    }

    /// [`BottomNav::draw`] over what is already there (a picture behind the bar).
    pub fn draw_over(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) {
        let line = px(2.0).max(1);
        let shadow = px(5.0);

        // The pill, with a soft shadow below.
        let bar = self.pill(r);
        let radius = bar.height() as i32 / 2;
        rounded(fb, &rect![bar.min.x + px(4.0), bar.min.y + shadow, bar.max.x - px(4.0), bar.max.y + shadow],
                radius, GRAY13, None);
        rounded(fb, &bar, radius, WHITE, Some((line, GRAY08)));

        // The round button on the right: lighter ring so it stays secondary to the content.
        if let (Some(icon), Some(button)) = (self.action, self.action_rect(r)) {
            let d = button.width() as i32;
            rounded(fb, &rect![button.min.x, button.min.y + shadow, button.max.x, button.max.y + shadow].intersection(r).unwrap_or(button),
                    d / 2, GRAY13, None);
            rounded(fb, &button, d / 2, WHITE, Some((px(2.5).max(2), GRAY05)));
            draw_icon(fb, icon, px(ACTION_ICON), button.center(), BLACK);
        }

        // The raised circle on top of it.
        if self.raised.is_some() {
            let circle = self.circle(r);
            let d = circle.width() as i32;
            rounded(fb, &rect![circle.min.x, circle.min.y + shadow, circle.max.x, circle.max.y + shadow].intersection(r).unwrap_or(circle),
                    d / 2, GRAY13, None);
            rounded(fb, &circle, d / 2, WHITE, Some((line, GRAY08)));
        }

        for (index, item) in self.items.iter().enumerate() {
            let is_active = self.active == Some(index);
            let raised = self.raised == Some(index);
            // Only the selected item is bold and black: the raised one keeps its circle, not
            // the look of the selected one, when another is selected.
            let style = if is_active { &NAV_LABEL_ACTIVE_STYLE } else { &NAV_LABEL_STYLE };
            let icon = if is_active { item.active_icon.unwrap_or(item.icon) } else { item.icon };
            let fg = if is_active { BLACK } else { GRAY03 };
            let w = text_width(fonts, style, item.label);
            if self.icons_only {
                let (center, size) = if raised {
                    (self.circle(r).center(), px(72.0))
                } else {
                    (self.item_rect(r, index).center(), px(62.0))
                };
                let first_of_half = index == 0 || self.raised.is_some_and(|c| index == c + 1);
                if !raised && !first_of_half {
                    let rect = self.item_rect(r, index);
                    vline(fb, rect.min.x, rect.min.y + px(28.0), rect.max.y - px(28.0), px(1.5).max(1), GRAY09);
                }
                // The selected one: a short line under its icon (none on the raised circle,
                // which stands out already).
                let lift = if is_active && !raised { px(8.0) } else { 0 };
                draw_icon(fb, icon, size, pt!(center.x, center.y - lift), fg);
                if is_active && !raised {
                    let (uw, y) = (px(44.0), center.y - lift + size / 2 + px(8.0));
                    rounded(fb, &rect![center.x - uw / 2, y, center.x + uw / 2, y + px(5.0)], px(3.0), BLACK, None);
                }
                continue;
            }
            if raised {
                let c = self.circle(r).center();
                draw_icon(fb, icon, px(58.0), pt!(c.x, c.y - px(20.0)), fg);
                draw_text(fb, fonts, style, item.label, c.x - w / 2, c.y + px(42.0), None, fg);
                continue;
            }
            let rect = self.item_rect(r, index);
            // A thin divider between two items of the same half.
            let first_of_half = index == 0 || self.raised.is_some_and(|c| index == c + 1);
            if !first_of_half {
                vline(fb, rect.min.x, rect.min.y + px(28.0), rect.max.y - px(28.0), px(1.5).max(1), GRAY09);
            }
            let (cx, cy) = (rect.center().x, rect.center().y);
            // With a selected item, its line under the label: icons and labels a little higher
            // so the line keeps room above the pill's border. Without (the reader's selection
            // bar, a lower pill), they stay in the middle.
            let lift = if self.active.is_some() { px(8.0) } else { 0 };
            draw_icon(fb, icon, px(52.0), pt!(cx, cy - px(18.0) - lift), fg);
            let baseline = cy + px(40.0) - lift;
            draw_text(fb, fonts, style, item.label, cx - w / 2, baseline, None, fg);
            if is_active {
                let uw = px(44.0);
                rounded(fb, &rect![cx - uw / 2, baseline + px(8.0), cx + uw / 2, baseline + px(13.0)], px(3.0), BLACK, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_playing_round_trip_and_old_format() {
        let mut np = NowPlaying::new("audiobooks", "headphones", "Deep Work");
        np.playing = false;
        np.position = Some(12.0);
        np.duration = Some(61.0);
        np.sleep = Some(SleepTimer::Minutes { minutes: 30, left: 1700 });
        assert_eq!(NowPlaying::parse(&np.serialize()), Some(np.clone()));
        np.sleep = Some(SleepTimer::EndOfChapter);
        assert_eq!(NowPlaying::parse(&np.serialize()), Some(np));
        // The first version: four lines, playing.
        let old = NowPlaying::parse("42\naudiobooks\nheadphones\nBook\n").unwrap();
        assert!(old.playing && old.position.is_none() && old.sleep.is_none() && old.pid == 42);
        assert!(NowPlaying::parse("x\na\nb\nc\n").is_none());
    }

    #[test]
    fn sleep_button_goes_round() {
        let mut np = NowPlaying::new("a", "i", "t");
        let mut seen = Vec::new();
        for _ in 0..5 {
            let cmd = np.next_sleep_command();
            np.sleep = match cmd.as_str() {
                "sleep off" => None,
                "sleep chapter" => Some(SleepTimer::EndOfChapter),
                c => {
                    let m = c.trim_start_matches("sleep ").parse().unwrap();
                    Some(SleepTimer::Minutes { minutes: m, left: m * 60 })
                },
            };
            seen.push(cmd);
        }
        assert_eq!(seen, ["sleep 15", "sleep 30", "sleep 45", "sleep chapter", "sleep off"]);
        assert_eq!(NowPlaying { sleep: Some(SleepTimer::Minutes { minutes: 15, left: 61 }), ..np }.sleep_label(), "2 min");
    }

    #[test]
    fn control_channel_delivers_commands() {
        let dir = std::env::temp_dir().join(format!("titos-np-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("np.ctl");
        assert!(!send_command(&path, "toggle"), "nobody listens yet");
        let (tx, rx) = std::sync::mpsc::channel();
        listen_commands(&path, move |line| { tx.send(line).ok(); }).unwrap();
        assert!(send_command(&path, "toggle"));
        assert!(send_command(&path, " back 15 "));
        let timeout = std::time::Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(timeout).unwrap(), "toggle");
        assert_eq!(rx.recv_timeout(timeout).unwrap(), "back 15");
        std::fs::remove_dir_all(&dir).ok();
    }
}
