//! Settings on the PC (SDL2), emulating a Kindle Oasis 3 (`ui::app::run_emulator`),
//! with a fake device (`sys`) and a copy of Titos' settings in `settings-data/titos.toml`.
//! Scripted session, e.g.:
//!   SETTINGS_SCRIPT="wait 1; tap 300 300; shot a.png; quit"

use ui::anyhow::Error;
use ui::app::{self, AppSpec, Userstore};
use settings::app::SettingsApp;
use settings::conf::{conf_path, TitosConf};

const SPEC: AppSpec = AppSpec { id: "settings", name: "Settings", userstore: Userstore::Restart };

fn main() -> Result<(), Error> {
    app::run_emulator(&SPEC, |context, hub| {
        settings::sys::set_fake(true);
        let path = conf_path("settings-data/titos.toml");
        // The status bar (`widgets::Status::now`) reads the clock's format from there too.
        std::env::set_var("TITOS_SETTINGS", &path);
        let old = path.with_file_name(ui::titos_file::OLD_FILE_NAME);
        if !path.exists() && !old.exists() {
            std::fs::create_dir_all(path.parent().unwrap()).ok();
            // Titos' emulator settings, as a starting point (an old `Settings.toml` is
            // migrated by `TitosConf::load`).
            let titos = concat!(env!("CARGO_MANIFEST_DIR"), "/../home/emulator-data/");
            if std::fs::copy(format!("{}{}", titos, ui::titos_file::FILE_NAME), &path).is_err() {
                std::fs::copy(format!("{}{}", titos, ui::titos_file::OLD_FILE_NAME), &old).ok();
            }
        }
        let conf = TitosConf::load(&path);
        println!("Titos settings in {}.", path.display());
        let mut settings = SettingsApp::new(context.fb.rect(), conf);
        settings.start(hub);
        Ok(settings)
    })
}
