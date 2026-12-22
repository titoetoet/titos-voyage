//! Titos' updates (docs/titos/UPDATE.md): look for a release (`latest.json`), download it to
//! /mnt/us, check it (size, sha256, minisign signature, the signed platform and build), then
//! hand it to titos.sh, which installs it once Titos has quit (`/tmp/titos_update`) and keeps the
//! version before it in `.prev`.
//!
//! The tarball is signed with the key in `deploy/titos-update.pub` (the secret one stays off the
//! repo, `mise run titos:release`): whoever controls the server still can't get anything else
//! installed. Nothing here is installed without the user saying so.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use fxhash::FxHashMap;
use minisign_verify::{PublicKey, Signature};
use serde::{Serialize, Deserialize};
use sha2::{Digest, Sha256};
use url::Url;
use crate::context::Context;
use crate::framebuffer::UpdateMode;
use crate::version;
use crate::view::{Event, EntryId, Hub, RenderData, RenderQueue, View, ViewId};
use crate::view::dialog::Dialog;

/// The keys a release may be signed with (the main one; a spare one can be added).
pub const PUBLIC_KEYS: &[&str] = &[include_str!("../../../deploy/titos-update.pub")];

/// titos.sh installs the tarball named here (its path, then its unpacked size in KB).
pub const REQUEST: &str = "/tmp/titos_update";
/// Settings → This Kindle → Software update / Previous version ("check", "previous"): read as
/// Titos starts (Settings quits back to Titos).
pub const MENU_REQUEST: &str = "/tmp/titos_software_update";
/// titos.sh puts back the version the last update replaced.
pub const ROLLBACK: &str = "/tmp/titos_rollback";
/// What titos.sh did: "updated", "update-failed", "rolled-back VERSION BUILD GIT".
pub const RESULT: &str = "/tmp/titos_update_result";
/// Written by titos.sh after an update, removed once the new Titos is up (in Titos' folder).
pub const PENDING: &str = ".update-pending";
/// While an update isn't confirmed ([`PENDING`]), titos.sh kills a Titos that has shown no sign
/// of life for 3 minutes: this file's content changing is that sign ([`still_starting`]).
pub const STARTING: &str = "/tmp/titos_starting";
/// What the last update kept of the version before it (in Titos' folder).
pub const PREVIOUS: &str = ".prev/.items";
/// When Titos last looked, the build it was told to skip, and the release being downloaded or
/// ready to install (in Titos' folder): starting an app quits Titos.
const STATE: &str = "update-state.json";
/// Downloads go to the user's storage: /var/local is small.
const DOWNLOADS: &str = "/mnt/us/.titos-update";
/// The automatic check: at most this often.
const CHECK_EVERY: i64 = 24 * 60 * 60;
/// After the Kindle is turned on (started, or woken from sleep): at most this often.
const WAKE_CHECK_EVERY: i64 = 60 * 60;
/// Free space kept on Titos' partition besides the new version (KB), as kindle-install.sh does.
const MARGIN_KB: u64 = 4096;
/// Below this, unplugged, Titos doesn't download nor install.
pub const MIN_BATTERY: f32 = 30.0;

/// `[update]` in titos.toml.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct UpdateSettings {
    /// Where the releases are: a folder (latest.json, beta.json in it) or a manifest's URL.
    /// Empty: no updates.
    pub url: String,
    /// "stable" (latest.json) or "beta" (beta.json).
    pub channel: String,
    /// Look for a new release when Wi-Fi comes on, at most once a day (never installs by itself).
    pub daily_check: bool,
}

/// Where Titos' releases are published (`mise run titos:publish`, TITOS_RELEASE_DEST in mise.toml).
pub const DEFAULT_URL: &str = "https://github.com/titoetoet/titos-voyage/releases/latest/download/";

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings { url: DEFAULT_URL.to_string(), channel: "stable".to_string(), daily_check: true }
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    build: u32,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    min_build: u32,
    packages: FxHashMap<String, Package>,
}

#[derive(Debug, Deserialize)]
struct Package {
    url: String,
    size: u64,
    sha256: String,
    minisig: String,
    /// KB once unpacked on the Kindle.
    #[serde(default)]
    unpacked: u64,
}

/// A release newer than this Titos, for this Kindle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Available {
    pub version: String,
    pub build: u32,
    pub notes: String,
    pub url: Url,
    pub minisig: Url,
    pub size: u64,
    pub sha256: String,
    pub unpacked_kb: u64,
}

impl Available {
    /// "0.4.0 (build 1234)".
    pub fn name(&self) -> String {
        format!("{} (build {})", self.version, self.build)
    }

    pub fn size_mb(&self) -> String {
        format!("{:.1} MB", self.size as f64 / 1_000_000.0)
    }

    fn file_name(&self) -> String {
        format!("titos-{}-b{}.tar.gz", self.version, self.build)
    }

    /// Its download, until it's whole and checked.
    fn part_name(&self) -> String {
        format!("{}.part", self.file_name())
    }
}

/// A downloaded and checked release, ready for titos.sh.
#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    pub available: Available,
    pub path: PathBuf,
    /// The text of its minisign signature: checked again before the install, without the network.
    pub signature: String,
}

/// What titos.sh did with the last request, read once when Titos starts.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Updated,
    Failed,
    /// It failed, and what it had installed couldn't all be put back.
    Broken,
    /// The version that was put back from.
    RolledBack { version: String, build: u32 },
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    last_check: i64,
    skip_build: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
}

/// The release the user asked for: what's left of it when Titos starts again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Pending {
    release: Available,
    /// Its signature, once it's downloaded and checked; still downloading otherwise.
    #[serde(default)]
    signature: Option<String>,
    /// When the user was last told that it's ready to install.
    #[serde(default)]
    told: i64,
}

/// What `Pending` comes to when Titos starts.
#[derive(Debug, PartialEq)]
enum Left {
    Ready(Ready),
    /// Cut off by Titos quitting: it goes on where it stopped.
    Unfinished(Available),
}

impl Pending {
    /// `None`: this Titos (`current`) is as new, or the download is gone (or isn't whole).
    /// The rest is checked before the install.
    fn left(self, dir: &Path, current: u32) -> Option<Left> {
        if self.release.build <= current {
            return None;
        }
        let Some(signature) = self.signature else { return Some(Left::Unfinished(self.release)) };
        let path = dir.join(self.release.file_name());
        fs::metadata(&path).is_ok_and(|m| m.len() == self.release.size)
            .then_some(Left::Ready(Ready { available: self.release, path, signature }))
    }
}

/// The checks (in their threads) and the main loop both change it.
static STATE_LOCK: Mutex<()> = Mutex::new(());

fn read_state() -> State {
    read_state_in(Path::new("."))
}

fn read_state_in(dir: &Path) -> State {
    fs::read_to_string(dir.join(STATE)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn change_state(change: impl FnOnce(&mut State)) {
    change_state_in(Path::new("."), change)
}

fn change_state_in(dir: &Path, change: impl FnOnce(&mut State)) {
    let _lock = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = read_state_in(dir);
    change(&mut state);
    let written = serde_json::to_vec(&state).map_err(anyhow::Error::from)
        .and_then(|buf| crate::feeds::write_atomically(&dir.join(STATE), &buf));
    if let Err(e) = written {
        eprintln!("Can't save {}: {:#}.", STATE, e);
    }
}

/// The manifest's URL for these settings.
pub fn manifest_url(settings: &UpdateSettings) -> Result<Url, String> {
    let base = settings.url.trim();
    if base.is_empty() {
        return Err("Updates aren't set up: [update] url in titos.toml.".to_string());
    }
    if base.ends_with(".json") {
        return Url::parse(base).map_err(|e| format!("Bad update URL: {}.", e));
    }
    let base = if base.ends_with('/') { base.to_string() } else { format!("{}/", base) };
    let file = if settings.channel == "beta" { "beta.json" } else { "latest.json" };
    Url::parse(&base).and_then(|u| u.join(file)).map_err(|e| format!("Bad update URL: {}.", e))
}

/// Small files (the manifest, a signature) through curl, as the rest of Titos does.
fn fetch(url: &Url, max: u64) -> Result<Vec<u8>, String> {
    let mut command = Command::new("curl");
    command.args(["-fsSL", "--max-time", "30", "--proto", "=https,http", "--max-filesize", &max.to_string()])
           .arg(url.as_str());
    let output = ui::net::output_within(&mut command, max)
        .map_err(|e| format!("Can't run curl: {}.", e))?
        .ok_or_else(|| "Bad answer from the update server: too large.".to_string())?;
    if !output.status.success() {
        return Err(format!("Can't reach the update server ({}).", curl_error(&output.stderr, output.status.code())));
    }
    Ok(output.stdout)
}

/// `error`, of a request that failed; or that there's no Wi-Fi, which is why (`online`: what
/// `ensure_online` said before the request, tried all the same: a server on the USB cable).
fn no_connection(online: bool, error: String) -> String {
    if online {
        error
    } else {
        "No connection: turn on Wi-Fi to update Titos.".to_string()
    }
}

fn curl_error(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let line = line.strip_prefix("curl: ").unwrap_or(line);
    if line.is_empty() {
        format!("curl {}", code.unwrap_or(-1))
    } else {
        line.to_string()
    }
}

/// Reads a manifest: the release for `platform` when it's newer than `current`.
fn available_in(text: &[u8], from: &Url, platform: &str, current: u32) -> Result<Option<Available>, String> {
    let m: Manifest = serde_json::from_slice(text).map_err(|e| format!("Bad update manifest: {}.", e))?;
    if m.build <= current {
        return Ok(None);
    }
    if current < m.min_build {
        return Err(format!("Titos {} can't be installed from this version: install it by hand.", m.version));
    }
    let p = m.packages.get(platform)
        .ok_or_else(|| format!("Titos {} has no package for this Kindle ({}).", m.version, platform))?;
    let join = |u: &str| from.join(u).map_err(|e| format!("Bad URL in the update manifest: {}.", e));
    Ok(Some(Available {
        version: m.version.clone(),
        build: m.build,
        notes: m.notes.clone(),
        url: join(&p.url)?,
        minisig: join(&p.minisig)?,
        size: p.size,
        sha256: p.sha256.to_lowercase(),
        unpacked_kb: p.unpacked,
    }))
}

/// Looks for a release newer than this Titos. `auto`: the daily check, which notes the time and
/// passes over a build that was put back (rolled back) before.
pub fn check(settings: &UpdateSettings, auto: bool) -> Result<Option<Available>, String> {
    let url = manifest_url(settings)?;
    // Asked for: Wi-Fi may have been turned off to save the battery (`ui::net`). The automatic
    // check comes with Wi-Fi, and doesn't turn it on.
    let online = auto || ui::net::ensure_online(ui::net::WAIT);
    let text = fetch(&url, 64 * 1024).map_err(|e| no_connection(online, e))?;
    let found = available_in(&text, &url, version::PLATFORM, version::build());
    if auto {
        change_state(|s| s.last_check = chrono::Utc::now().timestamp());
    }
    match found {
        Ok(Some(a)) if auto && a.build == read_state().skip_build => Ok(None),
        other => other,
    }
}

/// Time for the automatic check: once a day, or once an hour when the Kindle was just
/// turned on (`woke`).
pub fn due(settings: &UpdateSettings, woke: bool) -> bool {
    let every = if woke { WAKE_CHECK_EVERY } else { CHECK_EVERY };
    settings.daily_check && !settings.url.trim().is_empty()
        && chrono::Utc::now().timestamp().saturating_sub(read_state().last_check) >= every
}

fn free_kb(path: &Path) -> Option<u64> {
    let st = nix::sys::statvfs::statvfs(path).ok()?;
    Some(st.blocks_available() as u64 * st.fragment_size() as u64 / 1024)
}

/// What removing the last update's `.prev` frees (install-update.sh does it first): Titos' and
/// the apps' it lists in `.prev/.dirs`, their files not linked elsewhere.
fn prev_kb() -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut dirs = vec![PathBuf::from(".prev")];
    if let Ok(list) = fs::read_to_string(".prev/.dirs") {
        dirs.extend(list.lines().map(str::trim)
            .filter(|d| !d.is_empty() && *d != "titos" && !d.contains('/') && !d.starts_with('.'))
            .map(|d| Path::new("..").join(d).join(".prev")));
    }
    let mut seen = std::collections::HashMap::new();
    for dir in dirs {
        for m in walkdir::WalkDir::new(dir).into_iter().filter_map(Result::ok)
            .filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()) {
            // Freed once all its links are among these (the copies linked to each other).
            let e = seen.entry((m.dev(), m.ino())).or_insert((m.nlink(), 0, m.blocks() * 512 / 1024));
            e.1 += 1;
        }
    }
    seen.values().filter(|(n, found, _)| found >= n).map(|(_, _, kb)| kb).sum()
}

fn downloads() -> PathBuf {
    std::env::var_os("TITOS_UPDATE_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DOWNLOADS))
}

/// Enough room for the download (/mnt/us) and the install (Titos' own partition)?
pub fn check_space(a: &Available) -> Result<(), String> {
    let dir = downloads();
    let parent = dir.parent().unwrap_or(Path::new("/"));
    if let Some(free) = free_kb(parent) {
        if free < 2 * a.size / 1024 + MARGIN_KB {
            return Err(format!("Not enough room for the download: {} needed.", a.size_mb()));
        }
    }
    if let Some(free) = free_kb(Path::new(".")) {
        let need = a.unpacked_kb + MARGIN_KB;
        let free = free + prev_kb();
        if free < need {
            return Err(format!("Not enough room to install Titos {}: {} MB more needed.",
                               a.name(), (need - free).div_ceil(1024)));
        }
    }
    Ok(())
}

/// Downloads `a` to /mnt/us/.titos-update (a cut-off download goes on where it stopped) and checks
/// it. `progress` gets the bytes there are; `cancel` stops it.
pub fn download(a: &Available, cancel: &AtomicBool, mut progress: impl FnMut(u64)) -> Result<Ready, String> {
    let dir = downloads();
    fs::create_dir_all(&dir).map_err(|e| format!("Can't create {}: {}.", dir.display(), e))?;
    let path = dir.join(a.file_name());
    let part = dir.join(a.part_name());
    // Older downloads.
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.filter_map(Result::ok) {
            let p = e.path();
            if p != path && p != part {
                fs::remove_file(&p).ok();
            }
        }
    }
    let online = ui::net::ensure_online(ui::net::WAIT);
    let signature = fetch(&a.minisig, 4096).map_err(|e| no_connection(online, e))?;
    let signature = String::from_utf8_lossy(&signature).into_owned();

    if path.exists() {
        if verify(&path, a, &signature, PUBLIC_KEYS).is_ok() {
            return Ok(Ready { available: a.clone(), path, signature });
        }
        fs::remove_file(&path).ok();
    }
    if fs::metadata(&part).is_ok_and(|m| m.len() > a.size) {
        fs::remove_file(&part).ok();
    }
    if !fs::metadata(&part).is_ok_and(|m| m.len() == a.size) {
        // Titos may quit meanwhile (an app is started): curl goes with it, and the download goes
        // on when Titos is back (`Updater::started`).
        let mut child = ui::net::die_with_us(&mut Command::new("curl"))
            .args(["-fsSL", "-C", "-", "--retry", "3", "--connect-timeout", "30",
                   "--speed-limit", "1024", "--speed-time", "60", "--proto", "=https,http",
                   "--max-filesize", &a.size.to_string(), "-o"])
            .arg(&part)
            .arg(a.url.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Can't run curl: {}.", e))?;
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                child.kill().ok();
                child.wait().ok();
                return Err("Download canceled.".to_string());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => (),
                Err(e) => return Err(format!("Download failed: {}.", e)),
            }
            progress(fs::metadata(&part).map(|m| m.len()).unwrap_or(0));
            thread::sleep(Duration::from_millis(500));
        };
        if !status.success() {
            let mut stderr = Vec::new();
            if let Some(mut s) = child.stderr.take() {
                io::Read::read_to_end(&mut s, &mut stderr).ok();
            }
            // 33: the server can't resume: start over next time.
            if status.code() == Some(33) {
                fs::remove_file(&part).ok();
            }
            return Err(format!("Download failed ({}): try again later.", curl_error(&stderr, status.code())));
        }
    }
    progress(a.size);
    if let Err(e) = verify(&part, a, &signature, PUBLIC_KEYS) {
        fs::remove_file(&part).ok();
        return Err(e);
    }
    fs::rename(&part, &path).map_err(|e| format!("Can't keep the download: {}.", e))?;
    Ok(Ready { available: a.clone(), path, signature })
}

/// The tarball is the one the manifest names (size, sha256) and was signed, for this platform
/// and this build, with one of `keys`.
pub fn verify(path: &Path, a: &Available, signature: &str, keys: &[&str]) -> Result<(), String> {
    let data = fs::read(path).map_err(|e| format!("Can't read the download: {}.", e))?;
    if data.len() as u64 != a.size {
        return Err(format!("The download has {} bytes, not {}.", data.len(), a.size));
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{:02x}", b)).collect();
    if sum != a.sha256 {
        return Err("The download is damaged (sha256): not installed.".to_string());
    }
    let sig = Signature::decode(signature).map_err(|_| "Bad signature file: not installed.".to_string())?;
    let signed = keys.iter().filter_map(|k| PublicKey::decode(k.trim()).ok())
        .any(|k| k.verify(&data, &sig, false).is_ok());
    if !signed {
        return Err("The update isn't signed by Titos' key: not installed.".to_string());
    }
    let want = format!("titos {} {} {}", version::PLATFORM, a.build, a.version);
    if sig.trusted_comment() != want {
        return Err(format!("The signature is for \"{}\", not \"{}\": not installed.", sig.trusted_comment(), want));
    }
    Ok(())
}

/// Asks titos.sh to install `r` once Titos has quit.
pub fn request_install(r: &Ready) -> io::Result<()> {
    fs::write(REQUEST, format!("{}\n{}\n", r.path.display(), r.available.unpacked_kb))
}

/// Asks titos.sh to put back the previous version once Titos has quit.
pub fn request_rollback() -> io::Result<()> {
    fs::write(ROLLBACK, "")
}

/// The last update kept the version before it.
pub fn has_previous() -> bool {
    Path::new(PREVIOUS).exists()
}

/// The version `.prev` holds, if it says: "0.1.0 (build 377)".
pub fn previous_version() -> Option<String> {
    let v = fs::read_to_string(".prev/VERSION").ok()?;
    let mut words = v.split_whitespace();
    let version = words.next()?;
    Some(match words.next() {
        Some(build) => format!("{} (build {})", version, build),
        None => version.to_string(),
    })
}

/// A sign of life while Titos starts, for titos.sh (see [`STARTING`]): called by the thread that
/// starts Titos, between its slow steps (Wi-Fi turned on; books are imported on a thread, after), so that a start
/// which takes long isn't taken for one that hangs, and one that hangs still is. Only while an
/// update is waiting to be confirmed; at most one write a second, on tmpfs.
pub fn still_starting() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    static BEATS: AtomicU64 = AtomicU64::new(0);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) || !Path::new(PENDING).exists() {
        return;
    }
    *last = Some(Instant::now());
    fs::write(STARTING, format!("{}\n", BEATS.fetch_add(1, Ordering::Relaxed) + 1)).ok();
}

/// This Titos got to its home screen: an update that just installed it is good, titos.sh no
/// longer puts back the version before it after two crashes.
pub fn confirm_started() {
    if Path::new(PENDING).exists() {
        fs::remove_file(PENDING).ok();
        fs::remove_file(STARTING).ok();
        println!("Update confirmed: {}.", version::describe());
    }
}

fn parse_outcome(text: &str) -> Option<Outcome> {
    let mut words = text.split_whitespace();
    match words.next()? {
        "updated" => Some(Outcome::Updated),
        "update-failed" => Some(Outcome::Failed),
        "update-broken" => Some(Outcome::Broken),
        "rolled-back" => Some(Outcome::RolledBack {
            version: words.next().unwrap_or("?").to_string(),
            build: words.next().and_then(|b| b.parse().ok()).unwrap_or(0),
        }),
        _ => None,
    }
}

/// What titos.sh did since Titos last ran, once. A build that was put back isn't offered again by
/// the daily check.
pub fn take_outcome() -> Option<Outcome> {
    let text = fs::read_to_string(RESULT).ok()?;
    fs::remove_file(RESULT).ok();
    let outcome = parse_outcome(&text)?;
    if let Outcome::RolledBack { build, .. } = outcome {
        if build > 0 {
            change_state(|s| {
                s.skip_build = build;
                s.pending = s.pending.take().filter(|p| p.release.build != build);
            });
        }
    }
    Some(outcome)
}

/// What to tell the user about `o`.
pub fn outcome_message(o: &Outcome) -> String {
    match o {
        Outcome::Updated => format!("Updated: {}.", version::describe()),
        Outcome::Failed => "The update couldn't be installed: Titos is unchanged (see info.log).".to_string(),
        Outcome::Broken => "The update failed and couldn't all be undone: install it again, or see info.log.".to_string(),
        Outcome::RolledBack { version, .. } => format!("Titos {} is gone: back to {}.", version, version::describe()),
    }
}

// ---------------------------------------------------------------- In Titos

/// What a check or a download in the background sends back to the main loop.
#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Checked { auto: bool, result: Result<Option<Available>, String> },
    /// Wi-Fi is there: go on with the download that Titos quitting cut off.
    Resume,
    Downloaded(Result<Ready, String>),
    /// Checked again, right before the install.
    Verified(Result<Ready, String>),
}

/// The menu's Software Update and Previous Version, and the daily check, for the main loop
/// (app.rs): it hands over the events [`Updater::handles`] names; `true` from
/// [`Updater::handle`]: quit, titos.sh takes over.
#[derive(Default)]
pub struct Updater {
    available: Option<Available>,
    ready: Option<Ready>,
    /// A download cut off by Titos quitting: it goes on as soon as there's Wi-Fi.
    unfinished: Option<Available>,
    /// The download going on is such a one: nobody waits for it, a failure isn't said.
    resumed: bool,
    busy: bool,
    cancel: Arc<AtomicBool>,
    /// Started or woken from sleep, and not checked since: the next Wi-Fi checks sooner.
    woke: bool,
}

fn install_question(r: &Ready) -> String {
    format!("Install Titos {}? Titos restarts.", r.available.name())
}

/// Whether the release ready to install (`build`) is still the one to offer after a check.
fn keep_ready(build: u32, found: &Result<Option<Available>, String>) -> bool {
    !matches!(found, Ok(Some(a)) if a.build > build)
}

impl Updater {
    /// Titos just started: what titos.sh did, if anything; what Settings asked for; the daily
    /// check when Titos starts online.
    pub fn started(&mut self, hub: &Hub, context: &Context) {
        if let Some(o) = take_outcome() {
            hub.send(Event::Notify(outcome_message(&o))).ok();
        }
        let asked = fs::read_to_string(MENU_REQUEST).ok();
        if asked.is_some() {
            fs::remove_file(MENU_REQUEST).ok();
        }
        self.woke = true;
        self.restore(hub, asked.is_some());
        match asked.as_deref().map(str::trim) {
            Some("check") => { hub.send(Event::Select(EntryId::SoftwareUpdate)).ok(); },
            Some("previous") => { hub.send(Event::Select(EntryId::PreviousVersion)).ok(); },
            _ => if context.online {
                self.net_up(hub, context);
            },
        }
    }

    /// The download of before Titos quit: ready to install (said once a day, unless Settings
    /// `asked`: the question comes then), or to go on with.
    fn restore(&mut self, hub: &Hub, asked: bool) {
        let Some(pending) = read_state().pending else { return };
        let told = pending.told;
        match pending.left(&downloads(), version::build()) {
            Some(Left::Ready(r)) => {
                let now = chrono::Utc::now().timestamp();
                if !asked && now.saturating_sub(told) >= CHECK_EVERY {
                    hub.send(Event::Notify(format!("Titos {} is ready to install: Settings → This Kindle → Software update.",
                                                   r.available.name()))).ok();
                    change_state(|s| if let Some(p) = s.pending.as_mut() { p.told = now });
                }
                self.ready = Some(r);
            },
            Some(Left::Unfinished(a)) => self.unfinished = Some(a),
            None => change_state(|s| s.pending = None),
        }
    }

    /// The Kindle was woken from sleep: check when Wi-Fi is back (`net_up`).
    pub fn woke(&mut self) {
        self.woke = true;
    }

    /// Wi-Fi came on: the automatic check, if it's time.
    pub fn net_up(&mut self, hub: &Hub, context: &Context) {
        if self.busy {
            return;
        }
        if self.unfinished.is_some() {
            hub.send(Event::SoftwareUpdate(UpdateEvent::Resume)).ok();
        } else if due(&context.settings.update, self.woke) {
            self.spawn_check(true, hub, context);
        }
    }

    pub fn handles(evt: &Event) -> bool {
        matches!(evt, Event::SoftwareUpdate(..)
                      | Event::Select(EntryId::SoftwareUpdate | EntryId::PreviousVersion)
                      | Event::Confirmed(EntryId::DownloadUpdate | EntryId::InstallUpdate | EntryId::RollBack))
    }

    fn spawn_check(&mut self, auto: bool, hub: &Hub, context: &Context) {
        self.busy = true;
        let settings = context.settings.update.clone();
        let hub = hub.clone();
        thread::spawn(move || {
            let result = check(&settings, auto);
            hub.send(Event::SoftwareUpdate(UpdateEvent::Checked { auto, result })).ok();
        });
    }

    fn spawn_download(&mut self, a: Available, resumed: bool, hub: &Hub) {
        self.busy = true;
        self.resumed = resumed;
        self.unfinished = None;
        self.cancel.store(false, Ordering::Relaxed);
        let cancel = self.cancel.clone();
        let hub = hub.clone();
        thread::spawn(move || {
            let result = download(&a, &cancel, |_| ());
            hub.send(Event::SoftwareUpdate(UpdateEvent::Downloaded(result))).ok();
        });
    }

    /// Nothing downloaded to install or to go on with anymore.
    fn forget(&mut self) {
        self.ready = None;
        self.unfinished = None;
        change_state(|s| s.pending = None);
    }

    fn confirm(&self, question: String, entry: EntryId, view: &mut dyn View, rq: &mut RenderQueue, context: &mut Context) {
        let dialog = Dialog::new(ViewId::ConfirmDialog, Some(Event::Confirmed(entry)), question, context);
        rq.add(RenderData::new(dialog.id(), *dialog.rect(), UpdateMode::Gui));
        view.children_mut().push(Box::new(dialog) as Box<dyn View>);
    }

    /// Unplugged and low: no download nor install (a Kindle dying halfway through the install
    /// is what .deploy-items is for, but better not).
    fn battery_low(context: &mut Context) -> bool {
        let plugged = context.battery.status().is_ok_and(|v| v.first().is_some_and(|s| s.is_wired()));
        // Unknown: low, unless it's plugged in.
        let level = context.battery.capacity().ok().and_then(|v| v.first().copied());
        !plugged && level.is_none_or(|level| level < MIN_BATTERY)
    }

    pub fn handle(&mut self, evt: &Event, hub: &Hub, view: &mut dyn View, rq: &mut RenderQueue, context: &mut Context) -> bool {
        let notify = |msg: String| { hub.send(Event::Notify(msg)).ok(); };
        match evt {
            Event::Select(EntryId::SoftwareUpdate) => {
                if self.busy {
                    notify("Busy with the update: wait a moment.".to_string());
                } else if let Err(e) = manifest_url(&context.settings.update) {
                    match &self.ready {
                        Some(r) => self.confirm(install_question(r), EntryId::InstallUpdate, view, rq, context),
                        None => notify(e),
                    }
                } else {
                    // Even with a release ready to install: there may be a newer one.
                    notify("Looking for updates…".to_string());
                    self.spawn_check(false, hub, context);
                }
            },
            Event::SoftwareUpdate(UpdateEvent::Checked { auto, result }) => {
                self.busy = false;
                // Failed (Wi-Fi not quite back after the wake): sooner again next time.
                if *auto && result.is_ok() {
                    self.woke = false;
                }
                // Nothing newer than what's downloaded already, or no way to know: that one.
                if let Some(r) = self.ready.as_ref().filter(|r| keep_ready(r.available.build, result)) {
                    if let Err(e) = result {
                        eprintln!("Update check: {}", e);
                    }
                    if !auto {
                        self.confirm(install_question(r), EntryId::InstallUpdate, view, rq, context);
                    }
                    return false;
                }
                match result {
                    Ok(Some(a)) => {
                        let known = self.available.as_ref().is_some_and(|b| b.build == a.build);
                        // An older one ready to install stays until this one is downloaded in its
                        // place; one cut off isn't gone on with.
                        if self.ready.is_none() && read_state().pending.is_some_and(|p| p.release.build < a.build) {
                            self.forget();
                        }
                        self.available = Some(a.clone());
                        // Said once: not again at every wake.
                        if *auto {
                            if !known {
                                notify(format!("Titos {} is available: Settings → This Kindle → Software update.", a.name()));
                            }
                        } else {
                            // The dialog shows one line: the notes, if any, go in a notification.
                            if !a.notes.is_empty() {
                                notify(format!("Titos {}: {}", a.name(), a.notes));
                            }
                            let q = format!("Download Titos {}, {}?", a.name(), a.size_mb());
                            self.confirm(q, EntryId::DownloadUpdate, view, rq, context);
                        }
                    },
                    Ok(None) if !auto => notify(format!("Up to date: {}.", version::describe())),
                    Err(e) if !auto => notify(e.clone()),
                    Err(e) => eprintln!("Update check: {}", e),
                    Ok(None) => (),
                }
            },
            Event::Confirmed(EntryId::DownloadUpdate) => {
                let Some(a) = self.available.clone() else { return false };
                if self.busy {
                    return false;
                }
                if Self::battery_low(context) {
                    notify(format!("Charge the Kindle first (under {} %).", MIN_BATTERY));
                    return false;
                }
                if let Err(e) = check_space(&a) {
                    notify(e);
                    return false;
                }
                notify(format!("Downloading Titos {} ({}): Titos stays usable meanwhile.", a.name(), a.size_mb()));
                // `download` removes the file of an older one.
                self.ready = None;
                change_state(|s| s.pending = Some(Pending { release: a.clone(), signature: None, told: 0 }));
                self.spawn_download(a, false, hub);
            },
            Event::SoftwareUpdate(UpdateEvent::Resume) => {
                // Low: it stays for the next time Wi-Fi comes on.
                if self.busy || Self::battery_low(context) {
                    return false;
                }
                let Some(a) = self.unfinished.take() else { return false };
                if let Err(e) = check_space(&a) {
                    eprintln!("Update: {}", e);
                    return false;
                }
                println!("Going on with the download of Titos {}.", a.name());
                self.spawn_download(a, true, hub);
            },
            Event::SoftwareUpdate(UpdateEvent::Downloaded(result)) => {
                self.busy = false;
                match result {
                    Ok(r) => {
                        self.ready = Some(r.clone());
                        // Asked right below: not said again before tomorrow.
                        change_state(|s| s.pending = Some(Pending {
                            release: r.available.clone(),
                            signature: Some(r.signature.clone()),
                            told: chrono::Utc::now().timestamp(),
                        }));
                        let q = format!("Install Titos {} now? Titos restarts.", r.available.name());
                        self.confirm(q, EntryId::InstallUpdate, view, rq, context);
                    },
                    Err(e) => {
                        // Cut off (Wi-Fi went away): asked for again, or when Titos starts next,
                        // it goes on where it stopped.
                        let cut = read_state().pending.is_some_and(|p| downloads().join(p.release.part_name()).exists());
                        if !cut {
                            self.forget();
                        }
                        if self.resumed {
                            eprintln!("Update: {}", e);
                        } else {
                            notify(e.clone());
                        }
                    },
                }
            },
            Event::Confirmed(EntryId::InstallUpdate) => {
                let Some(r) = self.ready.clone() else { return false };
                if self.busy {
                    notify("Busy with the update: wait a moment.".to_string());
                    return false;
                }
                if Self::battery_low(context) {
                    notify(format!("Charge the Kindle first (under {} %).", MIN_BATTERY));
                    return false;
                }
                // Checked again right before: the file is on /mnt/us, which the PC can write to.
                // In a thread: it reads and hashes the whole tarball.
                self.busy = true;
                notify(format!("Checking Titos {}, then it's installed…", r.available.name()));
                let hub = hub.clone();
                thread::spawn(move || {
                    let result = verify(&r.path, &r.available, &r.signature, PUBLIC_KEYS).map(|_| r);
                    hub.send(Event::SoftwareUpdate(UpdateEvent::Verified(result))).ok();
                });
            },
            Event::SoftwareUpdate(UpdateEvent::Verified(result)) => {
                self.busy = false;
                match result {
                    Ok(r) => match request_install(r) {
                        Ok(()) => return true,
                        Err(e) => notify(format!("Can't hand the update over: {}.", e)),
                    },
                    Err(e) => {
                        if let Some(r) = &self.ready {
                            fs::remove_file(&r.path).ok();
                        }
                        self.forget();
                        notify(e.clone());
                    },
                }
            },
            Event::Select(EntryId::PreviousVersion) => {
                let q = match previous_version() {
                    Some(v) => format!("Go back to Titos {}? Titos restarts.", v),
                    None => "Go back to the previous Titos? Titos restarts.".to_string(),
                };
                self.confirm(q, EntryId::RollBack, view, rq, context);
            },
            Event::Confirmed(EntryId::RollBack) => {
                if !has_previous() {
                    notify("No previous version.".to_string());
                } else {
                    match request_rollback() {
                        Ok(()) => return true,
                        Err(e) => notify(format!("Can't ask for the previous version: {}.", e)),
                    }
                }
            },
            _ => (),
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A key made for these tests only (minisign -G -W), and a file it signed:
    // minisign -S -s test.key -m payload -t "titos oasis3 7 0.9.0".
    const TEST_KEY: &str = include_str!("../tests/fixtures/update/test.pub");
    const PAYLOAD: &[u8] = include_bytes!("../tests/fixtures/update/payload");
    const SIGNATURE: &str = include_str!("../tests/fixtures/update/payload.minisig");

    fn settings(url: &str, channel: &str) -> UpdateSettings {
        UpdateSettings { url: url.to_string(), channel: channel.to_string(), daily_check: true }
    }

    #[test]
    fn manifest_urls() {
        assert!(manifest_url(&settings("", "stable")).is_err());
        assert_eq!(manifest_url(&settings("https://github.com/o/r/releases/latest/download", "stable")).unwrap().as_str(),
                   "https://github.com/o/r/releases/latest/download/latest.json");
        assert_eq!(manifest_url(&settings("http://pc.local:8000/", "beta")).unwrap().as_str(),
                   "http://pc.local:8000/beta.json");
        assert_eq!(manifest_url(&settings("https://x.org/titos/latest.json", "beta")).unwrap().as_str(),
                   "https://x.org/titos/latest.json");
    }

    const MANIFEST: &str = r#"{"version": "0.9.0", "build": 7, "notes": "n", "min_build": 3,
        "packages": {"oasis3": {"url": "titos-0.9.0-b7-oasis3.tar.gz", "size": 12, "sha256": "AB",
                                "minisig": "https://cdn.x.org/s.minisig", "unpacked": 99}}}"#;

    #[test]
    fn manifests() {
        let from = Url::parse("https://x.org/titos/latest.json").unwrap();
        let a = available_in(MANIFEST.as_bytes(), &from, "oasis3", 5).unwrap().unwrap();
        assert_eq!(a.url.as_str(), "https://x.org/titos/titos-0.9.0-b7-oasis3.tar.gz");
        assert_eq!(a.minisig.as_str(), "https://cdn.x.org/s.minisig");
        assert_eq!((a.build, a.size, a.unpacked_kb, a.sha256.as_str()), (7, 12, 99, "ab"));
        // Not newer.
        assert_eq!(available_in(MANIFEST.as_bytes(), &from, "oasis3", 7).unwrap(), None);
        // Too old to update from, or another Kindle.
        assert!(available_in(MANIFEST.as_bytes(), &from, "oasis3", 2).is_err());
        assert!(available_in(MANIFEST.as_bytes(), &from, "pw12", 5).is_err());
        assert!(available_in(b"{}", &from, "oasis3", 5).is_err());
    }

    fn test_release(dir: &Path, version: &str, build: u32, sha: Option<String>) -> (PathBuf, Available) {
        let path = dir.join("payload");
        fs::write(&path, PAYLOAD).unwrap();
        let sum: String = Sha256::digest(PAYLOAD).iter().map(|b| format!("{:02x}", b)).collect();
        let url = Url::parse("http://x/").unwrap();
        (path, Available { version: version.to_string(), build, notes: String::new(), url: url.clone(), minisig: url,
                           size: PAYLOAD.len() as u64, sha256: sha.unwrap_or(sum), unpacked_kb: 1 })
    }

    #[test]
    fn signatures() {
        let dir = std::env::temp_dir().join(format!("titos-update-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (path, a) = test_release(&dir, "0.9.0", 7, None);
        assert_eq!(verify(&path, &a, SIGNATURE, &[TEST_KEY]), Ok(()));
        // Titos' own key didn't sign it.
        assert!(verify(&path, &a, SIGNATURE, PUBLIC_KEYS).unwrap_err().contains("isn't signed"));
        // A signature for another build (an older release offered again) or version.
        let (path, b) = test_release(&dir, "0.9.0", 8, None);
        assert!(verify(&path, &b, SIGNATURE, &[TEST_KEY]).unwrap_err().contains("signature is for"));
        // Damaged.
        let (path, c) = test_release(&dir, "0.9.0", 7, Some("00".repeat(32)));
        assert!(verify(&path, &c, SIGNATURE, &[TEST_KEY]).unwrap_err().contains("damaged"));
        fs::write(&path, b"other").unwrap();
        assert!(verify(&path, &a, SIGNATURE, &[TEST_KEY]).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_download_outlives_titos() {
        let dir = std::env::temp_dir().join(format!("titos-update-state-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // The state of a Titos from before downloads were kept, and one that can't be read.
        fs::write(dir.join(STATE), r#"{"last_check": 5, "skip_build": 6}"#).unwrap();
        assert_eq!((read_state_in(&dir).last_check, read_state_in(&dir).pending), (5, None));

        let (payload, a) = test_release(&dir, "0.9.0", 7, None);
        change_state_in(&dir, |s| s.pending = Some(Pending { release: a.clone(), signature: None, told: 0 }));
        let state = read_state_in(&dir);
        assert_eq!((state.last_check, state.skip_build), (5, 6));
        // Cut off: it goes on, unless this Titos is as new by now.
        let pending = state.pending.unwrap();
        assert_eq!(pending.clone().left(&dir, 6), Some(Left::Unfinished(a.clone())));
        assert_eq!(pending.left(&dir, 7), None);

        change_state_in(&dir, |s| s.pending.as_mut().unwrap().signature = Some(SIGNATURE.to_string()));
        let pending = read_state_in(&dir).pending.unwrap();
        // The tarball is gone.
        assert_eq!(pending.clone().left(&dir, 6), None);
        fs::rename(payload, dir.join(a.file_name())).unwrap();
        let Some(Left::Ready(r)) = pending.clone().left(&dir, 6) else { panic!("not ready") };
        // All that's needed to check it again is there, without the network.
        assert_eq!(verify(&r.path, &r.available, &r.signature, &[TEST_KEY]), Ok(()));
        assert_eq!(pending.clone().left(&dir, 7), None);
        // Cut short on /mnt/us.
        fs::write(&r.path, &PAYLOAD[1..]).unwrap();
        assert_eq!(pending.left(&dir, 6), None);

        assert!(!dir.join("update-state.tmp").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_newer_release_wins_over_the_one_downloaded() {
        let from = Url::parse("https://x.org/titos/latest.json").unwrap();
        let found = available_in(MANIFEST.as_bytes(), &from, "oasis3", 5);
        assert!(!keep_ready(6, &found));
        assert!(keep_ready(7, &found) && keep_ready(8, &found));
        // No newer one, or no network.
        assert!(keep_ready(6, &Ok(None)) && keep_ready(6, &Err("No connection.".to_string())));
    }

    #[test]
    fn titos_s_key_decodes() {
        assert!(PUBLIC_KEYS.iter().all(|k| PublicKey::decode(k.trim()).is_ok()));
    }

    /// A real release, served by hand: `python3 -m http.server -d target/titos-release 8765`, then
    /// `TITOS_UPDATE_TEST_URL=http://127.0.0.1:8765/ cargo test -p titos update::tests::served -- --ignored`.
    /// Tests are build 0: any release is newer.
    #[test]
    #[ignore]
    fn served_release_downloads_and_checks() {
        let url = std::env::var("TITOS_UPDATE_TEST_URL").expect("TITOS_UPDATE_TEST_URL");
        let dir = std::env::temp_dir().join(format!("titos-update-dl-{}", std::process::id()));
        std::env::set_var("TITOS_UPDATE_DIR", &dir);
        let a = check(&settings(&url, "stable"), false).unwrap().expect("a release");
        let mut seen = 0;
        let r = download(&a, &AtomicBool::new(false), |n| seen = n).unwrap();
        assert_eq!(seen, a.size);
        assert_eq!(fs::metadata(&r.path).unwrap().len(), a.size);
        // Again: already there and checked, nothing downloaded.
        let r2 = download(&a, &AtomicBool::new(false), |_| ()).unwrap();
        assert_eq!(r2.path, r.path);
        // Damaged on /mnt/us: refused.
        let sig = String::from_utf8(fetch(&a.minisig, 4096).unwrap()).unwrap();
        let mut data = fs::read(&r.path).unwrap();
        data[1000] ^= 1;
        fs::write(&r.path, data).unwrap();
        assert!(verify(&r.path, &a, &sig, PUBLIC_KEYS).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn outcomes() {
        assert_eq!(parse_outcome("updated\n"), Some(Outcome::Updated));
        assert_eq!(parse_outcome("update-failed"), Some(Outcome::Failed));
        assert_eq!(parse_outcome("update-broken"), Some(Outcome::Broken));
        assert_eq!(parse_outcome("rolled-back 0.2.0 12 abc\n"),
                   Some(Outcome::RolledBack { version: "0.2.0".to_string(), build: 12 }));
        assert_eq!(parse_outcome(""), None);
    }
}
