//! Calendar on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`). The
//! events go to `$TITOS_CALENDAR` (run-emulator.sh: ./emulator-data/calendar.json, shared with
//! Notes' emulator). Scripted session, e.g.:
//!   CALENDAR_SCRIPT="wait 1; tap 600 900; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use calendar::store::{default_path, Store};
use calendar_app::app::{date_arg, CalendarApp};

const SPEC: AppSpec = AppSpec { id: "calendar", name: "Calendar", userstore: Userstore::Stay };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        let path = default_path();
        let store = Store::open_or_keep(&path);
        let mut app = CalendarApp::new(store, context.fb.rect(), hub);
        if let Some(day) = date_arg() {
            app.select(day);
        }
        Ok(app)
    })
}
