//! The library (`library.json`): books, their chapters and where each one was left.
//! Ported from shellbooks' `library.rs`: a book is a single `.m4b` (chapters inside) or
//! a folder's audio files (a chapter per file). Times are in seconds.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use ui::anyhow::{bail, Context as ResultExt, Error};
use ui::serde_json;
use crate::media::{self, RawChapter, Tags};

/// Playback speeds offered, in order.
pub const SPEEDS: [f32; 8] = [0.75, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
    pub title: String,
    /// Index in `Book::files`.
    pub file: usize,
    /// Offset in that file.
    pub start: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Progress {
    /// Index in `Book::files`, and the position in that file.
    pub file: usize,
    pub position: f64,
    pub finished: bool,
    /// Unix time.
    pub last_played: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Book {
    /// Stable hash of the first file's path.
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub narrator: Option<String>,
    pub cover: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Duration of each file.
    pub durations: Vec<f64>,
    pub chapters: Vec<Chapter>,
    pub progress: Progress,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Status {
    NotStarted,
    Listening,
    Finished,
}

impl Book {
    pub fn total(&self) -> f64 {
        self.durations.iter().sum()
    }

    /// Seconds from the start of the book to `position` in `file`.
    pub fn elapsed_at(&self, file: usize, position: f64) -> f64 {
        self.durations.iter().take(file).sum::<f64>() + position
    }

    pub fn elapsed(&self) -> f64 {
        self.elapsed_at(self.progress.file, self.progress.position)
    }

    /// Fraction listened, from 0 to 1.
    pub fn fraction(&self) -> f64 {
        if self.progress.finished {
            return 1.0;
        }
        let total = self.total();
        if total <= 0.0 { 0.0 } else { (self.elapsed() / total).clamp(0.0, 1.0) }
    }

    pub fn status(&self) -> Status {
        if self.progress.finished {
            Status::Finished
        } else if self.progress.last_played.is_none() && self.elapsed() < 1.0 {
            Status::NotStarted
        } else {
            Status::Listening
        }
    }

    /// The chapter playing at `position` in `file`.
    pub fn chapter_at(&self, file: usize, position: f64) -> usize {
        self.chapters.iter()
            .rposition(|c| c.file < file || (c.file == file && c.start <= position + 0.05))
            .unwrap_or(0)
    }

    pub fn current_chapter(&self) -> usize {
        self.chapter_at(self.progress.file, self.progress.position)
    }

    /// Seconds into chapter `index` at the current position.
    pub fn chapter_offset(&self, index: usize) -> f64 {
        self.chapters.get(index).map_or(0.0, |c| {
            if c.file == self.progress.file { (self.progress.position - c.start).max(0.0) } else { 0.0 }
        })
    }

    pub fn reset(&mut self) {
        self.progress = Progress::default();
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct LibraryData {
    pub books: Vec<Book>,
    #[serde(default = "default_speed")]
    pub speed: f32,
    /// Id of the book last played.
    #[serde(default)]
    pub current: Option<String>,
}

fn default_speed() -> f32 {
    1.0
}

pub struct Library {
    pub data: LibraryData,
    path: PathBuf,
    covers: PathBuf,
}

/// FNV-1a: a stable id, the same from one build to the next.
fn hash_id(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

impl Library {
    /// The library in `dir/library.json`, covers in `dir/covers`.
    pub fn load(dir: &Path) -> Result<Library, Error> {
        let path = dir.join("library.json");
        let mut data = if path.exists() {
            let text = fs::read_to_string(&path).with_context(|| format!("can't read {}", path.display()))?;
            serde_json::from_str(&text).with_context(|| format!("can't parse {}", path.display()))?
        } else {
            LibraryData { speed: 1.0, ..Default::default() }
        };
        if !SPEEDS.contains(&data.speed) {
            data.speed = 1.0;
        }
        Ok(Library { data, path, covers: dir.join("covers") })
    }

    /// Written to a temporary file first: a crash mid-write doesn't lose the library.
    pub fn save(&self) -> Result<(), Error> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).ok();
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&self.data)?)?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.data.books.iter().position(|b| b.id == id)
    }

    pub fn current(&self) -> Option<usize> {
        self.data.current.as_deref().and_then(|id| self.index_of(id))
    }

    /// The book shown under "Continue listening": the last one played, unless finished.
    pub fn continue_listening(&self) -> Option<usize> {
        self.current().filter(|&i| !self.data.books[i].progress.finished).or_else(|| {
            self.data.books.iter().enumerate()
                .filter(|(_, b)| b.status() == Status::Listening)
                .max_by_key(|(_, b)| b.progress.last_played)
                .map(|(i, _)| i)
        })
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.data.books.len() {
            let book = self.data.books.remove(index);
            if self.data.current.as_deref() == Some(&book.id) {
                self.data.current = None;
            }
            if let Some(cover) = book.cover.filter(|c| c.starts_with(&self.covers)) {
                fs::remove_file(cover).ok();
            }
        }
    }
    /// Imports the selected files and folders (a folder: every audio file under it).
    /// Each `.m4b`/`.m4a` is a book. Other files are grouped by folder and album tag;
    /// untagged ones are one book when numbered ("01 - Intro.mp3", "Chương 2.mp3"), else
    /// a book each. Disc folders ("CD1", "Disc 2") belong to the book above them.
    /// Returns how many books were added; books already in the library are skipped.
    pub fn import(&mut self, selection: &[PathBuf]) -> Result<usize, Error> {
        let files = collect_audio(selection);
        if files.is_empty() {
            bail!("No audio files selected.");
        }
        let scanned = files.into_iter().map(|path| {
            let (mut tags, chapters) = media::read(&path);
            // Only the first file's cover is kept, read again when the book is built.
            tags.cover = None;
            Scanned { path, tags, chapters }
        }).collect();
        let mut added = 0;
        for group in group_files(scanned) {
            let id = hash_id(&group.files[0].path.to_string_lossy());
            if self.index_of(&id).is_some() {
                continue;
            }
            let book = self.build_book(id, group);
            self.data.books.push(book);
            added += 1;
        }
        self.data.books.sort_by(|a, b| natural_cmp(&a.title, &b.title));
        self.save()?;
        Ok(added)
    }

    fn build_book(&self, id: String, group: Group) -> Book {
        let first = &group.files[0];
        let tags = first.tags.clone();
        let title = group.title.clone()
            .or_else(|| tags.title.clone())
            .or_else(|| tags.album.clone())
            .unwrap_or_else(|| stem(&first.path));
        let cover = group.cover_dirs.iter().find_map(|d| media::sidecar_cover(d))
            .or_else(|| self.cache_cover(&id, media::read(&first.path).0.cover.as_deref()));
        let mut files = Vec::with_capacity(group.files.len());
        let mut durations = Vec::with_capacity(group.files.len());
        let mut chapters = Vec::new();
        for (index, Scanned { path, tags, chapters: raw }) in group.files.into_iter().enumerate() {
            let duration = tags.duration.unwrap_or(0.0);
            if raw.is_empty() {
                // Per-track titles are chapter titles, file names are a fallback (with the
                // disc in front: every disc has its "01.mp3").
                let title = tags.title.clone().unwrap_or_else(|| {
                    let name = media::clean_filename_title(&file_name(&path));
                    match path.parent().filter(|d| is_disc_dir(d)) {
                        Some(disc) => format!("{} · {}", file_name(disc), name),
                        None => name,
                    }
                });
                chapters.push(Chapter { title, file: index, start: 0.0, duration });
            } else {
                chapters.extend(raw.into_iter().map(|RawChapter { title, start, duration }| {
                    Chapter { title, file: index, start, duration }
                }));
            }
            files.push(path);
            durations.push(duration);
        }
        Book {
            id,
            title,
            author: tags.author,
            narrator: tags.narrator,
            cover,
            files,
            durations,
            chapters,
            progress: Progress::default(),
        }
    }

    fn cache_cover(&self, id: &str, bytes: Option<&[u8]>) -> Option<PathBuf> {
        let bytes = bytes?;
        let ext = media::sniff_image_ext(bytes)?;
        fs::create_dir_all(&self.covers).ok()?;
        let path = self.covers.join(format!("{}.{}", id, ext));
        fs::write(&path, bytes).ok()?;
        Some(path)
    }
}

struct Scanned {
    path: PathBuf,
    tags: Tags,
    chapters: Vec<RawChapter>,
}

/// The files of one book, in order.
struct Group {
    files: Vec<Scanned>,
    /// When it isn't the first file's tags.
    title: Option<String>,
    /// Where a `cover.jpg` would be this book's: only folders it has to itself.
    cover_dirs: Vec<PathBuf>,
}

#[derive(PartialEq)]
enum Key {
    /// An m4b: always a book of its own.
    Single,
    Album(PathBuf, String),
    Numbered(PathBuf),
    /// Untagged, unnumbered files: the same name but for the digits ("Part 1", "Part 2"),
    /// or a book alone.
    Series(PathBuf, String),
}

fn group_files(scanned: Vec<Scanned>) -> Vec<Group> {
    let mut groups: Vec<(Key, PathBuf, Vec<Scanned>)> = Vec::new();
    for s in scanned {
        let dir = s.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let book_dir = if is_disc_dir(&dir) { dir.parent().map_or(dir.clone(), Path::to_path_buf) } else { dir.clone() };
        let name = file_name(&s.path);
        let key = if media::is_single_file_book(&s.path) {
            Key::Single
        } else if let Some(album) = &s.tags.album {
            Key::Album(book_dir.clone(), album.to_lowercase())
        } else if book_dir != dir || name.starts_with(|c: char| c.is_ascii_digit()) {
            Key::Numbered(book_dir.clone())
        } else {
            Key::Series(dir, skeleton(&stem(&s.path)))
        };
        match groups.iter_mut().find(|(k, _, _)| *k == key && key != Key::Single) {
            Some((_, _, files)) => files.push(s),
            None => groups.push((key, book_dir, vec![s])),
        }
    }
    groups.into_iter().map(|(key, book_dir, files)| {
        let owned = owns_folders(&files);
        let title = match &key {
            Key::Single => None,
            Key::Album(..) => files[0].tags.album.clone(),
            Key::Numbered(_) => Some(file_name(&book_dir)),
            Key::Series(..) if files.len() == 1 => None,
            Key::Series(..) if owned => Some(file_name(&book_dir)),
            Key::Series(..) => Some(series_title(&stem(&files[0].path))),
        };
        let mut cover_dirs = Vec::new();
        if owned {
            cover_dirs.push(book_dir);
            cover_dirs.extend(files[0].path.parent().map(Path::to_path_buf));
        }
        Group { files, title, cover_dirs }
    }).collect()
}

/// Every audio file of the folders these files are in is one of them.
fn owns_folders(files: &[Scanned]) -> bool {
    let mut dirs: Vec<(&Path, usize)> = Vec::new();
    for f in files {
        let dir = f.path.parent().unwrap_or(Path::new(""));
        match dirs.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, n)) => *n += 1,
            None => dirs.push((dir, 1)),
        }
    }
    dirs.iter().all(|(dir, n)| {
        fs::read_dir(dir).map(|entries| {
            entries.filter_map(|e| e.ok()).filter(|e| media::is_audio_file(&e.path())).count() == *n
        }).unwrap_or(false)
    })
}

/// The audio files selected, those of selected folders too, in natural order.
fn collect_audio(selection: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.filter_map(|e| e.ok()) {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name.starts_with('$') {
                continue;
            }
            if path.is_dir() {
                if depth < 6 {
                    walk(&path, depth + 1, out);
                }
            } else if media::is_audio_file(&path) {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for path in selection {
        if path.is_dir() {
            walk(path, 0, &mut files);
        } else if media::is_audio_file(path) {
            files.push(path.clone());
        }
    }
    files.sort_by(|a, b| natural_path_cmp(a, b));
    files.dedup();
    files
}

/// "CD1", "CD 02", "Disc 3", "Disk_4", "Đĩa 5".
fn is_disc_dir(dir: &Path) -> bool {
    let name = file_name(dir).to_lowercase();
    ["cd", "disc", "disk", "đĩa", "dia"].iter().any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            let digits = rest.trim_start_matches([' ', '_', '-', '.']);
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        })
    })
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(|| "Unknown".to_string(), |n| n.to_string_lossy().into_owned())
}

/// A name with its numbers blanked: "Part 01" and "Part 2" are the same series.
fn skeleton(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.to_lowercase().chars() {
        if c.is_ascii_digit() {
            if !out.ends_with('#') {
                out.push('#');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// "Harry Potter - 01" → "Harry Potter".
fn series_title(stem: &str) -> String {
    let title: String = stem.chars().filter(|c| !c.is_ascii_digit()).collect();
    let title = title.trim_matches([' ', '-', '_', '.', '(', ')', '[', ']']);
    if title.is_empty() { stem.to_string() } else { title.to_string() }
}

/// Orders numbers by value ("2" before "10"), letters ignoring case, spaces and
/// underscores ignored ("CD1" before "CD 2").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        while x.next_if(|c| c.is_whitespace() || *c == '_').is_some() {}
        while y.next_if(|c| c.is_whitespace() || *c == '_').is_some() {}
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (n, m) = (take(&mut x), take(&mut y));
                let (n0, m0) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let order = n0.len().cmp(&m0.len()).then_with(|| n0.cmp(m0));
                if order != Ordering::Equal {
                    return order;
                }
            },
            (Some(c), Some(d)) => {
                let order = c.to_lowercase().cmp(d.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                x.next();
                y.next();
            },
        }
    }
}

fn natural_path_cmp(a: &Path, b: &Path) -> Ordering {
    let mut x = a.components();
    let mut y = b.components();
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) => {
                let order = natural_cmp(&c.as_os_str().to_string_lossy(), &d.as_os_str().to_string_lossy());
                if order != Ordering::Equal {
                    return order;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(chapters: Vec<Chapter>, durations: Vec<f64>) -> Book {
        Book {
            id: "x".into(),
            title: "T".into(),
            author: None,
            narrator: None,
            cover: None,
            files: durations.iter().enumerate().map(|(i, _)| PathBuf::from(format!("/b/{}.mp3", i))).collect(),
            durations,
            chapters,
            progress: Progress::default(),
        }
    }

    fn ch(file: usize, start: f64, duration: f64) -> Chapter {
        Chapter { title: String::new(), file, start, duration }
    }

    #[test]
    fn finds_chapters_in_a_single_file() {
        let b = book(vec![ch(0, 0.0, 60.0), ch(0, 60.0, 120.0), ch(0, 180.0, 120.0)], vec![300.0]);
        assert_eq!(b.chapter_at(0, 0.0), 0);
        assert_eq!(b.chapter_at(0, 59.0), 0);
        assert_eq!(b.chapter_at(0, 60.0), 1);
        assert_eq!(b.chapter_at(0, 250.0), 2);
    }

    #[test]
    fn finds_chapters_across_files() {
        let mut b = book(vec![ch(0, 0.0, 100.0), ch(1, 0.0, 50.0)], vec![100.0, 50.0]);
        assert_eq!(b.chapter_at(1, 10.0), 1);
        b.progress.file = 1;
        b.progress.position = 25.0;
        assert_eq!(b.elapsed(), 125.0);
        assert!((b.fraction() - 125.0 / 150.0).abs() < 1e-9);
        assert_eq!(b.chapter_offset(1), 25.0);
        assert_eq!(b.status(), Status::Listening);
    }

    #[test]
    fn status_follows_progress() {
        let mut b = book(vec![ch(0, 0.0, 100.0)], vec![100.0]);
        assert_eq!(b.status(), Status::NotStarted);
        b.progress.finished = true;
        assert_eq!(b.status(), Status::Finished);
        assert_eq!(b.fraction(), 1.0);
    }

    #[test]
    fn ids_are_stable() {
        assert_eq!(hash_id("/mnt/us/a.m4b"), hash_id("/mnt/us/a.m4b"));
        assert_ne!(hash_id("/mnt/us/a.m4b"), hash_id("/mnt/us/b.m4b"));
        assert_eq!(hash_id("").len(), 16);
    }

    #[test]
    fn imports_groups_and_skips_duplicates() {
        let dir = std::env::temp_dir().join(format!("audiobooks-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let folder = dir.join("us/Some Book");
        fs::create_dir_all(&folder).unwrap();
        for name in ["01 - One.mp3", "02 - Two.mp3", "Solo.m4b", "notes.txt"] {
            fs::write(folder.join(name), b"").unwrap();
        }
        let mut lib = Library::load(&dir).unwrap();
        let selection: Vec<PathBuf> = ["01 - One.mp3", "02 - Two.mp3", "Solo.m4b", "notes.txt"]
            .iter().map(|n| folder.join(n)).collect();
        assert_eq!(lib.import(&selection).unwrap(), 2);
        assert_eq!(lib.data.books.len(), 2);
        let multi = lib.data.books.iter().find(|b| b.files.len() == 2).unwrap();
        assert_eq!(multi.title, "Some Book");
        assert_eq!(multi.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        assert_eq!(lib.import(&selection).unwrap(), 0);
        let again = Library::load(&dir).unwrap();
        assert_eq!(again.data.books.len(), 2);
        fs::remove_dir_all(&dir).ok();
    }

    fn touch(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        fs::create_dir_all(dir).unwrap();
        names.iter().map(|n| {
            let p = dir.join(n);
            fs::write(&p, b"").unwrap();
            p
        }).collect()
    }

    fn summary(lib: &Library) -> Vec<(String, Vec<String>)> {
        lib.data.books.iter().map(|b| (b.title.clone(), b.chapters.iter().map(|c| c.title.clone()).collect())).collect()
    }

    #[test]
    fn imports_downloaded_layouts() {
        let dir = std::env::temp_dir().join(format!("audiobooks-layouts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let us = dir.join("us");
        // Unpadded numbers, a cover with capitals.
        let names: Vec<String> = (1..=11).map(|i| format!("{}.mp3", i)).collect();
        touch(&us.join("Sach A"), &names.iter().map(String::as_str).collect::<Vec<_>>());
        touch(&us.join("Sach A"), &["cover.jpg"]);
        // Lone books side by side, and a series of parts.
        touch(&us.join("Downloads"), &["Book One.mp3", "Book Two.mp3", "Tap 2.mp3", "Tap 10.mp3", "Tap 1.mp3"]);
        // Discs.
        touch(&us.join("Sach B/CD1"), &["01.mp3", "02.mp3"]);
        touch(&us.join("Sach B/CD 2"), &["01.mp3"]);
        touch(&us.join("Sach B"), &["folder.jpg"]);
        let mut lib = Library::load(&dir).unwrap();
        // Whole folders selected.
        assert_eq!(lib.import(&[us.join("Sach A"), us.join("Downloads"), us.join("Sach B")]).unwrap(), 5);
        let numbers: Vec<String> = (1..=11).map(|i| i.to_string()).collect();
        assert_eq!(summary(&lib), vec![
            ("Book One".to_string(), vec!["Book One".to_string()]),
            ("Book Two".to_string(), vec!["Book Two".to_string()]),
            ("Sach A".to_string(), numbers),
            ("Sach B".to_string(), ["CD1 · 01", "CD1 · 02", "CD 2 · 01"].map(String::from).to_vec()),
            ("Tap".to_string(), ["Tap 1", "Tap 2", "Tap 10"].map(String::from).to_vec()),
        ]);
        let cover = |t: &str| lib.data.books.iter().find(|b| b.title == t).unwrap().cover.clone();
        assert_eq!(cover("Sach A"), Some(us.join("Sach A/cover.jpg")));
        assert_eq!(cover("Sach B"), Some(us.join("Sach B/folder.jpg")));
        assert_eq!(cover("Book One"), None);
        // Again, by files: nothing new.
        assert_eq!(lib.import(&[us.join("Sach A/1.mp3"), us.join("Sach A/2.mp3")]).unwrap(), 0);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn orders_naturally() {
        let mut v = vec!["10.mp3", "2.mp3", "1.mp3", "Chương 02", "chương 1", "01.mp3"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["01.mp3", "1.mp3", "2.mp3", "10.mp3", "chương 1", "Chương 02"]);
    }

    #[test]
    fn recognizes_disc_folders() {
        for name in ["CD1", "cd 02", "Disc 3", "Disk_4", "Đĩa 5"] {
            assert!(is_disc_dir(Path::new(name)), "{}", name);
        }
        for name in ["CD", "Cdrom", "Discworld 1", "Sach B"] {
            assert!(!is_disc_dir(Path::new(name)), "{}", name);
        }
    }
}
