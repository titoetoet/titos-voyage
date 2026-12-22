//! A book to open at start: `open_path` of the hand-off (`ui::handoff`, File Manager → Titos)
//! or `--open <path>`. Shared by `titos` (app.rs) and `titos-emulator` (`#[path]`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use home::context::Context;
use home::document::file_kind;
use home::metadata::{FileInfo, Info};
use home::view::Event;

/// The book named by the hand-off or `--open`, if any (the hand-off file is removed).
pub fn requested() -> Option<PathBuf> {
    ui::handoff::take().and_then(|h| h.open_path).or_else(ui::handoff::open_arg)
}

/// The library's entry for `path` when it's in the library (its reading state, its title),
/// otherwise a bare entry: the Reader opens absolute paths too.
///
/// The library's own entry whenever the book is one of its books, even under a path the
/// database doesn't have yet (renamed or moved by File Manager, new, back from its trash:
/// `Library::entry_for_file`), so that the reader opens with the book's reading state and
/// saves under it. A bare entry made the reader start blank and save over that state.
pub fn info_for(path: &Path, context: &mut Context) -> Option<Info> {
    let md = fs::metadata(path).ok().filter(|md| md.is_file())?;
    if let Some(info) = context.library.entry_for_file(path, &context.settings.import) {
        return Some(info);
    }
    let home = &context.library.home;
    if let Ok(relat) = path.strip_prefix(home) {
        let dir = path.parent().unwrap_or(home);
        let (files, _) = context.library.list(dir, None, false);
        if let Some(info) = files.into_iter().find(|info| info.file.path == relat) {
            return Some(info);
        }
    }
    Some(Info {
        file: FileInfo {
            path: path.to_path_buf(),
            kind: file_kind(path).unwrap_or_default(),
            size: md.len(),
        },
        .. Default::default()
    })
}

/// The book to open at start, when one was asked for: its entry, or what to say when it
/// can't be found. Read before Home is made: under a book, Home draws nothing
/// (`Home::behind_book`).
pub fn take_requested(context: &mut Context) -> Option<Result<Info, String>> {
    let path = requested()?;
    println!("Opening {} (hand-off).", path.display());
    Some(info_for(&path, context).ok_or_else(|| format!("Can't open {}.", path.display())))
}

/// `Event::Open` for the requested book, or the notification: the first event of the session.
pub fn send_requested(requested: Option<Result<Info, String>>, hub: &Sender<Event>) {
    match requested {
        Some(Ok(info)) => { hub.send(Event::Open(Box::new(info))).ok(); },
        Some(Err(message)) => { hub.send(Event::Notify(message)).ok(); },
        None => (),
    }
}
