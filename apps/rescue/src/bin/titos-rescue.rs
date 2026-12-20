//! Titos' rescue screen on the Kindle, started by `titos.sh` (in /var/local/titos) when Titos
//! keeps crashing. Exits with the choice's code (`rescue::app::Choice`); 0 or a crash: titos.sh
//! brings the Amazon UI back.

use std::sync::atomic::Ordering;
use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use rescue::app::{Paths, RescueApp, CHOICE};

// Nothing of it on /mnt/us.
const SPEC: AppSpec = AppSpec { id: "rescue", name: "Titos rescue", userstore: Userstore::Stay };

fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, _hub| Ok(RescueApp::new(context.fb.rect(), Paths::default())))?;
    std::process::exit(CHOICE.load(Ordering::Relaxed));
}
