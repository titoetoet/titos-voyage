// Kindle frontlight (Titos).
//
// The stock `powerd` daemon keeps running under Titos and owns the frontlight:
// it restores its own level on wake-up. Writing to sysfs directly would leave
// powerd out of sync, so, like KOReader, we go through lipc.
//
// Kindle Oasis 3: intensity and warmth are both in the range [0, 24]
// (`flMaxIntensity`). For reference, in sysfs, /sys/class/backlight/lm3697-bl1
// is white and lm3697-bl0 is amber.
//
// Kindle Oasis 2 and Voyage: white LEDs only (no `currentAmberLevel`): the warmth is kept in Titos
// and never sent to powerd (`Device::has_natural_light`).
//
// Kindle Voyage: powerd's level 0 isn't off (KOReader's `canTurnFrontlightOff = no`), so at 0 the
// LEDs are also turned off in sysfs (max77696-bl), after powerd, as KOReader does.
//
// `powerd` also has its own automatic brightness (`flAuto`), driven by the
// ambient light sensor, turned on and off in the Settings app (Display → Auto
// brightness). It's left on while Titos runs: Titos doesn't set the intensity it
// saved when it starts, and setting the intensity by hand turns it off, as in
// the Amazon UI.
// Titos' own automatic mode: light presets matched against
// the sensor (see `KindleLightSensor` and `guess_frontlight`).

use std::sync::mpsc::{self, Sender};
use std::thread;
use anyhow::Error;
use crate::device::CURRENT_DEVICE;
use crate::kindle::lipc;
use super::{Frontlight, LightLevels};

const LEVEL_MAX: f32 = 24.0;
// The Voyage's white LEDs (KOReader's `fl_intensity_files`).
const VOYAGE_BACKLIGHT: &str = "/sys/class/backlight/max77696-bl/brightness";

pub struct KindleFrontlight {
    intensity: f32,
    warmth: f32,
    // powerd's automatic brightness is on.
    auto: bool,
    // No intensity was set yet: the first one is the saved one, set at startup.
    startup: bool,
    // Levels are sent to powerd from this thread: dragging a slider doesn't wait for
    // `lipc-set-prop`, and only the latest level of a burst is applied.
    worker: Sender<(&'static str, i64)>,
}

fn spawn_worker() -> Sender<(&'static str, i64)> {
    let (tx, rx) = mpsc::channel::<(&'static str, i64)>();
    thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            // Keep the last value of each property.
            let mut pending: [Option<i64>; 2] = [None, None];
            let slot = |p: &str| if p == "flIntensity" { 0 } else { 1 };
            pending[slot(first.0)] = Some(first.1);
            while let Ok((p, v)) = rx.try_recv() {
                pending[slot(p)] = Some(v);
            }
            for (i, property) in ["flIntensity", "currentAmberLevel"].iter().enumerate() {
                if let Some(v) = pending[i] {
                    set_powerd_int(property, v);
                    if i == 0 && v == 0 && !CURRENT_DEVICE.can_turn_frontlight_off() {
                        std::fs::write(VOYAGE_BACKLIGHT, "0")
                            .map_err(|e| eprintln!("Can't turn the frontlight off ({}): {}.", VOYAGE_BACKLIGHT, e))
                            .ok();
                    }
                }
            }
        }
    });
    tx
}

fn set_powerd_int(property: &str, value: i64) {
    lipc::set_int(lipc::POWERD, property, value)
         .map_err(|e| eprintln!("Can't set {}.{}: {:#}.", lipc::POWERD, property, e))
         .ok();
}

fn to_level(percent: f32) -> i64 {
    (percent.clamp(0.0, 100.0) / 100.0 * LEVEL_MAX).round() as i64
}

/// The level of `property` in percent, or `cached` when it can't be read or matches.
fn current_percent(property: &str, cached: f32) -> f32 {
    match lipc::get_int(lipc::POWERD, property) {
        Ok(level) if level != to_level(cached) => level.clamp(0, LEVEL_MAX as i64) as f32 / LEVEL_MAX * 100.0,
        _ => cached,
    }
}

impl KindleFrontlight {
    pub fn new(intensity: f32, warmth: f32) -> Result<KindleFrontlight, Error> {
        let auto = match lipc::get_int(lipc::POWERD, "flAuto") {
            Ok(auto) => auto != 0,
            Err(e) => {
                eprintln!("Can't read {}.flAuto: {:#}.", lipc::POWERD, e);
                false
            },
        };
        if auto {
            println!("powerd's automatic brightness is on.");
        }
        Ok(KindleFrontlight { intensity, warmth, auto, startup: true, worker: spawn_worker() })
    }

    /// Past the start of Titos (an app's): the first level set by hand is applied whatever it is.
    pub fn started(mut self) -> KindleFrontlight {
        self.startup = false;
        self
    }
}

impl Frontlight for KindleFrontlight {
    fn set_intensity(&mut self, intensity: f32) {
        let startup = std::mem::replace(&mut self.startup, false);
        if self.auto {
            // The saved level, at startup: powerd's automatic brightness decides.
            if startup && to_level(intensity) == to_level(self.intensity) {
                return;
            }
            set_powerd_int("flAuto", 0);
            self.auto = false;
        }
        self.worker.send(("flIntensity", to_level(intensity))).ok();
        self.intensity = intensity;
    }

    fn set_warmth(&mut self, warmth: f32) {
        if CURRENT_DEVICE.has_natural_light() {
            self.worker.send(("currentAmberLevel", to_level(warmth))).ok();
        }
        self.warmth = warmth;
    }

    // Read back from powerd, like the browser's quick settings: powerd may have changed the
    // levels on its own (wake-up, Amazon UI…). The cached value is kept when it's at the same level.
    fn levels(&self) -> LightLevels {
        LightLevels {
            intensity: current_percent("flIntensity", self.intensity),
            warmth: if CURRENT_DEVICE.has_natural_light() {
                current_percent("currentAmberLevel", self.warmth)
            } else {
                self.warmth
            },
        }
    }

    // powerd's automatic brightness follows the light sensor: none (the plain Paperwhite 12),
    // no switch (Quick Panel, reader, Settings), not one that does nothing.
    fn auto(&self) -> Option<bool> {
        if !CURRENT_DEVICE.has_lightsensor() {
            return None;
        }
        Some(lipc::get_int(lipc::POWERD, "flAuto").map_or(self.auto, |v| v != 0))
    }

    fn set_auto(&mut self, on: bool) {
        if !CURRENT_DEVICE.has_lightsensor() {
            return;
        }
        set_powerd_int("flAuto", on as i64);
        self.auto = on;
        self.startup = false;
    }
}

#[cfg(test)]
mod tests {
    use super::to_level;

    #[test]
    fn percent_to_level() {
        assert_eq!(to_level(0.0), 0);
        assert_eq!(to_level(50.0), 12);
        assert_eq!(to_level(100.0), 24);
        assert_eq!(to_level(150.0), 24);
    }
}
