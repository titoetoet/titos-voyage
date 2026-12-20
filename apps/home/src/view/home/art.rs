//! The drawings of the Wibu layout (`home.layout = "wibu"`), `art-<slot>.png` (or `.svg`),
//! one per place of the layout: the icon pack's when it has them, else Titos' own
//! (`icons/art-*.png`, the mascot napping under its tree, reading on a hill, on a stump,
//! walking to the village). Without a drawing, a component uses the whole of its room.
//!
//! A drawing is gray on white (white is the card), fitted into the room its component
//! gives it, against its bottom right corner. The slots, with the room they get on a
//! 1264 × 1680 screen (docs/icon-packs/wibu-brief.md):
//!
//! - `banner`: the right of the banner, beside the logo (≈ 900 × 190);
//! - `reading`: the right of the "Reading" card (≈ 360 × 260);
//! - `insights`: the top right corner of the Insights card (≈ 180 × 80);
//! - `suggestions`: under the Insights card, beside the Library card, on the screen's
//!   background (≈ 470 × 330);
//! - `corner`: the bottom left corner, left of the bottom bar (≈ 220 × 150), against its bottom left corner.

use std::path::PathBuf;
use std::sync::Mutex;
use fxhash::FxHashMap;
use lazy_static::lazy_static;
use crate::document::image::Image;
use crate::framebuffer::{Framebuffer, Pixmap};
use crate::geom::Rectangle;
use crate::font::Fonts;
use crate::context::Context;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue};

pub const BANNER: &str = "banner";
pub const READING: &str = "reading";
pub const INSIGHTS: &str = "insights";
pub const SUGGESTIONS: &str = "suggestions";
pub const CORNER: &str = "corner";

lazy_static! {
    /// The file of each slot (`None`: the pack has no drawing for it).
    static ref FILES: Mutex<FxHashMap<&'static str, Option<PathBuf>>> = Mutex::new(FxHashMap::default());
    /// Drawings scaled for a room: slot, width and height of the room.
    static ref PIXMAPS: Mutex<FxHashMap<(&'static str, u32, u32), Option<Pixmap>>> = Mutex::new(FxHashMap::default());
}

/// The file of the drawing of `slot`, from the icon pack (`appearance.icons`).
fn file(slot: &'static str) -> Option<PathBuf> {
    let mut files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    files.entry(slot).or_insert_with(|| {
        ["png", "svg"].iter()
            .map(|ext| ::ui::widgets::icon_path(&format!("art-{}.{}", slot, ext)))
            .find(|p| p.exists())
    }).clone()
}

/// Whether the icon pack has a drawing for `slot`: the layout leaves room for it.
pub fn has(slot: &'static str) -> bool {
    file(slot).is_some()
}

/// Draws the drawing of `slot` as large as fits in `room`, against its bottom right
/// corner. Returns where it was drawn, `None` without a drawing.
pub fn draw(fb: &mut dyn Framebuffer, slot: &'static str, room: &Rectangle) -> Option<Rectangle> {
    draw_as(fb, slot, room, false)
}

/// [`draw`], against the bottom left corner of `room`.
pub fn draw_left(fb: &mut dyn Framebuffer, slot: &'static str, room: &Rectangle) -> Option<Rectangle> {
    draw_as(fb, slot, room, true)
}

fn draw_as(fb: &mut dyn Framebuffer, slot: &'static str, room: &Rectangle, left: bool) -> Option<Rectangle> {
    let (w, h) = (room.width(), room.height());
    if w == 0 || h == 0 {
        return None;
    }
    let mut pixmaps = PIXMAPS.lock().unwrap_or_else(|e| e.into_inner());
    let pixmap = pixmaps.entry((slot, w, h)).or_insert_with(|| {
        let path = file(slot)?;
        let pixmap = Image::open(&path).and_then(|img| {
            let (iw, ih) = img.dims();
            img.pixmap((w as f32 / iw).min(h as f32 / ih), 1)
        });
        if pixmap.is_none() {
            eprintln!("Can't load {}.", path.display());
        }
        pixmap
    }).as_ref()?;
    let x = if left { room.min.x } else { room.max.x - pixmap.width as i32 };
    let pt = pt!(x, room.max.y - pixmap.height as i32);
    let drawn = pixmap.rect() + pt;
    fb.draw_pixmap(pixmap, pt);
    if fb.inverted() {
        fb.invert_region(&drawn);
    }
    Some(drawn)
}

/// A drawing on its own, on the screen's background (beside a card rather than in it).
pub struct Art {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    slot: &'static str,
}

impl Art {
    pub fn new(rect: Rectangle, slot: &'static str) -> Art {
        Art { id: ID_FEEDER.next(), rect, children: Vec::new(), slot }
    }
}

impl View for Art {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, _fonts: &mut Fonts) {
        super::backdrop::fill(fb, &self.rect);
        draw(fb, self.slot, &self.rect);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}
