//! Wi-Fi Transfer on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Files go below `WIFI_TRANSFER_ROOT` (default: ./home); the server listens on port 8080
//! of the PC. Scripted session, e.g.:
//!   WIFI_TRANSFER_SCRIPT="wait 1; shot a.png; quit"
//! `WIFI_TRANSFER_CLOSE_AFTER=30`: the server closes after 30 s unused (looked at each minute).

use std::path::{Path, PathBuf};
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use wifi_transfer::app::App;
use wifi_transfer::store::PREFS_PATH;

const SPEC: AppSpec = AppSpec { id: "wifi-transfer", name: "Wi-Fi Transfer", userstore: Userstore::Quit };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let root = std::env::var_os("WIFI_TRANSFER_ROOT").map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join("home"));
        std::fs::create_dir_all(root.join("documents")).ok();
        Ok(App::new(context.fb.rect(), &root, Path::new(PREFS_PATH), hub.clone()))
    })
}
