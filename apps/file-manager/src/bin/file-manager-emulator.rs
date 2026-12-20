//! The file manager on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Browses `FILE_MANAGER_HOME` (default: ./home). The PC keyboard types in names and
//! searches. Scripted session, e.g.:
//!   FILE_MANAGER_SCRIPT="wait 1; tap 300 400; hold 300 520; shot a.png; quit"

use std::path::PathBuf;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use file_manager::app::App;

const SPEC: AppSpec = AppSpec { id: "file-manager", name: "File Manager", userstore: Userstore::Quit };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let home = std::env::var_os("FILE_MANAGER_HOME").map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join("home"));
        std::fs::create_dir_all(&home).ok();
        Ok(App::new(context.fb.rect(), &home, hub.clone()))
    })
}
