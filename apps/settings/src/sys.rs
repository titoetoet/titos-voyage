//! The device: `powerd` and `wifid` over the lipc command line tools, sysfs, and a few
//! system commands. In the emulator (`set_fake`), an in-memory device stands in, so
//! every screen can be tried on the PC.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

static FAKE: AtomicBool = AtomicBool::new(false);

pub fn set_fake(fake: bool) {
    FAKE.store(fake, Ordering::SeqCst);
}

pub fn fake() -> bool {
    FAKE.load(Ordering::SeqCst)
}

/// A path of the Kindle (`/var/local/titos/battery.log`): itself on the Kindle; in the
/// emulator, the same below `settings-data/root` (or `$SETTINGS_ROOT`), so that nothing on
/// the PC is read or written by mistake.
pub fn device_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if !fake() {
        return path.to_path_buf();
    }
    let root = std::env::var_os("SETTINGS_ROOT").map_or_else(|| PathBuf::from("settings-data/root"), PathBuf::from);
    root.join(path.strip_prefix("/").unwrap_or(path))
}

const POWERD: &str = "com.lab126.powerd";
const WIFID: &str = "com.lab126.wifid";
const VOLUMD: &str = "com.lab126.volumd";
// The fuel gauge: MAX77796 on the Oasis 3, BD71827 on the Paperwhite 12, MAX77696 on the Voyage
// (whose firmware may have no power_supply folder for it: then powerd's battLevel and isCharging).
const BATTERIES: [&str; 3] = ["/sys/class/power_supply/max77796-battery", "/sys/class/power_supply/bd71827_bat",
                              "/sys/class/power_supply/max77696-battery"];

fn battery_dir() -> &'static Path {
    let dir = BATTERIES.iter().find(|d| Path::new(d).exists()).unwrap_or(&BATTERIES[0]);
    Path::new(dir)
}
/// powerd's frontlight levels go from 0 to this (`flMaxIntensity`).
pub const LEVEL_MAX: u32 = 24;

// ---------------------------------------------------------------- Fake device

struct Fake {
    intensity: u32,
    warmth: u32,
    auto: bool,
    wifi: bool,
    connected: Option<String>,
    profiles: Vec<(i64, String)>,
    screensaver: u32,
    usb_ssh: bool,
    autostart: bool,
    // powerd and wifid say no to every change.
    refuses: bool,
    bt: bool,
    // Address, name.
    bt_paired: Vec<(String, String)>,
    bt_connected: Option<String>,
}

static FAKE_DEVICE: LazyLock<Mutex<Fake>> = LazyLock::new(|| Mutex::new(Fake {
    bt: false,
    bt_paired: vec![("A0:0C:E2:01:79:13".to_string(), "OpenFit 2 by Shokz".to_string())],
    bt_connected: None,
    intensity: 15,
    warmth: 7,
    auto: false,
    wifi: true,
    connected: Some("TitosX_5G".to_string()),
    profiles: vec![(1, "TitosX_5G".to_string()), (2, "Home".to_string()), (3, "Office".to_string())],
    screensaver: 600,
    usb_ssh: true,
    autostart: false,
    refuses: false,
}));

/// The emulator's powerd and wifid refuse changes (tests).
pub fn set_fake_refuses(refuses: bool) {
    fake_device().refuses = refuses;
}

fn fake_device() -> std::sync::MutexGuard<'static, Fake> {
    FAKE_DEVICE.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- lipc

/// What a question to a service (lipc, `wpa_cli`, `pidof`) gets before it is given up on: a
/// hung `wifid` or `btfd` must not freeze Settings.
const ANSWER: Duration = Duration::from_secs(5);

/// What btfd and wifid get to carry out what takes them seconds (pairing, the radio, saving a
/// network): given up on sooner, only the lipc client dies, and a change that goes through
/// is reported as failed.
const SLOW_ANSWER: Duration = Duration::from_secs(30);

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    run_within(ANSWER, cmd, args)
}

/// `run` for what may take longer than an answer (`du`, `sync`, a service starting).
fn run_within(limit: Duration, cmd: &str, args: &[&str]) -> Option<String> {
    output(Command::new(cmd).args(args), None, limit)
}

/// Titos' scripts that change the system (the root file system, the USB gadget): never cut
/// off half way.
fn run_script(args: &[&str]) -> bool {
    script_status(args) == Some(0)
}

/// `run_script`, for a script whose exit status says why. `None`: not started, or killed.
fn script_status(args: &[&str]) -> Option<i32> {
    Command::new("sh").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().ok()?.code()
}

/// `run` without `$TZ`: the zone is the one in `/etc/localtime` (`/var/local/system/tz`),
/// which `set_time_zone` changes; a `TZ` inherited from whoever started Settings would
/// be stale or wrong.
fn run_local_time(cmd: &str, args: &[&str]) -> Option<String> {
    output(Command::new(cmd).args(args).env_remove("TZ"), None, ANSWER)
}

/// The command's output, when it succeeds within `limit`; killed otherwise.
fn output(cmd: &mut Command, input: Option<&str>, limit: Duration) -> Option<String> {
    let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
    let mut child = cmd.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let deadline = Instant::now() + limit;
    let written = match (input, child.stdin.take()) {
        (Some(input), Some(mut pipe)) => pipe.write_all(input.as_bytes()).is_ok(),
        _ => true,
    };
    // Read as it comes: a full pipe would stop the command.
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut data = Vec::new();
        if stdout.read_to_end(&mut data).is_ok() {
            tx.send(data).ok();
        }
    });
    let data = rx.recv_timeout(limit).ok().filter(|_| written);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if data.is_some() && Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            _ => break None,
        }
    };
    let Some(status) = status else {
        child.kill().ok();
        child.wait().ok();
        return None;
    };
    data.filter(|_| status.success()).map(|d| String::from_utf8_lossy(&d).into_owned())
}

fn get_str(publisher: &str, prop: &str) -> Option<String> {
    run("lipc-get-prop", &[publisher, prop]).map(|s| s.trim().to_string())
}

fn get_int(publisher: &str, prop: &str) -> Option<i64> {
    get_str(publisher, prop)?.parse().ok()
}

// `--`: lipc-set-prop parses its options with getopt, which also takes them after the
// operands, so a value such as an SSID starting with `-` would be read as options.
fn set_int(publisher: &str, prop: &str, value: i64) -> bool {
    run("lipc-set-prop", &["-i", "--", publisher, prop, &value.to_string()]).is_some()
}

/// The Voyage's PagePress force, right now (`conf::page_press`; Titos sets it again at start).
pub fn set_page_press(level: u8) -> bool {
    set_int("com.lab126.deviced", "fsrkeypadPressure", level.min(2) as i64)
}

fn set_str(publisher: &str, prop: &str, value: &str) -> bool {
    run("lipc-set-prop", &["-s", "--", publisher, prop, value]).is_some()
}

/// `set_str` for a change that takes its time.
fn set_str_slowly(publisher: &str, prop: &str, value: &str) -> bool {
    run_within(SLOW_ANSWER, "lipc-set-prop", &["-s", "--", publisher, prop, value]).is_some()
}

/// A hash array property (`lipc-hash-prop`), sending `input` (`{ key = "value" … }`).
fn hash_prop(publisher: &str, prop: &str, input: &str) -> Option<Vec<BTreeMap<String, String>>> {
    hash_prop_within(ANSWER, publisher, prop, input)
}

fn hash_prop_within(limit: Duration, publisher: &str, prop: &str, input: &str) -> Option<Vec<BTreeMap<String, String>>> {
    let mut cmd = Command::new("lipc-hash-prop");
    cmd.args([publisher, prop]);
    output(&mut cmd, Some(input), limit).map(|text| parse_hashes(&text))
}

/// `lipc-hash-prop`'s output: `Hash Index: 0`, then `\tkey = "value"` or `\tkey = (42)`.
pub fn parse_hashes(text: &str) -> Vec<BTreeMap<String, String>> {
    let mut hashes = Vec::new();
    for line in text.lines() {
        if line.starts_with("Hash Index") {
            hashes.push(BTreeMap::new());
            continue;
        }
        let Some((key, value)) = line.trim().split_once(" = ") else { continue };
        let value = value.trim();
        let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
                         .or_else(|| value.strip_prefix('(').and_then(|v| v.strip_suffix(')')))
                         .unwrap_or(value);
        if let Some(hash) = hashes.last_mut() {
            hash.insert(key.trim().to_string(), value.to_string());
        }
    }
    hashes
}

// ---------------------------------------------------------------- Frontlight

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Light {
    pub intensity: u32,
    pub warmth: u32,
    pub auto: bool,
}

pub fn light() -> Light {
    if fake() {
        let f = fake_device();
        return Light { intensity: f.intensity, warmth: f.warmth, auto: f.auto };
    }
    let level = |prop| get_int(POWERD, prop).map_or(0, |v| v.clamp(0, LEVEL_MAX as i64) as u32);
    // No amber LEDs on the Oasis 2.
    let warmth = if ui::device::CURRENT_DEVICE.has_natural_light() { level("currentAmberLevel") } else { 0 };
    Light { intensity: level("flIntensity"), warmth,
            auto: get_int(POWERD, "flAuto").is_some_and(|v| v != 0) }
}

pub fn set_intensity(level: u32) {
    if fake() {
        fake_device().intensity = level;
        return;
    }
    set_int(POWERD, "flIntensity", level as i64);
}

pub fn set_warmth(level: u32) {
    if fake() {
        fake_device().warmth = level;
        return;
    }
    if ui::device::CURRENT_DEVICE.has_natural_light() {
        set_int(POWERD, "currentAmberLevel", level as i64);
    }
}

/// False when powerd refused.
pub fn set_auto_brightness(on: bool) -> bool {
    if fake() {
        let mut f = fake_device();
        if !f.refuses {
            f.auto = on;
        }
        return !f.refuses;
    }
    set_int(POWERD, "flAuto", on as i64)
}

// ---------------------------------------------------------------- Power

/// Seconds without a touch before powerd sleeps.
pub fn screensaver_timeout() -> u32 {
    if fake() {
        return fake_device().screensaver;
    }
    get_int(POWERD, "screenSaverTimeout").map_or(600, |v| v.max(0) as u32)
}

/// False when powerd refused.
pub fn set_screensaver_timeout(seconds: u32) -> bool {
    if fake() {
        let mut f = fake_device();
        if !f.refuses {
            f.screensaver = seconds;
        }
        return !f.refuses;
    }
    set_int(POWERD, "screenSaverTimeout", seconds as i64)
}

/// Like a press of the power button: powerd shows its screen saver and suspends.
pub fn sleep_now() {
    if fake() {
        return;
    }
    run("powerd_test", &["-p"]);
}

/// Where the pictures are, copied there over USB (drive mode): `wallpapers/sleep` for the
/// sleep screens (Resting), `wallpapers/home` for behind the home screen (Home). A
/// picture made to sit behind text isn't one to sleep on, and the other way round.
pub use ui::titos_file::PICTURES_DIR as WALLPAPERS;

/// The folder of the sleep screen pictures (false) or of the home screen's (true).
pub fn pictures_dir(home: bool) -> PathBuf {
    let root = if fake() { Path::new("settings-data/wallpapers") } else { Path::new(WALLPAPERS) };
    root.join(picture_subdir(home))
}

/// The icon packs' folder (`settings-data/icons` in the emulator).
pub fn icon_packs_dir() -> PathBuf {
    if fake() && std::env::var_os("TITOS_ICON_PACKS").is_none() {
        PathBuf::from("settings-data/icons")
    } else {
        ui::titos_file::icon_packs_dir()
    }
}

/// Where downloaded extras go (`settings-data/…` in the emulator). `font_folder`: the
/// reader's, when set.
pub fn extras_places(font_folder: Option<String>) -> ui::extras::Places {
    if fake() {
        let d = Path::new("settings-data");
        return ui::extras::Places { icons: icon_packs_dir(), fonts: d.join("fonts"), pictures: d.join("wallpapers"), state: d.join("extras") };
    }
    let mut places = ui::extras::Places::kindle();
    if let Some(f) = font_folder {
        places.fonts = PathBuf::from(f);
    }
    places
}

/// Titos' build, from its VERSION file (0 when unknown).
pub fn titos_build() -> u32 {
    fs::read_to_string("/var/local/titos/VERSION").ok()
        .and_then(|v| v.split_whitespace().nth(1).and_then(|b| b.parse().ok()))
        .unwrap_or(0)
}

/// The subfolder of `wallpapers` for the home screen's pictures (true) or the sleep screens'.
pub fn picture_subdir(home: bool) -> &'static str {
    if home { "home" } else { "sleep" }
}

/// The pictures Titos can show (PNG, JPEG, GIF, WebP, SVG) in the sleep screen folder
/// (false) or the home screen's (true), by name, with their sizes. The folder is made
/// when missing, so it shows up on the PC.
pub fn pictures(home: bool) -> Vec<(PathBuf, u64)> {
    let dir = pictures_dir(home);
    if !dir.exists() {
        fs::create_dir_all(&dir).ok();
    }
    let mut found: Vec<(PathBuf, u64)> = fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| is_picture(&e.path()))
        .map(|e| (e.path(), e.metadata().map_or(0, |m| m.len())))
        .collect();
    found.sort_by_key(|(p, _)| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    found
}

pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).map(str::to_lowercase)
        .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg"))
}

pub fn reboot() {
    if fake() {
        return;
    }
    run_within(Duration::from_secs(60), "sync", &[]);
    run("reboot", &[]);
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Battery {
    pub level: Option<u32>,
    pub status: String,
    pub health: String,
    pub temp_c: Option<f32>,
    pub cycles: Option<u32>,
    pub voltage_mv: Option<u32>,
    pub capacity_mah: Option<u32>,
    pub design_mah: Option<u32>,
    /// What the battery holds now against when new, in % (the fuel gauge's `age`: its
    /// full capacity over the design one, learnt over charges).
    pub age_pct: Option<u32>,
    pub minutes_left: Option<u32>,
    pub usb: bool,
}

fn sysfs(name: &str) -> Option<String> {
    fs::read_to_string(battery_dir().join(name)).ok().map(|s| s.trim().to_string())
}

fn sysfs_num(name: &str) -> Option<i64> {
    sysfs(name)?.parse().ok()
}

pub fn battery() -> Battery {
    if fake() {
        return Battery { level: Some(78), status: "Discharging".to_string(), health: "Good".to_string(),
                         temp_c: Some(27.5), cycles: Some(42), voltage_mv: Some(3982), capacity_mah: Some(1110),
                         design_mah: Some(1136), age_pct: Some(97), minutes_left: Some(5520), usb: false };
    }
    // The driver reports a bit more than 100 % while charging.
    let usb = get_str(POWERD, "battStateInfo").is_some_and(|s| s.contains("\"usb\":true"));
    // `capacity` is in mAh, `charge_full_design` in µAh; `temp` in tenths of a °F.
    Battery {
        level: sysfs_num("capacity").or_else(|| get_int(POWERD, "battLevel")).map(|l| l.clamp(0, 100) as u32),
        status: sysfs("status").or_else(|| get_int(POWERD, "isCharging")
                                   .map(|c| if c != 0 { "Charging" } else { "Discharging" }.to_string()))
                               .unwrap_or_default(),
        health: sysfs("health").unwrap_or_default(),
        temp_c: sysfs_num("temp").map(|t| (t as f32 / 10.0 - 32.0) * 5.0 / 9.0),
        cycles: sysfs_num("cycle_count").map(|c| c as u32),
        voltage_mv: sysfs_num("voltage_now").map(|v| v as u32),
        capacity_mah: sysfs_num("charge_full").map(|c| c as u32),
        design_mah: sysfs_num("charge_full_design").map(|c| (c / 1000) as u32),
        age_pct: sysfs_num("age").filter(|&a| a > 0 && a <= 120).map(|a| a as u32),
        minutes_left: sysfs_num("time_to_empty_avg").filter(|&m| m > 0 && m < 60 * 24 * 60).map(|m| m as u32),
        usb,
    }
}

// ---------------------------------------------------------------- Wi-Fi

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WifiStatus {
    pub enabled: bool,
    /// wifid's `cmState`: CONNECTED, CONNECTING, READY (on, not connected), NA (off)…
    pub state: String,
    pub essid: Option<String>,
    pub signal: Option<u32>,
}

impl WifiStatus {
    pub fn connected(&self) -> bool {
        self.state == "CONNECTED"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub essid: String,
    pub secured: bool,
    pub known: bool,
    pub signal: u32,
    pub signal_max: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub netid: i64,
    pub essid: String,
}

pub fn wifi_status() -> WifiStatus {
    if fake() {
        let f = fake_device();
        let state = if !f.wifi { "NA" } else if f.connected.is_some() { "CONNECTED" } else { "READY" };
        return WifiStatus { enabled: f.wifi, state: state.to_string(), essid: f.connected.clone(), signal: Some(5) };
    }
    let enabled = get_int(WIFID, "enable").is_some_and(|v| v != 0);
    let state = get_str(WIFID, "cmState").unwrap_or_default();
    // wifid's `currentEssid` is a hash property: wpa_supplicant knows it too.
    let essid = if state == "CONNECTED" || state == "CONNECTING" {
        run("wpa_cli", &["-i", "wlan0", "status"])
            .and_then(|s| s.lines().find_map(|l| l.strip_prefix("ssid=").map(str::to_string)))
    } else {
        None
    };
    let signal = get_str(WIFID, "signalStrength")
        .and_then(|s| s.split('/').next().and_then(|n| n.trim().parse().ok()));
    WifiStatus { enabled, state, essid, signal }
}

/// False when wifid refused.
pub fn set_wifi(on: bool) -> bool {
    if fake() {
        let mut f = fake_device();
        if !f.refuses {
            f.wifi = on;
            f.connected = on.then(|| "TitosX_5G".to_string());
        }
        return !f.refuses;
    }
    set_int(WIFID, "enable", on as i64)
}

/// Asks wifid for a new scan (its results come a few seconds later).
pub fn start_scan() {
    if fake() {
        return;
    }
    set_str(WIFID, "scan", "");
}

/// The networks around, strongest first, each name once.
pub fn scan_results() -> Vec<Network> {
    let mut networks: Vec<Network> = if fake() {
        let f = fake_device();
        if !f.wifi {
            return Vec::new();
        }
        let known = |n: &str| f.profiles.iter().any(|p| p.1 == n);
        [("TitosX_5G", true, 5), ("TitosX_2.4G", true, 4), ("Home", true, 4), ("Office", true, 3), ("Cafe Sach", false, 2)]
            .iter().map(|&(n, s, sig)| Network { essid: n.to_string(), secured: s, known: known(n), signal: sig, signal_max: 5 })
            .collect()
    } else {
        hash_prop(WIFID, "scanList", "{}").unwrap_or_default().into_iter().filter_map(|h| {
            let essid = h.get("essid")?.clone();
            (!essid.is_empty()).then(|| Network {
                secured: h.get("secured").is_some_and(|v| v == "yes"),
                known: h.get("known").is_some_and(|v| v == "yes"),
                signal: h.get("signal").and_then(|v| v.parse().ok()).unwrap_or(0),
                signal_max: h.get("signal_max").and_then(|v| v.parse().ok()).unwrap_or(5),
                essid,
            })
        }).collect()
    };
    networks.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.essid.cmp(&b.essid)));
    networks.dedup_by(|a, b| a.essid == b.essid);
    networks
}

/// The saved networks (their passwords are never read out of the hashes).
pub fn profiles() -> Vec<Profile> {
    if fake() {
        return fake_device().profiles.iter().map(|(id, n)| Profile { netid: *id, essid: n.clone() }).collect();
    }
    let mut profiles: Vec<Profile> = hash_prop(WIFID, "profileData", "{}").unwrap_or_default().into_iter().filter_map(|h| {
        Some(Profile { netid: h.get("netid")?.parse().ok()?, essid: h.get("essid")?.clone() })
    }).collect();
    profiles.sort_by(|a, b| a.essid.to_lowercase().cmp(&b.essid.to_lowercase()));
    profiles
}

/// Connects to a saved network.
pub fn connect(essid: &str) -> bool {
    if fake() {
        let mut f = fake_device();
        f.wifi = true;
        f.connected = Some(essid.to_string());
        return true;
    }
    set_str(WIFID, "cmConnect", essid)
}

/// Characters the hash array syntax of `lipc-hash-prop` can't carry in a string.
pub fn unsupported_char(text: &str) -> Option<char> {
    text.chars().find(|&c| c == '"' || c == '\\' || c.is_control())
}

/// Saves a network (as KOReader does: `createProfile`), then connects to it.
pub fn add_network(essid: &str, password: Option<&str>) -> Result<(), String> {
    if let Some(c) = unsupported_char(essid).or_else(|| password.and_then(unsupported_char)) {
        return Err(format!("The character {:?} isn't supported.", c));
    }
    if fake() {
        let mut f = fake_device();
        let id = f.profiles.iter().map(|p| p.0).max().unwrap_or(0) + 1;
        if !f.profiles.iter().any(|p| p.1 == essid) {
            f.profiles.push((id, essid.to_string()));
        }
        f.connected = Some(essid.to_string());
        return Ok(());
    }
    let input = match password {
        Some(psk) => format!("{{ essid = \"{}\", secured = \"yes\", psk = \"{}\", store_nw_user_pref = (1) }}", essid, psk),
        None => format!("{{ essid = \"{}\", secured = \"no\", store_nw_user_pref = (1) }}", essid),
    };
    hash_prop_within(SLOW_ANSWER, WIFID, "createProfile", &input).ok_or_else(|| "wifid refused the network.".to_string())?;
    connect(essid).then_some(()).ok_or_else(|| "Can't connect.".to_string())
}

pub fn forget(netid: i64) -> bool {
    if fake() {
        let mut f = fake_device();
        if let Some(i) = f.profiles.iter().position(|p| p.0 == netid) {
            let (_, name) = f.profiles.remove(i);
            if f.connected.as_deref() == Some(name.as_str()) {
                f.connected = None;
            }
        }
        return true;
    }
    set_int(WIFID, "deleteProfile", netid)
}

/// What wifid knows of the connection (its diagnostic property `711`): label, value.
pub fn connection_info() -> Vec<(String, String)> {
    if fake() {
        return [("Network", "TitosX_5G"), ("Signal", "5/5"), ("Security", "WPA2-PSK"), ("Channel", "36"),
                ("IP address", "192.168.1.23"), ("Netmask", "255.255.255.0"), ("Gateway", "192.168.1.1"),
                ("DNS", "192.168.1.1"), ("Config", "DHCP"), ("MAC address", "B8:5F:98:00:00:00")]
            .iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    }
    let Some(text) = get_str(WIFID, "711") else { return Vec::new() };
    parse_connection_info(&text)
}

pub fn parse_connection_info(text: &str) -> Vec<(String, String)> {
    let keys = [("2.3 AP:", "Network"), ("Signal:", "Signal"), ("Security:", "Security"), ("Channel:", "Channel"),
                ("IP :", "IP address"), ("Netmask :", "Netmask"), ("Gateway :", "Gateway"), ("DNS :", "DNS"),
                ("Config :", "Config"), ("2.1 MAC:", "MAC address")];
    let mut info = Vec::new();
    for (key, label) in keys {
        let found = text.lines().find_map(|line| {
            let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
            let i = line.find(key)?;
            Some(line[i + key.len()..].trim().to_string())
        });
        if let Some(mut value) = found {
            if label == "Network" {
                // `Titos (3c:a7:ae:bb:61:3c)`: the name only.
                if let Some(i) = value.rfind(" (") {
                    value.truncate(i);
                }
            }
            let value = value.trim_end_matches(',').trim().to_string();
            if !value.is_empty() {
                info.push((label.to_string(), value));
            }
        }
    }
    info
}

// ---------------------------------------------------------------- Bluetooth

// Amazon's stack (docs/bluetooth.md): btfd starts btd, audiomgrd and the BSA server when
// the radio goes on, and stops them all with it. The same steps as the Bluetooth tile of
// Titos' quick settings, so either one turns it on and off.
const BTFD: &str = "com.lab126.btfd";
const AUDIOMGRD: &str = "com.lab126.audiomgrd";
/// The BSA server's pairings: still readable with the radio off.
const BT_DEVICES: &str = "/var/local/zbluetooth/bt_devices.xml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtDevice {
    pub name: String,
    pub address: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BtStatus {
    pub available: bool,
    pub on: bool,
    /// The connected device's name, once the audio route is up.
    pub connected: Option<String>,
}

pub fn bt_available() -> bool {
    fake() || Path::new("/etc/upstart/btfd.conf").exists()
}

// Read from /proc: nothing to spawn while it's off.
fn btfd_running() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else { return false };
    entries.flatten().any(|e| {
        e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            && fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "btfd")
    })
}

fn bt_audio_device() -> Option<String> {
    if get_int(AUDIOMGRD, "audioOutputConnected") != Some(1) {
        return None;
    }
    get_str(BTFD, "BTconnectedDevName").filter(|n| !n.is_empty())
}

pub fn bt_status() -> BtStatus {
    if fake() {
        let f = fake_device();
        let connected = f.bt_connected.as_ref()
            .and_then(|a| f.bt_paired.iter().find(|p| &p.0 == a)).map(|p| p.1.clone());
        return BtStatus { available: true, on: f.bt, connected };
    }
    if !bt_available() {
        return BtStatus::default();
    }
    // `BTstate`: 1 the radio is on, 2 a device is connected too.
    let on = btfd_running() && get_int(BTFD, "BTstate").is_some_and(|s| s > 0);
    BtStatus { available: true, on, connected: if on { bt_audio_device() } else { None } }
}

/// Turns the radio on or off. Blocks for several seconds: call it from a thread.
/// Turned on, paired headphones reconnect by themselves: returns their name.
pub fn bt_set(on: bool) -> Result<Option<String>, String> {
    if fake() {
        thread::sleep(Duration::from_millis(800));
        let mut f = fake_device();
        f.bt = on;
        f.bt_connected = if on { f.bt_paired.first().map(|p| p.0.clone()) } else { None };
        let name = f.bt_paired.first().filter(|_| on).map(|p| p.1.clone());
        return Ok(name);
    }
    if !on {
        if btfd_running() {
            set_str_slowly(BTFD, "BTenable", "0:1");
            run_within(Duration::from_secs(30), "stop", &["btfd"]);
        }
        return Ok(None);
    }
    if !btfd_running() && run_within(Duration::from_secs(30), "start", &["btfd"]).is_none() {
        return Err("Can't start Bluetooth (btfd).".to_string());
    }
    // btfd answers on lipc a moment after it started.
    let deadline = Instant::now() + Duration::from_secs(10);
    while get_str(BTFD, "BTstate").is_none() {
        if Instant::now() >= deadline {
            return Err("Bluetooth (btfd) doesn't answer.".to_string());
        }
        thread::sleep(Duration::from_millis(500));
    }
    if !set_str_slowly(BTFD, "BTenable", "1:1") {
        return Err("Can't turn the Bluetooth radio on.".to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline {
        if let Some(name) = bt_audio_device() {
            return Ok(Some(name));
        }
        thread::sleep(Duration::from_secs(1));
    }
    Ok(None)
}

fn bt_from_hash(h: &BTreeMap<String, String>) -> Option<BtDevice> {
    let address = h.get("bd_address")?.trim().to_string();
    if address.is_empty() {
        return None;
    }
    let name = h.get("bd_name").map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(&address).to_string();
    Some(BtDevice {
        name,
        address,
        paired: h.get("is_paired").is_some_and(|v| v == "1"),
        connected: h.get("is_connected").is_some_and(|v| v == "1"),
    })
}

/// The pairings in the BSA server's file (`<bd_addr>A0:0C:…:13:</bd_addr>`, `<device_name>`).
pub fn parse_bt_devices(xml: &str) -> Vec<BtDevice> {
    let tag = |block: &str, name: &str| -> Option<String> {
        let open = format!("<{}>", name);
        let start = block.find(&open)? + open.len();
        let end = block[start..].find("</")? + start;
        Some(block[start..end].trim().to_string())
    };
    xml.split("<device ").skip(1).filter_map(|block| {
        let address = tag(block, "bd_addr")?.trim_end_matches(':').to_uppercase();
        if address.is_empty() {
            return None;
        }
        let name = tag(block, "device_name").filter(|n| !n.is_empty()).unwrap_or_else(|| address.clone());
        Some(BtDevice { name, address, paired: true, connected: false })
    }).collect()
}

/// The paired devices, the connected one first.
pub fn bt_paired() -> Vec<BtDevice> {
    let mut devices = if fake() {
        let f = fake_device();
        f.bt_paired.iter().map(|(a, n)| BtDevice { name: n.clone(), address: a.clone(), paired: true,
                                                    connected: f.bt && f.bt_connected.as_ref() == Some(a) }).collect()
    } else if btfd_running() {
        hash_prop(BTFD, "ListPaired", "{}").unwrap_or_default().iter().filter_map(bt_from_hash).collect()
    } else {
        fs::read_to_string(BT_DEVICES).map(|x| parse_bt_devices(&x)).unwrap_or_default()
    };
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    devices
}

/// Searches for audio devices (headphones, speakers) around, for a few seconds.
/// Returns those not paired yet.
pub fn bt_scan() -> Vec<BtDevice> {
    if fake() {
        thread::sleep(Duration::from_secs(2));
        let f = fake_device();
        if !f.bt {
            return Vec::new();
        }
        return [("Sony WH-1000XM4", "38:18:4C:12:34:56"), ("JBL Flip 5", "F8:DF:15:AB:CD:EF")].iter()
            .filter(|(_, a)| !f.bt_paired.iter().any(|p| p.0 == *a))
            .map(|(n, a)| BtDevice { name: n.to_string(), address: a.to_string(), paired: false, connected: false })
            .collect();
    }
    set_int(BTFD, "DiscoverA2DP", 1);
    thread::sleep(Duration::from_secs(8));
    let mut found: Vec<BtDevice> = hash_prop(BTFD, "ListDiscovered", "{}").unwrap_or_default().iter()
        .filter_map(bt_from_hash).filter(|d| !d.paired).collect();
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found.dedup_by(|a, b| a.address == b.address);
    found
}

/// Waits until the audio route is up: the device's name.
fn bt_wait_audio(secs: u64) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if let Some(name) = bt_audio_device() {
            return Some(name);
        }
        thread::sleep(Duration::from_secs(1));
    }
    None
}

/// Connects a paired device. Blocks until its audio route is up (or 20 s).
pub fn bt_connect(address: &str) -> Result<String, String> {
    if fake() {
        thread::sleep(Duration::from_secs(1));
        let mut f = fake_device();
        f.bt_connected = Some(address.to_string());
        return f.bt_paired.iter().find(|p| p.0 == address).map(|p| p.1.clone()).ok_or_else(|| "Not paired.".to_string());
    }
    if !set_str_slowly(BTFD, "Connect", address) {
        return Err("Bluetooth refused to connect.".to_string());
    }
    bt_wait_audio(20).ok_or_else(|| "The device didn't connect: is it on and nearby?".to_string())
}

/// Pairs a device found by `bt_scan` (no code to confirm: btfd accepts), then connects it.
pub fn bt_pair(address: &str, name: &str) -> Result<String, String> {
    if fake() {
        thread::sleep(Duration::from_secs(2));
        let mut f = fake_device();
        if !f.bt_paired.iter().any(|p| p.0 == address) {
            f.bt_paired.push((address.to_string(), name.to_string()));
        }
        f.bt_connected = Some(address.to_string());
        return Ok(name.to_string());
    }
    if !set_str_slowly(BTFD, "Bond", address) {
        return Err(format!("Couldn't pair with {}.", name));
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // Some devices connect right after pairing.
        if let Some(connected) = bt_audio_device() {
            return Ok(connected);
        }
        if bt_paired().iter().any(|d| d.address.eq_ignore_ascii_case(address)) {
            break;
        }
        if Instant::now() >= deadline {
            return Err(format!("Couldn't pair with {}: put it in pairing mode.", name));
        }
        thread::sleep(Duration::from_secs(1));
    }
    bt_connect(address)
}

pub fn bt_disconnect(address: &str) {
    if fake() {
        fake_device().bt_connected = None;
        return;
    }
    set_str(BTFD, "Disconnect", address);
}

/// Removes a pairing (disconnecting the device first).
pub fn bt_forget(address: &str) -> bool {
    if fake() {
        let mut f = fake_device();
        f.bt_paired.retain(|p| p.0 != address);
        if f.bt_connected.as_deref() == Some(address) {
            f.bt_connected = None;
        }
        return true;
    }
    if bt_paired().iter().any(|d| d.connected && d.address.eq_ignore_ascii_case(address)) {
        set_str(BTFD, "Disconnect", address);
        thread::sleep(Duration::from_secs(1));
    }
    set_str_slowly(BTFD, "Unbond", address)
}

// ---------------------------------------------------------------- Storage

#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub total: u64,
    pub used: u64,
    pub free: u64,
}

/// Bytes on the file system holding `path`.
pub fn usage(path: &str) -> Option<Usage> {
    // -P: one line per file system (no wrapping after a long device name), fixed columns.
    parse_df(&run_within(Duration::from_secs(30), "df", &["-kP", path])?)
}

/// `df -kP`'s output: a header, then device, 1024-blocks, used, available, capacity, mount.
pub fn parse_df(text: &str) -> Option<Usage> {
    let line = text.lines().nth(1)?;
    let f: Vec<&str> = line.split_whitespace().collect();
    let n = |i: usize| f.get(i)?.parse::<u64>().ok().map(|k| k * 1024);
    Some(Usage { total: n(1)?, used: n(2)?, free: n(3)? })
}

/// Bytes under `path` (0 when it doesn't exist).
pub fn du(path: &str) -> u64 {
    if !Path::new(path).exists() {
        return 0;
    }
    // A large library takes a while on the Kindle's flash.
    run_within(Duration::from_secs(120), "du", &["-sk", path]).and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok()).map_or(0, |k| k * 1024)
}

/// Empties the folder `path`. In the emulator, nothing: the paths are the Kindle's.
pub fn remove_dir_contents(path: &str) {
    if fake() {
        return;
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                fs::remove_dir_all(&p).ok();
            } else {
                fs::remove_file(&p).ok();
            }
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{} B", bytes)
    }
}

// ---------------------------------------------------------------- System

/// Titos' script that switches the USB cable between SSH and the drive (Tools → SSH in Titos).
const USB_SSH: &str = "/var/local/titos/scripts/usb-ssh.sh";

/// The USB cable carries SSH (USB networking) rather than the drive (Mass Storage).
pub fn usb_ssh() -> bool {
    if fake() {
        return fake_device().usb_ssh;
    }
    get_int(VOLUMD, "useUsbForNetwork") == Some(1)
}

/// Switches the USB cable to SSH or to the drive (`drive`: `off` would leave it only charging).
/// It replugs the gadget: a few seconds. Both need the cable in.
pub fn set_usb_ssh(on: bool) -> Result<(), String> {
    if fake() {
        fake_device().usb_ssh = on;
        return Ok(());
    }
    if !std::path::Path::new(USB_SSH).exists() {
        return Err("Titos' usb-ssh.sh is missing: deploy Titos.".to_string());
    }
    run_script(&[USB_SSH, if on { "on" } else { "drive" }]).then_some(())
        .ok_or_else(|| "Couldn't switch the USB mode.".to_string())
}

/// Titos' script that makes it open when the Kindle starts, or not (/mnt/us/emergency.sh's block,
/// the Paperwhite's upstart job).
const AUTOSTART: &str = "/var/local/titos/scripts/autostart.sh";
/// autostart.sh's exit status 3 (`POWER_MIN` there).
const AUTOSTART_POWER: &str = "Plug the Kindle into its charger (or charge it to 30%), then try again.";
/// Left by older installers, whose first start of Settings asked about opening at startup:
/// Settings turns it on.
const WELCOME: &str = "/var/local/titos/.welcome";

/// Titos opens by itself when the Kindle starts (the installer turns it on, except on the
/// Paperwhite 12, where that writes the root file system: asked for there).
pub fn autostart() -> bool {
    if fake() {
        return fake_device().autostart;
    }
    run("sh", &[AUTOSTART, "status"]).is_some()
}

/// Slow the first time on the Paperwhite 12 (the root file system is written): on a thread.
pub fn set_autostart(on: bool) -> Result<(), String> {
    if fake() {
        let mut f = fake_device();
        if f.refuses {
            return Err(AUTOSTART_POWER.to_string());
        }
        f.autostart = on;
        return Ok(());
    }
    if !std::path::Path::new(AUTOSTART).exists() {
        return Err("Titos' autostart.sh is missing: update Titos.".to_string());
    }
    match script_status(&[AUTOSTART, if on { "on" } else { "off" }]) {
        Some(0) => Ok(()),
        // Nothing was written: neither on the charger nor charged enough.
        Some(3) => Err(AUTOSTART_POWER.to_string()),
        _ => Err("Couldn't change how Titos starts (details: Titos' info.log).".to_string()),
    }
}

/// Left by autostart.sh when `mntroot ro` failed after it wrote the Paperwhite's upstart job.
const ROOTFS_WARN: &str = "/var/local/titos/rootfs-writable";

/// The root file system is mounted writable now (it is read-only but for the moment something
/// is written to it), or autostart.sh said it couldn't make it read-only again. Left writable,
/// a freeze or a hard power-off can damage it, and the Kindle then never starts again
/// (docs/pw12/PORT.md §8): a restart makes it read-only.
pub fn rootfs_writable() -> bool {
    if fake() {
        return std::env::var("SETTINGS_ROOTFS_RW").is_ok_and(|v| v == "1");
    }
    // The last line for `/` is the real root (over `rootfs`).
    let rw = fs::read_to_string("/proc/mounts").ok()
        .and_then(|text| text.lines().filter_map(|l| {
            let mut f = l.split_whitespace();
            let (_, mount, _, opts) = (f.next()?, f.next()?, f.next()?, f.next()?);
            (mount == "/").then(|| opts.split(',').next() == Some("rw"))
        }).last());
    if std::path::Path::new(ROOTFS_WARN).exists() {
        // Read-only again (the restart asked for): the warning is over, and only autostart.sh's
        // next rootfs write would have taken it away.
        if rw == Some(false) {
            fs::remove_file(ROOTFS_WARN).ok();
            return false;
        }
        return true;
    }
    rw.unwrap_or(false)
}

/// Amazon's updates can't install themselves: their programs renamed away (Jobman's "Disable
/// OTA Updates": `/usr/bin/otaupd` and `/usr/bin/otav3` become `.bck`). An update applied over a
/// jailbroken root file system can leave the Kindle unable to start.
pub fn ota_blocked() -> bool {
    if fake() {
        return true;
    }
    !["/usr/bin/otaupd", "/usr/bin/otav3"].iter().any(|p| std::path::Path::new(p).exists())
}

/// An older installer left its welcome: once. In the emulator, with
/// `SETTINGS_WELCOME=1`.
pub fn take_welcome() -> bool {
    if fake() {
        return std::env::var("SETTINGS_WELCOME").is_ok_and(|v| v == "1");
    }
    std::fs::remove_file(WELCOME).is_ok()
}

pub fn usb_drive_mode() -> bool {
    !fake() && get_int(VOLUMD, "driveModeState").is_some_and(|v| v != 0)
}

pub fn ssh_running() -> bool {
    if fake() {
        return true;
    }
    run("pidof", &["dropbearmulti"]).is_some_and(|s| !s.trim().is_empty())
        || run("pidof", &["dropbear"]).is_some_and(|s| !s.trim().is_empty())
}

pub fn ip_address() -> Option<String> {
    if fake() {
        return Some("192.168.1.23".to_string());
    }
    let text = run("ifconfig", &["wlan0"])?;
    text.split_whitespace().find_map(|w| w.strip_prefix("addr:").map(str::to_string))
        .filter(|a| !a.is_empty())
}

pub fn firmware() -> String {
    fs::read_to_string("/etc/prettyversion.txt").ok()
        .and_then(|s| s.split_whitespace().nth(1).map(str::to_string))
        .unwrap_or_else(|| if fake() { "5.18.2".to_string() } else { "?".to_string() })
}

pub fn uptime() -> String {
    let secs = fs::read_to_string("/proc/uptime").ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) as u64;
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if d > 0 { format!("{} d {} h", d, h) } else { format!("{} h {} min", h, m) }
}

pub fn memory() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| text.lines().find_map(|l| {
        l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok()
    });
    let total = field("MemTotal:")?;
    let available = field("MemAvailable:").or_else(|| Some(field("MemFree:")? + field("Cached:")?))?;
    Some((total * 1024, available * 1024))
}

pub fn mac_address() -> Option<String> {
    if fake() {
        return Some("B8:5F:98:00:00:00".to_string());
    }
    get_str(WIFID, "macAddress")
}

/// Sets the clock from the network (SNTP), then the hardware clock (kept in UTC).
pub fn sync_time() -> Result<(), String> {
    if fake() {
        return Ok(());
    }
    let servers = ["pool.ntp.org", "time.google.com", "time.cloudflare.com"];
    for server in servers {
        let ok = Command::new("ntpdate").args(["-u", server]).stdout(Stdio::null()).stderr(Stdio::null())
                         .status().is_ok_and(|s| s.success());
        if ok {
            run_local_time("hwclock", &["-u", "-w"]);
            return Ok(());
        }
    }
    Err("No time server answered (is Wi-Fi on?).".to_string())
}

// ---------------------------------------------------------------- Time zone

/// Zones offered: name, POSIX TZ string (with its daylight saving rules).
pub const ZONES: &[(&str, &str)] = &[
    ("Pacific/Honolulu", "HST10"),
    ("America/Anchorage", "AKST9AKDT,M3.2.0,M11.1.0"),
    ("America/Los_Angeles", "PST8PDT,M3.2.0,M11.1.0"),
    ("America/Denver", "MST7MDT,M3.2.0,M11.1.0"),
    ("America/Chicago", "CST6CDT,M3.2.0,M11.1.0"),
    ("America/New_York", "EST5EDT,M3.2.0,M11.1.0"),
    ("America/Sao_Paulo", "<-03>3"),
    ("Atlantic/Azores", "<-01>1<+00>,M3.5.0/0,M10.5.0/1"),
    ("UTC", "UTC0"),
    ("Europe/London", "GMT0BST,M3.5.0/1,M10.5.0"),
    ("Europe/Paris", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Berlin", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Athens", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
    ("Europe/Moscow", "MSK-3"),
    ("Asia/Dubai", "<+04>-4"),
    ("Asia/Karachi", "PKT-5"),
    ("Asia/Kolkata", "IST-5:30"),
    ("Asia/Dhaka", "<+06>-6"),
    ("Asia/Bangkok", "<+07>-7"),
    ("Asia/Ho_Chi_Minh", "<+07>-7"),
    ("Asia/Jakarta", "WIB-7"),
    ("Asia/Singapore", "<+08>-8"),
    ("Asia/Shanghai", "CST-8"),
    ("Asia/Manila", "PST-8"),
    ("Asia/Seoul", "KST-9"),
    ("Asia/Tokyo", "JST-9"),
    ("Australia/Brisbane", "AEST-10"),
    ("Australia/Sydney", "AEST-10AEDT,M10.1.0,M4.1.0/3"),
    ("Pacific/Auckland", "NZST-12NZDT,M9.5.0,M4.1.0/3"),
];

const TZ_FILE: &str = "/var/local/system/tz";
const TZ_VAR: &str = "/var/local/system/tzVar";

/// The zone's name (`KINDLE_TZ` in `tzVar`, as the Amazon UI keeps it).
pub fn time_zone() -> String {
    if fake() {
        return FAKE_ZONE.lock().map(|z| z.clone()).unwrap_or_default();
    }
    fs::read_to_string(TZ_VAR).ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("KINDLE_TZ=").map(|v| v.trim().to_string())))
        .unwrap_or_else(|| "UTC".to_string())
}

static FAKE_ZONE: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new("Asia/Ho_Chi_Minh".to_string()));

/// The UTC offset of a POSIX TZ string's standard time, in seconds east of UTC.
pub fn posix_offset(tz: &str) -> i32 {
    let rest = if let Some(r) = tz.strip_prefix('<') {
        r.split_once('>').map_or("", |(_, r)| r)
    } else {
        tz.trim_start_matches(|c: char| c.is_ascii_alphabetic())
    };
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '+' || c == '-')).unwrap_or(rest.len());
    let s = &rest[..end];
    let (sign, s) = match s.strip_prefix('-') {
        Some(s) => (1, s),
        None => (-1, s.trim_start_matches('+')),
    };
    let mut parts = s.split(':').map(|p| p.parse::<i32>().unwrap_or(0));
    let (h, m) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    sign * (h * 3600 + m * 60)
}

pub fn offset_label(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let s = seconds.abs();
    if s % 3600 == 0 {
        format!("GMT{}{}", sign, s / 3600)
    } else {
        format!("GMT{}{}:{:02}", sign, s / 3600, s % 3600 / 60)
    }
}

/// A TZif (version 2) file with no transitions: one local time type, and the POSIX
/// string in the footer for the daylight saving rules. The C library reads the footer;
/// the system's zoneinfo (absent on the Kindle) isn't needed.
pub fn tzif(tz: &str) -> Vec<u8> {
    let offset = posix_offset(tz);
    let abbr = format!("{}\0", offset_label(offset).replace("GMT", "UTC"));
    let block = |out: &mut Vec<u8>| {
        // ttinfo: utoff (i32), isdst, desigidx.
        out.extend_from_slice(&offset.to_be_bytes());
        out.push(0);
        out.push(0);
        out.extend_from_slice(abbr.as_bytes());
    };
    let header = |out: &mut Vec<u8>| {
        out.extend_from_slice(b"TZif2");
        out.extend_from_slice(&[0u8; 15]);
        // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt.
        for n in [0u32, 0, 0, 0, 1, abbr.len() as u32] {
            out.extend_from_slice(&n.to_be_bytes());
        }
    };
    let mut out = Vec::new();
    header(&mut out);
    block(&mut out);
    header(&mut out);
    block(&mut out);
    out.extend_from_slice(format!("\n{}\n", tz).as_bytes());
    out
}

pub fn set_time_zone(name: &str) -> Result<(), String> {
    let Some(&(_, tz)) = ZONES.iter().find(|z| z.0 == name) else { return Err("Unknown zone.".to_string()) };
    if fake() {
        *FAKE_ZONE.lock().map_err(|e| e.to_string())? = name.to_string();
        return Ok(());
    }
    write_zone(Path::new(TZ_FILE), Path::new(TZ_VAR), name, tz)
}

/// Writes the zone's TZif file and its name, each atomically (`conf::write_atomic`), so
/// neither is ever left half-written. If the name can't be written, the old TZif file
/// is put back: the two never disagree. The first time, the Amazon UI's TZif file is
/// kept as `<tz_file>.orig`.
fn write_zone(tz_file: &Path, tz_var: &Path, name: &str, tz: &str) -> Result<(), String> {
    let old = fs::read(tz_file).ok();
    let mut backup = tz_file.as_os_str().to_os_string();
    backup.push(".orig");
    let backup = PathBuf::from(backup);
    if let Some(old) = &old {
        if !backup.exists() {
            crate::conf::write_atomic(&backup, old).ok();
        }
    }
    let fail = |path: &Path, e: std::io::Error| format!("Can't write {}: {}.", path.display(), e);
    crate::conf::write_atomic(tz_file, &tzif(tz)).map_err(|e| fail(tz_file, e))?;
    if let Err(e) = crate::conf::write_atomic(tz_var, format!("KINDLE_TZ={}\n", name).as_bytes()) {
        if let Some(old) = &old {
            crate::conf::write_atomic(tz_file, old).ok();
        }
        return Err(fail(tz_var, e));
    }
    Ok(())
}

/// The current zone's offset now, in seconds east of UTC (from `date +%z`).
pub fn current_offset() -> i32 {
    if fake() {
        let name = time_zone();
        return ZONES.iter().find(|z| z.0 == name).map_or(0, |z| posix_offset(z.1));
    }
    run_local_time("date", &["+%z"]).map_or(0, |s| {
        let s = s.trim();
        let sign = if s.starts_with('-') { -1 } else { 1 };
        let digits = s.trim_start_matches(['+', '-']);
        let (h, m) = (digits.get(..2).and_then(|h| h.parse::<i32>().ok()).unwrap_or(0),
                      digits.get(2..4).and_then(|m| m.parse::<i32>().ok()).unwrap_or(0));
        sign * (h * 3600 + m * 60)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_written_atomically() {
        let dir = std::env::temp_dir().join(format!("settings-zone-{}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        fs::create_dir_all(&dir).unwrap();
        let (tz, var) = (dir.join("tz"), dir.join("tzVar"));
        fs::write(&tz, "amazon").unwrap();
        fs::write(&var, "KINDLE_TZ=Europe/London\n").unwrap();

        write_zone(&tz, &var, "Asia/Tokyo", "JST-9").unwrap();
        assert_eq!(fs::read(&tz).unwrap(), tzif("JST-9"));
        assert_eq!(fs::read_to_string(&var).unwrap(), "KINDLE_TZ=Asia/Tokyo\n");
        assert_eq!(fs::read_to_string(dir.join("tz.orig")).unwrap(), "amazon");
        // The backup is the Amazon UI's file, kept once.
        write_zone(&tz, &var, "Asia/Seoul", "KST-9").unwrap();
        assert_eq!(fs::read_to_string(dir.join("tz.orig")).unwrap(), "amazon");
        assert_eq!(fs::read(&tz).unwrap(), tzif("KST-9"));
        // No temporary files left.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);

        // The name can't be written: the TZif file goes back to what it was.
        let bad_var = dir.join("nope/tzVar");
        assert!(write_zone(&tz, &bad_var, "Asia/Manila", "PST-8").is_err());
        assert_eq!(fs::read(&tz).unwrap(), tzif("KST-9"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn df_portable_output() {
        let text = "Filesystem           1024-blocks    Used Available Capacity Mounted on\n\
                    /dev/mmcblk2p6          237487    112072    112308  50% /var/local\n";
        let u = parse_df(text).unwrap();
        assert_eq!((u.total, u.used, u.free), (237487 * 1024, 112072 * 1024, 112308 * 1024));
        // A numeric device name doesn't shift the columns.
        let u = parse_df("Filesystem 1024-blocks Used Available Capacity Mounted on\n42 10 4 6 40% /x\n").unwrap();
        assert_eq!((u.total, u.used, u.free), (10 * 1024, 4 * 1024, 6 * 1024));
        assert!(parse_df("Filesystem\n").is_none());
    }

    #[test]
    fn commands_have_a_deadline() {
        let start = Instant::now();
        assert_eq!(output(Command::new("sleep").arg("20"), None, Duration::from_millis(200)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
        // Stdout closed, still running.
        assert_eq!(output(Command::new("sh").args(["-c", "exec >&-; sleep 20"]), None, Duration::from_millis(200)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
        // More than a pipe holds, and input.
        let big = output(Command::new("head").args(["-c", "300000", "/dev/zero"]), None, ANSWER).unwrap();
        assert_eq!(big.len(), 300_000);
        assert_eq!(output(&mut Command::new("cat"), Some("{}"), ANSWER).as_deref(), Some("{}"));
        assert_eq!(output(&mut Command::new("false"), None, ANSWER), None);
    }

    #[test]
    fn hashes() {
        let text = "Hash Index: 0\n\tbssid = \"3c:a7\"\n\tessid = \"Titos\"\n\tknown = \"yes\"\n\tnetid = (2)\n\n\
                    Hash Index: 1\n\tessid = \"Duong Hien 2\"\n\tsignal = (1)\n";
        let h = parse_hashes(text);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0]["essid"], "Titos");
        assert_eq!(h[0]["netid"], "2");
        assert_eq!(h[1]["essid"], "Duong Hien 2");
        assert_eq!(h[1]["signal"], "1");
    }

    #[test]
    fn info_711() {
        let text = "********* 2- Connection *********\n2.1 MAC: B8:5F:98:3A:FE:BA\n2.2 Wireless: On(1)\n\
                    2.3 AP: Titos (3c:a7:ae:bb:61:3c)\n2.3.1   Signal: 5/5\n2.3.3   Security: WPA2-PSK\n\
                    2.3.4   Channel: 7\n4.1  IP        : 192.168.102.63\n4.2  Netmask   : 255.255.255.0\n\
                    4.4  Gateway   : 192.168.102.1\n4.5  Config    : DHCP\n4.6  DNS       : 192.168.102.1, \n";
        let info = parse_connection_info(text);
        let get = |k: &str| info.iter().find(|i| i.0 == k).map(|i| i.1.as_str());
        assert_eq!(get("Network"), Some("Titos"));
        assert_eq!(get("Signal"), Some("5/5"));
        assert_eq!(get("IP address"), Some("192.168.102.63"));
        assert_eq!(get("Gateway"), Some("192.168.102.1"));
        assert_eq!(get("DNS"), Some("192.168.102.1"));
        assert_eq!(get("MAC address"), Some("B8:5F:98:3A:FE:BA"));
    }

    #[test]
    fn offsets() {
        assert_eq!(posix_offset("<+07>-7"), 7 * 3600);
        assert_eq!(posix_offset("IST-5:30"), 5 * 3600 + 1800);
        assert_eq!(posix_offset("PST8PDT,M3.2.0,M11.1.0"), -8 * 3600);
        assert_eq!(posix_offset("UTC0"), 0);
        assert_eq!(offset_label(7 * 3600), "GMT+7");
        assert_eq!(offset_label(-(3 * 3600 + 1800)), "GMT-3:30");
    }

    #[test]
    fn tzif_layout() {
        let data = tzif("<+07>-7");
        assert!(data.starts_with(b"TZif2"));
        assert!(data.ends_with(b"\n<+07>-7\n"));
        // Header (44) + ttinfo (6) + "UTC+7\0" (6), twice, then the footer.
        assert_eq!(data.len(), 2 * (44 + 6 + 6) + 9);
    }

    #[test]
    fn bt_devices_xml() {
        let xml = "<X_BROADCOM_COM_BluetoothAdapter>\n  <bt_devices>\n    <device value = \"0\">\n\
                   <bd_addr>A0:0C:E2:01:79:13:</bd_addr>\n      <device_name>OpenFit 2 by Shokz</device_name>\n\
                   <link_key>B5:28:</link_key>\n    </device>\n    <device value = \"1\">\n\
                   <bd_addr>38:18:4c:12:34:56:</bd_addr>\n      <device_name></device_name>\n    </device>\n\
                   </bt_devices>\n</X_BROADCOM_COM_BluetoothAdapter>\n";
        let d = parse_bt_devices(xml);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].address, "A0:0C:E2:01:79:13");
        assert_eq!(d[0].name, "OpenFit 2 by Shokz");
        assert_eq!(d[1].name, "38:18:4C:12:34:56");
    }

    #[test]
    fn bt_hashes() {
        let text = "Hash Index: 0\n\tbd_name = \"OpenFit 2 by Shokz\"\n\tbd_address = \"A0:0C:E2:01:79:13\"\n\
                    \tclass_of_device = \"Audio/Video\"\n\trssi = (999)\n\tis_paired = (1)\n\tis_connected = (1)\n";
        let d: Vec<BtDevice> = parse_hashes(text).iter().filter_map(bt_from_hash).collect();
        assert_eq!(d, vec![BtDevice { name: "OpenFit 2 by Shokz".to_string(), address: "A0:0C:E2:01:79:13".to_string(),
                                      paired: true, connected: true }]);
    }

    #[test]
    fn hash_input_chars() {
        assert_eq!(unsupported_char("abc\"d"), Some('"'));
        assert_eq!(unsupported_char("123qwe!@#"), None);
    }
}
