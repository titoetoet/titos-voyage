mod kindle;

use serde::{Serialize, Deserialize};
pub use self::kindle::KindleFrontlight;
use crate::geom::lerp;

#[derive(Debug, Copy, Clone, Serialize, Deserialize)]
pub struct LightLevels {
    pub intensity: f32,
    pub warmth: f32,
}

impl Default for LightLevels {
    fn default() -> Self {
        LightLevels {
            intensity: 0.0,
            warmth: 0.0,
        }
    }
}

impl LightLevels {
    pub fn interpolate(self, other: Self, t: f32) -> Self {
        LightLevels {
            intensity: lerp(self.intensity, other.intensity, t),
            warmth: lerp(self.warmth, other.warmth, t),
        }
    }
}

/// powerd's frontlight levels go from 0 to `LEVEL_MAX`; Titos keeps percents. The sliders
/// of the quick settings and the reader snap to whole levels.
pub const LEVEL_MAX: u32 = 24;

pub fn percent_to_level(percent: f32) -> u32 {
    (percent.clamp(0.0, 100.0) / 100.0 * LEVEL_MAX as f32).round() as u32
}

pub fn level_to_percent(level: u32) -> f32 {
    level.min(LEVEL_MAX) as f32 * 100.0 / LEVEL_MAX as f32
}

pub trait Frontlight {
    // value is a percentage.
    fn set_intensity(&mut self, value: f32);
    fn set_warmth(&mut self, value: f32);
    fn levels(&self) -> LightLevels;
    /// The device's own automatic brightness (powerd's on the Kindle), if it has one.
    fn auto(&self) -> Option<bool> { None }
    fn set_auto(&mut self, _on: bool) {}
}

impl Frontlight for LightLevels {
    fn set_intensity(&mut self, value: f32) {
        self.intensity = value;
    }

    fn set_warmth(&mut self, value: f32) {
        self.warmth = value;
    }

    fn levels(&self) -> LightLevels {
        *self
    }
}
