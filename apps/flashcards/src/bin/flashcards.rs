//! Flashcards on a jailbroken Kindle Oasis 3, started by `flashcards.sh`. The main loop is
//! ui crate's app shell (`ui::app`).

use std::path::Path;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use flashcards::app::{decks_dir, FlashApp};
use flashcards::store::Store;

const SPEC: AppSpec = AppSpec { id: "flashcards", name: "Flashcards", userstore: Userstore::Restart };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| {
        let dir = decks_dir("/mnt/us/flashcards");
        println!("Flashcards, decks in {}.", dir.display());
        let mut app = FlashApp::new(Store::new(&dir)?, Path::new("/mnt/us/documents"), context);
        app.warn_same_names(hub);
        // `--import <path>`: File Manager handed a deck over (`ui::handoff`).
        if let Some(path) = ui::handoff::arg_value(&std::env::args().skip(1).collect::<Vec<_>>(), "--import") {
            app.import_at_start(&path, hub);
        }
        Ok(app)
    })
}
