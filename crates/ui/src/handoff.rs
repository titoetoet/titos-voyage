//! The hand-off: what to start next when an app (or Titos) quits. Apps don't stay resident:
//! one quits, `system/titos.sh` starts the next one. The hand-off file tells it which, with
//! which arguments, and Titos which book to open:
//!
//! ```json
//! {"app": "notes", "args": ["--open", "/mnt/us/notes/todo.md"]}
//! {"app": "titos", "open_path": "/mnt/us/documents/book.epub"}
//! ```
//!
//! - `app`: `apps/<app>.sh` in Titos' folder (`[a-z0-9_-]+`, `titos.sh` checks it), or `titos`;
//! - `args`: passed to `apps/<app>.sh`, which passes them to the app's binary (by convention
//!   `--open <path>`, Flashcards `--import <path>`);
//! - `open_path`: for Titos, a book (`.epub`, `.html`…) opened in its Reader at start.
//!
//! `titos.sh` reads it after every quit (Titos' or an app's, so hand-offs chain: File Manager
//! → Notes → Titos) and removes it, except one for Titos: Titos takes it ([`take`]) when it starts.
//! It is written in one piece (a temporary file renamed): `titos.sh` never reads half of one.
//!
//! An app can hand off only when something will read the file: its launcher sets
//! `TITOS_HANDOFF` (the file's path) when Titos is installed ([`available`]). Run on its own
//! (emulator, `cargo run`), it opens what it can itself or says it can't.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use anyhow::{bail, Context as ResultExt, Error};
use serde::{Deserialize, Serialize};

/// Where `titos.sh` looks (a tmpfs: gone at reboot).
pub const HANDOFF_PATH: &str = "/tmp/titos_handoff.json";
/// Set by the launchers (`system/app-launcher.sh`) to the hand-off file's path.
pub const HANDOFF_ENV: &str = "TITOS_HANDOFF";
/// The `app` naming Titos itself.
pub const TITOS: &str = "titos";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub app: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_path: Option<PathBuf>,
}

impl Handoff {
    /// Start `apps/<app>.sh` with `args`.
    pub fn app<S: Into<String>>(app: S, args: Vec<String>) -> Handoff {
        Handoff { app: app.into(), args, open_path: None }
    }

    /// Start `app` with `--open <path>`.
    pub fn open_with<S: Into<String>, P: AsRef<Path>>(app: S, path: P) -> Handoff {
        Handoff::app(app, vec!["--open".to_string(), path.as_ref().to_string_lossy().into_owned()])
    }

    /// Start Titos with `path` open in its Reader.
    pub fn titos_open<P: AsRef<Path>>(path: P) -> Handoff {
        Handoff { app: TITOS.to_string(), args: Vec::new(), open_path: Some(path.as_ref().to_path_buf()) }
    }

    pub fn is_titos(&self) -> bool {
        self.app == TITOS
    }

    /// What `titos.sh` accepts: a name of letters, digits, `_`, `-`; no newline in the strings
    /// (it reads them line by line).
    pub fn validate(&self) -> Result<(), Error> {
        if self.app.is_empty() || !self.app.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') {
            bail!("invalid app name {:?}", self.app);
        }
        let open = self.open_path.as_ref().map(|p| p.to_string_lossy().into_owned());
        if self.args.iter().chain(open.iter()).any(|s| s.chars().any(char::is_control)) {
            bail!("control character in an argument");
        }
        Ok(())
    }

    /// Write it to `path`, in one piece.
    pub fn write_to<P: AsRef<Path>>(&self, path: P) -> Result<(), Error> {
        self.validate()?;
        let path = path.as_ref();
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string(self)?;
        fs::write(&tmp, json + "\n").with_context(|| format!("can't write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("can't rename {} to {}", tmp.display(), path.display()))?;
        Ok(())
    }

    /// Write it where the launcher said ([`HANDOFF_ENV`]); an error when nothing will read it.
    pub fn write(&self) -> Result<(), Error> {
        match path() {
            Some(path) => self.write_to(path),
            None => bail!("not started by Titos' launcher: no hand-off"),
        }
    }

    pub fn read_from<P: AsRef<Path>>(path: P) -> Result<Handoff, Error> {
        let text = fs::read_to_string(path.as_ref())
            .with_context(|| format!("can't read {}", path.as_ref().display()))?;
        let handoff: Handoff = serde_json::from_str(&text)?;
        handoff.validate()?;
        Ok(handoff)
    }
}

/// The hand-off file the launcher gave this app, if any.
pub fn path() -> Option<PathBuf> {
    env::var_os(HANDOFF_ENV).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Whether a hand-off written now will be acted upon.
pub fn available() -> bool {
    path().is_some()
}

/// Titos at start: the hand-off meant for it, removed. `TITOS_HANDOFF` overrides the path
/// (emulator). One for another app stays (`titos.sh` handles it), a broken one goes.
pub fn take() -> Option<Handoff> {
    let path = path().unwrap_or_else(|| PathBuf::from(HANDOFF_PATH));
    take_from(&path)
}

pub fn take_from(path: &Path) -> Option<Handoff> {
    if !path.exists() {
        return None;
    }
    match Handoff::read_from(path) {
        Ok(handoff) if handoff.is_titos() => {
            fs::remove_file(path).ok();
            Some(handoff)
        },
        Ok(_) => None,
        Err(e) => {
            eprintln!("Invalid hand-off {}: {:#}.", path.display(), e);
            fs::remove_file(path).ok();
            None
        },
    }
}

/// The value after `flag` in the arguments: `--open <path>`.
pub fn arg_value(args: &[String], flag: &str) -> Option<PathBuf> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().map(PathBuf::from);
        }
        if let Some(value) = arg.strip_prefix(flag).and_then(|rest| rest.strip_prefix('=')) {
            return Some(PathBuf::from(value));
        }
    }
    None
}

/// `--open <path>` in this process' arguments.
pub fn open_arg() -> Option<PathBuf> {
    arg_value(&env::args().skip(1).collect::<Vec<_>>(), "--open")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("ui-handoff-{}-{}", std::process::id(), name));
        fs::create_dir_all(&dir).unwrap();
        dir.join("handoff.json")
    }

    #[test]
    fn round_trip() {
        let path = tmp("rt");
        let h = Handoff::open_with("notes", "/mnt/us/a b \"c\".md");
        h.write_to(&path).unwrap();
        assert_eq!(Handoff::read_from(&path).unwrap(), h);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("{\"app\":\"notes\",\"args\":[\"--open\","), "{}", text);
        assert!(!text.contains("open_path"));
    }

    #[test]
    fn invalid() {
        assert!(Handoff::app("../x", vec![]).validate().is_err());
        assert!(Handoff::app("Notes", vec![]).validate().is_err());
        assert!(Handoff::app("", vec![]).validate().is_err());
        assert!(Handoff::app("notes", vec!["a\nb".into()]).validate().is_err());
        assert!(Handoff::app("file-manager_2", vec!["é ü".into()]).validate().is_ok());
    }

    #[test]
    fn take_only_for_titos() {
        let path = tmp("take");
        Handoff::open_with("notes", "/x.md").write_to(&path).unwrap();
        assert_eq!(take_from(&path), None);
        assert!(path.exists());
        Handoff::titos_open("/b.epub").write_to(&path).unwrap();
        assert_eq!(take_from(&path).unwrap().open_path, Some(PathBuf::from("/b.epub")));
        assert!(!path.exists());
        fs::write(&path, "{broken").unwrap();
        assert_eq!(take_from(&path), None);
        assert!(!path.exists());
    }

    #[test]
    fn args() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(arg_value(&a(&["--from-titos", "--open", "/x"]), "--open"), Some(PathBuf::from("/x")));
        assert_eq!(arg_value(&a(&["--import=/y.tsv"]), "--import"), Some(PathBuf::from("/y.tsv")));
        assert_eq!(arg_value(&a(&["--open"]), "--open"), None);
        assert_eq!(arg_value(&a(&["--opener", "x"]), "--open"), None);
    }
}
