//! Notes on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Typing on the PC keyboard goes straight to the text. Scripted session, e.g.:
//!   NOTES_SCRIPT="wait 1; tap 1100 60; type Vieetj Nam; key return; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use notes::app::{notes_dir, rescue_dirs, NotesApp};
use notes::store::Store;

const SPEC: AppSpec = AppSpec { id: "notes", name: "Notes", userstore: Userstore::Restart };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let dir = notes_dir("notes-data");
        println!("Notes in {}.", dir.display());
        let mut app = NotesApp::new(Store::new(&dir)?, rescue_dirs(), hub, context);
        // `--open <path>`: File Manager handed a Markdown file over (`ui::handoff`).
        if let Some(path) = ui::handoff::open_arg() {
            app.open_file(&path, context);
        }
        Ok(app)
    })
}
