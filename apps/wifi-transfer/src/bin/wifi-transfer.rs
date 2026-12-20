//! Wi-Fi Transfer on a jailbroken Kindle Oasis 3, started by `wifi-transfer.sh`. The main
//! loop is ui crate's app shell (`ui::app`).

use std::path::Path;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use wifi_transfer::app::App;
use wifi_transfer::store::PREFS_PATH;

// /mnt/us going to the PC (USB drive): nowhere left to write, it quits.
const SPEC: AppSpec = AppSpec { id: "wifi-transfer", name: "Wi-Fi Transfer", userstore: Userstore::Quit };
// Files go below it.
const ROOT: &str = "/mnt/us";

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| {
        Ok(App::new(context.fb.rect(), Path::new(ROOT), Path::new(PREFS_PATH), hub.clone()))
    })
}
