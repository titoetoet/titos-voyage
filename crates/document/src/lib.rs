//! Books for the reader: `book` is the API, `blitz` the engine behind it (rbook reads the
//! EPUB, Blitz lays it out, `blitz::paint` paints). Built on the graphics crate only: nothing here
//! knows about the Kindle, the views or Titos' settings (layout defaults in `config`).

#[macro_use]
extern crate graphics;
pub(crate) use graphics::{framebuffer, geom};

pub mod config;
pub use crate::config::LayoutConfig;
pub mod helpers;
pub mod book;
mod blitz;
pub use blitz::{family_names, reload_fonts};
pub use graphics::image;

use std::path::Path;
use std::fs::File;
use std::ffi::OsStr;
use std::os::unix::fs::FileExt;
use anyhow::{Error, format_err};
use serde::{Serialize, Deserialize};

/// The made-up page numbers of a book: its positions are bytes.
pub const BYTES_PER_PAGE: f64 = 2048.0;

pub fn file_kind<P: AsRef<Path>>(path: P) -> Option<String> {
    path.as_ref().extension()
        .and_then(OsStr::to_str)
        .map(str::to_lowercase)
        .or_else(|| guess_kind(path.as_ref())
                              .ok()
                              .map(String::from))
}

pub fn guess_kind<P: AsRef<Path>>(path: P) -> Result<&'static str, Error> {
    let file = File::open(path.as_ref())?;
    let mut magic = [0; 4];
    file.read_exact_at(&mut magic, 0)?;

    if &magic == b"PK\x03\x04" {
        let mut mime_type = [0; 28];
        file.read_exact_at(&mut mime_type, 30)?;
        if &mime_type == b"mimetypeapplication/epub+zip" {
            return Ok("epub");
        }
    }

    Err(format_err!("Unknown file type"))
}

pub trait HumanSize {
    fn human_size(&self) -> String;
}

const SIZE_BASE: f32 = 1024.0;

impl HumanSize for u64 {
    fn human_size(&self) -> String {
        let value = *self as f32;
        let level = (value.max(1.0).log(SIZE_BASE).floor() as usize).min(3);
        let factor = value / (SIZE_BASE).powi(level as i32);
        let precision = level.saturating_sub(1 + factor.log(10.0).floor() as usize);
        format!("{0:.1$} {2}", factor, precision, ['B', 'K', 'M', 'G'][level])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SimpleTocEntry {
    Leaf(String, TocLocation),
    Container(String, TocLocation, Vec<SimpleTocEntry>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TocLocation {
    Exact(usize),
    Uri(String),
}

impl From<TocLocation> for book::Target {
    fn from(loc: TocLocation) -> book::Target {
        match loc {
            TocLocation::Exact(n) => book::Target::Pos(n),
            TocLocation::Uri(uri) => book::Target::Uri(uri),
        }
    }
}
