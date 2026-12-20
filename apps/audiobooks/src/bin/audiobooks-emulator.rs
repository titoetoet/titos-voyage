//! Audiobooks on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! The library is in ./audiobooks-data, the import browser starts in ./audiobooks-data/us
//! (the Kindle's /mnt/us; `tools/make-test-books.sh` puts test books there). The sound goes
//! to `aplay` (`AUDIOBOOKS_SINK=null`: none). No background playback: quitting pauses.
//! Scripted session, e.g.:
//!   AUDIOBOOKS_SCRIPT="wait 1; tap 600 700; shot a.png; quit"
//! `-- --open audiobooks-data/us/book.mp3`: opens and plays that file's book.

use std::path::Path;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use ui::view::RenderQueue;
use audiobooks::app::AudiobooksApp;
use audiobooks::library::Library;

const SPEC: AppSpec = AppSpec { id: "audiobooks", name: "Audiobooks", userstore: Userstore::Restart };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let data = Path::new("audiobooks-data");
        std::fs::create_dir_all(data.join("us")).ok();
        let library = Library::load(data)?;
        println!("Library in {}.", data.display());
        let mut app = AudiobooksApp::new(library, &data.join("us"), hub, context);
        // `--open <path>`, as File Manager does on the Kindle.
        let mut args = std::env::args_os().skip_while(|a| a != "--open").skip(1);
        if let Some(path) = args.next() {
            app.open_path(Path::new(&path), hub, &mut RenderQueue::new());
        }
        Ok(app)
    })
}
