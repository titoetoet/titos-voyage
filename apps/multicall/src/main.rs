//! The apps on the ui crate in one Kindle binary (multi-call, like BusyBox). Each app still
//! ships it as /var/local/<app>/<app>; `deploy/app-dist.sh` copies the same file into every
//! app's dist/ and `deploy/kindle-dedupe.sh` hard-links the copies on the Kindle, so the
//! shared Rust code (ui, graphics, platform, document) is stored once on /var/local (232 MB).
//!
//! The app is picked by the file name it is started as (`./notes` → Notes): the launchers,
//! `pidof <app>` and each app's arguments stay as they were. `titos-apps <app> [args]` works
//! too, for testing. Each app's `main` is its own `src/bin/<app>.rs`, included here as is.
//! Titos (unwinding panics) and Titos Rescue (the fallback) stay separate binaries.

use std::ffi::OsString;
use std::path::Path;
use ui::anyhow::{bail, Error};

#[path = "../../calculator/src/bin/calculator.rs"]
mod calculator_main;
#[path = "../../calendar/src/bin/calendar.rs"]
mod calendar_main;
#[path = "../../flashcards/src/bin/flashcards.rs"]
mod flashcards_main;
#[path = "../../audiobooks/src/bin/audiobooks.rs"]
mod audiobooks_main;
#[path = "../../settings/src/bin/settings.rs"]
mod settings_main;
#[path = "../../notes/src/bin/notes.rs"]
mod notes_main;
#[path = "../../sudoku/src/bin/sudoku.rs"]
mod sudoku_main;
#[path = "../../wifi-transfer/src/bin/wifi-transfer.rs"]
mod wifi_transfer_main;
#[path = "../../file-manager/src/bin/file-manager.rs"]
mod file_manager_main;

const APPS: &[(&str, fn() -> Result<(), Error>)] = &[
    ("calculator", calculator_main::main),
    ("calendar", calendar_main::main),
    ("flashcards", flashcards_main::main),
    ("audiobooks", audiobooks_main::main),
    ("settings", settings_main::main),
    ("notes", notes_main::main),
    ("sudoku", sudoku_main::main),
    ("wifi-transfer", wifi_transfer_main::main),
    ("file-manager", file_manager_main::main),
];

fn file_name(arg: Option<&OsString>) -> String {
    arg.and_then(|a| Path::new(a).file_name())
       .map(|n| n.to_string_lossy().into_owned())
       .unwrap_or_default()
}

fn find(name: &str) -> Option<fn() -> Result<(), Error>> {
    APPS.iter().find(|(id, _)| *id == name).map(|(_, main)| *main)
}

fn main() -> Result<(), Error> {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(main) = find(&file_name(args.first())) {
        return main();
    }
    // `titos-apps <app> [args]`: the apps read their arguments from std::env::args, which
    // can't be shifted; only the bare form is supported this way (no app arguments).
    let name = file_name(args.get(1));
    if let (Some(main), 2) = (find(&name), args.len()) {
        return main();
    }
    let ids: Vec<&str> = APPS.iter().map(|(id, _)| *id).collect();
    bail!("start as one of {} (a hard link or copy named so), or `titos-apps <app>`", ids.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_by_file_name() {
        assert!(find(&file_name(Some(&"./notes".into()))).is_some());
        assert!(find(&file_name(Some(&"/var/local/file-manager/file-manager".into()))).is_some());
        assert!(find(&file_name(Some(&"titos".into()))).is_none());
        assert!(find(&file_name(Some(&"titos-rescue".into()))).is_none());
    }
}
