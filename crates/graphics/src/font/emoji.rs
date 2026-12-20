//! Emoji from images: the emoji `tools/emoji-images.py` made into black lines on white
//! (fonts/emoji/<hex>.png, from Noto Color Emoji) are drawn from those instead of a font's
//! black shapes.
//!
//! The shaping marks each such emoji as a glyph of its own ([`GRAY_EMOJI`] in the render
//! plan's scripts, its code point with [`FLAG`] as the glyph), a square a little larger than
//! the font's em; drawing scales the image to it, as a glyph's coverage.

use std::fs;
use std::path::Path;
use fxhash::{FxHashMap, FxHashSet};
use lazy_static::lazy_static;
use super::harfbuzz_sys::HbScript;

/// The render plan's "script" of a gray emoji (no HarfBuzz script has it).
pub const GRAY_EMOJI: HbScript = u32::from_be_bytes(*b"Zgry") as HbScript;
/// Set on a gray emoji's glyph, so it's never taken for one of a font's glyph indices.
pub const FLAG: u32 = 1 << 31;

// Beside the fallback fonts, relative to the working folder (the emulators' link to assets/fonts).
const DIR: &str = "fonts/emoji";

lazy_static! {
    // The emoji that have an image.
    static ref AVAILABLE: FxHashSet<u32> = {
        let dir = Path::new(DIR);
        fs::read_dir(dir).map(|entries| entries.filter_map(|e| {
            let name = e.ok()?.file_name();
            let hex = name.to_str()?.strip_suffix(".png")?;
            u32::from_str_radix(hex, 16).ok()
        }).collect()).unwrap_or_default()
    };
    static ref IMAGES: std::sync::Mutex<FxHashMap<u32, Option<(u32, Vec<u8>)>>> = Default::default();
}

/// Whether `c` is drawn from an image.
pub fn has(c: char) -> bool {
    AVAILABLE.contains(&(c as u32))
}

/// The side of an emoji's square for a font of `ppem` pixels, and the advance.
pub fn metrics(ppem: u32) -> (u32, i32) {
    let side = (ppem as f32 * 1.1).round() as u32;
    (side, side as i32 + (ppem as i32 / 8).max(1))
}

/// Where the square's top is above the baseline, and its left past the pen.
pub fn bearings(ppem: u32) -> (i32, i32) {
    let (side, advance) = metrics(ppem);
    ((side as f32 * 0.88).round() as i32, (advance - side as i32) / 2)
}

fn image(cp: u32) -> Option<(u32, Vec<u8>)> {
    let mut images = IMAGES.lock().ok()?;
    images.entry(cp).or_insert_with(|| {
        let dir = Path::new(DIR);
        let file = fs::File::open(dir.join(format!("{:x}.png", cp))).ok()?;
        let mut reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        if info.color_type != png::ColorType::Grayscale || info.bit_depth != png::BitDepth::Eight || info.width != info.height {
            return None;
        }
        buf.truncate(info.buffer_size());
        Some((info.width, buf))
    }).clone()
}

/// The coverage of emoji `cp` in a `side` square: its image, scaled by averaging areas.
pub fn coverage(cp: u32, side: u32) -> Option<Vec<u8>> {
    let (n, src) = image(cp)?;
    Some(scale(&src, n, side))
}

fn scale(src: &[u8], n: u32, side: u32) -> Vec<u8> {
    if side == 0 {
        return Vec::new();
    }
    let k = n as f32 / side as f32;
    let mut out = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        let (y0, y1) = (y as f32 * k, (y + 1) as f32 * k);
        for x in 0..side {
            let (x0, x1) = (x as f32 * k, (x + 1) as f32 * k);
            let (mut sum, mut area) = (0.0, 0.0);
            for sy in y0 as u32..(y1.ceil() as u32).min(n) {
                let fy = (sy as f32 + 1.0).min(y1) - (sy as f32).max(y0);
                if fy <= 0.0 {
                    continue;
                }
                for sx in x0 as u32..(x1.ceil() as u32).min(n) {
                    let fx = (sx as f32 + 1.0).min(x1) - (sx as f32).max(x0);
                    if fx <= 0.0 {
                        continue;
                    }
                    sum += src[(sy * n + sx) as usize] as f32 * fx * fy;
                    area += fx * fy;
                }
            }
            out.push(if area > 0.0 { (sum / area).round() as u8 } else { 0 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_keeps_the_ink() {
        // A 4 × 4 image, left half black: halved and doubled.
        let src: Vec<u8> = (0..16).map(|i| if i % 4 < 2 { 255 } else { 0 }).collect();
        assert_eq!(scale(&src, 4, 2), [255, 0, 255, 0]);
        let up = scale(&src, 4, 8);
        assert_eq!(&up[..8], &[255, 255, 255, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn the_flag_and_script_are_apart_from_fonts() {
        assert!(FLAG > 0x10FFFF);
        assert_ne!(GRAY_EMOJI, super::super::harfbuzz_sys::HB_SYMBOL_EMOJI);
    }
}
