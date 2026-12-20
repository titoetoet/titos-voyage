// From the graphics crate, under their old paths (home::geom…) so that nothing else has to
// change while core is split up.
#[macro_use]
extern crate graphics;
pub use graphics::{geom, color, unit, device, font};
pub use graphics::{pt, rect, vec2, bndr};
pub mod framebuffer {
    pub use graphics::framebuffer::*;
    pub use platform::kindle_fb::KindleFramebuffer;
}
pub use platform::{kindle, input, gesture, battery, frontlight, lightsensor};
pub mod helpers;
/// The EPUB/HTML engine (crate `document`), with Titos' generated pages and prepared layouts
/// still under the old path.
pub mod document {
    pub use ::document::*;
    pub use crate::prepared;
    pub use crate::document_html::*;
}
pub mod prepared;
mod document_html;
pub mod library;
pub mod view;
pub mod metadata;
pub mod settings;
pub mod context;
pub mod feeds;
pub mod readable;
pub mod reading_stats;
pub mod ai;
pub mod translate;
pub mod crossapp;
pub mod dictionary;
pub mod vocabulary;
pub mod search;
pub mod web;
pub mod touch_lock;
pub mod warmth_schedule;
pub mod night_schedule;
pub mod version;
pub mod update;
#[cfg(feature = "emulator")]
pub use ::ui::emulator;

pub use anyhow;
pub use fxhash;
pub use chrono;
pub use globset;
pub use walkdir;
pub use rand_core;
pub use rand_xoshiro;
pub use serde;
pub use serde_json;
pub use png;
