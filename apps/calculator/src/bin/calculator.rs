//! The calculator on a jailbroken Kindle Oasis 3, started by `calculator.sh`. The main
//! loop is ui crate's app shell (`ui::app`).

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use calculator::app::CalcApp;

// Nothing on `/mnt/us`: going to the PC changes nothing.
const SPEC: AppSpec = AppSpec { id: "calculator", name: "Calculator", userstore: Userstore::Stay };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, _hub| Ok(CalcApp::new(context.fb.rect())))
}
