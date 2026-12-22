//! The Kindle itself: LIPC and power (kindle), touch and buttons (input, gesture), battery,
//! frontlight, light sensor and the mxcfb framebuffer. Knows nothing about views or settings.

#[macro_use]
extern crate graphics;
pub(crate) use graphics::{color, device, framebuffer, geom, unit};

pub mod kindle;
pub mod input;
pub mod gesture;
pub mod battery;
pub mod frontlight;
pub mod lightsensor;
pub mod kindle_fb;
#[doc(hidden)]
pub mod testing;
