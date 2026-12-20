//! Flashcards on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Decks in ./flashcards-data, imports from ./flashcards-data/documents. Scripted session, e.g.:
//!   FLASHCARDS_SCRIPT="wait 1; tap 600 700; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use flashcards::app::{decks_dir, FlashApp};
use flashcards::store::Store;

const SPEC: AppSpec = AppSpec { id: "flashcards", name: "Flashcards", userstore: Userstore::Restart };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let dir = decks_dir("flashcards-data");
        println!("Flashcards in {}.", dir.display());
        let mut app = FlashApp::new(Store::new(&dir)?, &dir.join("documents"), context);
        app.warn_same_names(hub);
        // `--import <path>`: File Manager handed a deck over (`ui::handoff`).
        if let Some(path) = ui::handoff::arg_value(&std::env::args().skip(1).collect::<Vec<_>>(), "--import") {
            app.import_at_start(&path, hub);
        }
        Ok(app)
    })
}
