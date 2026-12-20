//! Settings on a jailbroken Kindle Oasis 3, started by `settings.sh` (Titos' Tools →
//! Settings). The main loop is ui crate's app shell (`ui::app`); the frontlight
//! is set through `powerd`.

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use settings::app::SettingsApp;
use settings::conf::{conf_path, TitosConf};

// `settings.sh` waits for `/mnt/us` to come back from the PC (`/tmp/settings_userstore`).
const SPEC: AppSpec = AppSpec { id: "settings", name: "Settings", userstore: Userstore::Restart };

pub fn main() -> Result<(), Error> {
    app::run_kindle(&SPEC, |context, hub| {
        let conf = TitosConf::load(&conf_path(ui::titos_file::KINDLE_PATH));
        let mut settings = SettingsApp::new(context.fb.rect(), conf);
        settings.start(hub);
        Ok(settings)
    })
}
