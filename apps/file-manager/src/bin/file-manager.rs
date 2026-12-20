//! The file manager on a jailbroken Kindle Oasis 3, started by `file-manager.sh`. The main
//! loop is ui crate's app shell (`ui::app`).

use std::path::Path;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use file_manager::app::App;

// /mnt/us going to the PC (USB drive): nothing left to browse, it saves and quits.
const SPEC: AppSpec = AppSpec { id: "file-manager", name: "File Manager", userstore: Userstore::Quit };
// The documents' root: where it starts the first time, and where the trash is.
const HOME: &str = "/mnt/us";

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| Ok(App::new(context.fb.rect(), Path::new(HOME), hub.clone())))
}
