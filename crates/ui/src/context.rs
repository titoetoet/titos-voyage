//! What an app's views get besides the events: the screen, the fonts, the lights and the
//! battery.

use crate::battery::Battery;
use crate::font::Fonts;
use crate::framebuffer::{Display, Framebuffer};
use crate::frontlight::{Frontlight, KindleFrontlight};
use crate::input::ButtonScheme;
use crate::lightsensor::LightSensor;

pub struct Context {
    pub fb: Box<dyn Framebuffer>,
    pub display: Display,
    pub fonts: Fonts,
    /// Levels kept in memory until [`Context::use_device_frontlight`] (the Quick Panel) on
    /// the Kindle: most apps never touch the light, and powerd keeps it meanwhile.
    pub frontlight: Box<dyn Frontlight>,
    pub battery: Box<dyn Battery>,
    pub lightsensor: Box<dyn LightSensor>,
    /// Which page turn button goes forward.
    pub button_scheme: ButtonScheme,
    /// Where the next notification goes (they are stacked).
    pub notification_index: u8,
    pub plugged: bool,
    pub online: bool,
    /// Running on the Kindle (`app::run_kindle`), not in an emulator.
    pub kindle: bool,
    device_frontlight: bool,
}

impl Context {
    pub fn new(fb: Box<dyn Framebuffer>, fonts: Fonts, battery: Box<dyn Battery>,
               frontlight: Box<dyn Frontlight>, lightsensor: Box<dyn LightSensor>) -> Context {
        let display = Display { dims: fb.dims(), rotation: fb.rotation() };
        Context { fb, display, fonts, frontlight, battery, lightsensor,
                  button_scheme: ButtonScheme::Natural, notification_index: 0,
                  plugged: false, online: false, kindle: false, device_frontlight: false }
    }

    /// On the Kindle, from now on the frontlight is powerd's (`KindleFrontlight`, over lipc).
    pub fn use_device_frontlight(&mut self) {
        if !self.kindle || self.device_frontlight {
            return;
        }
        self.device_frontlight = true;
        // Nothing asked of powerd here, on the UI thread: the levels Titos saved stand in
        // until the panel's background read is back (`Frontlight::reader`).
        let saved = self.frontlight.levels();
        self.frontlight = Box::new(KindleFrontlight::lazy(saved.intensity, saved.warmth));
    }
}
