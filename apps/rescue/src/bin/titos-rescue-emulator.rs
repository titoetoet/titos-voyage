//! Titos' rescue screen on the PC (SDL2), emulating a Kindle Oasis 3. Reads `RESCUE_LOG`
//! (default ./info.log); `RESCUE_CABLE=1`: the USB cable is in; `RESCUE_SETTINGS`: the
//! Settings launcher to look for. Prints and exits with the choice's code. Scripted session:
//!   RESCUE_SCRIPT="wait 1; tap 600 1000; shot a.png; quit"

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use rescue::app::{Paths, RescueApp, CHOICE};

const SPEC: AppSpec = AppSpec { id: "rescue", name: "Titos rescue", userstore: Userstore::Stay };

fn main() -> Result<(), Error> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let paths = Paths {
        log: var("RESCUE_LOG").unwrap_or_else(|| PathBuf::from("info.log")),
        settings: var("RESCUE_SETTINGS").unwrap_or_else(|| Paths::default().settings),
        previous: var("RESCUE_PREVIOUS").unwrap_or_else(|| Paths::default().previous),
        cable: Some(std::env::var("RESCUE_CABLE").is_ok_and(|v| v == "1")),
    };
    app::run_emulator(&SPEC, |context, _hub| Ok(RescueApp::new(context.fb.rect(), paths)))?;
    let code = CHOICE.load(Ordering::Relaxed);
    println!("Choice: {}.", code);
    std::process::exit(code);
}
