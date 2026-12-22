//! Notes are plain Markdown files in one directory (`/var/local/notes/data` on the Kindle:
//! a few kilobytes each, and unlike `/mnt/us` it stays mounted in USB drive mode). Deleted notes go to `.trash/`,
//! and `.pinned` lists the pinned file names.
//! Labels are the `#words` of a note.
//!
//! A note that can't be saved there as Notes goes away (the partition is small and fills up)
//! is written elsewhere, for the next start to offer it: [`Rescue`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use ui::anyhow::{Error, Context as ResultExt};
use ui::chrono::Local;
pub use ui::text::fold;
use ui::titos_file::write_atomic;

pub const TRASH_DIRNAME: &str = ".trash";
const PINNED_FILENAME: &str = ".pinned";
const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
const MAX_SLUG_LEN: usize = 48;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Folder {
    Notes,
    Trash,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub path: PathBuf,
    pub title: String,
    // Everything after the title line.
    pub body: String,
    pub labels: Vec<String>,
    pub tasks: usize,
    // The ticked ones.
    pub done: usize,
    pub pinned: bool,
    pub modified: SystemTime,
    // Folded (lowercase, no diacritics) title and body, for searching.
    folded: String,
}

impl Note {
    pub fn matches(&self, folded_query: &str) -> bool {
        folded_query.split_whitespace().all(|word| self.folded.contains(word))
    }

    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.eq_ignore_ascii_case(label))
    }
}

/// The first non-empty line, without the Markdown heading marks.
pub fn title_of(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// The text after the title line.
pub fn body_of(text: &str) -> &str {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        offset += line.len();
        if !line.trim().is_empty() {
            return &text[offset..];
        }
    }
    ""
}

/// `#word` (letters, digits, `_`, `-`), not a heading mark.
pub fn is_label(token: &str) -> bool {
    token.strip_prefix('#').is_some_and(|rest| {
        !rest.is_empty() && rest.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            && rest.chars().any(|c| c != '-' && c != '_')
    })
}

pub fn labels_of(text: &str) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        for token in line.split_whitespace() {
            let token = token.trim_end_matches([',', '.', ';', ':', '!', '?', ')']);
            if is_label(token) && !labels.iter().any(|l| l.eq_ignore_ascii_case(&token[1..])) {
                labels.push(token[1..].to_string());
            }
        }
    }
    labels
}

/// The text without its labels (they're shown apart).
pub fn strip_labels(line: &str) -> String {
    line.split(' ')
        .filter(|t| !is_label(t.trim_end_matches([',', '.', ';', ':', '!', '?', ')'])))
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end()
        .to_string()
}

/// The task items (`- [ ]`, `- [x]`), and how many are ticked: those the viewer shows as tasks
/// (not an example in a code block).
fn tasks_of(text: &str) -> (usize, usize) {
    crate::markdown::parse(text).iter().fold((0, 0), |(all, done), b| match b.kind {
        crate::markdown::BlockKind::Task { done: true, .. } => (all + 1, done + 1),
        crate::markdown::BlockKind::Task { .. } => (all + 1, done),
        _ => (all, done),
    })
}

/// A file name from the title: "Việc cần làm!" → "viec-can-lam".
pub fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in fold(title).chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() {
        Local::now().format("note-%Y%m%d-%H%M%S").to_string()
    } else {
        slug
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A Markdown or text file, not a hidden one.
fn is_note_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_lowercase);
    !file_name(path).starts_with('.') && ext.is_some_and(|e| EXTENSIONS.contains(&e.as_str())) && path.is_file()
}

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn new<P: AsRef<Path>>(dir: P) -> Result<Store, Error> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
        Ok(Store { dir })
    }

    pub fn folder_dir(&self, folder: Folder) -> PathBuf {
        match folder {
            Folder::Notes => self.dir.clone(),
            Folder::Trash => self.dir.join(TRASH_DIRNAME),
        }
    }

    fn pinned(&self) -> BTreeSet<String> {
        fs::read_to_string(self.dir.join(PINNED_FILENAME))
            .map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
            .unwrap_or_default()
    }

    fn write_pinned(&self, pinned: &BTreeSet<String>) -> Result<(), Error> {
        let mut text = String::new();
        for name in pinned {
            text.push_str(name);
            text.push('\n');
        }
        write_atomic(&self.dir.join(PINNED_FILENAME), text.as_bytes()).context("can't write the pinned notes")
    }

    pub fn set_pinned(&self, path: &Path, pinned: bool) -> Result<(), Error> {
        let mut set = self.pinned();
        let name = file_name(path);
        let changed = if pinned { set.insert(name) } else { set.remove(&name) };
        // Nothing to write: a note that isn't pinned goes to the trash on a full disk too.
        if changed { self.write_pinned(&set) } else { Ok(()) }
    }

    /// The files of the trash, not read: to count them, or delete them all.
    fn trash_files(&self) -> Vec<PathBuf> {
        fs::read_dir(self.folder_dir(Folder::Trash)).into_iter().flatten().flatten()
            .map(|e| e.path()).filter(|p| is_note_file(p)).collect()
    }

    /// How many notes are in the trash.
    pub fn trash_count(&self) -> usize {
        self.trash_files().len()
    }

    /// Deletes every note of the trash for good.
    pub fn empty_trash(&self) -> Result<(), Error> {
        self.trash_files().iter().try_for_each(|path| self.delete_forever(path))
    }

    /// The notes of `folder`, most recently modified first.
    pub fn list(&self, folder: Folder) -> Vec<Note> {
        let mut notes = Vec::new();
        let dir = self.folder_dir(folder);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                if folder == Folder::Notes {
                    eprintln!("Can't read {}: {:#}.", dir.display(), e);
                }
                return notes;
            },
        };
        let pinned = if folder == Folder::Notes { self.pinned() } else { BTreeSet::new() };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_note_file(&path) {
                continue;
            }
            let text = match fs::read(&path) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(_) => continue,
            };
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let title = title_of(&text).unwrap_or(stem);
            let folded = fold(&format!("{}\n{}", title, text));
            let (tasks, done) = tasks_of(&text);
            notes.push(Note {
                body: body_of(&text).to_string(),
                labels: labels_of(&text),
                tasks, done,
                pinned: pinned.contains(&name),
                path, title, modified, folded,
            });
        }
        notes.sort_by(|a, b| b.modified.cmp(&a.modified));
        notes
    }

    /// The text of `path` to show: bytes that aren't UTF-8 are replaced.
    pub fn load(&self, path: &Path) -> Result<String, Error> {
        let bytes = fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The text of `path` to edit: a file that isn't UTF-8 is refused, saving it would lose the
    /// bytes `load` replaces.
    pub fn load_for_edit(&self, path: &Path) -> Result<String, Error> {
        let bytes = fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
        String::from_utf8(bytes).map_err(|_| Error::msg(format!("{} isn't UTF-8 text, it can only be read here", file_name(path))))
    }

    /// Writes `text`. A new note (`path` is `None`) is named after its title.
    /// Returns the note's path.
    pub fn save(&self, path: Option<&Path>, text: &str) -> Result<PathBuf, Error> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => free_path(&self.dir, &slug(&title_of(text).unwrap_or_default()), "md"),
        };
        // In one piece: a crash never leaves half a note, nor a full disk a temporary file.
        write_atomic(&path, text.as_bytes()).with_context(|| format!("can't write {}", path.display()))?;
        Ok(path)
    }

    /// Moves a note to `folder` (the trash, or back to the notes). Returns its new path.
    pub fn move_to(&self, path: &Path, folder: Folder) -> Result<PathBuf, Error> {
        let dir = self.folder_dir(folder);
        fs::create_dir_all(&dir)?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "md".to_string());
        let target = free_path(&dir, &stem, &ext);
        if path.parent() == Some(self.dir.as_path()) {
            self.set_pinned(path, false)?;
        }
        fs::rename(path, &target).with_context(|| format!("can't move {}", path.display()))?;
        Ok(target)
    }

    /// For notes already in the trash.
    pub fn delete_forever(&self, path: &Path) -> Result<(), Error> {
        fs::remove_file(path).with_context(|| format!("can't delete {}", path.display()))
    }
}

fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{}.{}", stem, ext));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{}-{}.{}", stem, n, ext));
        n += 1;
    }
    path
}

/// The text of a note that couldn't be saved: a Markdown file (readable from a PC), with the
/// path of the note it's from in `.<name>.origin` beside it (none: a note never saved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rescue {
    pub path: PathBuf,
    pub origin: Option<PathBuf>,
}

impl Rescue {
    fn origin_file(path: &Path) -> PathBuf {
        path.with_file_name(format!(".{}.origin", file_name(path)))
    }

    /// Writes `text`, of the note at `origin`, in the first of `dirs` that takes it. Always a
    /// new file: an earlier rescue is only removed once this one is there.
    pub fn write(dirs: &[PathBuf], origin: Option<&Path>, text: &str) -> Result<Rescue, Error> {
        let stem = match origin {
            Some(o) => o.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            None => slug(&title_of(text).unwrap_or_default()),
        };
        let mut last = Error::msg("nowhere to write it");
        for dir in dirs {
            let written = (|| {
                // Not its parents: `/mnt/us` missing is not a folder to make.
                if !dir.is_dir() {
                    fs::create_dir(dir)?;
                }
                let path = free_path(dir, &stem, "md");
                let side = Rescue::origin_file(&path);
                if let Some(o) = origin {
                    use std::os::unix::ffi::OsStrExt;
                    write_atomic(&side, o.as_os_str().as_bytes())?;
                } else {
                    fs::remove_file(&side).ok();
                }
                write_atomic(&path, text.as_bytes()).inspect_err(|_| { fs::remove_file(&side).ok(); })?;
                Ok::<_, std::io::Error>(path)
            })();
            match written {
                Ok(path) => return Ok(Rescue { path, origin: origin.map(Path::to_path_buf) }),
                Err(e) => last = Error::new(e).context(format!("can't write in {}", dir.display())),
            }
        }
        Err(last)
    }

    /// The rescued notes in `dirs`, the oldest last.
    pub fn list(dirs: &[PathBuf]) -> Vec<Rescue> {
        use std::os::unix::ffi::OsStringExt;
        let mut found: Vec<(SystemTime, Rescue)> = Vec::new();
        for entry in dirs.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten() {
            let path = entry.path();
            let name = file_name(&path);
            if name.starts_with('.') || !name.ends_with(".md") || !path.is_file() {
                continue;
            }
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let origin = fs::read(Rescue::origin_file(&path)).ok().filter(|b| !b.is_empty())
                .map(|b| PathBuf::from(std::ffi::OsString::from_vec(b)));
            found.push((modified, Rescue { path, origin }));
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.path.cmp(&a.1.path)));
        found.into_iter().map(|f| f.1).collect()
    }

    /// Where the rescued text goes back: its note, unless that was changed since (then a new
    /// note, not over the changes) or is gone.
    pub fn target(&self) -> Option<PathBuf> {
        let origin = self.origin.as_ref()?;
        let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        (time(origin)? <= time(&self.path)?).then(|| origin.clone())
    }

    /// The text is saved: the copy goes.
    pub fn remove(&self) {
        fs::remove_file(&self.path).map_err(|e| eprintln!("Can't remove {}: {}.", self.path.display(), e)).ok();
        fs::remove_file(Rescue::origin_file(&self.path)).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_isnt_utf8_is_not_edited() {
        let dir = std::env::temp_dir().join(format!("titos-notes-latin1-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.txt");
        fs::write(&path, b"caf\xe9").unwrap();
        let store = Store::new(&dir).unwrap();
        assert!(store.load(&path).is_ok());
        assert!(store.load_for_edit(&path).is_err());
        fs::write(&path, "cà phê").unwrap();
        assert_eq!(store.load_for_edit(&path).unwrap(), "cà phê");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folding_and_slugs() {
        assert_eq!(fold("Việt Nam ĐẸP"), "viet nam dep");
        assert_eq!(slug("# Việc cần làm!"), "viec-can-lam");
        assert_eq!(slug("  Đi chợ: rau, thịt  "), "di-cho-rau-thit");
        assert!(slug("!!!").starts_with("note-"));
        assert_eq!(title_of("\n\n## Họp nhóm\nnội dung"), Some("Họp nhóm".to_string()));
        assert_eq!(title_of("  \n "), None);
        assert_eq!(body_of("\n# Tiêu đề\nmột\nhai"), "một\nhai");
    }

    #[test]
    fn labels() {
        let text = "# Ý tưởng\nViết công cụ #titosX, #idea.\n## Mục\n```\n#notalabel\n```\n#IDEA #việc-làm # ##";
        assert_eq!(labels_of(text), vec!["titosX", "idea", "việc-làm"]);
        assert_eq!(strip_labels("Đọc sách #reading #bigjava"), "Đọc sách");
        assert_eq!(tasks_of("- [ ] a\n  - [x] b\n- c"), (2, 1));
    }

    #[test]
    fn folders_and_pins() {
        let dir = std::env::temp_dir().join(format!("notes-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::new(&dir).unwrap();
        let a = store.save(None, "# Đi chợ\n- [ ] rau muống\n- [x] thịt #nhà").unwrap();
        let b = store.save(None, "# Đi chợ\nlần hai").unwrap();
        assert_eq!(a.file_name().unwrap(), "di-cho.md");
        assert_eq!(b.file_name().unwrap(), "di-cho-2.md");
        store.set_pinned(&a, true).unwrap();
        let notes = store.list(Folder::Notes);
        assert_eq!(notes.len(), 2);
        let na = notes.iter().find(|n| n.path == a).unwrap();
        assert!(na.pinned && na.tasks == 2 && na.has_label("nhà"));
        assert_eq!(notes.iter().filter(|n| n.matches(&fold("RAU muong"))).count(), 1);

        let trashed = store.move_to(&a, Folder::Trash).unwrap();
        assert_eq!(store.list(Folder::Notes).len(), 1);
        let back = store.move_to(&trashed, Folder::Notes).unwrap();
        assert!(!store.list(Folder::Notes).iter().any(|n| n.pinned), "trashing unpins");
        let trashed = store.move_to(&back, Folder::Trash).unwrap();
        assert!(dir.join(TRASH_DIRNAME).join("di-cho.md").exists());
        store.delete_forever(&trashed).unwrap();
        assert!(store.list(Folder::Trash).is_empty());
        store.move_to(&b, Folder::Trash).unwrap();
        let c = store.save(None, "# Ba").unwrap();
        fs::write(dir.join(TRASH_DIRNAME).join("photo.png"), b"").unwrap();
        assert_eq!(store.trash_count(), 1);
        store.empty_trash().unwrap();
        assert_eq!(store.trash_count(), 0);
        assert!(c.exists() && dir.join(TRASH_DIRNAME).join("photo.png").exists(), "only the trash's notes");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_save_leaves_the_note_and_nothing_else() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("titos-notes-full-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::new(&dir).unwrap();
        let path = store.save(None, "# One\nbefore").unwrap();
        // The rename fails (a folder is in the way): the temporary file goes.
        fs::create_dir_all(dir.join("taken.md/x")).unwrap();
        assert!(store.save(Some(&dir.join("taken.md")), "text").is_err());
        let names = |dir: &Path| {
            let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        assert_eq!(names(&dir), ["one.md", "taken.md"]);
        ui::testing::obey_permissions();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(store.save(Some(&path), "# One\nafter").is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# One\nbefore");
        assert_eq!(names(&dir), ["one.md", "taken.md"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rescues() {
        let dir = std::env::temp_dir().join(format!("titos-notes-rescue-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // The first place isn't there (no `/mnt/us`): the second one.
        let dirs = [dir.join("missing/rescue"), dir.join("rescue")];
        assert!(Rescue::write(&dirs[..1], None, "x").is_err());
        let note = dir.join("one.md");
        fs::write(&note, "# One").unwrap();
        let a = Rescue::write(&dirs, Some(&note), "# One\nmore").unwrap();
        let b = Rescue::write(&dirs, Some(&note), "# One\neven more").unwrap();
        let new = Rescue::write(&dirs, None, "# Việc mới").unwrap();
        assert_eq!(a.path, dirs[1].join("one.md"));
        assert_ne!(a.path, b.path);
        let found = Rescue::list(&dirs);
        assert_eq!(found.len(), 3);
        assert!(found.contains(&a) && found.contains(&b) && found.contains(&new));
        assert_eq!(a.target(), Some(note.clone()));
        assert_eq!(new.target(), None);
        // Changed since: not written over.
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        fs::File::options().write(true).open(&note).unwrap().set_modified(later).unwrap();
        assert_eq!(a.target(), None);
        for r in [&a, &b, &new] {
            r.remove();
        }
        assert_eq!(fs::read_dir(&dirs[1]).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
