//! Directories and files: listing, sizes and dates as shown, and the operations
//! (copy, move, trash, delete, rename, new folder).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Book,
    Text,
    Image,
    Archive,
    Audio,
    Other,
}

const TEXT: [&str; 22] = ["txt", "md", "markdown", "log", "csv", "tsv", "json", "toml", "ini", "conf", "cfg",
                          "yaml", "yml", "xml", "sh", "py", "lua", "rs", "c", "h", "js", "css"];
const IMAGE: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const BOOK: [&str; 10] = ["epub", "pdf", "mobi", "azw", "azw3", "kfx", "djvu", "cbz", "fb2", "html"];
const ARCHIVE: [&str; 6] = ["zip", "tar", "gz", "tgz", "bz2", "xz"];
const AUDIO: [&str; 7] = ["mp3", "m4a", "m4b", "aac", "ogg", "flac", "wav"];

impl Kind {
    pub fn of(path: &Path, is_dir: bool) -> Kind {
        if is_dir {
            return Kind::Folder;
        }
        let ext = extension(path);
        let e = ext.as_str();
        if TEXT.contains(&e) {
            Kind::Text
        } else if IMAGE.contains(&e) {
            Kind::Image
        } else if BOOK.contains(&e) {
            Kind::Book
        } else if ARCHIVE.contains(&e) {
            Kind::Archive
        } else if AUDIO.contains(&e) {
            Kind::Audio
        } else {
            Kind::Other
        }
    }

    /// What the file manager opens itself.
    pub fn opens_here(self) -> bool {
        matches!(self, Kind::Folder | Kind::Text | Kind::Image)
    }
}

/// The app that opens a file, through the hand-off (`ui::handoff`): File Manager quits and
/// `titos.sh` starts it with the file (`--open <path>`, Flashcards `--import <path>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opener {
    /// Titos' Reader (`open_path`).
    Titos,
    Notes,
    Audiobooks,
    /// Imports a deck (asks first).
    Flashcards,
}

impl Opener {
    pub fn of(path: &Path) -> Option<Opener> {
        match extension(path).as_str() {
            "epub" | "html" | "htm" | "xhtml" => Some(Opener::Titos),
            "md" | "markdown" => Some(Opener::Notes),
            "mp3" | "m4b" => Some(Opener::Audiobooks),
            "tsv" => Some(Opener::Flashcards),
            _ => None,
        }
    }

    /// For people.
    pub fn name(self) -> &'static str {
        match self {
            Opener::Titos => "Titos",
            Opener::Notes => "Notes",
            Opener::Audiobooks => "Audiobooks",
            Opener::Flashcards => "Flashcards",
        }
    }

    /// What to write for `titos.sh` (the names of Titos' `apps/<app>.sh`).
    pub fn handoff(self, path: &Path) -> ui::handoff::Handoff {
        use ui::handoff::Handoff;
        match self {
            Opener::Titos => Handoff::titos_open(path),
            Opener::Notes => Handoff::open_with("notes", path),
            Opener::Audiobooks => Handoff::open_with("audiobooks", path),
            Opener::Flashcards => Handoff::app("flashcards", vec!["--import".to_string(), path.to_string_lossy().into_owned()]),
        }
    }
}

/// The extension, lowercase (`""` without one).
pub fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase()
}

/// The label drawn on a file's icon ("PDF", "EPUB"): the extension, when it's short.
pub fn badge(path: &Path) -> Option<String> {
    let ext = extension(path);
    (!ext.is_empty() && ext.chars().count() <= 4).then(|| ext.to_uppercase())
}

/// The type, as the info sheet names it.
pub fn type_name(entry: &Entry) -> String {
    match entry.kind {
        Kind::Folder => "Folder".to_string(),
        _ => badge(&entry.path).unwrap_or_else(|| "File".to_string()),
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Folders: how many entries they hold (hidden ones counted when they're shown).
    pub items: Option<usize>,
    pub kind: Kind,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }

    /// What the list shows on the right: "12 items", "35.4 MB".
    pub fn summary(&self) -> String {
        if self.is_dir {
            match self.items {
                Some(1) => "1 item".to_string(),
                Some(n) => format!("{} items", n),
                None => String::new(),
            }
        } else {
            human_size(self.size)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Name,
    Date,
    Size,
}

impl Sort {
    pub fn key(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Date => "date",
            Sort::Size => "size",
        }
    }

    pub fn from_key(s: &str) -> Sort {
        match s {
            "date" => Sort::Date,
            "size" => Sort::Size,
            _ => Sort::Name,
        }
    }
}

/// The entries of `dir`: folders first, then files, in `sort` order.
pub fn list(dir: &Path, hidden: bool, sort: Sort) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = fs::read_dir(dir)?.flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            return None;
        }
        let path = e.path();
        // Follows links: a link to a folder is a folder.
        let meta = fs::metadata(&path).or_else(|_| e.metadata()).ok()?;
        let is_dir = meta.is_dir();
        let items = if is_dir {
            fs::read_dir(&path).ok().map(|rd| rd.flatten()
                .filter(|c| hidden || !c.file_name().to_string_lossy().starts_with('.')).count())
        } else {
            None
        };
        Some(Entry {
            kind: Kind::of(&path, is_dir),
            name,
            path,
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            items,
        })
    }).collect();
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| match sort {
            Sort::Name => natural_cmp(&a.name, &b.name),
            Sort::Date => b.modified.cmp(&a.modified).then_with(|| natural_cmp(&a.name, &b.name)),
            Sort::Size => b.size.cmp(&a.size).then_with(|| b.items.cmp(&a.items)).then_with(|| natural_cmp(&a.name, &b.name)),
        })
    });
    Ok(entries)
}

/// Case-insensitive, with numbers compared as numbers ("Part 2" before "Part 10").
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            },
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            },
        }
    }
}

/// "35.4 MB", "12 KB", "512 B" (powers of 1000, like the Kindle and most phones).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{} B", bytes);
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 {
        format!("{:.1} {}", value, UNITS[unit])
    } else if unit == 0 {
        format!("{:.0} {}", value, UNITS[unit])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}

/// "35,436,928".
pub fn grouped(n: u64) -> String {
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

/// "2026-12-01 14:28", local time.
pub fn date(time: Option<SystemTime>) -> String {
    time.map(|t| ui::chrono::DateTime::<ui::chrono::Local>::from(t).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".to_string())
}

// ------------------------------------------------------------------ Protected files

/// In the home (`/mnt/us`), what the Kindle needs to start Titos and to be reached: the
/// jailbreak's SSH, the scripts run at boot, the Amazon UI's launchers; on the Voyage, the ext3
/// image Titos, the apps and the notes are in (`titos-voyage`, system/kv/store.sh).
const PROTECTED: [&str; 6] = ["jobman", "custom", "Applications", "emergency.sh", "DISABLE_LAUNCHER", "titos-voyage"];

/// Whether `path` can't be moved, renamed or deleted here: everything outside `home` (the
/// system, the apps and their data in `/var/local`), `home` itself, and [`PROTECTED`] with
/// what's in them. Where the entry really is decides: links and `..` on the way are followed,
/// but not a link that `path` itself is (moving or deleting it leaves its target alone).
/// Protected too when that can't be told.
pub fn is_protected(path: &Path, home: &Path) -> bool {
    // No name (`/`, `a/..`).
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return true };
    let (Ok(parent), Ok(home)) = (parent.canonicalize(), home.canonicalize()) else { return true };
    let real = parent.join(name);
    let Ok(inside) = real.strip_prefix(&home) else { return true };
    match inside.components().next() {
        // `/mnt/us` is FAT: `Emergency.sh` is `emergency.sh`.
        Some(first) => PROTECTED.iter().any(|p| first.as_os_str().eq_ignore_ascii_case(p)),
        None => true,
    }
}

// ------------------------------------------------------------------ Operations

/// A name that's free in `dir`: `name`, else "name (2).ext", "name (3).ext"…
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    let p = Path::new(name);
    let (stem, ext) = match (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|e| e.to_str())) {
        (Some(stem), Some(ext)) if !stem.is_empty() => (stem.to_string(), format!(".{}", ext)),
        _ => (name.to_string(), String::new()),
    };
    (2..).map(|i| dir.join(format!("{} ({}){}", stem, i, ext)))
         .find(|c| fs::symlink_metadata(c).is_err())
         .unwrap()
}

fn copy_recursive(src: &Path, dest: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir(dest)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(src, dest).map(|_| ())
    }
}

fn check_not_inside(src: &Path, dest_dir: &Path) -> io::Result<()> {
    let (src, dest) = (src.canonicalize()?, dest_dir.canonicalize()?);
    if dest.starts_with(&src) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "can't put a folder inside itself"));
    }
    Ok(())
}

fn name_of(path: &Path) -> io::Result<String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no name"))
}

/// Suffix of a copy in progress: hidden, and renamed to its real name only once complete, so
/// an app stopped mid-copy (Home, /mnt/us going to the PC) leaves no half file under a real
/// name. One left behind is removed by the next paste into that folder.
const PARTIAL: &str = ".fm-partial";

fn remove_partials(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') && name.ends_with(PARTIAL) {
            remove(&entry.path()).ok();
        }
    }
}

/// Copies `src` to a hidden name in `dest_dir`, then renames it to a free name.
fn copy_complete(src: &Path, dest_dir: &Path, name: &str) -> io::Result<PathBuf> {
    remove_partials(dest_dir);
    let partial = dest_dir.join(format!(".{}{}", name, PARTIAL));
    if let Err(e) = copy_recursive(src, &partial) {
        // No half copy left behind.
        remove(&partial).ok();
        return Err(e);
    }
    let dest = free_name(dest_dir, name);
    if let Err(e) = fs::rename(&partial, &dest) {
        remove(&partial).ok();
        return Err(e);
    }
    Ok(dest)
}

/// Copies `src` (a file or a folder) into `dest_dir`, under a free name.
pub fn copy_into(src: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    check_not_inside(src, dest_dir)?;
    copy_complete(src, dest_dir, &name_of(src)?)
}

/// Moves `src` into `dest_dir` (nothing to do when it's there already). Across file
/// systems: a complete copy, then the original is removed.
pub fn move_into(src: &Path, dest_dir: &Path) -> io::Result<PathBuf> {
    if src.parent() == Some(dest_dir) {
        return Ok(src.to_path_buf());
    }
    check_not_inside(src, dest_dir)?;
    let name = name_of(src)?;
    let dest = free_name(dest_dir, &name);
    match fs::rename(src, &dest) {
        Ok(()) => Ok(dest),
        Err(e) if e.raw_os_error() == Some(libc_exdev()) => {
            let dest = copy_complete(src, dest_dir, &name)?;
            remove(src)?;
            Ok(dest)
        },
        Err(e) => Err(e),
    }
}

/// `e` is rename(2)'s across file systems: the trash can't take it, it can only be deleted.
pub fn is_cross_device(e: &io::Error) -> bool {
    e.raw_os_error() == Some(libc_exdev())
}

// EXDEV: rename(2) across file systems.
fn libc_exdev() -> i32 {
    18
}

/// Moves `src` into the trash folder. Only on the same file system (a rename): `Err`
/// otherwise, and the caller offers to delete it.
pub fn trash(src: &Path, trash_dir: &Path) -> io::Result<PathBuf> {
    // The trash itself, or a folder it's in: not into itself.
    if trash_dir.starts_with(src) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the trash is in it"));
    }
    fs::create_dir_all(trash_dir)?;
    let dest = free_name(trash_dir, &name_of(src)?);
    fs::rename(src, &dest)?;
    Ok(dest)
}

/// What Titos keeps in the trash, a library of its own (`apps/home/src/library.rs`): the
/// books' metadata, reading states and covers.
const TITOS_TRASH: [&str; 4] = [".metadata.json", ".fat32-epoch", ".reading-states", ".thumbnail-previews"];

/// What the user put in the trash, dot names too: all but Titos' own files.
fn trashed(trash_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(trash_dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !TITOS_TRASH.iter().any(|n| entry.file_name() == *n) {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

/// Whether there's something to empty.
pub fn has_trash(trash_dir: &Path) -> bool {
    trashed(trash_dir).is_ok_and(|t| !t.is_empty())
}

/// Deletes what's in the trash for good. Returns how many items couldn't be deleted.
pub fn empty_trash(trash_dir: &Path) -> io::Result<usize> {
    Ok(trashed(trash_dir)?.iter().filter(|p| remove(p).is_err()).count())
}

/// Deletes for good.
pub fn remove(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Why `name` can't be a file name in `dir`, if it can't.
pub fn invalid_name(dir: &Path, name: &str, current: Option<&Path>) -> Option<&'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Some("The name is empty");
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains('/') {
        return Some("Names can't contain /");
    }
    let target = dir.join(trimmed);
    if Some(target.as_path()) != current && fs::symlink_metadata(&target).is_ok() &&
       !current.is_some_and(|c| same_file(c, &target)) {
        return Some("That name is taken");
    }
    None
}

/// Whether two paths are the same file: on the Kindle's drive (FAT, case-insensitive),
/// `Book.epub` is `book.epub`.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

pub fn rename(path: &Path, new_name: &str) -> io::Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    let dest = dir.join(new_name.trim());
    if dest != path && same_file(path, &dest) {
        // Only the case changes, on a case-insensitive drive: a rename to the same file does
        // nothing there. Through a name of its own first.
        let step = dir.join(format!(".titos-rename-{}", std::process::id()));
        fs::rename(path, &step)?;
        if let Err(e) = fs::rename(&step, &dest) {
            fs::rename(&step, path).ok();
            return Err(e);
        }
        return Ok(dest);
    }
    fs::rename(path, &dest)?;
    Ok(dest)
}

pub fn new_folder(dir: &Path, name: &str) -> io::Result<PathBuf> {
    let dest = dir.join(name.trim());
    fs::create_dir(&dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openers() {
        assert_eq!(Opener::of(Path::new("/a/B.EPUB")), Some(Opener::Titos));
        assert_eq!(Opener::of(Path::new("x.md")), Some(Opener::Notes));
        assert_eq!(Opener::of(Path::new("x.m4b")), Some(Opener::Audiobooks));
        assert_eq!(Opener::of(Path::new("x.tsv")), Some(Opener::Flashcards));
        assert_eq!(Opener::of(Path::new("x.pdf")), None);
        let h = Opener::Flashcards.handoff(Path::new("/mnt/us/d.tsv"));
        assert_eq!((h.app.as_str(), h.args.as_slice()), ("flashcards", ["--import".to_string(), "/mnt/us/d.tsv".to_string()].as_slice()));
        assert_eq!(Opener::Titos.handoff(Path::new("/b.epub")).open_path, Some(PathBuf::from("/b.epub")));
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(12_288), "12 KB");
        assert_eq!(human_size(2_800_000), "2.8 MB");
        assert_eq!(human_size(35_436_928), "35.4 MB");
        assert_eq!(grouped(35_436_928), "35,436,928");
        assert_eq!(grouped(999), "999");
    }

    #[test]
    fn natural() {
        let mut v = vec!["Part 10", "part 2", "Part 1", "apple"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["apple", "Part 1", "part 2", "Part 10"]);
    }

    #[test]
    fn emptying_the_trash() {
        let root = std::env::temp_dir().join(format!("fm-trash-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        let trash = root.join(".trash");
        // No trash yet.
        assert!(!has_trash(&trash));
        assert_eq!(empty_trash(&trash).unwrap(), 0);
        fs::create_dir_all(trash.join(".reading-states")).unwrap();
        fs::create_dir_all(trash.join(".thumbnail-previews")).unwrap();
        fs::write(trash.join(".metadata.json"), "{}").unwrap();
        fs::write(trash.join(".fat32-epoch"), "").unwrap();
        assert!(!has_trash(&trash));
        // Dot names the user threw away go too.
        fs::create_dir_all(trash.join(".git/objects")).unwrap();
        fs::write(trash.join(".hidden"), "x").unwrap();
        fs::write(trash.join("book.epub"), "x").unwrap();
        assert!(has_trash(&trash));
        assert_eq!(empty_trash(&trash).unwrap(), 0);
        let mut left: Vec<_> = fs::read_dir(&trash).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [".fat32-epoch", ".metadata.json", ".reading-states", ".thumbnail-previews"]);
        assert!(!has_trash(&trash));
        // The trash can't be read: an error, not "emptied".
        fs::write(root.join("file"), "x").unwrap();
        assert!(empty_trash(&root.join("file")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn protected() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("fm-protected-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        let (home, local) = (root.join("mnt/us"), root.join("var/local"));
        for dir in [home.join("documents/custom"), home.join("jobman/ssh"), home.join("custom"), home.join("Applications/Titos"),
                    local.join("titos"), local.join("notes")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(home.join("emergency.sh"), "x").unwrap();
        let protected = |p: PathBuf| is_protected(&p, &home);

        // The user's own.
        assert!(!protected(home.join("documents")));
        assert!(!protected(home.join("documents/a.epub")));
        assert!(!protected(home.join("custom fonts")));
        // Only at the top of the home.
        assert!(!protected(home.join("documents/custom")));
        assert!(!protected(home.join("documents/emergency.sh")));
        // The list, what's inside, and in any case.
        for name in ["jobman", "custom", "Applications", "emergency.sh", "DISABLE_LAUNCHER", "titos-voyage", "Emergency.SH", "CUSTOM"] {
            assert!(protected(home.join(name)), "{}", name);
        }
        assert!(protected(home.join("jobman/ssh")));
        assert!(protected(home.join("titos-voyage/titos.ext3")));
        assert!(protected(home.join("Applications/Titos/titos.sh")));
        // The home itself, what holds it, and the rest of the system.
        for p in [home.clone(), root.join("mnt"), local.join("titos"), local.join("notes/a.md"), local.clone(),
                  PathBuf::from("/"), PathBuf::from("/etc/passwd"), PathBuf::from("/var/local/titos")] {
            assert!(protected(p.clone()), "{}", p.display());
        }
        // A sibling whose name starts the same.
        fs::create_dir_all(root.join("mnt/us2")).unwrap();
        assert!(protected(root.join("mnt/us2/a")));
        // `..`
        assert!(protected(home.join("documents/../jobman")));
        assert!(protected(home.join("documents/../../../var/local/titos")));
        assert!(protected(home.join("documents/..")));
        assert!(!protected(local.join("../../mnt/us/documents/a.epub")));
        // Links: what they lead to is protected, the link itself isn't.
        symlink(&local, home.join("documents/link")).unwrap();
        symlink(home.join("jobman"), home.join("documents/ssh")).unwrap();
        assert!(protected(home.join("documents/link/titos")));
        assert!(protected(home.join("documents/ssh/ssh")));
        assert!(!protected(home.join("documents/link")));
        // The home reached through a link.
        symlink(&home, root.join("us")).unwrap();
        assert!(!is_protected(&root.join("us/documents"), &home));
        assert!(is_protected(&home.join("jobman"), &root.join("us")));
        // A folder that's gone.
        assert!(protected(home.join("missing/a")));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn operations() {
        let root = std::env::temp_dir().join(format!("fm-test-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(a.join("sub")).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("x.txt"), "hi").unwrap();
        fs::write(a.join("sub/y.txt"), "yo").unwrap();
        let c = copy_into(&a, &b).unwrap();
        assert!(c.join("sub/y.txt").exists());
        // A copy cut short (app stopped) is cleared by the next paste there.
        fs::create_dir_all(b.join(".a.fm-partial/sub")).unwrap();
        let c2 = copy_into(&a, &b).unwrap();
        assert_eq!(c2.file_name().unwrap(), "a (2)");
        assert!(!b.join(".a.fm-partial").exists());
        assert!(copy_into(&a, &a.join("sub")).is_err());
        let x = move_into(&a.join("x.txt"), &b).unwrap();
        assert!(x.exists() && !a.join("x.txt").exists());
        assert_eq!(free_name(&b, "x.txt").file_name().unwrap(), "x (2).txt");
        let t = trash(&x, &root.join(".trash")).unwrap();
        assert!(t.exists());
        assert_eq!(invalid_name(&b, "a", None), Some("That name is taken"));
        assert_eq!(invalid_name(&b, "a/b", None), Some("Names can't contain /"));
        let entries = list(&b, false, Sort::Name).unwrap();
        assert_eq!(entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a", "a (2)"]);
        assert_eq!(entries[0].items, Some(2));
        fs::remove_dir_all(&root).unwrap();
    }
}
