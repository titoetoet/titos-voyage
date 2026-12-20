//! The picture behind the home screen (`home.picture`). Titos' (`titos:`, the default) is a
//! drawing behind the classic layout (`icons/backdrop-classic.png`, fitted by
//! `tools/fit-backdrop.sh`): a tree along the left edge, someone reading against its trunk,
//! mountains and a moon on the horizon, rising out of mist at the bottom of the screen; the
//! dashboard has its own, beside the greeting. A picture of the user's fills the screen in
//! both layouts, cut to its shape and faded ([`fade`]) as much as it needs for text to stay
//! readable over it: a drawing made for a background (thin lines on white) keeps its
//! black, a photo is faded to light grays.
//! `none:` leaves the screen white.
//!
//! It is drawn in screen coordinates. The layout turns it on ([`set`]); then every component
//! that would fill its background white paints its own piece of the picture instead
//! ([`fill`]), so that a component redrawn alone stays in place in the picture. Cards stay
//! white on top of it.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use lazy_static::lazy_static;
use crate::color::WHITE;
use crate::document::image::Image;
use crate::framebuffer::{Framebuffer, Pixmap};
use crate::geom::Rectangle;
use crate::font::Fonts;
use crate::context::Context;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue};

const PICTURE: &str = "icons/backdrop-classic.png";

/// `home.picture`: Titos' drawings.
pub const TITOS: &str = "titos:";
/// `home.picture`: no picture.
pub const NONE: &str = "none:";

/// The darkest gray a picture of the user's that fills the screen keeps once faded: black
/// text stays readable over it, and the e-ink screen refreshes it without ghosts.
const FADED_DARKEST: u8 = 0xC0;
/// How much of the picture is dark (below `FADED_DARKEST`): up to the first, a drawing
/// made for a background, left as it is; from the second on, faded all the way; between,
/// in part.
const SPARSE: f32 = 0.03;
const DENSE: f32 = 0.20;

static ON: AtomicBool = AtomicBool::new(false);

lazy_static! {
    /// The picture, for the setting and the screen size it was made for, once loaded (`None`
    /// if it can't be).
    static ref PICTURE_PIXMAP: Mutex<Option<(String, i32, i32, Option<Pixmap>)>> = Mutex::new(None);
}

/// Whether `picture` (`home.picture`) is one of the user's rather than Titos' or none.
pub fn is_users(picture: &str) -> bool {
    picture != TITOS && picture != NONE && !picture.is_empty()
}

/// Shows `picture` (`home.picture`) behind the components on `screen`, or not. Portrait
/// only: Titos' drawing is made for it, and a picture cut to a landscape screen would lose
/// most of itself.
pub fn set(on: bool, screen: &Rectangle, picture: &str) {
    let on = on && picture != NONE && screen.height() > screen.width();
    ON.store(on, Ordering::Relaxed);
    if on {
        let (width, height) = (screen.width() as i32, screen.height() as i32);
        let mut cached = PICTURE_PIXMAP.lock().unwrap_or_else(|e| e.into_inner());
        if cached.as_ref().is_none_or(|(p, w, h, _)| p != picture || *w != width || *h != height) {
            let pixmap = if is_users(picture) {
                load_users(picture, width as u32, height as u32)
            } else {
                load(PICTURE, |w, _| width as f32 / w)
            };
            *cached = Some((picture.to_string(), width, height, pixmap));
        }
    }
}

/// A picture of the user's at `width` × `height`: scaled to cover it, its middle kept, faded.
fn load_users(path: &str, width: u32, height: u32) -> Option<Pixmap> {
    let Some(image) = Image::open(path) else {
        eprintln!("Can't load {}.", path);
        return None;
    };
    let (w, h) = image.dims();
    let scaled = image.pixmap((width as f32 / w).max(height as f32 / h), 1)?;
    let (dx, dy) = (scaled.width.saturating_sub(width) / 2, scaled.height.saturating_sub(height) / 2);
    let mut pixmap = Pixmap::try_new(width, height, 1)?;
    for y in 0..height.min(scaled.height) {
        let src = ((y + dy) * scaled.width + dx) as usize;
        let n = width.min(scaled.width) as usize;
        let dst = (y * width) as usize;
        pixmap.data_mut()[dst..dst + n].copy_from_slice(&scaled.data()[src..src + n]);
    }
    let darkest = darkest_for(pixmap.data());
    fade(pixmap.data_mut(), darkest);
    Some(pixmap)
}

/// The darkest gray to fade `data` to, by how much of it is dark.
fn darkest_for(data: &[u8]) -> u8 {
    if data.is_empty() {
        return FADED_DARKEST;
    }
    let dark = data.iter().filter(|&&v| v < FADED_DARKEST).count() as f32 / data.len() as f32;
    let t = ((dark - SPARSE) / (DENSE - SPARSE)).clamp(0.0, 1.0);
    (t * FADED_DARKEST as f32).round() as u8
}

/// Fades gray levels into `darkest`..white; the lightest become white, so that the
/// screen's paper stays clean around text.
fn fade(data: &mut [u8], darkest: u8) {
    let range = 255 - darkest as u32;
    for v in data {
        let faded = darkest as u32 + *v as u32 * range / 255;
        *v = if faded >= 0xF4 { 255 } else { faded as u8 };
    }
}

/// Loads a picture of Titos' (`icons/…`) in gray, at the scale `scale` gives for its
/// width and height.
pub fn load(name: &str, scale: impl Fn(f32, f32) -> f32) -> Option<Pixmap> {
    let path = Path::new(name);
    // The emulator may run in a folder without Titos' icons.
    #[cfg(feature = "emulator")]
    let path = &if path.exists() { path.to_path_buf() } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets").join(name)
    };
    let pixmap = Image::open(path).and_then(|img| {
        let (w, h) = img.dims();
        img.pixmap(scale(w, h), 1)
    });
    if pixmap.is_none() {
        eprintln!("Can't load {}.", path.display());
    }
    pixmap
}

/// Fills `rect` as the background: white, with the picture's piece in it when it's shown.
pub fn fill(fb: &mut dyn Framebuffer, rect: &Rectangle) {
    fb.draw_rectangle(rect, WHITE);
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let picture = PICTURE_PIXMAP.lock().unwrap_or_else(|e| e.into_inner());
    let Some((_, _, _, Some(pixmap))) = picture.as_ref() else { return };
    let Some(part) = rect.intersection(&pixmap.rect()) else { return };
    fb.draw_framed_pixmap(pixmap, &part, part.min);
    if fb.inverted() {
        fb.invert_region(&part);
    }
}

/// The top of the picture in `rect`: the first row where it has a pixel darker than a
/// light gray, or `None` with no picture there.
pub fn top_in(rect: &Rectangle) -> Option<i32> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    let picture = PICTURE_PIXMAP.lock().unwrap_or_else(|e| e.into_inner());
    let Some((_, _, _, Some(pixmap))) = picture.as_ref() else { return None };
    let part = rect.intersection(&pixmap.rect())?;
    let n = pixmap.samples;
    (part.min.y..part.max.y).find(|&y| {
        (part.min.x..part.max.x).any(|x| {
            let i = (y as usize * pixmap.width as usize + x as usize) * n;
            pixmap.data[i] < 0xE0
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_keeps_text_readable() {
        let mut data = [0u8, 128, 230, 255];
        fade(&mut data, FADED_DARKEST);
        assert_eq!(data[0], FADED_DARKEST);
        assert!(data[1] > FADED_DARKEST && data[1] < 0xF4);
        assert_eq!(&data[2..], &[255, 255]);
    }

    #[test]
    fn line_drawings_keep_their_black() {
        // 1 % dark: a drawing on white, as made for a background.
        let mut sparse = vec![255u8; 1000];
        sparse[..10].fill(0);
        assert_eq!(darkest_for(&sparse), 0);
        // Half dark: a photo, faded all the way.
        let mut dense = vec![255u8; 1000];
        dense[..500].fill(40);
        assert_eq!(darkest_for(&dense), FADED_DARKEST);
        // Between: in part.
        let mut some = vec![255u8; 1000];
        some[..100].fill(0);
        assert!((1..FADED_DARKEST).contains(&darkest_for(&some)));
    }

    #[test]
    fn users_pictures() {
        assert!(!is_users(TITOS) && !is_users(NONE) && !is_users(""));
        assert!(is_users("/mnt/us/wallpapers/sea.png"));
    }
}

/// The background between components: the picture's piece when it's shown, white otherwise.
pub struct Backdrop {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
}

impl Backdrop {
    pub fn new(rect: Rectangle) -> Backdrop {
        Backdrop { id: ID_FEEDER.next(), rect, children: Vec::new() }
    }
}

impl View for Backdrop {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, _fonts: &mut Fonts) {
        if let Some(r) = self.rect.intersection(&rect) {
            fill(fb, &r);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}
