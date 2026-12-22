use std::fs::{self, File};
use std::str::FromStr;
use std::time::{SystemTime, Duration};
use std::path::{PathBuf, Path};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::{Error as IoError, ErrorKind};
use walkdir::WalkDir;
use indexmap::IndexMap;
use fxhash::{FxHashMap, FxHashSet, FxBuildHasher};
use chrono::{Local, DateTime};
use anyhow::{Error, bail, format_err};
use crate::metadata::{Info, ReaderInfo, FileInfo, BookQuery, SimpleStatus, SortMethod};
use crate::metadata::{sort, sorter, extract_metadata_from_document};
use crate::settings::{LibraryMode, ImportSettings};
use crate::document::file_kind;
use crate::helpers::{Fingerprint, Fp, save_json, load_json, IsHidden};

pub const METADATA_FILENAME: &str = ".metadata.json";
pub const FAT32_EPOCH_FILENAME: &str = ".fat32-epoch";
/// Beside a database that was set aside, until the one that replaces it is saved: the
/// library is to be listed again, at this start or at one after it.
const REBUILD_MARKER: &str = ".metadata.rebuild";
/// What a background import has found so far (the books without their reading states): an
/// import that's cut short (Titos quits for an app) goes on from it at the next start.
const PROGRESS_FILENAME: &str = ".metadata.partial.json";
/// New books between two saves of an import's progress, and the longest between them.
const PROGRESS_EVERY: usize = 25;
const PROGRESS_INTERVAL: Duration = Duration::from_secs(15);
pub const READING_STATES_DIRNAME: &str = ".reading-states";
/// In the reading states' folder: those of books no longer in the library, kept in case they
/// come back.
const ORPHANS_DIRNAME: &str = "orphans";
pub const THUMBNAIL_PREVIEWS_DIRNAME: &str = ".thumbnail-previews";

pub struct Library {
    pub home: PathBuf,
    pub mode: LibraryMode,
    pub db: IndexMap<Fp, Info, FxBuildHasher>,
    pub paths: FxHashMap<PathBuf, Fp>,
    pub reading_states: FxHashMap<Fp, ReaderInfo>,
    pub modified_reading_states: FxHashSet<Fp>,
    pub has_db_changed: bool,
    pub fat32_epoch: SystemTime,
    pub sort_method: SortMethod,
    pub reverse_order: bool,
    pub show_hidden: bool,
    /// The library starts empty and an import is to list its books again: the database was
    /// damaged (set aside as `.metadata.json.bad-<seconds>`) or couldn't be read.
    pub db_set_aside: bool,
    /// The database file is never written over: it couldn't be read (an I/O error: it may be
    /// whole) or couldn't be set aside. What it holds is still there for the next start.
    pub db_keep: bool,
    /// Counts the changes to which books the library has and where (a book added, renamed,
    /// removed, another import): an import started before one of them has an outdated list
    /// (`finish_import`).
    edits: u64,
    /// The fingerprints the last import replaced (a book whose file changed): old, new.
    refingerprinted: Vec<(Fp, Fp)>,
    /// The readers opened without a reading state (`note_open`), by the path they save
    /// under: what they have isn't saved over a state the book turns out to have.
    blank_opens: FxHashSet<PathBuf>,
    /// The books a blank reader's save was refused for: to be said (`take_refused`), and
    /// already said (once per opening).
    refused: Vec<PathBuf>,
    refusals_told: FxHashSet<PathBuf>,
    /// The copy an import walks the folders with (`import_job`) changes no file: what it
    /// would rename or remove is listed here, for `finish_import` to do once the result is
    /// taken. `None`: the library does it at once.
    pending_ops: Option<Vec<DiskOp>>,
    /// Books are gone since the last sweep of the files kept for them (`sweep`).
    removed: bool,
    /// An import is over and its books are in the database: once that's saved, the marks of
    /// an import to be done (`REBUILD_MARKER`, `PROGRESS_FILENAME`) go.
    progress_done: bool,
    /// The copy an import runs on: its progress, saved now and then.
    checkpoint: Option<Checkpoint>,
    /// The copy an import runs on: the books whose reading state came out of the orphans.
    restored: Vec<Fp>,
}

struct Checkpoint {
    path: PathBuf,
    every: usize,
    pending: usize,
    last: std::time::Instant,
    written: bool,
}

/// A change to the files kept beside the books (reading states, previews, covers) that an
/// import calls for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DiskOp {
    Rename(PathBuf, PathBuf),
    /// A reading state to its book's new fingerprint: never over one that says more.
    RenameState(PathBuf, PathBuf),
    Remove(PathBuf),
}

impl DiskOp {
    fn apply(&self) -> bool {
        match self {
            DiskOp::Rename(from, to) => fs::rename(from, to).is_ok(),
            DiskOp::RenameState(from, to) => rename_state(from, to),
            DiskOp::Remove(path) => fs::remove_file(path).is_ok(),
        }
    }
}

/// Where a library's `edits` start: apart for each one loaded, so that an import started for a
/// library that was left and loaded again since isn't taken for this one's.
fn first_edit() -> u64 {
    static LOADED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    LOADED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 32
}

/// What a reading state holds that a reader would miss: its marks (bookmarks, highlights,
/// notes), then whether it has a position at all. `None`: a blank one (a book just opened).
fn state_weight(reader: &ReaderInfo) -> Option<usize> {
    let marks = reader.bookmarks.len() + reader.annotations.len();
    (marks > 0 || reader.current_page > 0).then_some(marks)
}

/// Moves a reading state to the name its book has now. There may be one already (an import
/// that was cut short after its files and before its database did this once; a reader opened
/// since on the book as the old database has it wrote the other): the one that has content
/// stays, of two the one with more marks (if they have as many, the moved one, unless it comes
/// out of the orphans: that's the older one), and the other is set aside with the orphans under
/// a name of its own, not deleted. Only a blank state is dropped.
/// Whether there's a state under the new name.
fn rename_state(from: &Path, to: &Path) -> bool {
    if !from.exists() {
        return false;
    }
    if !to.exists() {
        return fs::rename(from, to).is_ok();
    }
    let weight = |path: &Path| load_json::<ReaderInfo, _>(path).ok().map(|reader| state_weight(&reader));
    let orphan = |path: &Path| path.parent().and_then(|dir| dir.file_name()).is_some_and(|n| n == ORPHANS_DIRNAME);
    let set_aside = |path: &Path| {
        let Some((dir, stem)) = path.parent().zip(path.file_stem()) else { return false };
        let orphans = if orphan(path) { dir.to_path_buf() } else { dir.join(ORPHANS_DIRNAME) };
        fs::create_dir_all(&orphans).ok();
        // Never onto one that's there: it may be another state of the same book, even `from`.
        let stem = stem.to_string_lossy();
        let free = std::iter::once(format!("{}.json", stem))
            .chain((1..).map(|n| format!("{}-{}.json", stem, n)))
            .map(|name| orphans.join(name)).find(|p| !p.exists());
        free.is_some_and(|free| fs::rename(path, free).is_ok())
    };
    match (weight(from), weight(to)) {
        // Nothing in the one to move: the one that's there is the book's.
        (Some(None), _) => { fs::remove_file(from).ok(); true },
        // It can't be read, the other is there: kept aside, in case.
        (None, _) => { if !orphan(from) { set_aside(from); } true },
        // Nothing in the one that's there.
        (Some(Some(_)), Some(None)) => fs::rename(from, to).is_ok(),
        // Nothing that can be read.
        (Some(Some(_)), None) => set_aside(to) && fs::rename(from, to).is_ok(),
        (Some(Some(moved)), Some(Some(there))) => {
            if moved > there || (moved == there && !orphan(from)) {
                set_aside(to) && fs::rename(from, to).is_ok()
            } else {
                if !orphan(from) {
                    set_aside(from);
                }
                true
            }
        },
    }
}

/// An import to run off the UI thread (`Library::import_job`): walking the folders takes a
/// `stat` per file, and a new book's metadata means opening it.
pub struct ImportJob {
    shadow: Library,
}

/// What a background import found, for `Library::finish_import`.
#[derive(Debug)]
pub struct Imported {
    home: PathBuf,
    edits: u64,
    changed: bool,
    db: IndexMap<Fp, Info, FxBuildHasher>,
    refingerprinted: Vec<(Fp, Fp)>,
    /// The files to rename and remove for it: nothing is touched before the result is taken
    /// (Titos may quit for an app, or the result be outdated, and the database on disk would
    /// no longer match the files).
    ops: Vec<DiskOp>,
    removed: bool,
    /// The books whose reading state comes out of the orphans (one of `ops` moves its file).
    restored: Vec<Fp>,
}

/// What became of a background import's result.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    /// Nothing new, nothing gone.
    Unchanged,
    /// The library has the books found.
    Merged,
    /// The library changed while the folders were walked (or is another one): the result
    /// was dropped, the import is to be run again.
    Stale,
}

impl ImportJob {
    /// The progress saved every `every` new books (`PROGRESS_EVERY` otherwise).
    pub fn checkpoint_every(mut self, every: usize) -> ImportJob {
        if let Some(checkpoint) = self.shadow.checkpoint.as_mut() {
            checkpoint.every = every.max(1);
        }
        self
    }

    /// Walks the library's folders (see `Library::import`). `announce` is told how many new
    /// books there are, if any, before they're read.
    pub fn run(mut self, settings: &ImportSettings, announce: &mut dyn FnMut(usize)) -> Imported {
        // The library's as the copy was made: the import counts as an edit of its own.
        let edits = self.shadow.edits;
        // What an import that was cut short had found: not read again.
        let seeded = self.shadow.seed_progress();
        self.shadow.import_with(settings, announce);
        let mut kept = false;
        for fp in seeded {
            let Some(relat) = self.shadow.db.get(&fp).map(|info| info.file.path.clone()) else { continue };
            kept = true;
            if let Some(reader) = self.shadow.found_reader_info(fp, &relat) {
                self.shadow.db[&fp].reader = Some(reader);
            }
        }
        // A long import that got this far is whole on disk, should its result not be taken.
        if self.shadow.checkpoint.as_ref().is_some_and(|c| c.written && c.pending > 0) {
            self.shadow.save_progress();
        }
        Imported {
            home: self.shadow.home,
            edits,
            changed: self.shadow.has_db_changed || kept,
            restored: self.shadow.restored,
            db: self.shadow.db,
            refingerprinted: self.shadow.refingerprinted,
            ops: self.shadow.pending_ops.unwrap_or_default(),
            removed: self.shadow.removed,
        }
    }
}

/// How many damaged databases are kept aside.
const BAD_DB_KEPT: usize = 3;

/// Moves a damaged database out of the way, as `.metadata.json.bad-<seconds>` (as a damaged
/// `titos.toml`): what it held can still be looked at by hand. The few last ones are kept.
/// Whether it's out of the way: if not, the file isn't to be written over.
fn set_db_aside(path: &Path) -> bool {
    let prefix = format!("{}.bad-", METADATA_FILENAME);
    let secs = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = path.with_file_name(format!("{}{}", prefix, secs));
    if let Err(e) = fs::rename(path, &aside) {
        eprintln!("Can't set {} aside: {:#}.", path.display(), e);
        return false;
    }
    let mut older: Vec<(u64, PathBuf)> = path.parent().into_iter().flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
        .filter_map(|entry| {
            let secs = entry.file_name().to_str()?.strip_prefix(&prefix)?.parse::<u64>().ok()?;
            Some((secs, entry.path()))
        }).collect();
    older.sort();
    for (_, old) in older.iter().rev().skip(BAD_DB_KEPT) {
        fs::remove_file(old).ok();
    }
    true
}

/// What the database file turned out to be.
enum DbFile {
    Read(IndexMap<Fp, Info, FxBuildHasher>),
    /// A library that has none yet.
    Missing,
    /// Read whole, and not a database: cut short by a power loss, or otherwise damaged.
    Damaged,
    /// Couldn't be read (EIO, the mount going away…): it may well be whole.
    Unreadable,
}

fn read_db(path: &Path) -> DbFile {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return DbFile::Missing,
        Err(e) => {
            eprintln!("Can't read the library's database {}: {:#}. It's left as it is.", path.display(), e);
            return DbFile::Unreadable;
        },
    };
    match serde_json::from_slice(&bytes) {
        Ok(db) => DbFile::Read(db),
        Err(e) => {
            eprintln!("Can't load the library's database {}: {:#}. Starting an empty one.", path.display(), e);
            DbFile::Damaged
        },
    }
}

impl Library {
    pub fn new<P: AsRef<Path>>(home: P, mode: LibraryMode) -> Result<Self, Error> {
        if let Err(e) = fs::create_dir(&home) {
            if e.kind() != ErrorKind::AlreadyExists {
                bail!(e);
            }
        }

        let path = home.as_ref().join(METADATA_FILENAME);
        let mut db = IndexMap::with_capacity_and_hasher(0, FxBuildHasher::default());
        let mut db_set_aside = false;
        let mut db_keep = false;
        if mode == LibraryMode::Database {
            match read_db(&path) {
                DbFile::Read(v) => db = v,
                DbFile::Missing => (),
                // A database cut short by a power loss, or otherwise damaged, mustn't keep
                // Titos from starting: the books are still there, an import lists them again
                // (their reading states are files of their own, found again by fingerprint).
                // Only a file that was read whole and isn't a database is damaged; and if it
                // can't be moved out of the way, nothing is written in its place.
                DbFile::Damaged => {
                    db_set_aside = true;
                    db_keep = !set_db_aside(&path);
                    if !db_keep {
                        fs::write(home.as_ref().join(REBUILD_MARKER), b"").ok();
                    }
                },
                // An error while reading it says nothing of what it holds: the books are
                // listed for this session, the file stays.
                DbFile::Unreadable => {
                    db_set_aside = true;
                    db_keep = true;
                },
            }
            // Set aside at a start before this one, and not listed again since (Titos quit
            // before the import was over): still to be done, whatever `import.at-start` says.
            if home.as_ref().join(REBUILD_MARKER).exists() {
                db_set_aside = true;
            }
        }

        let mut reading_states = FxHashMap::default();

        let path = home.as_ref().join(READING_STATES_DIRNAME);
        if let Err(e) = fs::create_dir(&path) {
            if e.kind() != ErrorKind::AlreadyExists {
                bail!(e);
            }
        }

        for entry in fs::read_dir(&path)? {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if let Some(fp) = path.file_stem().and_then(|v| v.to_str())
                                  .and_then(|v| Fp::from_str(v).ok()) {
                // With an empty database (set aside): read when the import finds the books.
                if mode == LibraryMode::Database && db.is_empty() {
                    continue;
                }
                if let Ok(reader_info) = load_json(path).map_err(|e| eprintln!("Can't load reading state: {:#}.", e)) {
                    if mode == LibraryMode::Database {
                        if let Some(info) = db.get_mut(&fp) {
                            info.reader = Some(reader_info);
                        } else {
                            eprintln!("Unknown fingerprint: {}.", fp);
                        }
                    } else {
                        reading_states.insert(fp, reader_info);
                    }
                }
            }
        }

        let path = home.as_ref().join(THUMBNAIL_PREVIEWS_DIRNAME);
        if !path.exists() {
            fs::create_dir(&path).ok();
        }

        let paths = if mode == LibraryMode::Database {
            db.iter().map(|(fp, info)| (info.file.path.clone(), *fp)).collect()
        } else {
            FxHashMap::default()
        };

        let path = home.as_ref().join(FAT32_EPOCH_FILENAME);
        if !path.exists() {
            let file = File::create(&path)?;
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(315_532_800))?;
        }

        let fat32_epoch = path.metadata()?.modified()?;

        let sort_method = SortMethod::Opened;

        Ok(Library {
            home: home.as_ref().to_path_buf(),
            mode,
            db,
            paths,
            reading_states,
            modified_reading_states: FxHashSet::default(),
            // Nothing is written in place of a database that was set aside before the books
            // are listed again (`import_settled`): saved empty at a sleep or a quit while the
            // import ran, it was a valid database at the next start, with no book in it.
            has_db_changed: false,
            db_keep,
            fat32_epoch,
            sort_method,
            reverse_order: sort_method.reverse_order(),
            show_hidden: false,
            db_set_aside,
            edits: first_edit(),
            refingerprinted: Vec::new(),
            blank_opens: FxHashSet::default(),
            refused: Vec::new(),
            refusals_told: FxHashSet::default(),
            pending_ops: None,
            removed: false,
            progress_done: false,
            checkpoint: None,
            restored: Vec::new(),
        })
    }

    pub fn list<P: AsRef<Path>>(&self, prefix: P, query: Option<&BookQuery>, skip_files: bool) -> (Vec<Info>, BTreeSet<PathBuf>) {
        let (files, dirs) = self.list_ref(prefix, query, skip_files);
        (files.into_iter().map(Cow::into_owned).collect(), dirs)
    }

    /// As `list`, without a copy of every book: a database's books are lent (a screen that
    /// shows twelve of them copies those twelve), the ones read from the folders are given.
    pub fn list_ref<P: AsRef<Path>>(&self, prefix: P, query: Option<&BookQuery>, skip_files: bool) -> (Vec<Cow<'_, Info>>, BTreeSet<PathBuf>) {
        let mut dirs = BTreeSet::new();
        let mut files = Vec::new();

        match self.mode {
            LibraryMode::Database => {
                let relat_prefix = prefix.as_ref().strip_prefix(&self.home)
                                         .unwrap_or_else(|_| prefix.as_ref());
                for (_, info) in self.db.iter() {
                    if let Ok(relat) = info.file.path.strip_prefix(relat_prefix) {
                        let mut compos = relat.components();
                        let mut first = compos.next();
                        // `first` is a file.
                        if compos.next().is_none() {
                            first = None;
                        }
                        if let Some(child) = first {
                            dirs.insert(prefix.as_ref().join(child.as_os_str()));
                        }
                        if skip_files {
                            continue;
                        }
                        if query.map_or(true, |q| q.is_match(info)) {
                            files.push(Cow::Borrowed(info));
                        }
                    }
                }
            },
            LibraryMode::Filesystem => {
                if !prefix.as_ref().is_dir() {
                    return (files, dirs);
                }
                let mut found = Vec::new();

                let max_depth = if query.is_some() {
                    usize::MAX
                } else {
                    1
                };

                for entry in WalkDir::new(prefix.as_ref())
                                     .min_depth(1)
                                     .max_depth(max_depth)
                                     .into_iter()
                                     .filter_entry(|e| self.show_hidden || !e.is_hidden()) {
                    if entry.is_err() {
                        continue;
                    }
                    let entry = entry.unwrap();
                    let path = entry.path();

                    if path.is_dir() {
                        if entry.depth() == 1 {
                            dirs.insert(path.to_path_buf());
                        }
                    } else {
                        let relat = path.strip_prefix(&self.home)
                                        .unwrap_or(path);
                        if skip_files || query.map_or(false, |q| {
                            relat.to_str().map_or(true, |s| !q.is_simple_match(s))
                        }) {
                            continue;
                        }

                        let kind = file_kind(&path).unwrap_or_default();
                        // Gone since it was listed, or unreadable: not a book to show.
                        let Ok(md) = entry.metadata() else { continue };
                        let size = md.len();
                        let Ok(fp) = md.fingerprint(self.fat32_epoch) else { continue };
                        let file = FileInfo {
                            path: relat.to_path_buf(),
                            kind,
                            size,
                        };
                        let secs = (*fp >> 32) as i64;
                        let nsecs = ((*fp & ((1<<32) - 1)) % 1_000_000_000) as u32;
                        let added = DateTime::from_timestamp(secs, nsecs).unwrap_or_default().naive_utc();
                        let info = Info {
                            file,
                            added,
                            reader: self.reading_states.get(&fp).cloned(),
                            .. Default::default()
                        };

                        found.push(info);
                    }
                }

                sort(&mut found, self.sort_method, self.reverse_order);
                files = found.into_iter().map(Cow::Owned).collect();
            },
        }

        (files, dirs)
    }

    /// The library as an import needs it, to run on another thread while this one stays
    /// with the screen: `ImportJob::run` there, then `finish_import` here with what it found.
    /// The copy has the books without their reading states (those stay here, and are put
    /// back on the books found). `None` for a library that isn't a database.
    pub fn import_job(&self) -> Option<ImportJob> {
        if self.mode != LibraryMode::Database {
            return None;
        }
        let db = self.db.iter().map(|(fp, info)| {
            let mut info = info.clone();
            info.reader = None;
            (*fp, info)
        }).collect();
        Some(ImportJob {
            shadow: Library {
                home: self.home.clone(),
                mode: self.mode,
                db,
                paths: self.paths.clone(),
                reading_states: FxHashMap::default(),
                modified_reading_states: FxHashSet::default(),
                has_db_changed: false,
                fat32_epoch: self.fat32_epoch,
                sort_method: self.sort_method,
                reverse_order: self.reverse_order,
                show_hidden: self.show_hidden,
                db_set_aside: false,
                db_keep: true,
                edits: self.edits,
                refingerprinted: Vec::new(),
                blank_opens: FxHashSet::default(),
                refused: Vec::new(),
                refusals_told: FxHashSet::default(),
                pending_ops: Some(Vec::new()),
                removed: false,
                progress_done: false,
                checkpoint: Some(Checkpoint {
                    path: self.home.join(PROGRESS_FILENAME),
                    every: PROGRESS_EVERY,
                    pending: 0,
                    last: std::time::Instant::now(),
                    written: false,
                }),
                restored: Vec::new(),
            },
        })
    }

    /// Takes what a background import found: the books as it lists them, each with the
    /// reading state and the heart it has here (they may have changed since the import
    /// started; a new book comes with the reading state found for it).
    pub fn finish_import(&mut self, imported: Imported) -> ImportOutcome {
        if imported.home != self.home || imported.edits != self.edits || self.mode != LibraryMode::Database {
            return ImportOutcome::Stale;
        }
        if !imported.changed {
            self.import_settled();
            return ImportOutcome::Unchanged;
        }
        // The files first, now that the result is taken: the reading states of the books
        // whose fingerprint changed under their new names, the covers of the old ones gone.
        for op in &imported.ops {
            op.apply();
        }
        let mut old = std::mem::take(&mut self.db);
        let was: FxHashMap<Fp, Fp> = imported.refingerprinted.iter().map(|(old, new)| (*new, *old)).collect();
        for (fp, mut info) in imported.db {
            if let Some(mine) = old.swap_remove(was.get(&fp).unwrap_or(&fp)) {
                info.reader = mine.reader;
                info.favorite = mine.favorite;
            }
            self.db.insert(fp, info);
        }
        // A book that's back, with the reading state that was set aside for it: saved under
        // its name if the file couldn't be moved back.
        for fp in imported.restored {
            if self.db.get(&fp).is_some_and(|info| info.reader.is_some()) && !self.reading_state_path(fp).exists() {
                self.modified_reading_states.insert(fp);
            }
        }
        self.refingerprinted = imported.refingerprinted.clone();
        self.settle_refingerprinted();
        if imported.removed {
            self.sweep();
        }
        // What isn't saved yet of a book whose fingerprint changed goes to its new file.
        let now: FxHashMap<Fp, Fp> = imported.refingerprinted.into_iter().collect();
        let db = &self.db;
        self.modified_reading_states = self.modified_reading_states.iter()
            .map(|fp| *now.get(fp).unwrap_or(fp))
            .filter(|fp| db.contains_key(fp))
            .collect();
        self.paths = self.db.iter().map(|(fp, info)| (info.file.path.clone(), *fp)).collect();
        self.has_db_changed = true;
        self.edits += 1;
        self.import_settled();
        ImportOutcome::Merged
    }

    /// Looks for books added, moved, changed or removed since the database was written.
    pub fn import(&mut self, settings: &ImportSettings) {
        self.import_with(settings, &mut |_| ());
    }

    fn import_with(&mut self, settings: &ImportSettings, announce: &mut dyn FnMut(usize)) {
        if self.mode == LibraryMode::Filesystem {
            return;
        }
        self.refingerprinted.clear();
        let was_changed = self.has_db_changed;
        self.has_db_changed = false;

        // The files first, each with its fingerprint: how many are new is known (and can be
        // said) before the slow part, reading their metadata.
        let mut found = Vec::new();
        for entry in WalkDir::new(&self.home).min_depth(1).into_iter()
                             .filter_entry(|e| !e.is_hidden()) {
            let Ok(entry) = entry else { continue };
            if entry.file_type().is_dir() {
                continue;
            }
            // A file removed while the folders were walked, or one that can't be read (a
            // damaged FAT entry): skipped, the others are still imported.
            match entry.metadata().map_err(IoError::from)
                       .and_then(|md| md.fingerprint(self.fat32_epoch).map(|fp| (md, fp))) {
                Ok((md, fp)) => found.push((entry.into_path(), md, fp)),
                Err(e) => eprintln!("Can't import {}: {:#}.", entry.path().display(), e),
            }
        }
        let new = found.iter().filter(|(path, md, fp)| {
            let relat = path.strip_prefix(&self.home).unwrap_or(path);
            !self.db.contains_key(fp) && !self.paths.contains_key(relat) &&
            self.drifted(md, *fp).is_none() &&
            settings.allowed_kinds.contains(&file_kind(path).unwrap_or_default())
        }).count();
        if new > 0 {
            announce(new);
        }

        for (path, md, fp) in found {
            let path = path.as_path();
            let relat = path.strip_prefix(&self.home)
                            .unwrap_or(path);

            // The fp is know: update the path if it changed.
            if self.db.contains_key(&fp) {
                if relat != self.db[&fp].file.path {
                    println!("Update path for {}: {} → {}.",
                             fp, self.db[&fp].file.path.display(), relat.display());
                    self.paths.remove(&self.db[&fp].file.path);
                    self.paths.insert(relat.to_path_buf(), fp);
                    self.db[&fp].file.path = relat.to_path_buf();
                    self.has_db_changed = true;
                }
            // The path is known: update the fp.
            } else if let Some(fp2) = self.paths.get(relat).cloned() {
                println!("Update fingerprint for {}: {} → {}.", relat.display(), fp2, fp);
                let Some(mut info) = self.db.swap_remove(&fp2) else { continue };
                if settings.sync_metadata && settings.metadata_kinds.contains(&info.file.kind) {
                    extract_metadata_from_document(&self.home, &mut info);
                }
                self.db.insert(fp, info);
                self.db[&fp].file.size = md.len();
                self.paths.insert(relat.to_path_buf(), fp);
                self.refingerprinted.push((fp2, fp));
                self.disk(DiskOp::RenameState(self.reading_state_path(fp2), self.reading_state_path(fp)));
                self.disk(DiskOp::Remove(self.thumbnail_preview_path(fp2)));
                self.disk(DiskOp::Remove(self.cover_path(fp2)));
                for extra in self.cover_extras(fp2) {
                    self.disk(DiskOp::Remove(extra));
                }
                self.has_db_changed = true;
            } else {
                if let Some(nfp) = self.drifted(&md, fp) {
                    println!("Update fingerprint for {}: {} → {}.", self.db[&nfp].file.path.display(), nfp, fp);
                    let Some(info) = self.db.swap_remove(&nfp) else { continue };
                    self.db.insert(fp, info);
                    self.refingerprinted.push((nfp, fp));
                    self.disk(DiskOp::RenameState(self.reading_state_path(nfp), self.reading_state_path(fp)));
                    self.disk(DiskOp::Rename(self.thumbnail_preview_path(nfp), self.thumbnail_preview_path(fp)));
                    self.disk(DiskOp::Rename(self.cover_path(nfp), self.cover_path(fp)));
                    for (from, to) in self.cover_extras(nfp).into_iter().zip(self.cover_extras(fp)) {
                        self.disk(DiskOp::Rename(from, to));
                    }
                    if relat != self.db[&fp].file.path {
                        println!("Update path for {}: {} → {}.",
                                 fp, self.db[&fp].file.path.display(), relat.display());
                        self.paths.remove(&self.db[&fp].file.path);
                        self.paths.insert(relat.to_path_buf(), fp);
                        self.db[&fp].file.path = relat.to_path_buf();
                    }
                // We found a new file: add it to the db.
                } else {
                    let Some(info) = self.new_entry(path, relat, &md, fp, settings) else { continue };
                    self.db.insert(fp, info);
                    self.paths.insert(relat.to_path_buf(), fp);
                    // Reading a book's metadata is the slow part: what's found so far is kept.
                    if let Some(checkpoint) = self.checkpoint.as_mut() {
                        checkpoint.pending += 1;
                        if checkpoint.pending >= checkpoint.every || checkpoint.last.elapsed() >= PROGRESS_INTERVAL {
                            self.save_progress();
                        }
                    }
                }

                self.has_db_changed = true;
            }
        }

        let home = &self.home;
        let len = self.db.len();

        self.db.retain(|fp, info| {
            let path = home.join(&info.file.path);
            if path.exists() {
                true
            } else {
                println!("Remove entry: {}, {}.", fp, info.file.path.display());
                false
            }
        });

        if self.db.len() != len {
            self.has_db_changed = true;
            let db = &self.db;
            self.paths.retain(|_, fp| db.contains_key(fp));
            self.modified_reading_states.retain(|fp| db.contains_key(fp));

            self.removed = true;
        }

        if self.pending_ops.is_none() {
            self.settle_refingerprinted();
            if self.removed {
                self.sweep();
            }
            self.import_settled();
        }

        // `has_db_changed` says, until here, whether this import changed anything.
        if self.has_db_changed {
            self.edits += 1;
        }
        self.has_db_changed |= was_changed;
    }

    /// Does `op`, or lists it for `finish_import` (the copy an import runs on).
    fn disk(&mut self, op: DiskOp) -> bool {
        match self.pending_ops.as_mut() {
            Some(ops) => { ops.push(op); true },
            None => op.apply(),
        }
    }

    /// The books whose fingerprint the import replaced get the reading state that's on disk
    /// under the new one, now that the files are moved (`rename_state` may have kept another
    /// than the one in memory: left by an import that was cut short between its files and
    /// its database, the book looked new, and reading it would have saved over that state).
    /// What isn't saved yet stays, unless it's blank and the disk's isn't.
    fn settle_refingerprinted(&mut self) {
        for (old, fp) in self.refingerprinted.clone() {
            if !self.db.contains_key(&fp) {
                continue;
            }
            let unsaved = self.modified_reading_states.contains(&old) || self.modified_reading_states.contains(&fp);
            if unsaved && self.db[&fp].reader.as_ref().is_some_and(|reader| state_weight(reader).is_some()) {
                continue;
            }
            let Some(saved) = self.saved_reader_info(fp) else { continue };
            if unsaved && state_weight(&saved).is_none() {
                continue;
            }
            self.db[&fp].reader = Some(saved);
            self.modified_reading_states.remove(&old);
            self.modified_reading_states.remove(&fp);
        }
    }

    /// What's kept for books the library no longer has: their previews and covers go, their
    /// reading states are set aside.
    fn sweep(&mut self) {
        self.removed = false;
        let home = &self.home;
        {
            let reading_states_dir = home.join(READING_STATES_DIRNAME);
            let orphans_dir = reading_states_dir.join(ORPHANS_DIRNAME);
            let thumbnail_previews_dir = home.join(THUMBNAIL_PREVIEWS_DIRNAME);
            for entry in fs::read_dir(&reading_states_dir).into_iter().flatten()
                            .chain(fs::read_dir(&thumbnail_previews_dir).into_iter().flatten()) {
                let Ok(entry) = entry else { continue };
                let path = entry.path();
                let Some(fp) = owner_fp(&path) else { continue };
                if self.db.contains_key(&fp) {
                    continue;
                }
                // A book's highlights, notes and position: kept aside, not deleted. The book
                // may come back (out of a trash File Manager moved it to, from a computer…)
                // with the same fingerprint, and then its reading state with it.
                if path.parent() == Some(reading_states_dir.as_path())
                   && path.extension().is_some_and(|e| e == "json") {
                    fs::create_dir_all(&orphans_dir).ok();
                    if rename_state(&path, &orphans_dir.join(entry.file_name())) {
                        continue;
                    }
                    eprintln!("Can't set aside the reading state {}.", path.display());
                    continue;
                }
                fs::remove_file(&path).ok();
            }
            // Set aside a year ago and not come back: gone.
            let year = std::time::SystemTime::now().checked_sub(Duration::from_secs(365 * 24 * 3600));
            for entry in fs::read_dir(&orphans_dir).into_iter().flatten().flatten() {
                let old = entry.metadata().ok().and_then(|m| m.modified().ok())
                               .zip(year).is_some_and(|(t, year)| t < year);
                if old {
                    fs::remove_file(entry.path()).ok();
                }
            }
        }
    }

    /// The entry of a file the database doesn't have (`relat`: its path in the library), with
    /// the reading state there is for it. `None` for a kind of file that isn't imported.
    fn new_entry(&mut self, path: &Path, relat: &Path, md: &std::fs::Metadata, fp: Fp, settings: &ImportSettings) -> Option<Info> {
        let kind = file_kind(path).unwrap_or_default();
        if !settings.allowed_kinds.contains(&kind) {
            return None;
        }
        println!("Add new entry: {}, {}.", fp, relat.display());
        let size = md.len();
        let file = FileInfo {
            path: relat.to_path_buf(),
            kind,
            size,
        };
        let mut info = Info {
            file,
            .. Default::default()
        };
        if settings.metadata_kinds.contains(&info.file.kind) {
            extract_metadata_from_document(&self.home, &mut info);
        }
        info.reader = self.found_reader_info(fp, relat);
        Some(info)
    }

    /// The reading state there is for a book the database didn't have.
    fn found_reader_info(&mut self, fp: Fp, relat: &Path) -> Option<ReaderInfo> {
        // A book that was here before: its reading state, set aside, is back.
        let orphan = self.home.join(READING_STATES_DIRNAME).join(ORPHANS_DIRNAME)
                         .join(format!("{}.json", fp));
        if orphan.exists() {
            match load_json::<ReaderInfo, _>(&orphan) {
                Ok(reader_info) => {
                    // The book has another one, that says as much or more: that one is its own
                    // (as `rename_state` has it), and what a reader is to be given.
                    if let Some(saved) = self.saved_reader_info(fp)
                                             .filter(|saved| state_weight(saved) >= state_weight(&reader_info)) {
                        return Some(saved);
                    }
                    println!("Reading state back for {}.", relat.display());
                    // If its file can't be moved back, it's written anew by the next flush.
                    if !self.disk(DiskOp::RenameState(orphan, self.reading_state_path(fp))) {
                        self.modified_reading_states.insert(fp);
                    }
                    self.restored.push(fp);
                    return Some(reader_info);
                },
                Err(e) => eprintln!("Can't load reading state: {:#}.", e),
            }
        }
        // A book the database didn't have, with a reading state all the same (the
        // database was set aside and is being filled again): its position, its
        // highlights and its notes are its own, not to be saved over as a new book's.
        self.saved_reader_info(fp)
    }

    /// The import is over, its books are the database's: a database that was set aside has
    /// its replacement, to be saved; the marks of an import to be done go with that save.
    fn import_settled(&mut self) {
        if self.db_set_aside {
            self.db_set_aside = false;
            self.has_db_changed = true;
        }
        self.progress_done = true;
    }

    /// The books an import that was cut short had found (`PROGRESS_FILENAME`), put in this
    /// copy as if the database had them: the import checks them as any other (gone, moved)
    /// and doesn't read them again. Their fingerprints.
    fn seed_progress(&mut self) -> Vec<Fp> {
        let path = self.home.join(PROGRESS_FILENAME);
        if !path.exists() {
            return Vec::new();
        }
        let Ok(found) = load_json::<IndexMap<Fp, Info, FxBuildHasher>, _>(&path)
                                 .map_err(|e| eprintln!("Can't load the import's progress: {:#}.", e)) else {
            return Vec::new();
        };
        let mut seeded = Vec::new();
        for (fp, mut info) in found {
            if self.db.contains_key(&fp) || self.paths.contains_key(&info.file.path) {
                continue;
            }
            info.reader = None;
            self.paths.insert(info.file.path.clone(), fp);
            self.db.insert(fp, info);
            seeded.push(fp);
        }
        seeded
    }

    fn save_progress(&mut self) {
        let Some(mut checkpoint) = self.checkpoint.take() else { return };
        match save_json(&self.db, &checkpoint.path) {
            Ok(()) => checkpoint.written = true,
            Err(e) => eprintln!("Can't save the import's progress: {:#}.", e),
        }
        checkpoint.pending = 0;
        checkpoint.last = std::time::Instant::now();
        self.checkpoint = Some(checkpoint);
    }

    /// The reading state on disk for `fp`, if there's one that can be read.
    fn saved_reader_info(&self, fp: Fp) -> Option<ReaderInfo> {
        let state = self.reading_state_path(fp);
        if !state.exists() {
            return None;
        }
        load_json::<ReaderInfo, _>(&state).map_err(|e| eprintln!("Can't load reading state: {:#}.", e)).ok()
    }

    /// The library's entry for the book at `path` (absolute), opened from outside the
    /// library's lists: File Manager's hand-off, `--open`. The import may not have seen the
    /// file as it is (Titos opens the book before it runs): a book that was renamed or moved
    /// is known by its fingerprint and keeps its entry and its reading state, under its new
    /// path; one that's new to the library (or back from a trash, with the reading state that
    /// was set aside) gets its entry now. Never a bare entry for a book the library has: a
    /// reader opened with it starts blank, and what it saves lands, by fingerprint, on the
    /// highlights, the notes and the position the book had.
    ///
    /// `None` for what the library doesn't keep: a file outside its folder or in a hidden one
    /// (a trash), a kind that isn't imported, a library read from the folders.
    pub fn entry_for_file(&mut self, path: &Path, settings: &ImportSettings) -> Option<Info> {
        if self.mode != LibraryMode::Database {
            return None;
        }
        let relat = path.strip_prefix(&self.home).ok()?.to_path_buf();
        if relat.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')) {
            return None;
        }
        if let Some(info) = self.paths.get(&relat).and_then(|fp| self.db.get(fp)) {
            return Some(info.clone());
        }
        let md = path.metadata().ok().filter(|md| md.is_file())?;
        let fp = md.fingerprint(self.fat32_epoch).ok()?;
        let known = if self.db.contains_key(&fp) { Some(fp) } else { self.drifted(&md, fp) };
        if let Some(known) = known {
            let old = self.db[&known].file.path.clone();
            // Still where the database has it: `path` is a copy, the book is that entry.
            if !self.home.join(&old).exists() {
                println!("Update path for {}: {} → {}.", known, old.display(), relat.display());
                self.paths.remove(&old);
                self.paths.insert(relat.clone(), known);
                self.db[&known].file.path = relat;
                self.has_db_changed = true;
                self.edits += 1;
            }
            if self.db[&known].reader.is_none() {
                self.db[&known].reader = self.saved_reader_info(known);
            }
            return self.db.get(&known).cloned();
        }
        let info = self.new_entry(path, &relat, &md, fp, settings)?;
        self.db.insert(fp, info.clone());
        self.paths.insert(relat, fp);
        self.has_db_changed = true;
        self.edits += 1;
        Some(info)
    }

    /// A reader is being opened on the book at `path` (as it saves it: `Info::file.path`),
    /// with the reading state the book had, or without one.
    pub fn note_open<P: AsRef<Path>>(&mut self, path: P, with_state: bool) {
        self.refusals_told.remove(path.as_ref());
        if with_state {
            self.blank_opens.remove(path.as_ref());
        } else {
            self.blank_opens.insert(path.as_ref().to_path_buf());
        }
    }

    /// A blank reader's save isn't kept: logged, and to be said to the reader once.
    fn refuse(&mut self, path: &Path) {
        eprintln!("Not saving a new reading state over the one {} has.", path.display());
        if self.refusals_told.insert(path.to_path_buf()) {
            self.refused.push(path.to_path_buf());
        }
    }

    /// A book whose reader, opened blank, had its save refused since the last call (the
    /// state the book had is intact, and is what the next opening gets): the reader is to
    /// be told, what's read in this opening isn't kept. Once per opening of a book.
    pub fn take_refused(&mut self) -> Option<PathBuf> {
        self.refused.pop()
    }

    /// The fingerprint the database has for a file whose own is `fp`, when it's one second
    /// off. On a FAT32 file system, the modification time has a two-second precision.
    /// This might be the reason why the modification time of a file can sometimes
    /// drift by one second, when the file is created within an operating system
    /// and moved within another.
    fn drifted(&self, md: &std::fs::Metadata, fp: Fp) -> Option<Fp> {
        let fp1 = self.fat32_epoch.checked_sub(Duration::from_secs(1))
                      .and_then(|epoch| md.fingerprint(epoch).ok()).unwrap_or(fp);
        let fp2 = self.fat32_epoch.checked_add(Duration::from_secs(1))
                      .and_then(|epoch| md.fingerprint(epoch).ok()).unwrap_or(fp);
        if fp1 != fp && self.db.contains_key(&fp1) {
            Some(fp1)
        } else if fp2 != fp && self.db.contains_key(&fp2) {
            Some(fp2)
        } else {
            None
        }
    }

    pub fn add_document(&mut self, info: Info) {
        let path = self.home.join(&info.file.path);
        let fp = match path.metadata().and_then(|md| md.fingerprint(self.fat32_epoch)) {
            Ok(fp) => fp,
            Err(e) => {
                eprintln!("Can't add {}: {:#}.", path.display(), e);
                return;
            },
        };

        if info.reader.is_some() {
            self.modified_reading_states.insert(fp);
        }

        if self.mode == LibraryMode::Database {
            self.paths.insert(info.file.path.clone(), fp);
            self.db.insert(fp, info);
            self.has_db_changed = true;
            self.edits += 1;
        } else {
            if let Some(reader_info) = info.reader {
                self.reading_states.insert(fp, reader_info);
            }
        }
    }

    pub fn rename<P: AsRef<Path>>(&mut self, path: P, file_name: &str) -> Result<(), Error> {
        let src = self.home.join(path.as_ref());

        let fp = self.paths.get(path.as_ref()).cloned().or_else(|| {
           src.metadata().ok()
              .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
        }).ok_or_else(|| format_err!("can't get fingerprint of {}", path.as_ref().display()))?;

        let mut dest = src.clone();
        dest.set_file_name(file_name);
        // Never over another book (a rename replaces it). The same file under another case,
        // on FAT32, is this one.
        if let Ok(other) = dest.metadata() {
            use std::os::unix::fs::MetadataExt;
            let this = src.metadata()?;
            if (other.dev(), other.ino()) != (this.dev(), this.ino()) {
                bail!("there's already a file named {}", file_name);
            }
        }
        fs::rename(&src, &dest)?;
        self.paths.remove(path.as_ref());
        self.edits += 1;

        if self.mode == LibraryMode::Database {
            let new_path = dest.strip_prefix(&self.home)?;
            self.paths.insert(new_path.to_path_buf(), fp);
            if let Some(info) = self.db.get_mut(&fp) {
                info.file.path = new_path.to_path_buf();
                self.has_db_changed = true;
            }
        }

        Ok(())
    }

    pub fn remove<P: AsRef<Path>>(&mut self, path: P) -> Result<(), Error> {
        let full_path = self.home.join(path.as_ref());

        let fp = self.paths.get(path.as_ref()).cloned().or_else(|| {
           full_path.metadata().ok()
                    .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
        }).ok_or_else(|| format_err!("can't get fingerprint of {}", path.as_ref().display()))?;

        if full_path.exists() {
            fs::remove_file(&full_path)?;
        }

        if let Some(parent) = full_path.parent() {
            if parent != self.home {
                fs::remove_dir(parent).ok();
            }
        }

        let rsp = self.reading_state_path(fp);
        if rsp.exists() {
            fs::remove_file(rsp)?;
        }

        let tpp = self.thumbnail_preview_path(fp);
        if tpp.exists() {
            fs::remove_file(tpp)?;
        }

        let cover = self.cover_path(fp);
        if cover.exists() {
            fs::remove_file(cover)?;
        }
        for extra in self.cover_extras(fp) {
            fs::remove_file(extra).ok();
        }

        self.edits += 1;
        if self.mode == LibraryMode::Database {
            self.paths.remove(path.as_ref());
            if self.db.shift_remove(&fp).is_some() {
                self.has_db_changed = true;
            }
        } else {
            self.reading_states.remove(&fp);
        }

        self.modified_reading_states.remove(&fp);

        Ok(())
    }

    pub fn copy_to<P: AsRef<Path>>(&mut self, path: P, other: &mut Library) -> Result<(), Error> {
        let src = self.home.join(path.as_ref());

        if !src.exists() {
            return Err(format_err!("can't copy non-existing file {}", path.as_ref().display()));
        }

        let md = src.metadata()?;
        let fp = self.paths.get(path.as_ref()).cloned()
                     .or_else(|| md.fingerprint(self.fat32_epoch).ok())
                     .ok_or_else(|| format_err!("can't get fingerprint of {}", path.as_ref().display()))?;

        let mut dest = other.home.join(path.as_ref());
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        if dest.exists() {
            let prefix = Local::now().format("%Y%m%d_%H%M%S ");
            let name = dest.file_name().and_then(|name| name.to_str())
                           .map(|name| prefix.to_string() + name)
                           .ok_or_else(|| format_err!("can't compute new name for {}", dest.display()))?;
            dest.set_file_name(name);
        }

        fs::copy(&src, &dest)?;
        {
            let fdest = File::open(&dest)?;
            fdest.set_modified(md.modified()?)?;
        }

        let rsp_src = self.reading_state_path(fp);
        if rsp_src.exists() {
            let rsp_dest = other.reading_state_path(fp);
            fs::copy(&rsp_src, &rsp_dest)?;
        }

        let tpp_src = self.thumbnail_preview_path(fp);
        if tpp_src.exists() {
            let tpp_dest = other.thumbnail_preview_path(fp);
            fs::copy(&tpp_src, &tpp_dest)?;
        }

        if other.mode == LibraryMode::Database {
            let info = self.db.get(&fp).cloned()
                           .or_else(||
                               self.reading_states.get(&fp).cloned()
                                   .map(|reader_info| Info {
                                       file: FileInfo {
                                           size: md.len(),
                                           kind: file_kind(&dest).unwrap_or_default(),
                                           .. Default::default()
                                       },
                                       reader: Some(reader_info),
                                       .. Default::default()
                                   })
                           );
            if let Some(mut info) = info {
                let dest_path = dest.strip_prefix(&other.home)?;
                info.file.path = dest_path.to_path_buf();
                other.db.insert(fp, info);
                other.paths.insert(dest_path.to_path_buf(), fp);
                other.has_db_changed = true;
                other.edits += 1;
            }
        } else {
            let reader_info = self.reading_states.get(&fp).cloned()
                                  .or_else(|| self.db.get(&fp).cloned()
                                                  .and_then(|info| info.reader));
            if let Some(reader_info) = reader_info {
                other.reading_states.insert(fp, reader_info);
            }
        }

        other.modified_reading_states.insert(fp);

        Ok(())
    }

    pub fn move_to<P: AsRef<Path>>(&mut self, path: P, other: &mut Library) -> Result<(), Error> {
        let src = self.home.join(path.as_ref());

        if !src.exists() {
            return Err(format_err!("can't move non-existing file {}", path.as_ref().display()));
        }

        let md = src.metadata()?;
        let fp = self.paths.get(path.as_ref()).cloned()
                     .or_else(|| md.fingerprint(self.fat32_epoch).ok())
                     .ok_or_else(|| format_err!("can't get fingerprint of {}", path.as_ref().display()))?;

        let src = self.home.join(path.as_ref());
        let mut dest = other.home.join(path.as_ref());
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        if dest.exists() {
            let prefix = Local::now().format("%Y%m%d_%H%M%S ");
            let name = dest.file_name().and_then(|name| name.to_str())
                           .map(|name| prefix.to_string() + name)
                           .ok_or_else(|| format_err!("can't compute new name for {}", dest.display()))?;
            dest.set_file_name(name);
        }

        // The reading state first: if it can't follow, the book stays where it is.
        let rsp_src = self.reading_state_path(fp);
        let rsp_dest = other.reading_state_path(fp);
        let moved_state = rsp_src.exists();
        if moved_state {
            fs::rename(&rsp_src, &rsp_dest)?;
        }
        if let Err(e) = fs::rename(&src, &dest) {
            if moved_state {
                fs::rename(&rsp_dest, &rsp_src).ok();
            }
            return Err(e.into());
        }

        // Thumbnails and covers are made again if they can't follow.
        let tpp_src = self.thumbnail_preview_path(fp);
        if tpp_src.exists() {
            let tpp_dest = other.thumbnail_preview_path(fp);
            if fs::rename(&tpp_src, &tpp_dest).is_err() {
                fs::remove_file(&tpp_src).ok();
            }
        }
        fs::rename(self.cover_path(fp), other.cover_path(fp)).ok();
        for (from, to) in self.cover_extras(fp).iter().zip(other.cover_extras(fp)) {
            fs::rename(from, to).ok();
        }

        if other.mode == LibraryMode::Database {
            let info = self.db.shift_remove(&fp)
                           .or_else(||
                               self.reading_states.remove(&fp)
                                   .map(|reader_info| Info {
                                       file: FileInfo {
                                           size: md.len(),
                                           kind: file_kind(&dest).unwrap_or_default(),
                                           .. Default::default()
                                       },
                                       reader: Some(reader_info),
                                       .. Default::default()
                                   })
                           );
            if let Some(mut info) = info {
                let dest_path = dest.strip_prefix(&other.home)?;
                info.file.path = dest_path.to_path_buf();
                other.db.insert(fp, info);
                self.paths.remove(path.as_ref());
                other.paths.insert(dest_path.to_path_buf(), fp);
                self.has_db_changed = true;
                other.has_db_changed = true;
            }
            self.edits += 1;
            other.edits += 1;
        } else {
            let reader_info = self.reading_states.remove(&fp)
                                  .or_else(|| self.db.shift_remove(&fp)
                                                  .and_then(|info| info.reader));
            if let Some(reader_info) = reader_info {
                other.reading_states.insert(fp, reader_info);
            }
        }

        if self.modified_reading_states.remove(&fp) {
            other.modified_reading_states.insert(fp);
        }

        Ok(())
    }

    pub fn clean_up(&mut self) {
        if self.mode == LibraryMode::Database {
            return;
        }

        let fps = WalkDir::new(&self.home)
                          .min_depth(1).into_iter()
                          .filter_map(|entry| entry.ok())
                          .filter_map(|entry| {
                              if entry.file_type().is_dir() {
                                  None
                              } else {
                                  entry.metadata().ok()
                                       .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
                              }
                          })
                          .collect::<FxHashSet<Fp>>();

        self.reading_states.retain(|fp, _| {
            if fps.contains(fp) {
                true
            } else {
                println!("Remove reading state for {}.", fp);
                false
            }
        });
        self.modified_reading_states.retain(|fp| fps.contains(fp));

        let reading_states_dir = self.home.join(READING_STATES_DIRNAME);
        let thumbnail_previews_dir = self.home.join(THUMBNAIL_PREVIEWS_DIRNAME);
        // A folder that's missing or can't be listed has nothing to clean up.
        for entry in fs::read_dir(&reading_states_dir).into_iter().flatten()
                        .chain(fs::read_dir(&thumbnail_previews_dir).into_iter().flatten()) {
            let Ok(entry) = entry else { continue };
            if let Some(fp) = owner_fp(&entry.path()) {
                if !fps.contains(&fp) {
                    fs::remove_file(entry.path()).ok();
                }
            }
        }
    }

    pub fn sort(&mut self, sort_method: SortMethod, reverse_order: bool) {
        self.sort_method = sort_method;
        self.reverse_order = reverse_order;

        if self.mode == LibraryMode::Filesystem {
            return;
        }

        let sort_fn = sorter(sort_method);

        if reverse_order {
            self.db.sort_by(|_, a, _, b| sort_fn(a, b).reverse());
        } else {
            self.db.sort_by(|_, a, _, b| sort_fn(a, b));
        }
    }

    pub fn apply<F>(&mut self, f: F) where F: Fn(&Path, &mut Info) {
        if self.mode == LibraryMode::Filesystem {
            return;
        }

        for (_, info) in &mut self.db {
            f(&self.home, info);
        }

        self.has_db_changed = true;
    }

    pub fn sync_reader_info<P: AsRef<Path>>(&mut self, path: P, reader: &ReaderInfo) {
        crate::reading_stats::record(path.as_ref(), reader);
        self.store_reader_info(path, reader);
    }

    /// The book's reading state as it is now, to be saved by the next flush, without counting
    /// the reading time (`sync_reader_info` does). Nothing when the book is gone (`/mnt/us`
    /// unmounted for the USB drive, the file deleted): said in the log.
    pub fn store_reader_info<P: AsRef<Path>>(&mut self, path: P, reader: &ReaderInfo) {
        let fp = match self.paths.get(path.as_ref()) {
            Some(fp) => *fp,
            None => {
                let full = self.home.join(path.as_ref());
                match full.metadata().and_then(|m| m.fingerprint(self.fat32_epoch)) {
                    Ok(fp) => fp,
                    Err(e) => {
                        eprintln!("Can't keep the reading state of {}: {:#}.", full.display(), e);
                        return;
                    },
                }
            },
        };
        // A reader that was opened without a reading state (a book that looked new: opened
        // by its path alone, or before the import found its state) and a book that has one:
        // the blank reader's isn't saved over it. Opened again, the book has its state.
        if self.blank_opens.contains(path.as_ref()) {
            let known = match self.mode {
                LibraryMode::Database => self.db.get(&fp).map(|info| info.reader.is_some()),
                LibraryMode::Filesystem => Some(self.reading_states.contains_key(&fp)),
            };
            if known == Some(false) && !self.modified_reading_states.contains(&fp) {
                // Not in memory, on disk all the same (an import that was cut short): under
                // the fingerprint the database has, or under the one the file has now (cut
                // short after the state was moved there, before the database was saved).
                let now = self.home.join(path.as_ref()).metadata().ok()
                              .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
                              .filter(|now| *now != fp);
                let saved = self.saved_reader_info(fp)
                                .or_else(|| now.and_then(|now| self.saved_reader_info(now)));
                if let Some(saved) = saved {
                    match self.mode {
                        LibraryMode::Database => self.db[&fp].reader = Some(saved),
                        LibraryMode::Filesystem => { self.reading_states.insert(fp, saved); },
                    }
                    self.refuse(path.as_ref());
                    return;
                }
            }
            match known {
                Some(true) => {
                    self.refuse(path.as_ref());
                    return;
                },
                // The book's first reading state: this reader's, from now on.
                Some(false) => { self.blank_opens.remove(path.as_ref()); },
                // Not a book of the library (yet): nothing is kept for it.
                None => (),
            }
        }
        self.modified_reading_states.insert(fp);
        match self.mode {
            LibraryMode::Database => {
                if let Some(info) = self.db.get_mut(&fp) {
                    info.reader = Some(reader.clone());
                }
            },
            LibraryMode::Filesystem => {
                self.reading_states.insert(fp, reader.clone());
            },
        }
    }

    pub fn thumbnail_preview<P: AsRef<Path>>(&self, path: P) -> PathBuf {
        if path.as_ref().starts_with(THUMBNAIL_PREVIEWS_DIRNAME) {
            self.home.join(path.as_ref())
        } else {
            // A book that's gone (deleted since it was listed): a preview that isn't there.
            let fp = self.paths.get(path.as_ref()).cloned().or_else(|| {
                self.home.join(path.as_ref())
                    .metadata().ok()
                    .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
            });
            match fp {
                Some(fp) => self.thumbnail_preview_path(fp),
                None => self.home.join(THUMBNAIL_PREVIEWS_DIRNAME).join("missing.png"),
            }
        }
    }

    pub fn set_status<P: AsRef<Path>>(&mut self, path: P, status: SimpleStatus) {
        let fp = self.paths.get(path.as_ref()).cloned().or_else(|| {
            self.home.join(path.as_ref())
                .metadata().ok()
                .and_then(|md| md.fingerprint(self.fat32_epoch).ok())
        });
        let Some(fp) = fp else {
            eprintln!("Can't set the status of {}: the file is gone.", path.as_ref().display());
            return;
        };
        if self.mode == LibraryMode::Database {
            match status {
                SimpleStatus::New => {
                    if let Some(info) = self.db.get_mut(&fp) {
                        info.reader = None;
                    }
                    fs::remove_file(self.reading_state_path(fp)).ok();
                    self.modified_reading_states.remove(&fp);
                },
                SimpleStatus::Reading | SimpleStatus::Finished => {
                    if let Some(info) = self.db.get_mut(&fp) {
                        let reader_info = info.reader
                                              .get_or_insert_with(ReaderInfo::default);
                        reader_info.finished = status == SimpleStatus::Finished;
                        self.modified_reading_states.insert(fp);
                    }
                },
            }
        } else {
            match status {
                SimpleStatus::New => {
                    self.reading_states.remove(&fp);
                    fs::remove_file(self.reading_state_path(fp)).ok();
                    self.modified_reading_states.remove(&fp);
                },
                SimpleStatus::Reading | SimpleStatus::Finished => {
                    let reader_info = self.reading_states.entry(fp)
                                          .or_insert_with(ReaderInfo::default);
                    reader_info.finished = status == SimpleStatus::Finished;
                    self.modified_reading_states.insert(fp);
                },
            }
        }
    }

    /// Hearts a book, or not. Kept in the database (`.metadata.json`): nothing is kept
    /// for a library in filesystem mode.
    pub fn set_favorite<P: AsRef<Path>>(&mut self, path: P, favorite: bool) {
        if self.mode != LibraryMode::Database {
            return;
        }
        if let Some(info) = self.paths.get(path.as_ref()).cloned()
                                .and_then(|fp| self.db.get_mut(&fp)) {
            if info.favorite != favorite {
                info.favorite = favorite;
                self.has_db_changed = true;
            }
        }
    }

    pub fn reload(&mut self) {
        if self.mode == LibraryMode::Database {
            let path = self.home.join(METADATA_FILENAME);

            match load_json(&path) {
                Err(e) => {
                    eprintln!("Can't reload database: {:#}.", e);
                    return;
                },
                Ok(v) => {
                    self.db = v;
                    self.has_db_changed = false;
                    self.edits += 1;
                },
            }
        }

        let path = self.home.join(READING_STATES_DIRNAME);

        self.modified_reading_states.clear();
        if self.mode == LibraryMode::Filesystem {
            self.reading_states.clear();
        }

        for entry in fs::read_dir(&path).into_iter().flatten() {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if let Some(fp) = path.file_stem().and_then(|v| v.to_str())
                                  .and_then(|v| Fp::from_str(v).ok()) {
                if let Ok(reader_info) = load_json(path).map_err(|e| eprintln!("Can't load reading state: {:#}.", e)) {
                    if self.mode == LibraryMode::Database {
                        if let Some(info) = self.db.get_mut(&fp) {
                            info.reader = Some(reader_info);
                        } else {
                            eprintln!("Unknown fingerprint: {}.", fp);
                        }
                    } else {
                        self.reading_states.insert(fp, reader_info);
                    }
                }
            }
        }

        if self.mode == LibraryMode::Database {
            self.paths = self.db.iter().map(|(fp, info)| (info.file.path.clone(), *fp)).collect();
        }
    }

    /// Saves what changed. What can't be saved stays marked, for the next flush.
    pub fn flush(&mut self) {
        let mut failed = FxHashSet::default();

        for fp in &self.modified_reading_states {
            let reader_info = if self.mode == LibraryMode::Database {
                self.db.get(fp).and_then(|info| info.reader.as_ref())
            } else {
                self.reading_states.get(fp)
            };
            if let Some(reader_info) = reader_info {
                if let Err(e) = save_json(reader_info, self.reading_state_path(*fp)) {
                    eprintln!("Can't save reading state: {:#}.", e);
                    failed.insert(*fp);
                }
            }
        }

        self.modified_reading_states = failed;

        // Never over a database that couldn't be read or set aside (`db_keep`), and not
        // before the books of one that was set aside are listed again (`db_set_aside`).
        if self.has_db_changed && !self.db_keep && !self.db_set_aside {
            match save_json(&self.db, self.home.join(METADATA_FILENAME)) {
                Ok(()) => self.has_db_changed = false,
                Err(e) => eprintln!("Can't save database: {:#}.", e),
            }
        }
        // The import's books are saved: nothing is left to be done again at the next start.
        if self.progress_done && !self.has_db_changed && !self.db_keep {
            self.progress_done = false;
            fs::remove_file(self.home.join(PROGRESS_FILENAME)).ok();
            fs::remove_file(self.home.join(REBUILD_MARKER)).ok();
        }
    }

    pub fn is_empty(&self) -> Option<bool> {
        if self.mode == LibraryMode::Database {
            Some(self.db.is_empty())
        } else {
            None
        }
    }

    fn reading_state_path(&self, fp: Fp) -> PathBuf {
        self.home
            .join(READING_STATES_DIRNAME)
            .join(format!("{}.json", fp))
    }

    fn thumbnail_preview_path(&self, fp: Fp) -> PathBuf {
        self.home
            .join(THUMBNAIL_PREVIEWS_DIRNAME)
            .join(format!("{}.png", fp))
    }

    /// Titos' cover of a book, next to its thumbnail preview (made by the home view).
    fn cover_path(&self, fp: Fp) -> PathBuf {
        self.home
            .join(THUMBNAIL_PREVIEWS_DIRNAME)
            .join(format!("{}-cover.png", fp))
    }

    /// What the home view keeps beside a book's cover: the marker of a book that has no
    /// cover, and its chapter and first words where it was left.
    fn cover_extras(&self, fp: Fp) -> [PathBuf; 2] {
        let dir = self.home.join(THUMBNAIL_PREVIEWS_DIRNAME);
        [dir.join(format!("{}-cover.none", fp)), dir.join(format!("{}-chapter.json", fp))]
    }
}

/// What to tell the reader when the book `info` (in the library at `home`, or anywhere with an
/// absolute path) was tapped and couldn't be opened.
pub fn cant_open_message(home: &Path, info: &Info) -> String {
    let path = &info.file.path;
    let title = if info.title.trim().is_empty() {
        path.file_stem().or_else(|| path.file_name())
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
    } else {
        info.title.trim().to_string()
    };
    if home.join(path).is_file() {
        format!("Can't open {}: the file is damaged.", title)
    } else {
        format!("Can't open {}: the file is missing.", title)
    }
}

/// What the reading statistics need of a reading state (`reading_stats::start`: how far the
/// book was), without its highlights and notes.
pub fn progress_stub(reader: &ReaderInfo) -> ReaderInfo {
    ReaderInfo {
        finished: reader.finished,
        current_page: reader.current_page,
        pages_count: reader.pages_count,
        .. Default::default()
    }
}

/// The book a file of the reading states or thumbnail previews folders belongs to:
/// `<fp>.json`, `<fp>.png`, Titos' cover `<fp>-cover.png`, one being written
/// (`<fp>-cover.png.part`), the marker of a book without one (`<fp>-cover.none`), or its
/// chapter where it was left (`<fp>-chapter.json`).
fn owner_fp(path: &Path) -> Option<Fp> {
    let name = path.file_name()?.to_str()?;
    let stem = name.split('.').next()?;
    let stem = stem.strip_suffix("-cover").or_else(|| stem.strip_suffix("-chapter")).unwrap_or(stem);
    Fp::from_str(stem).ok()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use super::{owner_fp, cant_open_message, progress_stub, Library};
    use crate::metadata::{Info, ReaderInfo};
    use crate::settings::{ImportSettings, LibraryMode};

    fn import_settings() -> ImportSettings {
        ImportSettings { metadata_kinds: Default::default(), ..Default::default() }
    }

    #[test]
    fn rename_never_replaces_another_book() {
        let home = std::env::temp_dir().join(format!("titos-library-rename-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        fs::write(home.join("b.epub"), "BBBBBB").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        assert!(library.rename("a.epub", "b.epub").is_err());
        assert_eq!(fs::read_to_string(home.join("a.epub")).unwrap(), "AAAA");
        assert_eq!(fs::read_to_string(home.join("b.epub")).unwrap(), "BBBBBB");
        library.rename("a.epub", "c.epub").unwrap();
        assert!(home.join("c.epub").exists() && !home.join("a.epub").exists());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_book_that_comes_back_gets_its_reading_state_back() {
        let root = std::env::temp_dir().join(format!("titos-library-orphans-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        let home = root.join("documents");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        let mut reader = ReaderInfo::default();
        reader.bookmarks.insert(42);
        library.sync_reader_info("a.epub", &reader);
        library.flush();
        // Out of the library (into a trash it doesn't see), then back.
        fs::rename(home.join("a.epub"), root.join("a.epub")).unwrap();
        library.import(&import_settings());
        assert!(library.list("", None, false).0.is_empty());
        fs::rename(root.join("a.epub"), home.join("a.epub")).unwrap();
        library.import(&import_settings());
        let (books, _) = library.list("", None, false);
        assert_eq!(books.len(), 1);
        assert!(books[0].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_database_lends_its_books() {
        use std::borrow::Cow;
        let home = std::env::temp_dir().join(format!("titos-library-lent-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(home.join("sf")).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        fs::write(home.join("sf").join("b.epub"), "BBBBBB").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        // The same books as `list`, in the same order, and none of them copied.
        let (lent, dirs) = library.list_ref(&home, None, false);
        let (copied, dirs2) = library.list(&home, None, false);
        assert_eq!(lent.len(), 2);
        assert!(lent.iter().all(|info| matches!(info, Cow::Borrowed(_))));
        assert!(lent.iter().zip(&copied).all(|(a, b)| a.file.path == b.file.path));
        assert_eq!(dirs, dirs2);
        assert_eq!(dirs.len(), 1);
        let (inside, _) = library.list_ref(home.join("sf"), None, false);
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].file.path, Path::new("sf/b.epub"));
        // Read from the folders: the books are made for the list, and given.
        let library = Library::new(&home, LibraryMode::Filesystem).unwrap();
        let (found, dirs) = library.list_ref(&home, None, false);
        assert_eq!((found.len(), dirs.len()), (1, 1));
        assert!(matches!(found[0], Cow::Owned(_)));
        fs::remove_dir_all(&home).ok();
    }

    /// The damaged databases set aside in `home`.
    fn bad_dbs(home: &Path) -> Vec<std::path::PathBuf> {
        let mut found: Vec<_> = fs::read_dir(home).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(".metadata.json.bad")).collect();
        found.sort();
        found
    }

    #[test]
    fn a_database_that_cant_be_read_is_left_alone() {
        let home = fresh_home("db-unreadable");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.flush();
        // An error reading it (here: a folder in its place; on the Kindle, EIO or the
        // userstore going away) isn't damage: nothing is set aside, nothing written over.
        let db = home.join(super::METADATA_FILENAME);
        let kept = home.join("kept.json");
        fs::rename(&db, &kept).unwrap();
        fs::create_dir(&db).unwrap();
        fs::write(db.join("inside"), "x").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db_keep && library.db_set_aside && library.db.is_empty());
        // The books are listed for the session all the same.
        library.import(&import_settings());
        assert_eq!(library.db.len(), 1);
        library.flush();
        assert!(db.is_dir() && db.join("inside").exists());
        assert!(bad_dbs(&home).is_empty());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_damaged_database_that_cant_be_set_aside_isnt_written_over() {
        let home = fresh_home("db-aside-fails");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let db = home.join(super::METADATA_FILENAME);
        fs::write(&db, "{ \"cut").unwrap();
        // The names it could be set aside under are taken, by folders that aren't empty.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        for secs in now..now + 30 {
            let taken = home.join(format!(".metadata.json.bad-{}", secs));
            fs::create_dir(&taken).unwrap();
            fs::write(taken.join("inside"), "x").unwrap();
        }
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db_keep && library.db_set_aside);
        library.import(&import_settings());
        library.flush();
        assert_eq!(fs::read_to_string(&db).unwrap(), "{ \"cut");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn damaged_databases_are_kept_a_few_generations() {
        let home = fresh_home("db-generations");
        let db = home.join(super::METADATA_FILENAME);
        for secs in [100, 200, 300, 400] {
            fs::write(home.join(format!(".metadata.json.bad-{}", secs)), secs.to_string()).unwrap();
        }
        fs::write(&db, "damaged now").unwrap();
        assert!(Library::new(&home, LibraryMode::Database).unwrap().db_set_aside);
        let kept = bad_dbs(&home);
        assert_eq!(kept.len(), 3);
        assert!(kept.iter().any(|p| fs::read_to_string(p).unwrap() == "damaged now"));
        assert!(kept.iter().all(|p| !p.ends_with(".metadata.json.bad-100") && !p.ends_with(".metadata.json.bad-200")));
        fs::remove_dir_all(&home).ok();
    }

    fn marked(page: usize) -> ReaderInfo {
        let mut reader = ReaderInfo { current_page: page, pages_count: 900, ..Default::default() };
        reader.bookmarks.insert(page);
        reader
    }

    fn fresh_home(name: &str) -> std::path::PathBuf {
        let home = std::env::temp_dir().join(format!("titos-library-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        home
    }

    #[test]
    fn a_renamed_book_opened_by_its_path_keeps_its_reading_state() {
        let home = fresh_home("handed-renamed");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.sync_reader_info("a.epub", &marked(42));
        library.flush();

        // Renamed and moved by File Manager (the same file: same size, same time), then
        // opened from there: Titos starts with the database as it was.
        fs::create_dir_all(home.join("sf")).unwrap();
        fs::rename(home.join("a.epub"), home.join("sf").join("b.epub")).unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        let info = library.entry_for_file(&home.join("sf").join("b.epub"), &import_settings()).unwrap();
        assert_eq!(info.file.path, Path::new("sf/b.epub"));
        assert!(info.reader.as_ref().is_some_and(|r| r.current_page == 42 && r.bookmarks.contains(&42)));
        assert_eq!(library.db.len(), 1);
        assert!(library.paths.contains_key(Path::new("sf/b.epub")) && !library.paths.contains_key(Path::new("a.epub")));
        // The reader opened with it saves under the path it was given.
        library.note_open(&info.file.path, info.reader.is_some());
        let mut reader = info.reader.unwrap();
        reader.current_page = 50;
        library.sync_reader_info(&info.file.path, &reader);
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert_eq!(again.db[0].file.path, Path::new("sf/b.epub"));
        assert!(again.db[0].reader.as_ref().is_some_and(|r| r.current_page == 50 && r.bookmarks.contains(&42)));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_blank_reader_never_saves_over_a_reading_state() {
        let home = fresh_home("blank-reader");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        fs::write(home.join("new.epub"), "NNNNNN").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.sync_reader_info("a.epub", &marked(42));
        library.flush();

        // Opened by a path the library doesn't know it under (a bare entry), without its
        // state: what that reader has lands on the book by its fingerprint.
        fs::rename(home.join("a.epub"), home.join("b.epub")).unwrap();
        let handed = home.join("b.epub");
        library.note_open(&handed, false);
        library.sync_reader_info(&handed, &ReaderInfo::default());
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        let state = again.db.values().find_map(|i| i.reader.as_ref()).unwrap();
        assert!(state.current_page == 42 && state.bookmarks.contains(&42));
        // Said once per opening, not at every page saved.
        assert_eq!(library.take_refused().as_deref(), Some(handed.as_path()), "a reading that isn't kept goes unsaid");
        library.sync_reader_info(&handed, &ReaderInfo::default());
        assert!(library.take_refused().is_none());
        library.note_open(&handed, false);
        library.sync_reader_info(&handed, &ReaderInfo::default());
        assert!(library.take_refused().is_some());

        // A new book's first reading state is its reader's, and the ones after it.
        library.note_open("new.epub", false);
        library.sync_reader_info("new.epub", &marked(3));
        library.sync_reader_info("new.epub", &marked(4));
        assert!(library.db.values().any(|i| i.reader.as_ref().is_some_and(|r| r.current_page == 4)));

        // In memory without its state, which is on disk: not saved over either.
        let fp = library.paths[Path::new("new.epub")];
        library.flush();
        library.db[&fp].reader = None;
        library.note_open("new.epub", false);
        library.sync_reader_info("new.epub", &ReaderInfo::default());
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(again.db[&fp].reader.as_ref().is_some_and(|r| r.current_page == 4));
        // The entry has its state back: the next opening is the right one.
        assert!(library.db[&fp].reader.as_ref().is_some_and(|r| r.current_page == 4));
        assert!(library.take_refused().is_some());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_book_opened_by_its_path_is_the_librarys() {
        let home = fresh_home("handed-new");
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        // Back from a trash: its reading state was set aside when it left.
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        library.import(&import_settings());
        library.sync_reader_info("a.epub", &marked(42));
        library.flush();
        fs::create_dir_all(home.join(".trash")).unwrap();
        fs::rename(home.join("a.epub"), home.join(".trash").join("a.epub")).unwrap();
        library.import(&import_settings());
        library.flush();
        assert!(library.db.is_empty());
        // In the trash: not a book of the library.
        assert!(library.entry_for_file(&home.join(".trash").join("a.epub"), &import_settings()).is_none());
        fs::rename(home.join(".trash").join("a.epub"), home.join("back.epub")).unwrap();
        let info = library.entry_for_file(&home.join("back.epub"), &import_settings()).unwrap();
        assert_eq!(info.file.path, Path::new("back.epub"));
        assert!(info.reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        // New to the library: an entry of its own, by its path in the library.
        fs::write(home.join("new.epub"), "NNNNNN").unwrap();
        let info = library.entry_for_file(&home.join("new.epub"), &import_settings()).unwrap();
        assert!(info.file.path == Path::new("new.epub") && info.reader.is_none());
        assert_eq!(library.db.len(), 2);
        // Not the library's: outside its folder, or a kind it doesn't import.
        fs::write(home.join("notes.txt"), "not a book at all").unwrap();
        assert!(library.entry_for_file(&home.join("notes.txt"), &import_settings()).is_none());
        assert!(library.entry_for_file(Path::new("/nonexistent/x.epub"), &import_settings()).is_none());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_database_set_aside_is_rebuilt_even_over_several_starts() {
        use super::ImportOutcome;
        let home = fresh_home("db-rebuild-durable");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.sync_reader_info("a.epub", &marked(42));
        library.flush();
        let db = home.join(super::METADATA_FILENAME);
        fs::write(&db, "{ \"cut").unwrap();

        // Set aside; Titos sleeps or quits for an app while the import runs: the empty
        // database isn't saved in the place of the one that was damaged.
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db_set_aside);
        let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
        library.flush();
        drop(found);
        assert!(!db.exists(), "an empty database was saved before its books were listed again");
        // The next start still knows the books are to be listed again.
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db_set_aside && library.db.is_empty());
        let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
        assert_eq!(library.finish_import(found), ImportOutcome::Merged);
        assert!(!library.db_set_aside);
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(!again.db_set_aside && again.db.len() == 1);
        assert!(again.db[0].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        assert!(!home.join(super::REBUILD_MARKER).exists());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_import_cut_short_goes_on_at_the_next_start() {
        use super::ImportOutcome;
        let home = fresh_home("import-progress");
        for (name, text) in [("a.epub", "A"), ("b.epub", "BB"), ("c.epub", "CCC")] {
            fs::write(home.join(name), text).unwrap();
        }
        let library = Library::new(&home, LibraryMode::Database).unwrap();
        let mut announced = Vec::new();
        let found = library.import_job().unwrap().checkpoint_every(1).run(&import_settings(), &mut |n| announced.push(n));
        assert_eq!(announced, [3]);
        // Titos quits for an app before the result is taken.
        drop(found);
        drop(library);
        assert!(home.join(super::PROGRESS_FILENAME).exists());
        assert!(!home.join(super::METADATA_FILENAME).exists());

        // One of the books is gone meanwhile. The others aren't read again.
        fs::remove_file(home.join("c.epub")).unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        let mut announced = Vec::new();
        let found = library.import_job().unwrap().run(&import_settings(), &mut |n| announced.push(n));
        assert!(announced.is_empty(), "the books found before were read again");
        assert_eq!(library.finish_import(found), ImportOutcome::Merged);
        assert_eq!(library.db.len(), 2);
        library.flush();
        assert!(!home.join(super::PROGRESS_FILENAME).exists());
        assert_eq!(Library::new(&home, LibraryMode::Database).unwrap().db.len(), 2);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_background_import_changes_no_file_before_it_is_taken() {
        use super::ImportOutcome;
        let home = fresh_home("import-no-writes");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        fs::write(home.join("gone.epub"), "GG").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.sync_reader_info("a.epub", &marked(42));
        library.sync_reader_info("gone.epub", &marked(7));
        library.flush();
        let (old, gone) = (library.paths[Path::new("a.epub")], library.paths[Path::new("gone.epub")]);
        let states = home.join(super::READING_STATES_DIRNAME);
        let previews = home.join(super::THUMBNAIL_PREVIEWS_DIRNAME);
        fs::write(previews.join(format!("{}-cover.png", old)), "cover").unwrap();

        // Another edition under the same name (a new fingerprint), a book removed; the
        // folders are walked, and Titos quits for an app before the result is taken.
        fs::write(home.join("a.epub"), "AAAAAAAAAAAA").unwrap();
        fs::remove_file(home.join("gone.epub")).unwrap();
        let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
        assert!(states.join(format!("{}.json", old)).exists(), "the reading state was renamed by the walk");
        assert!(states.join(format!("{}.json", gone)).exists(), "the reading state was set aside by the walk");
        assert!(previews.join(format!("{}-cover.png", old)).exists());
        drop(found);
        // The next start: the database and the files still match, the book has its state.
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db[&old].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));

        // Taken: the files follow the database.
        let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
        assert_eq!(library.finish_import(found), ImportOutcome::Merged);
        let new = library.paths[Path::new("a.epub")];
        assert_ne!(new, old);
        assert!(!states.join(format!("{}.json", old)).exists() && states.join(format!("{}.json", new)).exists());
        assert!(!previews.join(format!("{}-cover.png", old)).exists());
        assert!(states.join("orphans").join(format!("{}.json", gone)).exists());
        assert!(library.db[&new].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(again.db.len() == 1 && again.db[&new].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_reading_state_left_under_the_new_fingerprint_is_found() {
        use super::ImportOutcome;
        for background in [false, true] {
            let home = fresh_home("import-heal");
            fs::write(home.join("a.epub"), "AAAA").unwrap();
            let mut library = Library::new(&home, LibraryMode::Database).unwrap();
            library.import(&import_settings());
            library.sync_reader_info("a.epub", &marked(42));
            library.flush();
            let old = library.paths[Path::new("a.epub")];
            // What an import cut short between its files and its database left: the state
            // under the fingerprint the file has now, the database with the one before.
            fs::write(home.join("a.epub"), "AAAAAAAAAAAA").unwrap();
            let new = {
                use crate::helpers::Fingerprint;
                home.join("a.epub").metadata().unwrap().fingerprint(library.fat32_epoch).unwrap()
            };
            let states = home.join(super::READING_STATES_DIRNAME);
            fs::rename(states.join(format!("{}.json", old)), states.join(format!("{}.json", new))).unwrap();
            let mut library = Library::new(&home, LibraryMode::Database).unwrap();
            assert!(library.db[&old].reader.is_none());
            if background {
                let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
                assert_eq!(library.finish_import(found), ImportOutcome::Merged);
            } else {
                library.import(&import_settings());
            }
            assert!(library.db[&new].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)), "background: {}", background);
            fs::remove_dir_all(&home).ok();
        }
    }

    #[test]
    fn a_reading_state_under_the_new_fingerprint_is_never_replaced_by_a_blank_one() {
        use super::ImportOutcome;
        // The reader is opened as the library tells it (`guarded`), or by any other way.
        for (background, guarded) in [(false, false), (true, false), (false, true), (true, true)] {
            let home = fresh_home("import-crash");
            fs::write(home.join("a.epub"), "AAAA").unwrap();
            let mut library = Library::new(&home, LibraryMode::Database).unwrap();
            library.import(&import_settings());
            library.sync_reader_info("a.epub", &marked(42));
            library.flush();
            let old = library.paths[Path::new("a.epub")];
            // An import cut short after its files, before its database.
            fs::write(home.join("a.epub"), "AAAAAAAAAAAA").unwrap();
            let new = {
                use crate::helpers::Fingerprint;
                home.join("a.epub").metadata().unwrap().fingerprint(library.fat32_epoch).unwrap()
            };
            let states = home.join(super::READING_STATES_DIRNAME);
            fs::rename(states.join(format!("{}.json", old)), states.join(format!("{}.json", new))).unwrap();
            // The next start: the book is opened and saved before the import is back.
            let mut library = Library::new(&home, LibraryMode::Database).unwrap();
            let job = library.import_job().unwrap();
            if guarded {
                library.note_open("a.epub", false);
            }
            library.store_reader_info("a.epub", &ReaderInfo::default());
            library.flush();
            assert_eq!(library.take_refused().is_some(), guarded);
            if background {
                let found = job.run(&import_settings(), &mut |_| ());
                assert_eq!(library.finish_import(found), ImportOutcome::Merged);
            } else {
                library.import(&import_settings());
            }
            library.flush();
            let case = format!("background: {}, guarded: {}", background, guarded);
            assert!(library.db[&new].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)), "{}", case);
            let again = Library::new(&home, LibraryMode::Database).unwrap();
            assert!(again.db[&new].reader.as_ref().is_some_and(|r| r.current_page == 42 && r.bookmarks.contains(&42)), "{}", case);
            fs::remove_dir_all(&home).ok();
        }
    }

    #[test]
    fn an_orphan_never_takes_the_place_of_a_state_that_says_more() {
        use super::{load_json, save_json};
        use crate::helpers::Fingerprint;
        // The marks of the state set aside, and of the one the book has: which is the book's.
        for (aside, own, kept) in [(3, 1, 3), (1, 3, 3), (0, 0, 0)] {
            for background in [false, true] {
                let home = fresh_home(&format!("orphan-pair-{}-{}-{}", aside, own, background));
                let state = |page: usize, marks: usize| {
                    let mut reader = marked(page);
                    reader.bookmarks = (0..marks).collect();
                    reader
                };
                let mut library = Library::new(&home, LibraryMode::Database).unwrap();
                let book = home.join("a.epub");
                fs::write(&book, "AAAA").unwrap();
                let fp = book.metadata().unwrap().fingerprint(library.fat32_epoch).unwrap();
                let path = library.reading_state_path(fp);
                let orphans = path.with_file_name(super::ORPHANS_DIRNAME);
                fs::create_dir_all(&orphans).unwrap();
                save_json(&state(100, aside), orphans.join(path.file_name().unwrap())).unwrap();
                save_json(&state(200, own), &path).unwrap();
                if background {
                    let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
                    library.finish_import(found);
                } else {
                    library.import(&import_settings());
                }
                let case = format!("{} aside, {} own, background: {}", aside, own, background);
                let page = if aside > own { 100 } else { 200 };
                let is_kept = |r: &ReaderInfo| r.bookmarks.len() == kept && r.current_page == page;
                // In memory as on disk, and the other one isn't lost.
                assert!(library.db[&fp].reader.as_ref().is_some_and(is_kept), "{}", case);
                assert!(is_kept(&load_json::<ReaderInfo, _>(&path).unwrap()), "{}", case);
                let left: Vec<usize> = fs::read_dir(&orphans).unwrap().flatten()
                    .map(|e| load_json::<ReaderInfo, _>(e.path()).unwrap().current_page).collect();
                assert_eq!(left, [300 - page], "{}", case);
                fs::remove_dir_all(&home).ok();
            }
        }
    }

    #[test]
    fn an_import_from_before_a_library_was_loaded_again_is_stale() {
        let home = fresh_home("loaded-again");
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let library = Library::new(&home, LibraryMode::Database).unwrap();
        let found = library.import_job().unwrap().run(&import_settings(), &mut |_| ());
        let mut again = Library::new(&home, LibraryMode::Database).unwrap();
        assert_eq!(again.finish_import(found), super::ImportOutcome::Stale);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn of_two_reading_states_the_one_that_says_more_stays() {
        let home = fresh_home("rename-state");
        let (from, to) = (home.join("1.json"), home.join("2.json"));
        let orphan = |name: &str| home.join(super::ORPHANS_DIRNAME).join(name);
        use super::{load_json, save_json};
        let page = |path: &Path| load_json::<ReaderInfo, _>(path).map(|r| r.current_page).ok();
        let mut rich = marked(7);
        rich.bookmarks.insert(8);
        // Nothing there: moved.
        save_json(&marked(1), &from).unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(1) && !from.exists());
        // A blank one never replaces one with content, and goes.
        save_json(&ReaderInfo::default(), &from).unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(1) && !from.exists());
        // One with content replaces a blank one.
        save_json(&ReaderInfo::default(), &to).unwrap();
        save_json(&marked(2), &from).unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(2));
        // Both have content: the one with more marks stays, the other is set aside.
        save_json(&rich, &from).unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(7));
        assert_eq!(page(&orphan("2.json")), Some(2));
        save_json(&marked(3), &from).unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(7));
        assert_eq!(page(&orphan("1.json")), Some(3));
        // One that can't be read is kept aside too.
        fs::write(&from, "{ cut sho").unwrap();
        assert!(super::rename_state(&from, &to) && page(&to) == Some(7));
        assert!(orphan("1-1.json").exists() && !from.exists());
        assert_eq!(page(&orphan("1.json")), Some(3));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_damaged_database_is_set_aside_and_rebuilt() {
        let home = std::env::temp_dir().join(format!("titos-library-damaged-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        let mut reader = ReaderInfo::default();
        reader.bookmarks.insert(42);
        library.sync_reader_info("a.epub", &reader);
        library.flush();
        assert!(!library.db_set_aside);
        // Cut short, as by a power loss while it was written.
        let db = home.join(super::METADATA_FILENAME);
        let text = fs::read_to_string(&db).unwrap();
        fs::write(&db, &text[..text.len() / 2]).unwrap();

        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(library.db_set_aside && library.db.is_empty());
        assert!(!db.exists());
        assert_eq!(bad_dbs(&home).len(), 1);
        assert_eq!(fs::read_to_string(&bad_dbs(&home)[0]).unwrap(), &text[..text.len() / 2]);
        // The import finds the book again, with what was read and marked in it.
        library.import(&import_settings());
        let (books, _) = library.list("", None, false);
        assert_eq!(books.len(), 1);
        assert!(books[0].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        library.flush();
        let library = Library::new(&home, LibraryMode::Database).unwrap();
        assert!(!library.db_set_aside && library.db.len() == 1);
        // An empty file is a damaged one too.
        fs::write(&db, "").unwrap();
        assert!(Library::new(&home, LibraryMode::Database).unwrap().db_set_aside);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_background_import_keeps_what_changed_meanwhile() {
        use super::ImportOutcome;
        let home = std::env::temp_dir().join(format!("titos-library-background-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        fs::write(home.join("gone.epub"), "GG").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.flush();

        // Nothing new: nothing to merge, nothing announced.
        let mut announced = Vec::new();
        let found = library.import_job().unwrap().run(&import_settings(), &mut |n| announced.push(n));
        assert_eq!(library.finish_import(found), ImportOutcome::Unchanged);
        assert!(announced.is_empty() && !library.has_db_changed);

        // Two books copied over, one removed; while the folders are walked, a book is read
        // and hearted here.
        fs::write(home.join("b.epub"), "BBBBBB").unwrap();
        fs::write(home.join("c.epub"), "CCCCCCCC").unwrap();
        fs::write(home.join("notes.txt"), "not a book").unwrap();
        fs::remove_file(home.join("gone.epub")).unwrap();
        let job = library.import_job().unwrap();
        let mut reader = ReaderInfo::default();
        reader.bookmarks.insert(42);
        library.sync_reader_info("a.epub", &reader);
        library.set_favorite("a.epub", true);
        let found = job.run(&import_settings(), &mut |n| announced.push(n));
        assert_eq!(announced, [2]);
        assert_eq!(library.finish_import(found), ImportOutcome::Merged);
        let (mut books, _) = library.list("", None, false);
        books.sort_by(|a, b| a.file.path.cmp(&b.file.path));
        assert_eq!(books.iter().map(|i| i.file.path.to_str().unwrap()).collect::<Vec<_>>(), ["a.epub", "b.epub", "c.epub"]);
        assert!(books[0].favorite && books[0].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42)));
        assert!(library.has_db_changed);
        // Saved, and read back the same.
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert_eq!(again.db.len(), 3);
        assert!(again.db.values().any(|i| i.favorite && i.reader.as_ref().is_some_and(|r| r.bookmarks.contains(&42))));

        // A book renamed here while the folders are walked: the walk's list is outdated.
        let job = library.import_job().unwrap();
        library.rename("b.epub", "d.epub").unwrap();
        let found = job.run(&import_settings(), &mut |_| ());
        assert_eq!(library.finish_import(found), ImportOutcome::Stale);
        assert!(library.paths.contains_key(Path::new("d.epub")));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_changed_file_keeps_its_unsaved_reading_state() {
        use super::ImportOutcome;
        let home = std::env::temp_dir().join(format!("titos-library-refp-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("a.epub"), "AAAA").unwrap();
        let mut library = Library::new(&home, LibraryMode::Database).unwrap();
        library.import(&import_settings());
        library.flush();
        // Replaced by another edition (another size): a new fingerprint for the same path.
        fs::write(home.join("a.epub"), "AAAAAAAAAAAA").unwrap();
        let job = library.import_job().unwrap();
        let mut reader = ReaderInfo::default();
        reader.bookmarks.insert(7);
        library.sync_reader_info("a.epub", &reader);
        let found = job.run(&import_settings(), &mut |_| ());
        assert_eq!(library.finish_import(found), ImportOutcome::Merged);
        library.flush();
        let again = Library::new(&home, LibraryMode::Database).unwrap();
        assert_eq!(again.db.len(), 1);
        assert_eq!(again.db[0].file.size, 12);
        assert!(again.db[0].reader.as_ref().is_some_and(|r| r.bookmarks.contains(&7)));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_book_that_is_gone_stops_nothing() {
        let home = std::env::temp_dir().join(format!("titos-library-gone-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        let mut library = Library::new(&home, LibraryMode::Filesystem).unwrap();
        // Neither in the library nor on disk: no panic.
        assert!(library.thumbnail_preview("gone.epub").ends_with("missing.png"));
        library.set_status("gone.epub", crate::metadata::SimpleStatus::Finished);
        library.add_document(Info { file: crate::metadata::FileInfo { path: "gone.epub".into(), ..Default::default() },
                                    ..Default::default() });
        // Its folders gone as well.
        fs::remove_dir_all(home.join(super::READING_STATES_DIRNAME)).unwrap();
        fs::remove_dir_all(home.join(super::THUMBNAIL_PREVIEWS_DIRNAME)).unwrap();
        library.clean_up();
        library.reload();
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_book_that_cant_be_opened_is_named() {
        let home = std::env::temp_dir().join(format!("titos-library-cant-open-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("broken.epub"), "not a zip").unwrap();
        let mut info = Info::default();
        info.file.path = "broken.epub".into();
        assert_eq!(cant_open_message(&home, &info), "Can't open broken: the file is damaged.");
        info.title = "Dế Mèn".to_string();
        assert_eq!(cant_open_message(&home, &info), "Can't open Dế Mèn: the file is damaged.");
        info.file.path = "gone.epub".into();
        assert_eq!(cant_open_message(&home, &info), "Can't open Dế Mèn: the file is missing.");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn the_progress_stub_keeps_where_the_book_was() {
        let mut reader = ReaderInfo::default();
        reader.current_page = 120;
        reader.pages_count = 480;
        reader.bookmarks.insert(7);
        let stub = progress_stub(&reader);
        assert_eq!((stub.current_page, stub.pages_count, stub.finished), (120, 480, false));
        assert!(stub.bookmarks.is_empty());
    }

    #[test]
    fn owners() {
        let fp = "0123456789ABCDEF".parse().ok();
        for name in ["0123456789ABCDEF.json", "0123456789ABCDEF.png", "0123456789ABCDEF-cover.png",
                     "0123456789ABCDEF-cover.png.part", "0123456789ABCDEF-cover.none",
                     "0123456789ABCDEF-chapter.json"] {
            assert_eq!(owner_fp(Path::new("/x/.thumbnail-previews").join(name).as_path()), fp, "{}", name);
        }
        assert_eq!(owner_fp(Path::new("notes.txt")), None);
        assert_eq!(owner_fp(Path::new(".hidden")), None);
    }
}
