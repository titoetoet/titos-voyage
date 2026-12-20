//! Calendar on a jailbroken Kindle Oasis 3, started by `calendar.sh`. The main loop is ui
//! crate's app shell (`ui::app`).

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use calendar::store::{default_path, Store};
use calendar_app::app::{date_arg, CalendarApp};

// The events are on /var/local; only the .ics files are on /mnt/us.
const SPEC: AppSpec = AppSpec { id: "calendar", name: "Calendar", userstore: Userstore::Stay };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| {
        let path = default_path();
        println!("Calendar in {}.", path.display());
        let store = Store::open_or_keep(&path);
        let mut app = CalendarApp::new(store, context.fb.rect(), hub);
        if let Some(day) = date_arg() {
            app.select(day);
        }
        Ok(app)
    })
}
