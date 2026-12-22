//! Where received files go: folders below the root (`/mnt/us` on the Kindle), named by
//! their path relative to it (`documents/books`, `""` for the root itself), and the
//! destination kept between runs.
//!
//! Paths and names come from the browser: nothing may lead outside the root (a `..`, a
//! folder in a file's name, a symbolic link), and names are made valid on FAT32, which
//! `/mnt/us` is (and on Windows, which reads it over USB).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where the destination is kept, in the app's directory.
pub const PREFS_PATH: &str = "wifi-transfer.prefs";

/// The folder chosen the first time, when it exists.
const FIRST_DESTINATION: &str = "documents";

/// Where files are written while they arrive (`N.part`), in the root: hidden, and on the
/// same file system as every folder a file goes to, to be renamed there once complete.
pub const PARTS_DIR: &str = ".wifi-transfer";

pub struct Store {
    root: PathBuf,
}

/// The components of a relative path (`a/b`), or `None` if it would leave the root.
fn components(rel: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for part in rel.split(['/', '\\']) {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ if part.contains('\0') => return None,
            _ => parts.push(part),
        }
    }
    Some(parts)
}

/// `rel` written the canonical way: components joined with `/`, no leading or trailing `/`.
pub fn normalize(rel: &str) -> Option<String> {
    components(rel).map(|parts| parts.join("/"))
}

/// The longest name kept, in UTF-16 units (FAT32's long names go to 255), with room left
/// for the ` (12)` that [`unique_path`] may add.
pub const MAX_NAME: usize = 240;

/// Characters FAT32 (and Windows) don't allow in a name, besides control characters and
/// `/` and `\`, which can't get this far.
const INVALID: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Names Windows keeps for devices, with any extension (`nul.txt`).
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

/// `name` cut to [`MAX_NAME`] UTF-16 units, keeping its extension when it's short.
fn truncate(name: &str) -> String {
    let units = |s: &str| s.encode_utf16().count();
    if units(name) <= MAX_NAME {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && units(&name[i..]) <= 16 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut kept = String::new();
    let mut left = MAX_NAME - units(ext);
    for c in stem.chars() {
        if c.len_utf16() > left {
            break;
        }
        left -= c.len_utf16();
        kept.push(c);
    }
    let kept = kept.trim_end_matches(['.', ' ']);
    format!("{}{}", kept, ext)
}

/// A file or folder name sent by the browser, made safe to create: its last component only
/// (no way out of its folder), control characters left out, characters FAT32 refuses
/// (`<>:"|?*`) turned into `_`, no spaces around it nor dots at its end, `_` before a
/// device name (`CON`, `nul.txt`…), cut to [`MAX_NAME`]. `None` if nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last.chars()
                              .filter(|c| !c.is_control())
                              .map(|c| if INVALID.contains(&c) { '_' } else { c })
                              .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    if cleaned.is_empty() {
        return None;
    }
    let cleaned = if reserved(cleaned) { format!("_{}", cleaned) } else { cleaned.to_string() };
    let cleaned = truncate(&cleaned);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// `name` in `dir`, or `name (1)`, `name (2)`… before the extension when it's taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..).map(|n| dir.join(format!("{} ({}){}", stem, n, ext)))
         .find(|p| fs::symlink_metadata(p).is_err())
         .unwrap()
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The existing folder `rel`, still inside the root once symbolic links are followed.
    pub fn dir(&self, rel: &str) -> Option<PathBuf> {
        let parts = components(rel)?;
        let path = parts.iter().fold(self.root.clone(), |p, c| p.join(c));
        let real = path.canonicalize().ok()?;
        let root = self.root.canonicalize().ok()?;
        (real.starts_with(&root) && real.is_dir()).then_some(path)
    }

    /// The free space where files go, in bytes (`None` if it can't be read).
    pub fn free(&self) -> Option<u64> {
        let st = nix::sys::statvfs::statvfs(&self.root).ok()?;
        // Not u64 on the Kindle (32 bits).
        #[allow(clippy::unnecessary_cast)]
        Some(st.blocks_available() as u64 * st.fragment_size() as u64)
    }

    /// [`PARTS_DIR`], created if needed, emptied of the `.part` files an earlier run left
    /// (the app was killed in the middle of a file).
    pub fn parts_dir(&self) -> io::Result<PathBuf> {
        let dir = self.root.join(PARTS_DIR);
        fs::create_dir_all(&dir)?;
        for entry in fs::read_dir(&dir)?.filter_map(Result::ok) {
            if entry.path().extension().is_some_and(|e| e == "part") {
                fs::remove_file(entry.path()).ok();
            }
        }
        Ok(dir)
    }

    /// The folders in `rel`, hidden ones (`.name`) left out, sorted without regard to case.
    pub fn list_dirs(&self, rel: &str) -> io::Result<Vec<String>> {
        let dir = self.dir(rel).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such folder"))?;
        let mut names: Vec<String> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.') && n != "System Volume Information")
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        Ok(names)
    }

    /// Creates the folder `name` in `rel` and returns its relative path (an existing
    /// folder of that name is fine).
    pub fn mkdir(&self, rel: &str, name: &str) -> io::Result<String> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid folder name");
        let parent = self.dir(rel).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such folder"))?;
        let name = clean_name(name).ok_or_else(invalid)?;
        if name.contains(['/', '\\']) {
            return Err(invalid());
        }
        let path = parent.join(&name);
        if !path.is_dir() {
            fs::create_dir(&path)?;
        }
        let rel = normalize(rel).unwrap_or_default();
        Ok(if rel.is_empty() { name } else { format!("{}/{}", rel, name) })
    }

    /// The destination kept in `prefs`, if that folder still exists, else `documents`
    /// (or the root when there's no such folder).
    pub fn load_destination(&self, prefs: &Path) -> String {
        let kept = fs::read_to_string(prefs).ok()
                      .and_then(|s| normalize(s.trim()))
                      .filter(|rel| self.dir(rel).is_some());
        kept.unwrap_or_else(|| {
            if self.dir(FIRST_DESTINATION).is_some() { FIRST_DESTINATION.to_string() } else { String::new() }
        })
    }

    pub fn save_destination(&self, prefs: &Path, rel: &str) {
        if let Err(e) = fs::write(prefs, format!("{}\n", rel)) {
            eprintln!("Can't write {}: {}.", prefs.display(), e);
        }
    }

    /// How a destination is shown: `/documents/books`, `/` for the root.
    pub fn display(rel: &str) -> String {
        format!("/{}", rel)
    }

    /// The backups that Settings (System → Back up my data) leaves in the root, newest first:
    /// name, size. Only regular files named like one ([`is_backup`]), no link.
    pub fn backups(&self) -> Vec<(String, u64)> {
        let mut found: Vec<(String, u64)> = fs::read_dir(&self.root).map(|d| d.flatten().filter_map(|e| {
            let name = e.file_name().into_string().ok().filter(|n| is_backup(n))?;
            let meta = fs::symlink_metadata(e.path()).ok().filter(|m| m.is_file())?;
            Some((name, meta.len()))
        }).collect()).unwrap_or_default();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found
    }

    /// The backup `name` (one of [`Store::backups`]), `None` for any other name.
    pub fn backup(&self, name: &str) -> Option<PathBuf> {
        if !is_backup(name) {
            return None;
        }
        let path = self.root.join(name);
        fs::symlink_metadata(&path).ok().filter(|m| m.is_file()).map(|_| path)
    }
}

/// `titos-backup-YYYYMMDD.tar.gz`, as Settings names its backups.
pub fn is_backup(name: &str) -> bool {
    name.strip_prefix("titos-backup-").and_then(|r| r.strip_suffix(".tar.gz"))
        .is_some_and(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups() {
        let root = temp_root("backups");
        fs::write(root.join("titos-backup-20261205.tar.gz"), b"old").unwrap();
        fs::write(root.join("titos-backup-20261206.tar.gz"), b"newer").unwrap();
        fs::write(root.join("titos-backup-20261207.tar.gz.part"), b"half").unwrap();
        fs::write(root.join("notes.tar.gz"), b"x").unwrap();
        fs::create_dir(root.join("titos-backup-20261208.tar.gz")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("titos-backup-20261209.tar.gz")).unwrap();
        let store = Store::new(&root);
        assert_eq!(store.backups(), vec![("titos-backup-20261206.tar.gz".to_string(), 5),
                                         ("titos-backup-20261205.tar.gz".to_string(), 3)]);
        assert_eq!(store.backup("titos-backup-20261206.tar.gz"), Some(root.join("titos-backup-20261206.tar.gz")));
        for bad in ["titos-backup-20261207.tar.gz.part", "titos-backup-20261208.tar.gz", "titos-backup-20261209.tar.gz",
                    "../titos-backup-20261206.tar.gz", "documents/titos-backup-20261206.tar.gz", "notes.tar.gz",
                    "titos-backup-20261210.tar.gz"] {
            assert_eq!(store.backup(bad), None, "{}", bad);
        }
        fs::remove_dir_all(&root).ok();
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("wifi-transfer-test-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("documents/books")).unwrap();
        root
    }

    #[test]
    fn names() {
        assert_eq!(clean_name("Big Java.pdf").as_deref(), Some("Big Java.pdf"));
        assert_eq!(clean_name("C:\\Users\\me\\a.epub").as_deref(), Some("a.epub"));
        assert_eq!(clean_name("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(clean_name("a\nb.txt").as_deref(), Some("ab.txt"));
        assert_eq!(clean_name(".."), None);
        assert_eq!(clean_name("..."), None);
        assert_eq!(clean_name("dir/"), None);
        assert_eq!(clean_name("  "), None);
        assert_eq!(clean_name("\u{7f}\u{1}"), None);
        // Characters FAT32 refuses.
        assert_eq!(clean_name("a<b>c:d\"e|f?g*h.pdf").as_deref(), Some("a_b_c_d_e_f_g_h.pdf"));
        assert_eq!(clean_name("?").as_deref(), Some("_"));
        assert_eq!(clean_name("Sách hay 📚.epub").as_deref(), Some("Sách hay 📚.epub"));
        // Trailing dots and spaces, leading spaces; a leading dot stays.
        assert_eq!(clean_name(" notes. . ").as_deref(), Some("notes"));
        assert_eq!(clean_name("a.pdf.").as_deref(), Some("a.pdf"));
        assert_eq!(clean_name(".hidden").as_deref(), Some(".hidden"));
        // Device names.
        assert_eq!(clean_name("CON").as_deref(), Some("_CON"));
        assert_eq!(clean_name("nul.txt").as_deref(), Some("_nul.txt"));
        assert_eq!(clean_name("Com1.tar.gz").as_deref(), Some("_Com1.tar.gz"));
        assert_eq!(clean_name("lpt9").as_deref(), Some("_lpt9"));
        assert_eq!(clean_name("COM0").as_deref(), Some("COM0"));
        assert_eq!(clean_name("CONSOLE.txt").as_deref(), Some("CONSOLE.txt"));
        assert_eq!(clean_name("aux .txt").as_deref(), Some("_aux .txt"));
        // Length, in UTF-16 units, the extension kept.
        let long = format!("{}.epub", "a".repeat(300));
        let cut = clean_name(&long).unwrap();
        assert_eq!(cut.encode_utf16().count(), MAX_NAME);
        assert!(cut.ends_with("aaa.epub"));
        let wide = "📚".repeat(200);
        let cut = clean_name(&wide).unwrap();
        assert_eq!(cut.encode_utf16().count(), MAX_NAME);
        assert_eq!(cut, "📚".repeat(MAX_NAME / 2));
        let dots = format!("{}. .{}", "a".repeat(MAX_NAME - 7), ".x".repeat(20));
        assert!(!clean_name(&dots).unwrap().ends_with(['.', ' ']));
        assert_eq!(clean_name(&"b".repeat(MAX_NAME)).unwrap().len(), MAX_NAME);
        // Never out of its folder.
        assert_eq!(clean_name("..\\..\\x").as_deref(), Some("x"));
        assert_eq!(clean_name("a/..").as_deref(), None);
    }

    #[test]
    fn paths() {
        assert_eq!(normalize("/documents//books/").as_deref(), Some("documents/books"));
        assert_eq!(normalize(""), Some(String::new()));
        assert_eq!(normalize("documents/../.."), None);
        let root = temp_root("paths");
        let store = Store::new(&root);
        assert_eq!(store.dir("documents/books"), Some(root.join("documents/books")));
        assert_eq!(store.dir(""), Some(root.clone()));
        assert_eq!(store.dir("missing"), None);
        assert_eq!(store.dir(".."), None);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", root.join("out")).unwrap();
            assert_eq!(store.dir("out"), None);
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn unique() {
        let root = temp_root("unique");
        let dir = root.join("documents");
        assert_eq!(unique_path(&dir, "a.pdf"), dir.join("a.pdf"));
        fs::write(dir.join("a.pdf"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.pdf"), dir.join("a (1).pdf"));
        fs::write(dir.join("a (1).pdf"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "a.pdf"), dir.join("a (2).pdf"));
        fs::write(dir.join("README"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "README"), dir.join("README (1)"));
        fs::write(dir.join(".hidden"), b"x").unwrap();
        assert_eq!(unique_path(&dir, ".hidden"), dir.join(".hidden (1)"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn folders_and_destination() {
        let root = temp_root("folders");
        let store = Store::new(&root);
        fs::create_dir(root.join(".hidden")).unwrap();
        fs::create_dir(root.join("Audible")).unwrap();
        fs::write(root.join("file.txt"), b"x").unwrap();
        assert_eq!(store.list_dirs("").unwrap(), vec!["Audible", "documents"]);
        assert_eq!(store.mkdir("documents", "Inbox").unwrap(), "documents/Inbox");
        assert_eq!(store.mkdir("", "New").unwrap(), "New");
        assert!(store.mkdir("documents", "..").is_err());
        assert_eq!(store.mkdir("documents", "a:b").unwrap(), "documents/a_b");
        assert_eq!(store.mkdir("documents", "../../x").unwrap(), "documents/x");
        assert!(root.join("documents/x").is_dir());
        assert!(root.join("documents/Inbox").is_dir());

        let prefs = root.join("prefs");
        assert_eq!(store.load_destination(&prefs), "documents");
        store.save_destination(&prefs, "documents/books");
        assert_eq!(store.load_destination(&prefs), "documents/books");
        fs::remove_dir_all(root.join("documents/books")).unwrap();
        assert_eq!(store.load_destination(&prefs), "documents");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn parts() {
        let root = temp_root("parts");
        let store = Store::new(&root);
        let dir = store.parts_dir().unwrap();
        assert_eq!(dir, root.join(PARTS_DIR));
        fs::write(dir.join("3.part"), b"x").unwrap();
        fs::write(dir.join("keep.txt"), b"x").unwrap();
        store.parts_dir().unwrap();
        assert!(!dir.join("3.part").exists());
        assert!(dir.join("keep.txt").exists());
        assert_eq!(store.list_dirs("").unwrap(), vec!["documents"]);
        fs::remove_dir_all(&root).ok();
    }
}
