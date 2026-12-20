//! Extras: icon packs, fonts and pictures downloaded from a catalog (docs/titos/EXTRAS.md).
//!
//! The catalog is `index.json` in a folder on the web (the `catalog` release of
//! titoetoet/titos-extras by default), signed next to it (`index.json.minisig`) with the key
//! in `deploy/titos-extras.pub`. It names every pack: its kind, version, size and sha256.
//! A pack is a `.tar.gz` holding `pack.toml` and `files/`; the files go where Titos already
//! looks for them:
//!
//! - `icons`: `/mnt/us/icons/<id>/` (`ui-*.svg`, Wibu's `art-*.png`);
//! - `fonts`: `/mnt/us/fonts/<id>/` (the reader finds fonts in its subfolders);
//! - `pictures`: `/mnt/us/wallpapers/home/` and `/mnt/us/wallpapers/sleep/`;
//! - `layouts`: `/mnt/us/.titos-extras/layouts/<id>/layout.toml`, a home layout
//!   (`crate::home_layout`, docs/titos/LAYOUTS.md); the catalog holds the file too
//!   (`Pack::sketch`), for Settings to draw it before it's downloaded;
//! - `themes`: `/mnt/us/.titos-extras/themes/<id>/`: `theme.toml` (the settings it sets, the
//!   packs it needs, see [`Theme`]) and pictures of its own (`home/`, `sleep/`).
//!
//! What was installed, and which files, is kept in `installed.json` (in [`Places::state`]), so
//! that an update replaces exactly the pack's files and a removal takes them all away. A pack
//! holds data only: nothing in it is ever run.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where the catalog is published (the extras repository's `catalog` release).
pub const DEFAULT_CATALOG: &str = "https://github.com/titoetoet/titos-extras/releases/download/catalog/";
/// The catalog's file, and its signature next to it.
pub const INDEX: &str = "index.json";
pub const INDEX_SIG: &str = "index.json.minisig";
/// The key the catalog is signed with (`tools/setup-signing.sh` in titos-extras). While the
/// file holds no key, catalogs aren't signed and are taken from HTTPS as they are; once it
/// holds one, an unsigned or badly signed catalog is refused.
const PUBLIC_KEY: &str = include_str!("../../../deploy/titos-extras.pub");
/// What a catalog's signature says it is.
const TRUSTED_COMMENT: &str = "titos-extras catalog";
/// The catalog formats this code reads.
const FORMAT: u32 = 1;
/// No pack is bigger than this, packed or unpacked.
const MAX_SIZE: u64 = 256 * 1024 * 1024;
/// The catalog is looked for again after this long (seconds).
pub const REFRESH_EVERY: i64 = 6 * 60 * 60;

/// What a pack holds, and so where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtraKind {
    Icons,
    Fonts,
    Pictures,
    Themes,
    Layouts,
}

impl ExtraKind {
    pub const ALL: [ExtraKind; 5] = [ExtraKind::Themes, ExtraKind::Layouts, ExtraKind::Icons, ExtraKind::Fonts, ExtraKind::Pictures];

    pub fn key(self) -> &'static str {
        match self {
            ExtraKind::Icons => "icons",
            ExtraKind::Fonts => "fonts",
            ExtraKind::Pictures => "pictures",
            ExtraKind::Themes => "themes",
            ExtraKind::Layouts => "layouts",
        }
    }

    /// "Icon packs", "Fonts", "Pictures".
    pub fn title(self) -> &'static str {
        match self {
            ExtraKind::Icons => "Icon packs",
            ExtraKind::Fonts => "Fonts",
            ExtraKind::Pictures => "Pictures",
            ExtraKind::Themes => "Themes",
            ExtraKind::Layouts => "Layouts",
        }
    }

    fn from_key(key: &str) -> Option<ExtraKind> {
        ExtraKind::ALL.into_iter().find(|k| k.key() == key)
    }
}

/// Where packs go, and where this module keeps its own files.
#[derive(Debug, Clone, PartialEq)]
pub struct Places {
    pub icons: PathBuf,
    pub fonts: PathBuf,
    /// Holds `home/` and `sleep/`.
    pub pictures: PathBuf,
    /// `installed.json`, the catalog last read, downloads.
    pub state: PathBuf,
}

impl Places {
    /// The Kindle's folders (all on the user's storage, `/mnt/us`).
    pub fn kindle() -> Places {
        Places {
            icons: crate::titos_file::icon_packs_dir(),
            fonts: PathBuf::from("/mnt/us/fonts"),
            pictures: PathBuf::from(crate::titos_file::PICTURES_DIR),
            state: PathBuf::from("/mnt/us/.titos-extras"),
        }
    }

    /// The folder a pack of `kind` called `id` fills (pictures share theirs).
    pub fn root(&self, kind: ExtraKind, id: &str) -> PathBuf {
        match kind {
            ExtraKind::Icons => self.icons.join(id),
            ExtraKind::Fonts => self.fonts.join(id),
            ExtraKind::Pictures => self.pictures.clone(),
            ExtraKind::Themes => self.state.join("themes").join(id),
            ExtraKind::Layouts => self.layouts().join(id),
        }
    }

    /// The downloaded layouts' folder (`crate::home_layout::dir` on the Kindle).
    pub fn layouts(&self) -> PathBuf {
        self.state.join("layouts")
    }

    /// Where Settings keeps the settings a theme replaced, to put them back.
    pub fn before_theme(&self) -> PathBuf {
        self.state.join("before-theme.toml")
    }

    fn installed_file(&self) -> PathBuf {
        self.state.join("installed.json")
    }

    fn downloads(&self) -> PathBuf {
        self.state.join("downloads")
    }
}

/// A pack the catalog offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    pub id: String,
    pub kind: ExtraKind,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    /// The archive, relative to the catalog.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// Bytes once unpacked.
    #[serde(default)]
    pub unpacked: u64,
    /// How many files it brings (icons, fonts, pictures).
    #[serde(default)]
    pub files: usize,
    /// The oldest Titos build it's made for.
    #[serde(default)]
    pub min_build: u32,
    /// A layout's `layout.toml`, for Settings to draw it before it's downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCatalog {
    format: u32,
    #[serde(default)]
    packs: Vec<serde_json::Value>,
}

/// The catalog as read: the packs this Titos can use, by kind then name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub packs: Vec<Pack>,
    /// When it was downloaded (Unix time), 0 if never.
    pub fetched: i64,
}

impl Catalog {
    pub fn get(&self, id: &str) -> Option<&Pack> {
        self.packs.iter().find(|p| p.id == id)
    }

    pub fn of(&self, kind: ExtraKind) -> impl Iterator<Item = &Pack> {
        self.packs.iter().filter(move |p| p.kind == kind)
    }

    pub fn stale(&self, now: i64) -> bool {
        now - self.fetched > REFRESH_EVERY || now < self.fetched
    }
}

/// A pack on this Kindle: what it was, and the files it put there (relative to its root).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub kind: ExtraKind,
    pub name: String,
    pub version: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub packs: Vec<Installed>,
}

impl Registry {
    pub fn load(places: &Places) -> Registry {
        fs::read(places.installed_file()).ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, places: &Places) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&places.installed_file(), &text).map_err(|e| format!("Can't save the list of extras: {}.", e))
    }

    pub fn get(&self, id: &str) -> Option<&Installed> {
        self.packs.iter().find(|p| p.id == id)
    }
}

/// Where a pack stands on this Kindle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Available,
    Installed,
    /// Installed, and the catalog has another version.
    Update,
}

pub fn status(registry: &Registry, pack: &Pack) -> Status {
    match registry.get(&pack.id) {
        None => Status::Available,
        Some(i) if i.version != pack.version => Status::Update,
        Some(_) => Status::Installed,
    }
}

/// The catalog's URL for `base`: a folder (ends with `/`), or the index itself.
fn index_url(base: &str) -> String {
    let base = base.trim();
    if base.ends_with(".json") {
        base.to_string()
    } else if base.ends_with('/') {
        format!("{}{}", base, INDEX)
    } else {
        format!("{}/{}", base, INDEX)
    }
}

/// `url` read relative to the catalog at `index` (an absolute URL stays as it is).
fn join(index: &str, url: &str) -> String {
    if url.contains("://") {
        return url.to_string();
    }
    let folder = index.rfind('/').map_or(index, |i| &index[..=i]);
    format!("{}{}", folder, url.trim_start_matches('/'))
}

/// Small files through curl, as the rest of Titos does.
fn fetch(url: &str, max: u64) -> Result<Vec<u8>, String> {
    let output = Command::new("curl")
        .args(["-fsSL", "--max-time", "30", "--proto", "=https,http", "--max-filesize", &max.to_string()])
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Can't run curl: {}.", e))?;
    if !output.status.success() {
        return Err(format!("Can't reach the extras ({}).", curl_error(&output.stderr, output.status.code())));
    }
    Ok(output.stdout)
}

fn curl_error(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let line = line.strip_prefix("curl: ").unwrap_or(line);
    if line.is_empty() { format!("curl {}", code.unwrap_or(-1)) } else { line.to_string() }
}

/// The catalog's key, when there is one.
fn public_key(key: &str) -> Option<PublicKey> {
    key.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
        .find_map(|l| PublicKey::from_base64(l).ok())
}

/// `index` was signed with `key` (when there is a key).
fn verify_index(index: &[u8], signature: Option<&[u8]>, key: &str) -> Result<(), String> {
    let Some(key) = public_key(key) else { return Ok(()) };
    let signature = signature.ok_or("The extras' catalog isn't signed.")?;
    let sig = Signature::decode(&String::from_utf8_lossy(signature)).map_err(|_| "Bad signature on the extras' catalog.".to_string())?;
    key.verify(index, &sig, false).map_err(|_| "The extras' catalog isn't signed by Titos' key.".to_string())?;
    if !sig.trusted_comment().starts_with(TRUSTED_COMMENT) {
        return Err("The signature isn't for an extras catalog.".to_string());
    }
    Ok(())
}

/// The packs in a catalog that this Titos (`build`, 0 if unknown) can use, by kind then name.
/// Packs of a kind it doesn't know (made for a later Titos) are left out.
fn parse(index: &[u8], build: u32) -> Result<Vec<Pack>, String> {
    let raw: RawCatalog = serde_json::from_slice(index).map_err(|e| format!("Bad extras catalog: {}.", e))?;
    if raw.format > FORMAT {
        return Err("The extras' catalog is for a newer Titos: update Titos first.".to_string());
    }
    let mut packs: Vec<Pack> = raw.packs.into_iter()
        .filter(|v| v.get("kind").and_then(|k| k.as_str()).and_then(ExtraKind::from_key).is_some())
        .filter_map(|v| serde_json::from_value::<Pack>(v).ok())
        .filter(|p| valid_id(&p.id) && (build == 0 || p.min_build <= build))
        .collect();
    packs.sort_by(|a, b| (a.kind.key(), a.name.to_lowercase()).cmp(&(b.kind.key(), b.name.to_lowercase())));
    packs.dedup_by(|a, b| a.id == b.id);
    Ok(packs)
}

/// A pack's id is a folder's name: letters, digits, `-` and `_`.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id != "default"
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The catalog last downloaded from `base`, checked again (none: never downloaded, or no
/// longer valid).
pub fn cached(places: &Places, base: &str, build: u32) -> Option<Catalog> {
    let index = fs::read(places.state.join(INDEX)).ok()?;
    let signature = fs::read(places.state.join(INDEX_SIG)).ok();
    verify_index(&index, signature.as_deref(), PUBLIC_KEY).ok()?;
    let fetched = fs::metadata(places.state.join(INDEX)).ok()?.modified().ok()?
        .duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let url = index_url(base);
    let packs = parse(&index, build).ok()?.into_iter().map(|mut p| { p.url = join(&url, &p.url); p }).collect();
    Some(Catalog { packs, fetched })
}

/// Downloads the catalog at `base`, checks it and keeps it (see [`cached`]).
pub fn refresh(places: &Places, base: &str, build: u32) -> Result<Catalog, String> {
    let url = index_url(base);
    let index = fetch(&url, 1024 * 1024)?;
    let signature = if public_key(PUBLIC_KEY).is_some() {
        Some(fetch(&join(&url, INDEX_SIG), 4096)?)
    } else {
        None
    };
    verify_index(&index, signature.as_deref(), PUBLIC_KEY)?;
    let packs = parse(&index, build)?;
    fs::create_dir_all(&places.state).map_err(|e| format!("Can't create {}: {}.", places.state.display(), e))?;
    write_atomic(&places.state.join(INDEX), &index).ok();
    match &signature {
        Some(s) => { write_atomic(&places.state.join(INDEX_SIG), s).ok(); },
        None => { fs::remove_file(places.state.join(INDEX_SIG)).ok(); },
    }
    // The packs' URLs are relative to where the catalog was found.
    let packs = packs.into_iter().map(|mut p| { p.url = join(&url, &p.url); p }).collect();
    Ok(Catalog { packs, fetched: chrono::Utc::now().timestamp() })
}

/// Downloads `pack` (its URL as [`refresh`] made it), checks it and installs it, in place of
/// the version there was. Returns what's now installed.
pub fn install(places: &Places, pack: &Pack) -> Result<Installed, String> {
    if pack.size > MAX_SIZE || pack.unpacked > MAX_SIZE {
        return Err(format!("{} is too big.", pack.name));
    }
    let downloads = places.downloads();
    fs::create_dir_all(&downloads).map_err(|e| format!("Can't create {}: {}.", downloads.display(), e))?;
    let archive = downloads.join(format!("{}.tar.gz", pack.id));
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--connect-timeout", "30", "--speed-limit", "1024", "--speed-time", "60",
               "--proto", "=https,http", "--max-filesize", &pack.size.to_string(), "-o"])
        .arg(&archive)
        .arg(&pack.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Can't run curl: {}.", e))?;
    if !status.status.success() {
        fs::remove_file(&archive).ok();
        return Err(format!("Download failed ({}).", curl_error(&status.stderr, status.status.code())));
    }
    let result = install_archive(places, pack, &archive);
    fs::remove_file(&archive).ok();
    result
}

/// Installs a downloaded archive of `pack`: checked against the catalog first.
pub fn install_archive(places: &Places, pack: &Pack, archive: &Path) -> Result<Installed, String> {
    let _one_at_a_time = lock();
    let data = fs::read(archive).map_err(|e| format!("Can't read the download: {}.", e))?;
    if data.len() as u64 != pack.size {
        return Err(format!("The download has {} bytes, not {}.", data.len(), pack.size));
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{:02x}", b)).collect();
    if sum != pack.sha256.to_lowercase() {
        return Err("The download is damaged (sha256): not installed.".to_string());
    }
    let files = unpack(&data, pack.kind)?;
    if files.is_empty() {
        return Err(format!("{} has nothing in it.", pack.name));
    }
    if pack.kind == ExtraKind::Layouts {
        if crate::home_layout::BUILT_IN.iter().any(|l| l.0 == pack.id) {
            return Err(format!("{} has the name of one of Titos' layouts.", pack.name));
        }
        let text = files.iter().find(|(n, _)| n == "layout.toml").map(|(_, b)| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| format!("{} has no layout.toml.", pack.name))?;
        crate::home_layout::parse(&text).map_err(|e| format!("Bad layout.toml: {}.", e))?;
    }

    let mut registry = Registry::load(places);
    let old = registry.get(&pack.id).cloned();
    let root = places.root(pack.kind, &pack.id);
    // What's already there isn't in the way. A pack's folder (copied by hand, or left by an
    // install that didn't finish): a file of the same name is replaced by the pack's, any other
    // is left as it is. Pictures share their folders with the user's own photos: one of the same
    // name stays, and the pack goes without it. Only the pack's own files are its (Remove).
    let mut files = files;
    if pack.kind == ExtraKind::Pictures {
        files.retain(|(name, _)| old.as_ref().is_some_and(|o| o.files.contains(name)) || !root.join(name).exists());
        if files.is_empty() {
            return Err(format!("Every picture of {} has the name of one already here.", pack.name));
        }
    }

    // Written next to where they go (same file system), then moved in.
    let stage = places.state.join("stage").join(&pack.id);
    fs::remove_dir_all(&stage).ok();
    for (name, bytes) in &files {
        let path = stage.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Can't unpack: {}.", e))?;
        }
        fs::write(&path, bytes).map_err(|e| format!("Can't unpack: {}.", e))?;
    }
    if let Some(old) = &old {
        remove_files(&root, &old.files, old.kind);
    }
    for (name, _) in &files {
        let to = root.join(name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Can't create {}: {}.", parent.display(), e))?;
        }
        let from = stage.join(name);
        if fs::rename(&from, &to).is_err() {
            fs::copy(&from, &to).map_err(|e| format!("Can't install {}: {}.", name, e))?;
        }
    }
    fs::remove_dir_all(&stage).ok();
    if let Some(parent) = stage.parent() {
        fs::remove_dir(parent).ok();
    }

    let installed = Installed { id: pack.id.clone(), kind: pack.kind, name: pack.name.clone(), version: pack.version.clone(),
                                files: files.into_iter().map(|(n, _)| n).collect() };
    registry.packs.retain(|p| p.id != pack.id);
    registry.packs.push(installed.clone());
    registry.save(places)?;
    Ok(installed)
}

/// Takes away a pack this module installed, every file of it.
pub fn remove(places: &Places, id: &str) -> Result<(), String> {
    let _one_at_a_time = lock();
    let mut registry = Registry::load(places);
    let Some(old) = registry.get(id).cloned() else {
        return Err("It wasn't downloaded here.".to_string());
    };
    remove_files(&places.root(old.kind, &old.id), &old.files, old.kind);
    registry.packs.retain(|p| p.id != id);
    registry.save(places)
}

/// One install or removal at a time: two at once (two themes needing the same font) would each
/// find the other's folder there but not yet in installed.json, and save over its registry.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn remove_files(root: &Path, files: &[String], kind: ExtraKind) {
    for name in files {
        if safe_path(name).is_some() {
            fs::remove_file(root.join(name)).ok();
        }
    }
    // The pack's own folder, once empty (left when the user put something of theirs in it).
    if kind != ExtraKind::Pictures {
        let mut dirs: Vec<PathBuf> = files.iter().filter_map(|n| Path::new(n).parent().map(|p| root.join(p))).collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        dirs.dedup();
        for d in dirs {
            fs::remove_dir(d).ok();
        }
        fs::remove_dir(root).ok();
    }
}

/// `name` as a relative path of plain folder names, or none.
fn safe_path(name: &str) -> Option<PathBuf> {
    let path = Path::new(name);
    let ok = !name.is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
        && !path.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
    ok.then(|| path.to_path_buf())
}

/// The file `name` may be in a pack of `kind` (where it goes, what it is).
fn allowed(kind: ExtraKind, name: &str) -> bool {
    let path = Path::new(name);
    let file = path.file_name().map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
    let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
    let depth = path.components().count();
    let license = matches!(ext.as_str(), "txt" | "md") || file == "license" || file == "ofl";
    match kind {
        ExtraKind::Icons => depth == 1 && ((file.starts_with("ui-") && ext == "svg") || (file.starts_with("art-") && ext == "png") || license),
        ExtraKind::Fonts => depth <= 2 && (matches!(ext.as_str(), "ttf" | "otf") || license),
        ExtraKind::Pictures => is_picture_path(path),
        ExtraKind::Themes => (depth == 1 && (file == "theme.toml" || license)) || is_picture_path(path),
        ExtraKind::Layouts => depth == 1 && (file == "layout.toml" || license),
    }
}

/// `home/<picture>` or `sleep/<picture>`.
fn is_picture_path(path: &Path) -> bool {
    let ext = path.extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
    path.components().count() == 2
        && matches!(path.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).as_deref(), Some("home" | "sleep"))
        && matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg")
}

/// The files of a pack's archive (`files/…` in a .tar.gz), checked: plain files only, paths
/// that stay in their folder, the kinds of files the pack's kind may bring, within the sizes.
fn unpack(data: &[u8], kind: ExtraKind) -> Result<Vec<(String, Vec<u8>)>, String> {
    let gz = flate2::read::GzDecoder::new(data);
    let mut archive = tar::Archive::new(gz);
    let mut files = Vec::new();
    let mut total = 0u64;
    let bad = |e: io::Error| format!("Bad pack: {}.", e);
    for entry in archive.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        let path = entry.path().map_err(bad)?.to_string_lossy().replace('\\', "/");
        let path = path.trim_start_matches("./").to_string();
        let kind_of = entry.header().entry_type();
        if kind_of.is_dir() || path == "pack.toml" || !path.starts_with("files/") {
            continue;
        }
        let name = path["files/".len()..].to_string();
        if !kind_of.is_file() {
            return Err(format!("Bad pack: {} isn't a plain file.", name));
        }
        if safe_path(&name).is_none() {
            return Err(format!("Bad pack: “{}”.", name));
        }
        if !allowed(kind, &name) {
            continue;
        }
        total += entry.size();
        if total > MAX_SIZE {
            return Err("Bad pack: too big.".to_string());
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes).map_err(bad)?;
        files.push((name, bytes));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files.dedup_by(|a, b| a.0 == b.0);
    Ok(files)
}

// ---------------------------------------------------------------- Themes

/// A theme's `theme.toml`: the packs it needs (downloaded with it), then what it sets. A
/// setting it leaves out stays as it is.
///
/// ```toml
/// requires = ["wibu", "literata"]
/// [settings]
/// layout = "wibu"                 # home.layout: classic, dashboard, wibu or a layout pack's id
/// icons = "wibu"                  # appearance.icons: an icon pack's id, or "default"
/// system-font = "noto-serif"      # appearance.font
/// reading-font = "Literata"       # ignored: the book font is chosen while reading
/// home-picture = "home/hills.png" # home.picture: one of the theme's, "titos:" or "none:"
/// sleep-screen = "sleep/moon.png" # rest.sleep-screen: one of the theme's, "logo:" or "cover:"
/// dark-mode = false               # ignored: dark pages are the reader's (Aa → Theme)
/// ```
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Theme {
    pub requires: Vec<String>,
    pub settings: ThemeSettings,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ThemeSettings {
    pub layout: Option<String>,
    pub icons: Option<String>,
    pub system_font: Option<String>,
    /// Read but not applied: the book font is the reader's (its Display sheet).
    pub reading_font: Option<String>,
    /// As in titos.toml once read by [`theme`]: a picture's full path, or "titos:", "none:".
    pub home_picture: Option<String>,
    pub sleep_screen: Option<String>,
    /// Read but not applied: dark pages are the reader's (its Theme sheet).
    pub dark_mode: Option<bool>,
}

/// The theme `id` as installed, checked, its pictures made full paths.
pub fn theme(places: &Places, id: &str) -> Result<Theme, String> {
    let root = places.root(ExtraKind::Themes, id);
    let text = fs::read_to_string(root.join("theme.toml")).map_err(|_| "The theme has no theme.toml.".to_string())?;
    parse_theme(&text, &root)
}

fn parse_theme(text: &str, root: &Path) -> Result<Theme, String> {
    let mut t: Theme = toml::from_str(text).map_err(|e| format!("Bad theme.toml: {}.", e.message()))?;
    let s = &mut t.settings;
    if let Some(l) = &s.layout {
        if !crate::home_layout::safe_id(l) {
            return Err(format!("Bad theme.toml: no layout called “{}”.", l));
        }
    }
    if let Some(i) = &s.icons {
        if i != crate::titos_file::DEFAULT_ICON_PACK && !valid_id(i) {
            return Err(format!("Bad theme.toml: no icon pack called “{}”.", i));
        }
    }
    let picture = |value: &str, folder: &str, specials: &[&str]| -> Result<String, String> {
        if specials.contains(&value) {
            return Ok(value.to_string());
        }
        match safe_path(value) {
            Some(p) if p.starts_with(folder) && is_picture_path(&p) => Ok(root.join(p).to_string_lossy().into_owned()),
            _ => Err(format!("Bad theme.toml: “{}” isn't one of the theme's pictures in {}/.", value, folder)),
        }
    };
    if let Some(v) = s.home_picture.take() {
        s.home_picture = Some(picture(&v, "home", &["titos:", "none:"])?);
    }
    if let Some(v) = s.sleep_screen.take() {
        s.sleep_screen = Some(picture(&v, "sleep", &["logo:", "cover:"])?);
    }
    t.requires.retain(|r| valid_id(r));
    Ok(t)
}

/// A pack that's on the Kindle without having been downloaded here: copied by hand (an icon
/// pack, a font, a layout, a theme). It counts as there: a theme that needs it uses it, and
/// Settings shows it instead of a Download button. Pictures share their folders: never.
pub fn on_kindle(places: &Places, kind: ExtraKind, id: &str) -> bool {
    if !valid_id(id) {
        return false;
    }
    let root = places.root(kind, id);
    match kind {
        ExtraKind::Icons | ExtraKind::Fonts => fs::read_dir(root).is_ok_and(|mut d| d.next().is_some()),
        ExtraKind::Layouts => root.join("layout.toml").is_file(),
        ExtraKind::Themes => root.join("theme.toml").is_file(),
        ExtraKind::Pictures => false,
    }
}

/// Pack `id` is on the Kindle: downloaded here, or copied by hand ([`on_kindle`]) as a pack of
/// `kind` (unknown: as any kind). What everything that asks "is it there?" asks.
pub fn present(places: &Places, registry: &Registry, kind: Option<ExtraKind>, id: &str) -> bool {
    registry.get(id).is_some()
        || kind.map_or(ExtraKind::ALL.to_vec(), |k| vec![k]).into_iter().any(|k| on_kindle(places, k, id))
}

/// The packs of `kind` copied by hand ([`on_kindle`], not in `registry`), by id.
pub fn by_hand(places: &Places, registry: &Registry, kind: ExtraKind) -> Vec<String> {
    let dir = match kind {
        ExtraKind::Icons => places.icons.clone(),
        ExtraKind::Fonts => places.fonts.clone(),
        ExtraKind::Layouts => places.layouts(),
        ExtraKind::Themes => places.state.join("themes"),
        ExtraKind::Pictures => return Vec::new(),
    };
    let mut ids: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|id| registry.get(id).is_none() && on_kindle(places, kind, id))
        .collect();
    ids.sort();
    ids
}

/// Installs `pack`, then, for a theme, the packs it needs that aren't here or have another
/// version in `catalog`. Returns the names of the packs it needed and couldn't get.
pub fn install_with_requires(places: &Places, catalog: &[Pack], pack: &Pack) -> Result<Vec<String>, String> {
    install(places, pack)?;
    if pack.kind != ExtraKind::Themes {
        return Ok(Vec::new());
    }
    let theme = theme(places, &pack.id)?;
    let mut missing = Vec::new();
    for id in &theme.requires {
        let registry = Registry::load(places);
        let in_catalog = catalog.iter().find(|p| &p.id == id && p.kind != ExtraKind::Themes);
        match in_catalog {
            // There already (downloaded, or copied by hand): used as it is.
            Some(p) if status(&registry, p) == Status::Installed => (),
            Some(p) if registry.get(id).is_none() && on_kindle(places, p.kind, id) => (),
            // Not there, or an older version of ours: downloaded.
            Some(p) => if let Err(e) = install(places, p) {
                missing.push(format!("{} ({})", p.name, e));
            },
            None if present(places, &registry, None, id) => (),
            None => missing.push(id.clone()),
        }
    }
    Ok(missing)
}

fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

/// "1.2 MB", "340 KB".
pub fn size_label(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else {
        format!("{} KB", (bytes / 1000).max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(name: &str) -> Places {
        let dir = std::env::temp_dir().join(format!("titos-extras-test-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&dir).ok();
        Places { icons: dir.join("icons"), fonts: dir.join("fonts"), pictures: dir.join("wallpapers"), state: dir.join("state") }
    }

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default()));
        let mut put = |name: &str, data: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            tar.append_data(&mut h, name, data).unwrap();
        };
        put("pack.toml", b"id = \"x\"");
        for (n, d) in files {
            put(n, d);
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn pack_for(places: &Places, id: &str, kind: ExtraKind, version: &str, data: &[u8]) -> (Pack, PathBuf) {
        let path = places.state.join(format!("{}-{}.tar.gz", id, version));
        fs::create_dir_all(&places.state).unwrap();
        fs::write(&path, data).unwrap();
        let sha256 = Sha256::digest(data).iter().map(|b| format!("{:02x}", b)).collect();
        (Pack { id: id.into(), kind, name: id.into(), version: version.into(), description: String::new(), author: String::new(),
                license: String::new(), url: String::new(), size: data.len() as u64, sha256, unpacked: 0, files: 0, min_build: 0,
                sketch: None }, path)
    }

    #[test]
    fn installs_updates_and_removes_an_icon_pack() {
        let p = places("icons");
        let v1 = archive(&[("files/ui-wifi.svg", b"<svg/>"), ("files/ui-home.svg", b"<svg/>"), ("files/run.sh", b"rm -rf /")]);
        let (pack, path) = pack_for(&p, "cats", ExtraKind::Icons, "1.0", &v1);
        let installed = install_archive(&p, &pack, &path).unwrap();
        assert_eq!(installed.files, vec!["ui-home.svg", "ui-wifi.svg"]);
        assert!(p.icons.join("cats/ui-wifi.svg").exists());
        assert!(!p.icons.join("cats/run.sh").exists());
        assert_eq!(status(&Registry::load(&p), &Pack { version: "1.1".into(), ..pack.clone() }), Status::Update);

        let v2 = archive(&[("files/ui-wifi.svg", b"<svg v2/>")]);
        let (pack2, path2) = pack_for(&p, "cats", ExtraKind::Icons, "1.1", &v2);
        install_archive(&p, &pack2, &path2).unwrap();
        assert!(!p.icons.join("cats/ui-home.svg").exists());
        assert_eq!(fs::read(p.icons.join("cats/ui-wifi.svg")).unwrap(), b"<svg v2/>");
        assert_eq!(status(&Registry::load(&p), &pack2), Status::Installed);

        remove(&p, "cats").unwrap();
        assert!(!p.icons.join("cats").exists());
        assert!(Registry::load(&p).packs.is_empty());
    }

    #[test]
    fn takes_over_a_leftover_folder_and_installs_one_at_a_time() {
        let p = places("leftover");
        let data = archive(&[("files/ui-wifi.svg", b"<svg/>")]);
        let (pack, path) = pack_for(&p, "cats", ExtraKind::Icons, "1.0", &data);
        // Left by an install that didn't finish: taken over.
        fs::create_dir_all(p.icons.join("cats")).unwrap();
        fs::write(p.icons.join("cats/ui-wifi.svg"), b"old").unwrap();
        install_archive(&p, &pack, &path).unwrap();
        assert_eq!(fs::read(p.icons.join("cats/ui-wifi.svg")).unwrap(), b"<svg/>");
        // Someone's own file in it: left alone, and not the pack's.
        let (other, other_path) = pack_for(&p, "dogs", ExtraKind::Icons, "1.0", &data);
        fs::create_dir_all(p.icons.join("dogs")).unwrap();
        fs::write(p.icons.join("dogs/mine.svg"), b"mine").unwrap();
        assert_eq!(install_archive(&p, &other, &other_path).unwrap().files, vec!["ui-wifi.svg"]);
        remove(&p, "dogs").unwrap();
        assert_eq!(fs::read(p.icons.join("dogs/mine.svg")).unwrap(), b"mine");
        // The same pack twice at once (two themes needing it): no error, one entry.
        remove(&p, "cats").unwrap();
        let threads: Vec<_> = (0..4).map(|_| {
            let (p, pack, path) = (p.clone(), pack.clone(), path.clone());
            std::thread::spawn(move || install_archive(&p, &pack, &path))
        }).collect();
        for t in threads {
            t.join().unwrap().unwrap();
        }
        assert_eq!(Registry::load(&p).packs.iter().filter(|i| i.id == "cats").count(), 1);
    }

    #[test]
    fn refuses_a_damaged_download_and_paths_outside() {
        let p = places("bad");
        let data = archive(&[("files/ui-wifi.svg", b"<svg/>")]);
        let (mut pack, path) = pack_for(&p, "x", ExtraKind::Icons, "1", &data);
        pack.sha256 = "00".into();
        assert!(install_archive(&p, &pack, &path).unwrap_err().contains("damaged"));
        assert!(safe_path("../etc/passwd").is_none());
        assert!(safe_path("/etc/passwd").is_none());
        assert!(safe_path("home/.hidden.png").is_none());
        assert!(safe_path("home/sea.png").is_some());
    }

    #[test]
    fn pictures_leave_the_users_own_alone() {
        let p = places("pictures");
        fs::create_dir_all(p.pictures.join("home")).unwrap();
        fs::write(p.pictures.join("home/sea.png"), b"mine").unwrap();
        let data = archive(&[("files/home/sea.png", b"theirs"), ("files/sleep/moon.png", b"m")]);
        let (pack, path) = pack_for(&p, "sea", ExtraKind::Pictures, "1", &data);
        // The user's sea.png stays; the pack comes without its own.
        assert_eq!(install_archive(&p, &pack, &path).unwrap().files, vec!["sleep/moon.png"]);
        assert_eq!(fs::read(p.pictures.join("home/sea.png")).unwrap(), b"mine");
        remove(&p, "sea").unwrap();
        assert_eq!(fs::read(p.pictures.join("home/sea.png")).unwrap(), b"mine");

        let data = archive(&[("files/home/hills.png", b"h"), ("files/sleep/moon.png", b"m"), ("files/other/x.png", b"x")]);
        let (pack, path) = pack_for(&p, "hills", ExtraKind::Pictures, "1", &data);
        assert_eq!(install_archive(&p, &pack, &path).unwrap().files, vec!["home/hills.png", "sleep/moon.png"]);
        remove(&p, "hills").unwrap();
        assert!(!p.pictures.join("home/hills.png").exists());
        assert!(p.pictures.join("home/sea.png").exists());
    }

    #[test]
    fn installs_and_reads_a_theme() {
        let p = places("theme");
        let toml = br#"requires = ["wibu", "../x"]
[settings]
layout = "wibu"
icons = "wibu"
reading-font = "Literata"
home-picture = "home/hills.png"
sleep-screen = "logo:"
dark-mode = false
"#;
        let data = archive(&[("files/theme.toml", toml), ("files/home/hills.png", b"h"), ("files/run.sh", b"x")]);
        let (pack, path) = pack_for(&p, "cozy", ExtraKind::Themes, "1", &data);
        assert_eq!(install_archive(&p, &pack, &path).unwrap().files, vec!["home/hills.png", "theme.toml"]);
        let t = theme(&p, "cozy").unwrap();
        assert_eq!(t.requires, vec!["wibu"]);
        assert_eq!(t.settings.layout.as_deref(), Some("wibu"));
        assert_eq!(t.settings.home_picture, Some(p.state.join("themes/cozy/home/hills.png").to_string_lossy().into_owned()));
        assert_eq!(t.settings.sleep_screen.as_deref(), Some("logo:"));
        assert_eq!(t.settings.system_font, None);

        let root = Path::new("/t");
        assert!(parse_theme("[settings]\nlayout = \"../grid\"", root).is_err());
        assert!(parse_theme("[settings]\nlayout = \"grid\"", root).is_ok());
        assert!(parse_theme("[settings]\nhome-picture = \"../../etc/x.png\"", root).is_err());
        assert!(parse_theme("[settings]\nhome-picture = \"sleep/x.png\"", root).is_err());
        assert!(parse_theme("[settings]\nicons = \"a/b\"", root).is_err());
        assert!(parse_theme("[settings]\nicons = \"default\"\nfuture = 1", root).is_ok());
    }

    #[test]
    fn sees_an_icon_pack_copied_by_hand() {
        let p = places("byhand");
        // The user's own wibu, with a file the catalog's hasn't: kept, and enough for the theme.
        fs::create_dir_all(p.icons.join("wibu")).unwrap();
        fs::write(p.icons.join("wibu/ui-extra.svg"), b"mine").unwrap();
        assert!(on_kindle(&p, ExtraKind::Icons, "wibu"));
        assert!(!on_kindle(&p, ExtraKind::Icons, "cats"));
        assert_eq!(by_hand(&p, &Registry::load(&p), ExtraKind::Icons), vec!["wibu"]);
        fs::create_dir_all(p.layouts().join("mine")).unwrap();
        assert!(by_hand(&p, &Registry::load(&p), ExtraKind::Layouts).is_empty());
        fs::write(p.layouts().join("mine/layout.toml"), b"").unwrap();
        assert_eq!(by_hand(&p, &Registry::load(&p), ExtraKind::Layouts), vec!["mine"]);
        assert!(!on_kindle(&p, ExtraKind::Pictures, "wibu"));
        assert_eq!(fs::read(p.icons.join("wibu/ui-extra.svg")).unwrap(), b"mine");
    }

    #[test]
    fn installs_a_layout_and_refuses_a_bad_one() {
        let p = places("layout");
        let good = b"name = \"Shelf\"\n[[row]]\nblocks = [{ kind = \"library\" }]\n";
        let data = archive(&[("files/layout.toml", good), ("files/preview.png", b"x")]);
        let (pack, path) = pack_for(&p, "shelf", ExtraKind::Layouts, "1", &data);
        assert_eq!(install_archive(&p, &pack, &path).unwrap().files, vec!["layout.toml"]);
        assert!(crate::home_layout::load_from(&p.layouts(), "shelf").is_some());

        let bad = archive(&[("files/layout.toml", b"name = \"Bad\"\n[[row]]\nblocks = [{ kind = \"rail\" }]\n")]);
        let (pack, path) = pack_for(&p, "bad", ExtraKind::Layouts, "1", &bad);
        assert!(install_archive(&p, &pack, &path).unwrap_err().contains("layout.toml"));
        let (pack, path) = pack_for(&p, "wibu", ExtraKind::Layouts, "1", &data);
        assert!(install_archive(&p, &pack, &path).is_err());
        assert!(!p.layouts().join("bad").exists());
    }

    #[test]
    fn reads_a_catalog() {
        let index = br#"{"format": 1, "packs": [
            {"id": "wibu", "kind": "icons", "name": "Wibu", "version": "1.0", "url": "icons-wibu-1.0.tar.gz", "size": 10, "sha256": "ab"},
            {"id": "later", "kind": "widgets", "name": "Later", "version": "1", "url": "t.tar.gz", "size": 1, "sha256": "ab"},
            {"id": "new", "kind": "fonts", "name": "New", "version": "1", "url": "f.tar.gz", "size": 1, "sha256": "ab", "min_build": 9999},
            {"id": "../x", "kind": "fonts", "name": "Bad", "version": "1", "url": "f.tar.gz", "size": 1, "sha256": "ab"}
        ]}"#;
        let packs = parse(index, 1600).unwrap();
        assert_eq!(packs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["wibu"]);
        assert_eq!(parse(index, 0).unwrap().len(), 2);
        assert!(parse(br#"{"format": 2, "packs": []}"#, 0).is_err());
        assert_eq!(join("https://x.org/a/index.json", "p.tar.gz"), "https://x.org/a/p.tar.gz");
        assert_eq!(index_url("https://x.org/a"), "https://x.org/a/index.json");
    }

    #[test]
    fn checks_the_signature_once_there_is_a_key() {
        // A key made for these tests only (minisign -G -W), and a catalog it signed.
        let key = include_str!("../tests/fixtures/extras/test.pub");
        let index = include_bytes!("../tests/fixtures/extras/index.json");
        let good = include_bytes!("../tests/fixtures/extras/index.json.minisig");
        let other = include_bytes!("../tests/fixtures/extras/other.minisig");
        assert!(verify_index(index, None, "# no key yet").is_ok());
        assert!(verify_index(index, Some(good), key).is_ok());
        assert!(verify_index(index, None, key).is_err());
        assert!(verify_index(b"{\"format\": 1, \"packs\": [1]}", Some(good), key).is_err());
        assert!(verify_index(index, Some(other), key).unwrap_err().contains("isn't for"));
    }
}
