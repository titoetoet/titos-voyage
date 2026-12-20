//! Sudoku on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Mouse: touch. The PC keyboard types digits too. Scripted session (no mouse needed), e.g.:
//!   SUDOKU_SCRIPT="wait 1; tap 600 900; type 5; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use sudoku::app::SudokuApp;

const SPEC: AppSpec = AppSpec { id: "sudoku", name: "Sudoku", userstore: Userstore::Stay };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, _hub| Ok(SudokuApp::new(context.fb.rect())))
}
