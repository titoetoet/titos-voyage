//! Layout defaults of the engine. Titos' settings re-export these.

use std::fmt;
use serde::{Serialize, Deserialize};

// Default font size in points.
pub const DEFAULT_FONT_SIZE: f32 = 11.0;
// Default margin width in millimeters.
pub const DEFAULT_MARGIN_WIDTH: i32 = 8;
// Default line height in ems.
pub const DEFAULT_LINE_HEIGHT: f32 = 1.2;
// Default font family name.
pub const DEFAULT_FONT_FAMILY: &str = "Libertinus Serif";
// Default text alignment: justified, with hyphenation, as books are printed and as other
// readers (Kindle, Kobo, KOReader) start.
pub const DEFAULT_TEXT_ALIGN: TextAlign = TextAlign::Justify;
pub const HYPHEN_PENALTY: i32 = 50;
pub const STRETCH_TOLERANCE: f32 = 1.26;

#[derive(Serialize, Deserialize, Debug, Copy, Clone, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum TextAlign {
    Justify,
    Left,
    Right,
    Center,
}

impl fmt::Display for TextAlign {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Everything that changes how a reflowable document is laid out: what the reader sets in one
/// call ([`crate::Document::configure`]) and compares to know whether a layout can be reused.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutConfig {
    /// Page size in pixels.
    pub width: u32,
    pub height: u32,
    pub dpi: u16,
    /// In points.
    pub font_size: f32,
    /// In millimeters.
    pub margin_width: i32,
    pub font_family: String,
    /// Where the files of `font_family` are.
    pub font_path: String,
    /// In ems.
    pub line_height: f32,
    pub text_align: TextAlign,
    pub hyphen_penalty: i32,
    pub stretch_tolerance: f32,
    pub ignore_document_css: bool,
    /// How much heavier (above 0) or lighter (below) the glyphs are drawn, in ems: their
    /// outlines grow or shrink by half of it on each side. Changing it only repaints.
    pub embolden: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        LayoutConfig {
            width: 0,
            height: 0,
            dpi: 300,
            font_size: DEFAULT_FONT_SIZE,
            margin_width: DEFAULT_MARGIN_WIDTH,
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            font_path: String::new(),
            line_height: DEFAULT_LINE_HEIGHT,
            text_align: DEFAULT_TEXT_ALIGN,
            hyphen_penalty: HYPHEN_PENALTY,
            stretch_tolerance: STRETCH_TOLERANCE,
            ignore_document_css: false,
            embolden: 0.0,
        }
    }
}
