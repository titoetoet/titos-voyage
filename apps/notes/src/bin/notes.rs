//! Notes on a jailbroken Kindle Oasis 3, started by `notes.sh`. The main loop is
//! ui crate's app shell (`ui::app`).

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use notes::app::{notes_dir, rescue_dirs, NotesApp};
use notes::store::Store;

const SPEC: AppSpec = AppSpec { id: "notes", name: "Notes", userstore: Userstore::Restart };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| {
        let dir = notes_dir("/var/local/notes/data");
        println!("Notes in {}.", dir.display());
        let mut app = NotesApp::new(Store::new(&dir)?, rescue_dirs(), hub, context);
        // `--open <path>`: File Manager handed a Markdown file over (`ui::handoff`).
        if let Some(path) = ui::handoff::open_arg() {
            app.open_file(&path, context);
        }
        Ok(app)
    })
}
