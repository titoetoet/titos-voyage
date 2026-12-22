//! The apps' kit: a lean view tree and its events, the context (framebuffer, fonts, lights,
//! battery), Titos' widgets (status bar, Header, Menu, Dialog, list rows, keyboard, the Quick
//! Panel), Telex, and the shell that runs an app on the Kindle or in the emulator. Built on
//! graphics and platform; nothing here knows about books or the library.

#[macro_use]
extern crate graphics;
pub use graphics::{geom, color, unit, device, font, image};
pub use graphics::{pt, rect, vec2, bndr};
pub use platform::{kindle, input, gesture, battery, frontlight, lightsensor};
#[doc(hidden)]
pub use platform::testing;
pub mod framebuffer {
    pub use graphics::framebuffer::*;
    pub use platform::kindle_fb::KindleFramebuffer;
}

pub mod view;
pub mod notification;
pub mod context;
pub mod widgets;
pub mod titos_file;
pub mod kbd;
pub mod list;
pub mod overlay;
pub mod picker;
pub mod reminders;
pub mod telex;
pub mod suggest;
pub mod text;
pub mod app;
pub mod handoff;
pub mod quick_panel;
pub mod ai;
pub mod net;
pub mod adblock;
pub mod extras;
pub mod home_layout;
#[cfg(feature = "emulator")]
pub mod emulator;

pub use anyhow;
pub use fxhash;
pub use chrono;
pub use calendar;
pub use serde_json;
