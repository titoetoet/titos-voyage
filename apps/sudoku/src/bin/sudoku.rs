//! Sudoku on a jailbroken Kindle Oasis 3, started by `sudoku.sh`. The main loop is
//! ui crate's app shell (`ui::app`).

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use sudoku::app::SudokuApp;

// Nothing on `/mnt/us`: going to the PC changes nothing.
const SPEC: AppSpec = AppSpec { id: "sudoku", name: "Sudoku", userstore: Userstore::Stay };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, _hub| Ok(SudokuApp::new(context.fb.rect())))
}
