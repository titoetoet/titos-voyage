//! Painting a page straight into its pixmap: Blitz's drawing commands (`anyrender::PaintScene`)
//! blended into the page's samples (one gray byte a pixel on the Kindle), with the glyphs drawn
//! from masks rasterized once and kept from page to page (`Glyphs`).
//!
//! What a book's page is made of is drawn as it is: text, rectangles (backgrounds, borders, rules,
//! underlines) and the paths of inline SVGs. What an e-ink page has no use for is approximated:
//! a gradient is drawn with the average of its colors, a layer's clip is its bounding box and its
//! opacity applies to each thing drawn in it, box shadows and blend modes are left out. The
//! book's pictures are drawn where Blitz paints their placeholders (`resources::Placeholders`),
//! in the page's order, within its clips and at its opacity (`Pictures`).

use std::sync::Arc;
use anyrender::{Glyph, NormalizedCoord, Paint, PaintRef, PaintScene, RenderContext};
use fxhash::FxHashMap;
use kurbo::{Affine, PathEl, Point, Rect, Shape, Stroke, StrokeOpts};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use skrifa::instance::{LocationRef, NormalizedCoord as Coord, Size};
use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use crate::framebuffer::Pixmap;

/// Glyph masks kept: a few books' worth of characters at a few sizes.
const MAX_GLYPHS: usize = 4096;
/// Hinting instances kept (one per font, size and variation).
const MAX_HINTERS: usize = 32;
/// Horizontal positions of a glyph's mask within a pixel.
const SUBPIXELS: f64 = 4.0;
/// How closely curves are followed, in device pixels.
const TOLERANCE: f64 = 0.1;
/// As vello_cpu hints: vertically only, keeping the advances.
const HINTING: HintingOptions = HintingOptions {
    engine: skrifa::outline::Engine::AutoFallback,
    target: skrifa::outline::Target::Smooth {
        mode: skrifa::outline::SmoothMode::Lcd,
        symmetric_rendering: false,
        preserve_linear_metrics: true,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u64,
    index: u32,
    /// In 1/64 pixel.
    size: u32,
    id: u32,
    subpixel: u8,
    /// Synthetic italic: the skew's factor in 1/1024.
    skew: i32,
    /// A hash of the variation coordinates.
    coords: u64,
    hinted: bool,
    /// `Glyphs::embolden` in 1/1024 em.
    embolden: i32,
}

/// A glyph's coverage, placed from its origin (the pen's position on the baseline).
struct GlyphMask {
    left: i32,
    top: i32,
    width: usize,
    height: usize,
    data: Box<[u8]>,
}

/// The glyphs painted so far (kept by the engine for the whole book).
#[derive(Default)]
pub struct Glyphs {
    /// How much heavier (above 0) or lighter the glyphs are, in ems (`LayoutConfig::embolden`).
    pub embolden: f32,
    masks: FxHashMap<GlyphKey, Option<Arc<GlyphMask>>>,
    hinters: FxHashMap<(u64, u32, u32, u64), Option<Arc<HintingInstance>>>,
}

impl Glyphs {
    fn hinter(&mut self, font: &FontData, size: f32, coords: &[Coord], coords_hash: u64) -> Option<Arc<HintingInstance>> {
        let key = (font.data.id(), font.index, (size * 64.0).round() as u32, coords_hash);
        if let Some(h) = self.hinters.get(&key) {
            return h.clone();
        }
        if self.hinters.len() >= MAX_HINTERS {
            self.hinters.clear();
        }
        let hinter = FontRef::from_index(font.data.as_ref(), font.index).ok().and_then(|f| {
            HintingInstance::new(&f.outline_glyphs(), Size::new(size), LocationRef::new(coords), HINTING).ok()
        }).map(Arc::new);
        self.hinters.insert(key, hinter.clone());
        hinter
    }

    #[allow(clippy::too_many_arguments)]
    fn mask(&mut self, font: &FontData, size: f32, coords: &[Coord], coords_hash: u64, hint: bool,
            id: u32, subpixel: u8, skew: f64) -> Option<Arc<GlyphMask>> {
        let key = GlyphKey { font: font.data.id(), index: font.index, size: (size * 64.0).round() as u32, id,
                             subpixel, skew: (skew * 1024.0).round() as i32, coords: coords_hash, hinted: hint,
                             embolden: (self.embolden * 1024.0).round() as i32 };
        if let Some(m) = self.masks.get(&key) {
            return m.clone();
        }
        let hinter = if hint && skew == 0.0 { self.hinter(font, size, coords, coords_hash) } else { None };
        if self.masks.len() >= MAX_GLYPHS {
            self.masks.clear();
        }
        let mask = rasterize_glyph(font, size, coords, hinter.as_deref(), id, subpixel as f64 / SUBPIXELS, skew,
                                   key.embolden as f32 / 1024.0 * size).map(Arc::new);
        self.masks.insert(key, mask.clone());
        mask
    }
}

/// `embolden`: by how many pixels the strokes get thicker (thinner when negative): the outline
/// is stroked that wide and the stroke's coverage added to the glyph's (or taken from it), so
/// the edges stay as smooth as the font's.
#[allow(clippy::too_many_arguments)]
fn rasterize_glyph(font: &FontData, size: f32, coords: &[Coord], hinter: Option<&HintingInstance>,
                   id: u32, dx: f64, skew: f64, embolden: f32) -> Option<GlyphMask> {
    let font_ref = FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    let outlines = font_ref.outline_glyphs();
    let glyph = outlines.get(GlyphId::new(id))?;
    let settings = match hinter {
        Some(h) => DrawSettings::hinted(h, false),
        None => DrawSettings::unhinted(Size::new(size), LocationRef::new(coords)),
    };
    // Font units go up: flipped, with the skew of a synthetic italic and the subpixel offset.
    let mut pen = Pen { path: PathBuilder::new(), transform: Affine::new([1.0, 0.0, -skew, -1.0, dx, 0.0]) };
    glyph.draw(settings, &mut pen).ok()?;
    let path = pen.path.finish()?;
    let b = path.bounds();
    let grow = if embolden > 0.0 { embolden / 2.0 + 1.0 } else { 0.0 };
    let (left, top) = ((b.left() - grow).floor() as i32, (b.top() - grow).floor() as i32);
    let (right, bottom) = ((b.right() + grow).ceil() as i32, (b.bottom() + grow).ceil() as i32);
    let (width, height) = ((right - left).max(0) as u32, (bottom - top).max(0) as u32);
    let mut mask = Mask::new(width, height)?;
    let at = Transform::from_translate(-left as f32, -top as f32);
    mask.fill_path(&path, FillRule::Winding, true, at);
    if embolden.abs() >= 0.05 {
        let stroke = tiny_skia::Stroke { width: embolden.abs(), line_join: tiny_skia::LineJoin::Round,
                                         ..Default::default() };
        if let Some(outline) = path.stroke(&stroke, 1.0) {
            if let Some(mut edge) = Mask::new(width, height) {
                edge.fill_path(&outline, FillRule::Winding, true, at);
                let thicker = embolden > 0.0;
                for (d, &e) in mask.data_mut().iter_mut().zip(edge.data()) {
                    *d = if thicker { (*d).max(e) } else { d.saturating_sub(e) };
                }
            }
        }
    }
    Some(GlyphMask { left, top, width: width as usize, height: height as usize, data: mask.data().into() })
}

/// Builds a tiny-skia path, the points transformed.
struct Pen {
    path: PathBuilder,
    transform: Affine,
}

impl Pen {
    fn point(&self, x: f64, y: f64) -> (f32, f32) {
        let p = self.transform * Point::new(x, y);
        (p.x as f32, p.y as f32)
    }

    fn element(&mut self, el: PathEl) {
        match el {
            PathEl::MoveTo(p) => self.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => self.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(a, p) => self.quad_to(a.x as f32, a.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(a, b, p) => self.curve_to(a.x as f32, a.y as f32, b.x as f32, b.y as f32, p.x as f32, p.y as f32),
            PathEl::ClosePath => self.close(),
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x as f64, y as f64);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.point(x as f64, y as f64);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (cx0, cy0) = self.point(cx0 as f64, cy0 as f64);
        let (x, y) = self.point(x as f64, y as f64);
        self.path.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (cx0, cy0) = self.point(cx0 as f64, cy0 as f64);
        let (cx1, cy1) = self.point(cx1 as f64, cy1 as f64);
        let (x, y) = self.point(x as f64, y as f64);
        self.path.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

/// A rectangle of pixels, `x1` and `y1` excluded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Clip {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Clip {
    fn of(r: Rect) -> Clip {
        Clip { x0: r.x0.floor() as i32, y0: r.y0.floor() as i32, x1: r.x1.ceil() as i32, y1: r.y1.ceil() as i32 }
    }

    fn intersect(self, o: Clip) -> Clip {
        Clip { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }

    fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
}

/// A color to blend: its samples (gray, or RGB) and its opacity (0–255).
#[derive(Debug, Clone, Copy)]
struct Ink {
    rgb: [u8; 3],
    gray: u8,
    alpha: u32,
}

impl Ink {
    fn new(color: Color, alpha: f32) -> Ink {
        let c = color.to_rgba8();
        let gray = ((77 * c.r as u32 + 150 * c.g as u32 + 29 * c.b as u32 + 128) >> 8) as u8;
        let alpha = (c.a as f32 * alpha.clamp(0.0, 1.0)).round() as u32;
        Ink { rgb: [c.r, c.g, c.b], gray, alpha }
    }
}

/// `a * b / 255`, rounded.
#[inline]
fn mul255(a: u32, b: u32) -> u32 {
    let x = a * b + 128;
    (x + (x >> 8)) >> 8
}

/// A picture decoded at the size drawn: its samples, and its opacity per pixel when it has
/// transparent parts.
pub type Decoded = (Pixmap, Option<Vec<u8>>);

/// Where the pictures come from, decoded at the size they're drawn.
pub trait Pictures {
    /// Whether `color` (straight RGBA) is a picture's placeholder's
    /// (`resources::Placeholders::path`).
    fn is_picture(&self, color: [u8; 4]) -> bool;
    /// The picture whose placeholder is of `color`, at `width`×`height` pixels.
    fn picture(&mut self, color: [u8; 4], width: u32, height: u32, samples: usize) -> Option<Arc<Decoded>>;
}

/// Pictures drawn this large at most (pixels): a picture made far larger than the page, of
/// which a clip shows a part, is left out rather than decoded at that size.
const MAX_PICTURE_PIXELS: u64 = 4 * 1264 * 1680;

/// Paints into a page: `clip` is the part of it Blitz draws in (the text area).
pub struct GrayScene<'a> {
    pixmap: &'a mut Pixmap,
    glyphs: &'a mut Glyphs,
    pictures: Option<&'a mut dyn Pictures>,
    clips: Vec<Clip>,
    alphas: Vec<f32>,
    coords: Vec<Coord>,
}

impl<'a> GrayScene<'a> {
    pub fn new(pixmap: &'a mut Pixmap, glyphs: &'a mut Glyphs, clip: (u32, u32, u32, u32)) -> GrayScene<'a> {
        let page = Clip { x0: 0, y0: 0, x1: pixmap.width as i32, y1: pixmap.height as i32 };
        let clip = Clip { x0: clip.0 as i32, y0: clip.1 as i32, x1: clip.2 as i32, y1: clip.3 as i32 }.intersect(page);
        GrayScene { pixmap, glyphs, pictures: None, clips: vec![clip], alphas: vec![1.0], coords: Vec::new() }
    }

    /// Draws the pictures where their placeholders are painted.
    pub fn with_pictures(mut self, pictures: &'a mut dyn Pictures) -> GrayScene<'a> {
        self.pictures = Some(pictures);
        self
    }

    // A placeholder's picture, in the box (device pixels) it fills: true if `color` is a
    // placeholder's (drawn, or left out when it can't be).
    fn draw_picture(&mut self, color: [u8; 4], r: Rect) -> bool {
        let Some(pictures) = self.pictures.as_deref_mut() else { return false };
        if !pictures.is_picture(color) {
            return false;
        }
        let (x0, y0) = (r.x0.round() as i32, r.y0.round() as i32);
        let (w, h) = ((r.x1.round() as i32 - x0).max(1) as u32, (r.y1.round() as i32 - y0).max(1) as u32);
        let clip = Clip { x0, y0, x1: x0 + w as i32, y1: y0 + h as i32 }.intersect(*self.clips.last().unwrap());
        if clip.is_empty() || w as u64 * h as u64 > MAX_PICTURE_PIXELS {
            return true;
        }
        let samples = self.pixmap.samples;
        if let Some(decoded) = pictures.picture(color, w, h, samples) {
            let opacity = (self.alpha().clamp(0.0, 1.0) * 255.0).round() as u32;
            let (image, alpha) = &*decoded;
            blit(self.pixmap, image, alpha.as_deref(), x0, y0, clip, opacity);
        }
        true
    }

    fn clip(&self) -> Clip {
        *self.clips.last().unwrap()
    }

    // A glyph is drawn only if its baseline is in the text area: the page is cut at the top of a
    // line, and the accents above that line (Vietnamese stacks two over a letter) reach up above
    // its box, onto the page before, as the descenders of the line above reach down onto the next.
    fn on_page(&self, baseline: f64) -> bool {
        let area = self.clips[0];
        baseline >= area.y0 as f64 && baseline < area.y1 as f64
    }

    fn alpha(&self) -> f32 {
        *self.alphas.last().unwrap()
    }

    fn ink(&self, paint: PaintRef<'_>, alpha: f32) -> Option<Ink> {
        let color = match paint {
            Paint::Solid(color) => color,
            Paint::Gradient(gradient) => {
                let n = gradient.stops.len().max(1) as f32;
                let sum = gradient.stops.iter().fold([0.0f32; 4], |acc, stop| {
                    let c = stop.color.to_alpha_color::<peniko::color::Srgb>().components;
                    [acc[0] + c[0], acc[1] + c[1], acc[2] + c[2], acc[3] + c[3]]
                });
                Color::new([sum[0] / n, sum[1] / n, sum[2] / n, sum[3] / n])
            },
            _ => return None,
        };
        let ink = Ink::new(color, alpha * self.alpha());
        (ink.alpha > 0).then_some(ink)
    }

    // Blends `ink` at `coverage` (0–255) into the pixel at index `i` (of the pixel, not the sample).
    #[inline]
    fn blend(data: &mut [u8], samples: usize, i: usize, ink: &Ink, coverage: u32) {
        let a = if ink.alpha == 255 { coverage } else { mul255(coverage, ink.alpha) };
        if a == 0 {
            return;
        }
        if samples == 1 {
            let d = &mut data[i];
            *d = if a == 255 { ink.gray } else { (mul255(*d as u32, 255 - a) + mul255(ink.gray as u32, a)) as u8 };
        } else {
            let px = &mut data[3 * i..3 * i + 3];
            for (d, &c) in px.iter_mut().zip(ink.rgb.iter()) {
                *d = if a == 255 { c } else { (mul255(*d as u32, 255 - a) + mul255(c as u32, a)) as u8 };
            }
        }
    }

    // A rectangle (device pixels), its edges anti-aliased.
    fn fill_rect(&mut self, r: Rect, ink: &Ink) {
        let clip = Clip::of(r).intersect(self.clip());
        if clip.is_empty() {
            return;
        }
        let (w, samples) = (self.pixmap.width as usize, self.pixmap.samples);
        let cover = |lo: f64, hi: f64, p: i32| -> f64 {
            ((hi.min(p as f64 + 1.0) - lo.max(p as f64)).clamp(0.0, 1.0)) * 255.0
        };
        for y in clip.y0..clip.y1 {
            let cy = cover(r.y0, r.y1, y);
            for x in clip.x0..clip.x1 {
                let c = (cover(r.x0, r.x1, x) * cy / 255.0).round() as u32;
                Self::blend(&mut self.pixmap.data, samples, y as usize * w + x as usize, ink, c);
            }
        }
    }

    // Any path (device pixels), rasterized by tiny-skia in a mask of its bounds.
    fn fill_path(&mut self, elements: impl Iterator<Item = PathEl>, transform: Affine, rule: Fill, ink: &Ink) {
        let mut pen = Pen { path: PathBuilder::new(), transform };
        for el in elements {
            pen.element(el);
        }
        let Some(path) = pen.path.finish() else { return };
        let b = path.bounds();
        let clip = Clip::of(Rect::new(b.left() as f64, b.top() as f64, b.right() as f64, b.bottom() as f64))
                       .intersect(self.clip());
        if clip.is_empty() {
            return;
        }
        let (mw, mh) = ((clip.x1 - clip.x0) as u32, (clip.y1 - clip.y0) as u32);
        let Some(mut mask) = Mask::new(mw, mh) else { return };
        let rule = match rule {
            Fill::NonZero => FillRule::Winding,
            Fill::EvenOdd => FillRule::EvenOdd,
        };
        mask.fill_path(&path, rule, true, Transform::from_translate(-clip.x0 as f32, -clip.y0 as f32));
        let (w, samples) = (self.pixmap.width as usize, self.pixmap.samples);
        for (row, y) in mask.data().chunks_exact(mw as usize).zip(clip.y0..clip.y1) {
            let start = y as usize * w + clip.x0 as usize;
            for (j, &c) in row.iter().enumerate() {
                if c != 0 {
                    Self::blend(&mut self.pixmap.data, samples, start + j, ink, c as u32);
                }
            }
        }
    }

    fn fill_shape(&mut self, transform: Affine, shape: &impl Shape, rule: Fill, ink: &Ink) {
        let [a, b, c, d, _, _] = transform.as_coeffs();
        if b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0 {
            if let Some(rect) = shape.as_rect() {
                self.fill_rect(transform.transform_rect_bbox(rect), ink);
                return;
            }
        }
        self.fill_path(shape.path_elements(TOLERANCE / transform.determinant().abs().sqrt().max(1e-6)), transform, rule, ink);
    }

    /// A black hyphen of `font` with its origin at (`x`, `y`), anywhere on the page.
    pub fn draw_hyphen(&mut self, font: &FontData, size: f32, coords: &[i16], x: f64, y: f64) {
        let Ok(font_ref) = FontRef::from_index(font.data.as_ref(), font.index) else { return };
        let charmap = font_ref.charmap();
        let Some(id) = charmap.map('-').or_else(|| charmap.map('\u{2010}')) else { return };
        let coords_hash = coords.iter().fold(0xcbf29ce484222325u64, |h, &c| (h ^ c as u16 as u64).wrapping_mul(0x100000001b3));
        let sk: Vec<Coord> = coords.iter().map(|&c| Coord::from_bits(c)).collect();
        let ix = x.floor();
        let sub = ((x - ix) * SUBPIXELS).round().min(SUBPIXELS - 1.0);
        let Some(mask) = self.glyphs.mask(font, size, &sk, coords_hash, true, id.to_u32(), sub as u8, 0.0) else { return };
        let page = Clip { x0: 0, y0: 0, x1: self.pixmap.width as i32, y1: self.pixmap.height as i32 };
        self.clips.push(page);
        self.draw_mask(&mask, ix as i32, y.round() as i32, &Ink { rgb: [0, 0, 0], gray: 0, alpha: 255 });
        self.clips.pop();
    }

    fn draw_mask(&mut self, mask: &GlyphMask, x: i32, y: i32, ink: &Ink) {
        let (x0, y0) = (x + mask.left, y + mask.top);
        let clip = Clip { x0, y0, x1: x0 + mask.width as i32, y1: y0 + mask.height as i32 }.intersect(self.clip());
        if clip.is_empty() {
            return;
        }
        let (w, samples) = (self.pixmap.width as usize, self.pixmap.samples);
        let data = &mut self.pixmap.data;
        for y in clip.y0..clip.y1 {
            let src = &mask.data[(y - y0) as usize * mask.width..][(clip.x0 - x0) as usize..(clip.x1 - x0) as usize];
            let start = y as usize * w + clip.x0 as usize;
            if samples == 1 && ink.alpha == 255 && ink.gray == 0 {
                // Black text, nearly all of a book.
                for (d, &c) in data[start..start + src.len()].iter_mut().zip(src) {
                    if c != 0 {
                        *d = mul255(*d as u32, 255 - c as u32) as u8;
                    }
                }
            } else {
                for (j, &c) in src.iter().enumerate() {
                    if c != 0 {
                        Self::blend(data, samples, start + j, ink, c as u32);
                    }
                }
            }
        }
    }
}

impl RenderContext for GrayScene<'_> {}

impl PaintScene for GrayScene<'_> {
    fn reset(&mut self) {
        self.clips.truncate(1);
        self.alphas.truncate(1);
    }

    fn push_layer(&mut self, _fill: Fill, _blend: impl Into<BlendMode>, alpha: f32, transform: Affine,
                  clip: &impl Shape, _filter: Option<Arc<anyrender::Filter>>,
                  _backdrop_filter: Option<Arc<anyrender::Filter>>) {
        let clip = Clip::of(transform.transform_rect_bbox(clip.bounding_box())).intersect(self.clip());
        self.clips.push(clip);
        self.alphas.push(self.alpha() * alpha);
    }

    fn push_clip_layer(&mut self, _fill: Fill, transform: Affine, clip: &impl Shape) {
        let clip = Clip::of(transform.transform_rect_bbox(clip.bounding_box())).intersect(self.clip());
        self.clips.push(clip);
        self.alphas.push(self.alpha());
    }

    fn pop_layer(&mut self) {
        if self.clips.len() > 1 {
            self.clips.pop();
            self.alphas.pop();
        }
    }

    fn stroke<'b>(&mut self, style: &Stroke, transform: Affine, brush: impl Into<PaintRef<'b>>,
                  _brush_transform: Option<Affine>, shape: &impl Shape) {
        let Some(ink) = self.ink(brush.into(), 1.0) else { return };
        let tolerance = TOLERANCE / transform.determinant().abs().sqrt().max(1e-6);
        let outline = kurbo::stroke(shape.path_elements(tolerance), style, &StrokeOpts::default(), tolerance);
        self.fill_path(outline.elements().iter().copied(), transform, Fill::NonZero, &ink);
    }

    fn fill<'b>(&mut self, style: Fill, transform: Affine, brush: impl Into<PaintRef<'b>>,
                _brush_transform: Option<Affine>, shape: &impl Shape) {
        let brush = brush.into();
        if let (Paint::Solid(color), true) = (&brush, self.pictures.is_some()) {
            let c = color.to_rgba8();
            if self.draw_picture([c.r, c.g, c.b, c.a], transform.transform_rect_bbox(shape.bounding_box())) {
                return;
            }
        }
        let Some(ink) = self.ink(brush, 1.0) else { return };
        self.fill_shape(transform, shape, style, &ink);
    }

    fn draw_glyphs<'b, 's: 'b>(&'s mut self, font: &'b FontData, font_size: f32, hint: bool,
                               normalized_coords: &'b [NormalizedCoord], _embolden: kurbo::Vec2,
                               style: impl Into<StyleRef<'b>>, brush: impl Into<PaintRef<'b>>,
                               brush_alpha: f32, transform: Affine, glyph_transform: Option<Affine>,
                               glyphs: impl Iterator<Item = Glyph> + Clone) {
        let Some(ink) = self.ink(brush.into(), brush_alpha) else { return };
        if let StyleRef::Stroke(_) = style.into() {
            // Outlined text isn't something books do; drawn filled.
        }
        let [a, b, c, d, e, f] = transform.as_coeffs();
        let skew = glyph_transform.map_or(0.0, |g| g.as_coeffs()[2]);
        let simple = b == 0.0 && c == 0.0 && a == d && a > 0.0
                     && glyph_transform.is_none_or(|g| { let k = g.as_coeffs(); k[0] == 1.0 && k[1] == 0.0 && k[3] == 1.0 });
        self.coords.clear();
        self.coords.extend(normalized_coords.iter().map(|&c| Coord::from_bits(c)));
        let coords_hash = normalized_coords.iter().fold(0xcbf29ce484222325u64, |h, &c| (h ^ c as u16 as u64).wrapping_mul(0x100000001b3));
        let coords = std::mem::take(&mut self.coords);
        if simple {
            let size = font_size * a as f32;
            for glyph in glyphs {
                let gx = a * glyph.x as f64 + e;
                let gy = d * glyph.y as f64 + f;
                if !self.on_page(gy) {
                    continue;
                }
                let ix = gx.floor();
                let mut sub = ((gx - ix) * SUBPIXELS).round();
                let mut ix = ix as i32;
                if sub >= SUBPIXELS {
                    sub = 0.0;
                    ix += 1;
                }
                let Some(mask) = self.glyphs.mask(font, size, &coords, coords_hash, hint, glyph.id, sub as u8, skew) else { continue };
                self.draw_mask(&mask, ix, gy.round() as i32, &ink);
            }
        } else {
            // Rotated or stretched text: each glyph's outline as a path.
            let Ok(font_ref) = FontRef::from_index(font.data.as_ref(), font.index) else { self.coords = coords; return };
            let outlines = font_ref.outline_glyphs();
            for glyph in glyphs {
                if !self.on_page((transform * Point::new(glyph.x as f64, glyph.y as f64)).y) {
                    continue;
                }
                let Some(outline) = outlines.get(GlyphId::new(glyph.id)) else { continue };
                let mut pen = Pen { path: PathBuilder::new(), transform: Affine::IDENTITY };
                let settings = DrawSettings::unhinted(Size::new(font_size), LocationRef::new(&coords));
                if outline.draw(settings, &mut pen).is_err() {
                    continue;
                }
                let Some(path) = pen.path.finish() else { continue };
                let elements: Vec<PathEl> = path.segments().map(|s| match s {
                    tiny_skia::PathSegment::MoveTo(p) => PathEl::MoveTo(Point::new(p.x as f64, p.y as f64)),
                    tiny_skia::PathSegment::LineTo(p) => PathEl::LineTo(Point::new(p.x as f64, p.y as f64)),
                    tiny_skia::PathSegment::QuadTo(a, p) => PathEl::QuadTo(Point::new(a.x as f64, a.y as f64), Point::new(p.x as f64, p.y as f64)),
                    tiny_skia::PathSegment::CubicTo(a, b, p) => PathEl::CurveTo(Point::new(a.x as f64, a.y as f64), Point::new(b.x as f64, b.y as f64), Point::new(p.x as f64, p.y as f64)),
                    tiny_skia::PathSegment::Close => PathEl::ClosePath,
                }).collect();
                let at = transform * Affine::translate((glyph.x as f64, glyph.y as f64))
                         * glyph_transform.unwrap_or_default() * Affine::FLIP_Y;
                self.fill_path(elements.into_iter(), at, Fill::NonZero, &ink);
            }
        }
        self.coords = coords;
    }

    fn draw_box_shadow(&mut self, _transform: Affine, _rect: Rect, _brush: Color, _radius: f64, _std_dev: f64) {}
}

/// Draws `src` on `dst` at (`x0`, `y0`), within `clip`, over what's there where `alpha` (per
/// pixel of `src`) or `opacity` (0–255, all of it) says it's transparent.
pub(super) fn blit(dst: &mut Pixmap, src: &Pixmap, alpha: Option<&[u8]>, x0: i32, y0: i32, clip: Clip, opacity: u32) {
    let page = Clip { x0: 0, y0: 0, x1: dst.width as i32, y1: dst.height as i32 };
    let clip = clip.intersect(page).intersect(Clip { x0, y0, x1: x0 + src.width as i32, y1: y0 + src.height as i32 });
    if clip.is_empty() || opacity == 0 {
        return;
    }
    let samples = dst.samples;
    let luma = |s: &[u8]| ((77 * s[0] as u32 + 150 * s[1] as u32 + 29 * s[2] as u32 + 128) >> 8) as u8;
    for dy in clip.y0..clip.y1 {
        let sy = (dy - y0) as usize;
        for dx in clip.x0..clip.x1 {
            let i = sy * src.width as usize + (dx - x0) as usize;
            let s = &src.data[src.samples * i..src.samples * (i + 1)];
            let d = samples * (dy as usize * dst.width as usize + dx as usize);
            let a = alpha.map_or(255, |alpha| alpha[i] as u32);
            let a = if opacity == 255 { a } else { mul255(a, opacity) };
            if a == 0 {
                continue;
            }
            for k in 0..samples {
                let c = if src.samples == samples { s[k] } else if src.samples == 1 { s[0] } else { luma(s) };
                dst.data[d + k] = if a == 255 { c } else { (mul255(c as u32, a) + mul255(dst.data[d + k] as u32, 255 - a)) as u8 };
            }
        }
    }
}
