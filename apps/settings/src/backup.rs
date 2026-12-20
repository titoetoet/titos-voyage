//! System → Backup: the data worth keeping, in `/mnt/us/titos-backup-YYYYMMDD.tar.gz`, where a
//! computer (USB drive) or a browser (Wi-Fi Transfer) can take it. Notes, the reader's
//! highlights, positions and stats, Flashcards' schedule and log, the feeds, and every app's
//! settings. Never books, caches nor logs.
//!
//! Written by `tar czf` (BusyBox on the Kindle) to a `.part` file, read back (every path asked
//! for must be in it), then renamed: a second backup the same day replaces the first only once
//! it's whole, and the first is put back if the rename fails.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::sys;

/// Paths on the Kindle (files or folders), kept when they exist.
pub const SOURCES: &[&str] = &[
    // Titos: its settings (not ai.toml: it holds an API key), reading stats, feeds (not the
    // articles' copies nor thumbnails: they come again), power-watch's settings.
    "/var/local/titos/titos.toml",
    "/var/local/titos/reading-stats.json",
    // The words looked up while reading (Contents → Words, Flashcards).
    "/var/local/titos/vocabulary.json",
    "/var/local/titos/power.conf",
    // Ad blocking: on or off, the lists (not the rules: they are downloaded again).
    "/var/local/titos/adblock.toml",
    "/var/local/titos/feeds/feeds.toml",
    "/var/local/titos/feeds/items.json",
    // The reader's library: highlights, notes, positions (one file per book).
    "/mnt/us/documents/.metadata.json",
    "/mnt/us/documents/.reading-states",
    // Notes, with its trash.
    "/var/local/notes/data",
    // Calendar: the events and the notes' reminders, the quotes of one's own.
    "/var/local/calendar/data",
    // Flashcards: the decks, their schedule and the review log.
    "/mnt/us/flashcards",
    // The apps' own state.
    "/var/local/audiobooks/library.json",
    "/var/local/calculator/history.txt",
    "/var/local/sudoku/sudoku.state",
];

/// Every app's settings: `/var/local/<app>/<app>.prefs`.
const PREFS_ROOT: &str = "/var/local";
pub const DEST_DIR: &str = "/mnt/us";
const PREFIX: &str = "titos-backup-";
const SUFFIX: &str = ".tar.gz";
/// Room left on the drive besides the backup.
const SPARE: u64 = 4 * 1024 * 1024;

/// `titos-backup-20261206.tar.gz`.
pub fn file_name(date: &str) -> String {
    format!("{}{}{}", PREFIX, date, SUFFIX)
}

pub fn is_backup(name: &str) -> bool {
    name.strip_prefix(PREFIX).and_then(|r| r.strip_suffix(SUFFIX))
        .is_some_and(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
}

/// The paths to save, relative to `/` (what tar is given), that exist below `root` (`/` on
/// the Kindle, the emulator's stand-in on the PC).
pub fn entries(root: &Path) -> Vec<String> {
    let mut rels: Vec<String> = SOURCES.iter().map(|p| p.trim_start_matches('/').to_string()).collect();
    if let Ok(apps) = fs::read_dir(root.join(PREFS_ROOT.trim_start_matches('/'))) {
        let mut prefs: Vec<String> = apps.flatten().filter_map(|app| {
            let name = app.file_name().to_string_lossy().into_owned();
            let rel = format!("{}/{}/{}.prefs", PREFS_ROOT.trim_start_matches('/'), name, name);
            root.join(&rel).is_file().then_some(rel)
        }).collect();
        prefs.sort();
        rels.extend(prefs);
    }
    rels.retain(|r| root.join(r).exists());
    rels
}

/// The size of the files below `path`, symbolic links not followed.
pub fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if meta.is_dir() {
        fs::read_dir(path).map(|d| d.flatten().map(|e| size(&e.path())).sum()).unwrap_or(0)
    } else {
        meta.len()
    }
}

/// The backups on the drive, newest first: path, size.
pub fn existing() -> Vec<(PathBuf, u64)> {
    let dir = sys::device_path(DEST_DIR);
    let mut found: Vec<(PathBuf, u64)> = fs::read_dir(&dir).map(|d| d.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        is_backup(&name).then(|| (e.path(), e.metadata().map_or(0, |m| m.len())))
    }).collect()).unwrap_or_default();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found
}

/// What a backup made.
#[derive(Debug, Clone)]
pub struct Made {
    pub path: PathBuf,
    pub size: u64,
    pub entries: usize,
}

/// Makes today's backup.
pub fn run() -> Result<Made, String> {
    let date = ui::chrono::Local::now().format("%Y%m%d").to_string();
    make(&sys::device_path("/"), &sys::device_path(DEST_DIR), &date)
}

/// Saves [`entries`] below `root` to `dest_dir/titos-backup-<date>.tar.gz`.
pub fn make(root: &Path, dest_dir: &Path, date: &str) -> Result<Made, String> {
    let rels = entries(root);
    if rels.is_empty() {
        return Err("Nothing to back up yet.".to_string());
    }
    let need: u64 = rels.iter().map(|r| size(&root.join(r))).sum::<u64>() + SPARE;
    if !dest_dir.is_dir() {
        return Err(format!("{} isn't there (USB drive mode?).", dest_dir.display()));
    }
    if let Some(u) = sys::usage(&dest_dir.to_string_lossy()) {
        if u.free < need {
            return Err(format!("Not enough room: {} needed, {} free.", sys::human_size(need), sys::human_size(u.free)));
        }
    }
    let target = dest_dir.join(file_name(date));
    let part = dest_dir.join(format!("{}.part", file_name(date)));
    fs::remove_file(&part).ok();
    let result = tar(root, &part, &rels).and_then(|()| check(&part, &rels)).and_then(|entries| {
        replace(&part, &target)?;
        Ok(entries)
    });
    if result.is_err() {
        fs::remove_file(&part).ok();
    }
    let entries = result?;
    let size = fs::metadata(&target).map_or(0, |m| m.len());
    Ok(Made { path: target, size, entries })
}

/// `part` becomes `target`. On FAT32 (/mnt/us) a rename doesn't replace: an older `target`
/// is moved aside first, and back if `part` can't take its place.
fn replace(part: &Path, target: &Path) -> Result<(), String> {
    let old = target.with_extension("gz.old");
    let had_old = target.exists();
    if had_old {
        fs::remove_file(&old).ok();
        fs::rename(target, &old).map_err(|e| format!("Can't replace today's backup: {}.", e))?;
    }
    if let Err(e) = fs::rename(part, target) {
        if had_old {
            fs::rename(&old, target).ok();
        }
        return Err(format!("Can't name the backup: {}.", e));
    }
    if had_old {
        fs::remove_file(&old).ok();
    }
    Ok(())
}

/// `tar czf part -C root rels…`; without gzip in tar (a BusyBox without it), tar piped to gzip,
/// each one's exit status checked.
fn tar(root: &Path, part: &Path, rels: &[String]) -> Result<(), String> {
    let out = Command::new("tar").arg("-czf").arg(part).arg("-C").arg(root).args(rels).output()
        .map_err(|e| format!("Can't run tar: {}.", e))?;
    if out.status.success() && fs::metadata(part).is_ok_and(|m| m.len() > 0) {
        return Ok(());
    }
    let first = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").to_string();
    let file = fs::File::create(part).map_err(|e| format!("Can't create {}: {}.", part.display(), e))?;
    let mut tar = Command::new("tar").arg("-cf").arg("-").arg("-C").arg(root).args(rels)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("Can't run tar: {}.", e))?;
    let piped = tar.stdout.take().ok_or("tar has no output.")?;
    let gzip = Command::new("gzip").arg("-c").stdin(piped).stdout(file).stderr(Stdio::null()).status();
    let tar = tar.wait_with_output().map_err(|e| format!("tar failed: {}.", e))?;
    let gzip = gzip.map_err(|e| format!("Can't run gzip: {}.", e))?;
    if tar.status.success() && gzip.success() {
        return Ok(());
    }
    let second = String::from_utf8_lossy(&tar.stderr).lines().next().unwrap_or("").to_string();
    let why = if !first.is_empty() { first } else if !second.is_empty() { second } else { "gzip failed".to_string() };
    Err(format!("tar failed: {}", why))
}

/// Reads the archive back: every path of `rels` must be in it. Returns how many entries it has.
fn check(part: &Path, rels: &[String]) -> Result<usize, String> {
    let gzip = Command::new("gzip").arg("-dc").arg(part).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
        .map_err(|e| format!("Can't run gzip: {}.", e))?;
    let list = Command::new("tar").arg("-tf").arg("-").stdin(gzip.stdout.ok_or("gzip has no output.")?)
        .output().map_err(|e| format!("Can't run tar: {}.", e))?;
    if !list.status.success() {
        return Err("The backup can't be read back.".to_string());
    }
    let names: Vec<String> = String::from_utf8_lossy(&list.stdout).lines()
        .map(|l| l.trim_start_matches("./").trim_end_matches('/').to_string())
        .filter(|l| !l.is_empty()).collect();
    if let Some(missing) = rels.iter().find(|r| !names.iter().any(|n| n == *r || n.starts_with(&format!("{}/", r)))) {
        return Err(format!("The backup lacks {}.", missing));
    }
    Ok(names.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(file_name("20261206"), "titos-backup-20261206.tar.gz");
        assert!(is_backup("titos-backup-20261206.tar.gz"));
        assert!(!is_backup("titos-backup-20261206.tar.gz.part"));
        assert!(!is_backup("titos-backup-2026126.tar.gz"));
        assert!(!is_backup("titos-backup-../../x.tar.gz"));
    }

    #[test]
    fn backup() {
        let root = std::env::temp_dir().join(format!("settings-backup-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        let w = |rel: &str, text: &str| {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        w("var/local/titos/titos.toml", "a = 1\n");
        w("var/local/titos/ai.toml", "key = \"secret\"\n");
        w("var/local/titos/info.log", "log\n");
        w("var/local/titos/feeds/feeds.toml", "[[feed]]\n");
        w("var/local/titos/feeds/thumbs/x.png", "png");
        w("var/local/notes/data/Hello.md", "# Hello\n");
        w("var/local/notes/notes.prefs", "sort=1\n");
        w("var/local/calculator/calculator.prefs", "deg\n");
        w("var/local/calculator/other.prefs", "no\n");
        w("mnt/us/documents/book.epub", "BOOK");
        w("mnt/us/documents/.metadata.json", "[]");
        w("mnt/us/documents/.reading-states/abc.json", "{}");
        w("mnt/us/flashcards/.schedule.json", "{}");
        let e = entries(&root);
        assert_eq!(e, vec!["var/local/titos/titos.toml", "var/local/titos/feeds/feeds.toml",
                           "mnt/us/documents/.metadata.json", "mnt/us/documents/.reading-states",
                           "var/local/notes/data", "mnt/us/flashcards",
                           "var/local/calculator/calculator.prefs", "var/local/notes/notes.prefs"]);
        let dest = root.join("mnt/us");
        let made = make(&root, &dest, "20261206").unwrap();
        assert_eq!(made.path, dest.join("titos-backup-20261206.tar.gz"));
        assert!(made.size > 0);
        assert!(!dest.join("titos-backup-20261206.tar.gz.part").exists());
        let list = Command::new("tar").arg("-tzf").arg(&made.path).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        assert!(list.contains("var/local/notes/data/Hello.md"));
        assert!(list.contains("mnt/us/documents/.reading-states/abc.json"));
        assert!(!list.contains("book.epub") && !list.contains("ai.toml") && !list.contains("thumbs") && !list.contains("info.log"));
        // Again the same day: replaced.
        w("var/local/notes/data/Second.md", "2\n");
        let again = make(&root, &dest, "20261206").unwrap();
        let list = Command::new("tar").arg("-tzf").arg(&again.path).output().unwrap();
        assert!(String::from_utf8_lossy(&list.stdout).contains("Second.md"));
        assert!(!dest.join("titos-backup-20261206.tar.gz.old").exists());
        // A path that's gone by the time tar runs: no backup made, the morning's one kept.
        let rels = vec!["var/local/titos/titos.toml".to_string(), "var/local/gone".to_string()];
        let part = dest.join("x.part");
        assert!(tar(&root, &part, &rels).is_err());
        assert!(again.path.exists());
        fs::remove_dir_all(&root).ok();
    }
}
