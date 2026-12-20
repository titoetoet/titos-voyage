//! The calculator on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`).
//! Mouse: touch. The PC keyboard types too: digits, `+ - * / ^ ( ) .`, Return for `=`,
//! Backspace, Escape to clear. Scripted session (no mouse needed), e.g.:
//!   CALCULATOR_SCRIPT="wait 1; type 2*(3+4; key return; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use calculator::app::CalcApp;

const SPEC: AppSpec = AppSpec { id: "calculator", name: "Calculator", userstore: Userstore::Stay };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, _hub| Ok(CalcApp::new(context.fb.rect())))
}
