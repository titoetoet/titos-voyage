pub mod image;
pub mod transform;

use anyhow::Error;
use crate::geom::{Point, Rectangle, surface_area, nearest_segment_point, lerp};
use crate::geom::{CornerSpec, BorderSpec, ColorSource, Vec2};
use crate::color::{Color, BLACK, WHITE};

pub use self::image::Pixmap;

#[derive(Debug, Copy, Clone)]
pub struct Display {
    pub dims: (u32, u32),
    pub rotation: i8,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub enum UpdateMode {
    Gui,
    Partial,
    Full,
    Fast,
    FastMono,
}

pub trait Framebuffer {
    fn set_pixel(&mut self, x: u32, y: u32, color: Color);
    fn set_blended_pixel(&mut self, x: u32, y: u32, color: Color, alpha: f32);
    fn invert_region(&mut self, rect: &Rectangle);
    fn shift_region(&mut self, rect: &Rectangle, drift: u8);
    fn update(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error>;
    fn wait(&self, token: u32) -> Result<i32, Error>;
    fn save(&self, path: &str) -> Result<(), Error>;
    fn set_rotation(&mut self, n: i8) -> Result<(u32, u32), Error>;
    fn set_monochrome(&mut self, enable: bool);
    fn set_dithered(&mut self, enable: bool);
    fn set_inverted(&mut self, enable: bool);
    fn monochrome(&self) -> bool;
    fn dithered(&self) -> bool;
    fn inverted(&self) -> bool;
    fn width(&self) -> u32;
    fn height(&self) -> u32;

    fn toggle_inverted(&mut self) {
        self.set_inverted(!self.inverted());
    }

    fn toggle_monochrome(&mut self) {
        self.set_monochrome(!self.monochrome());
    }

    fn toggle_dithered(&mut self) {
        self.set_dithered(!self.dithered());
    }

    fn rotation(&self) -> i8 {
        0
    }

    fn dims(&self) -> (u32, u32) {
        (self.width(), self.height())
    }

    fn rect(&self) -> Rectangle {
        let (width, height) = self.dims();
        rect![0, 0, width as i32, height as i32]
    }

    fn clear(&mut self, color: Color) {
        let rect = self.rect();
        self.draw_rectangle(&rect, color);
    }

    fn draw_rectangle(&mut self, rect: &Rectangle, color: Color) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                self.set_pixel(x as u32, y as u32, color);
            }
        }
    }

    fn draw_blended_rectangle(&mut self, rect: &Rectangle, color: Color, alpha: f32) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                self.set_blended_pixel(x as u32, y as u32, color, alpha);
            }
        }
    }

    fn draw_rectangle_outline(&mut self, rect: &Rectangle, border: &BorderSpec) {
        let BorderSpec { thickness: border_thickness,
                         color: border_color } = *border;
        self.draw_rectangle(&rect![rect.min.x, rect.min.y,
                                   rect.max.x - border_thickness as i32,
                                   rect.min.y + border_thickness as i32],
                            border_color);
        self.draw_rectangle(&rect![rect.max.x - border_thickness as i32, rect.min.y,
                                   rect.max.x, rect.max.y - border_thickness as i32],
                            border_color);
        self.draw_rectangle(&rect![rect.min.x + border_thickness as i32,
                                   rect.max.y - border_thickness as i32,
                                   rect.max.x, rect.max.y],
                            border_color);
        self.draw_rectangle(&rect![rect.min.x, rect.min.y + border_thickness as i32,
                                   rect.min.x + border_thickness as i32,
                                   rect.max.y],
                            border_color);
    }

    fn draw_pixmap(&mut self, pixmap: &Pixmap, pt: Point) {
        for y in 0..pixmap.height {
            for x in 0..pixmap.width {
                let px = x + pt.x as u32;
                let py = y + pt.y as u32;
                let color = pixmap.get_pixel(x, y);
                self.set_pixel(px, py, color);
            }
        }
    }

    fn draw_framed_pixmap(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let px = x - rect.min.x + pt.x;
                let py = y - rect.min.y + pt.y;
                let color = pixmap.get_pixel(x as u32, y as u32);
                self.set_pixel(px as u32, py as u32, color);
            }
        }
    }

    fn draw_framed_pixmap_contrast(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point, exponent: f32, gray: f32) {
        if (exponent - 1.0).abs() < f32::EPSILON {
            self.draw_framed_pixmap(pixmap, rect, pt);
            return;
        }
        let rem_gray = 255.0 - gray;
        let inv_exponent = 1.0 / exponent;
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let px = x - rect.min.x + pt.x;
                let py = y - rect.min.y + pt.y;
                let raw_color = pixmap.get_pixel(x as u32, y as u32);
                let color = raw_color.apply(|comp| {
                    let c = comp as f32;
                    if c < gray {
                        (gray * (c / gray).powf(exponent)) as u8
                    } else if c > gray {
                        (gray + rem_gray * ((c - gray) / rem_gray).powf(inv_exponent)) as u8
                    } else {
                        gray as u8
                    }
                });
                self.set_pixel(px as u32, py as u32, color);
            }
        }
    }

    /// Titos: draws `pixmap` with each component mapped through `lut`.
    fn draw_framed_pixmap_lut(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point, lut: &[u8; 256]) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let px = x - rect.min.x + pt.x;
                let py = y - rect.min.y + pt.y;
                let color = pixmap.get_pixel(x as u32, y as u32).apply(|c| lut[c as usize]);
                self.set_pixel(px as u32, py as u32, color);
            }
        }
    }

    fn draw_framed_pixmap_halftone(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let px = x - rect.min.x + pt.x;
                let py = y - rect.min.y + pt.y;
                let source_color = pixmap.get_pixel(x as u32, y as u32);
                let color = if source_color == BLACK {
                    BLACK
                } else if source_color == WHITE {
                    WHITE
                } else {
                    transform::transform_dither_g2(x as u32, y as u32, source_color)
                };
                self.set_pixel(px as u32, py as u32, color);
            }
        }
    }

    /// Blends `color` with the coverage values of `mask` (`width` × `height`, 255: opaque).
    fn draw_alpha_mask(&mut self, mask: &[u8], width: u32, height: u32, pt: Point, color: Color) {
        for y in 0..height {
            for x in 0..width {
                // A mask shorter than its size covers nothing past its end.
                let Some(&a) = mask.get(y as usize * width as usize + x as usize) else { return };
                self.set_blended_pixel((pt.x + x as i32) as u32, (pt.y + y as i32) as u32, color, a as f32 / 255.0);
            }
        }
    }

    fn draw_blended_pixmap(&mut self, pixmap: &Pixmap, pt: Point, color: Color) {
        for y in 0..pixmap.height {
            for x in 0..pixmap.width {
                let px = x + pt.x as u32;
                let py = y + pt.y as u32;
                let alpha = (255.0 - pixmap.get_pixel(x, y).gray() as f32) / 255.0;
                self.set_blended_pixel(px as u32, py as u32, color, alpha);
            }
        }
    }

    fn draw_rounded_rectangle(&mut self, rect: &Rectangle, corners: &CornerSpec, color: Color) {
        let (nw, ne, se, sw) = match *corners {
            CornerSpec::Uniform(v) => (v, v, v, v),
            CornerSpec::North(v) => (v, v, 0, 0),
            CornerSpec::East(v) => (0, v, v, 0),
            CornerSpec::South(v) => (0, 0, v, v),
            CornerSpec::West(v) => (v, 0, 0, v),
            CornerSpec::Detailed {
                north_west,
                north_east,
                south_east,
                south_west
            } => (north_west, north_east, south_east, south_west),
        };
        let nw_c = rect.min + nw;
        let ne_c = pt!(rect.max.x - ne, rect.min.y + ne);
        let se_c = rect.max - se;
        let sw_c = pt!(rect.min.x + sw, rect.max.y - sw);
        // Titos: the rows without corners are a plain rectangle (fast on the Kindle):
        // only the corner rows are drawn pixel by pixel.
        let (y0, y1) = (rect.min.y + nw.max(ne), rect.max.y - se.max(sw));
        if y0 < y1 {
            self.draw_rectangle(&rect![rect.min.x, y0, rect.max.x, y1], color);
        }
        for y in rect.min.y..rect.max.y {
            if y >= y0 && y < y1 {
                continue;
            }
            // Between the corners, the row is straight: one rectangle, the arcs pixel by pixel.
            let (a, b) = straight_span(rect, y, nw_c, ne_c, se_c, sw_c);
            if a < b {
                self.draw_rectangle(&rect![a, y, b, y + 1], color);
            }
            // The opaque pixels of the arcs go out a run at a time, the ones outside not at all.
            let mut run = OpaqueRun::default();
            for x in (rect.min.x..a.max(rect.min.x)).chain(b.min(rect.max.x).max(a)..rect.max.x) {
                let mut alpha = 1.0;
                let mut pole = None;
                if x < nw_c.x && y < nw_c.y {
                    pole = Some((nw_c, nw));
                } else if x >= ne_c.x && y < ne_c.y {
                    pole = Some((ne_c, ne));
                } else if x >= se_c.x && y >= se_c.y {
                    pole = Some((se_c, se));
                } else if x < sw_c.x && y >= sw_c.y {
                    pole = Some((sw_c, sw));
                }
                if let Some((center, radius)) = pole {
                    let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                    alpha = disk_coverage(v, radius as f32);
                }
                if alpha >= 1.0 {
                    if let Some(done) = run.push(x) {
                        self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
                    }
                    continue;
                }
                if let Some(done) = run.take() {
                    self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
                }
                if alpha > 0.0 {
                    self.set_blended_pixel(x as u32, y as u32, color, alpha);
                }
            }
            if let Some(done) = run.take() {
                self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
            }
        }
    }

    fn draw_rounded_rectangle_with_border(&mut self, rect: &Rectangle, corners: &CornerSpec, border: &BorderSpec, color: &dyn ColorSource) {
        let (nw, ne, se, sw) = match *corners {
            CornerSpec::Uniform(v) => (v, v, v, v),
            CornerSpec::North(v) => (v, v, 0, 0),
            CornerSpec::East(v) => (0, v, v, 0),
            CornerSpec::South(v) => (0, 0, v, v),
            CornerSpec::West(v) => (v, 0, 0, v),
            CornerSpec::Detailed {
                north_west,
                north_east,
                south_east,
                south_west
            } => (north_west, north_east, south_east, south_west),
        };

        let BorderSpec { thickness: border_thickness,
                         color: border_color } = *border;
        let nw_c = rect.min + nw;
        let ne_c = pt!(rect.max.x - ne, rect.min.y + ne);
        let se_c = rect.max - se;
        let sw_c = pt!(rect.min.x + sw, rect.max.y - sw);

        // Titos: with a uniform fill, the rows without corners are three plain rectangles
        // (border, inside, border): only the corner rows are drawn pixel by pixel.
        let bt = border_thickness as i32;
        let (mut y0, mut y1) = (0, 0);
        if let Some(fill) = color.uniform() {
            y0 = rect.min.y + nw.max(ne).max(bt);
            y1 = rect.max.y - se.max(sw).max(bt);
            if y0 < y1 && rect.width() as i32 > 2 * bt {
                self.draw_rectangle(&rect![rect.min.x, y0, rect.min.x + bt, y1], border_color);
                self.draw_rectangle(&rect![rect.min.x + bt, y0, rect.max.x - bt, y1], fill);
                self.draw_rectangle(&rect![rect.max.x - bt, y0, rect.max.x, y1], border_color);
            } else {
                y1 = y0;
            }
        }

        let uniform = color.uniform();
        for y in rect.min.y..rect.max.y {
            if y >= y0 && y < y1 {
                continue;
            }
            // With a uniform fill, the straight part of the row (border or fill) is one rectangle.
            let (mut a, mut b) = (rect.min.x, rect.min.x);
            if let Some(fill) = uniform {
                let (l, r) = straight_span(rect, y, nw_c, ne_c, se_c, sw_c);
                let border_row = y < rect.min.y + bt || y >= rect.max.y - bt;
                (a, b) = if border_row { (l, r) } else { (l.max(rect.min.x + bt), r.min(rect.max.x - bt)) };
                if a < b {
                    self.draw_rectangle(&rect![a, y, b, y + 1], if border_row { border_color } else { fill });
                } else {
                    (a, b) = (rect.min.x, rect.min.x);
                }
            }
            for x in (rect.min.x..a).chain(b.max(a)..rect.max.x) {
                let mut alpha = 1.0;
                let mut pole = None;
                let mut color = color.color(x, y);
                if x < nw_c.x && y < nw_c.y {
                    pole = Some((nw_c, nw));
                } else if x >= ne_c.x && y < ne_c.y {
                    pole = Some((ne_c, ne));
                } else if x >= se_c.x && y >= se_c.y {
                    pole = Some((se_c, se));
                } else if x < sw_c.x && y >= sw_c.y {
                    pole = Some((sw_c, sw));
                }
                if let Some((center, radius)) = pole {
                    let small_radius = radius - border_thickness as i32;
                    let mid_radius = 0.5 * (radius as f32 + small_radius as f32);
                    let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                    // Squared distances first: no square root for the pixels well outside
                    // the corner (nothing to draw) or well inside the border (the fill),
                    // and an angle only for the ones the two arcs cross.
                    let d2 = v.x * v.x + v.y * v.y;
                    let (outer, inner) = (radius as f32 + RING, small_radius as f32 - RING);
                    if d2 > outer * outer {
                        continue;
                    }
                    if inner > 0.0 && d2 < inner * inner {
                        color = color.lerp(border_color, 0.0);
                    } else {
                        let dist = v.length();
                        if dist < mid_radius {
                            let delta_dist = small_radius as f32 - dist;
                            alpha = boundary_coverage(delta_dist, v);
                            color = color.lerp(border_color, alpha);
                            alpha = 1.0;
                        } else {
                            let delta_dist = dist - radius as f32;
                            color = border_color;
                            alpha = boundary_coverage(delta_dist, v);
                        }
                    }
                } else if x < rect.min.x + border_thickness as i32 ||
                          x >= rect.max.x - border_thickness as i32 ||
                          y < rect.min.y + border_thickness as i32 ||
                          y >= rect.max.y - border_thickness as i32 {
                    color = border_color;
                }
                if alpha > 0.0 {
                    self.set_blended_pixel(x as u32, y as u32, color, alpha);
                }
            }
        }
    }

    fn draw_triangle(&mut self, triangle: &[Point], color: Color) {
        let mut x_min = ::std::i32::MAX;
        let mut x_max = ::std::i32::MIN;
        let mut y_min = ::std::i32::MAX;
        let mut y_max = ::std::i32::MIN;

        for p in triangle.iter() {
            if p.x < x_min {
                x_min = p.x;
            }
            if p.x > x_max {
                x_max = p.x;
            }
            if p.y < y_min {
                y_min = p.y;
            }
            if p.y > y_max {
                y_max = p.y;
            }
        }

        x_max += 1;
        y_max += 1;

        let mut a: Vec2 = triangle[0].into();
        let mut b: Vec2 = triangle[1].into();
        let mut c: Vec2 = triangle[2].into();

        a += 0.5;
        b += 0.5;
        c += 0.5;

        let ab = b - a;
        let ac = c - a;
        let bc = c - b;

        for y in y_min..y_max {
            for x in x_min..x_max {
                let p = vec2!(x as f32 + 0.5, y as f32 + 0.5);
                let ap = p - a;
                let bp = p - b;

                let s_ab = ab.cross(ap).is_sign_positive();
                let inside = ac.cross(ap).is_sign_positive() != s_ab &&
                             bc.cross(bp).is_sign_positive() == s_ab;

                let mut dmin = ::std::f32::MAX;
                let mut nearest = None;

                for &(u, v) in &[(a, b), (b, c), (a, c)] {
                    let (n, _) = nearest_segment_point(p, u, v);
                    let d = (n - p).length();
                    if d < dmin {
                        dmin = d;
                        nearest = Some(n);
                    }
                }

                if let Some(n) = nearest {
                    let angle = (n - p).angle();
                    let delta_dist = if inside { -dmin } else { dmin };
                    let alpha = surface_area(delta_dist, angle);
                    self.set_blended_pixel(x as u32, y as u32, color, alpha);
                }
            }
        }
    }

    fn draw_disk(&mut self, center: Point, radius: i32, color: Color) {
        let rect = Rectangle::from_disk(center, radius);

        for y in rect.min.y..rect.max.y {
            let mut run = OpaqueRun::default();
            for x in rect.min.x..rect.max.x {
                let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                let alpha = disk_coverage(v, radius as f32);
                if alpha >= 1.0 {
                    if let Some(done) = run.push(x) {
                        self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
                    }
                    continue;
                }
                if let Some(done) = run.take() {
                    self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
                }
                if alpha > 0.0 {
                    self.set_blended_pixel(x as u32, y as u32, color, alpha);
                }
            }
            if let Some(done) = run.take() {
                self.draw_rectangle(&rect![done.0, y, done.1, y + 1], color);
            }
        }
    }

    fn draw_segment(&mut self, start: Point, end: Point, start_radius: f32, end_radius: f32, color: Color) {
        let rect = Rectangle::from_segment(start, end, start_radius.ceil() as i32, end_radius.ceil() as i32);
        let a = vec2!(start.x as f32, start.y as f32) + 0.5;
        let b = vec2!(end.x as f32, end.y as f32) + 0.5;

        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let p = vec2!(x as f32, y as f32) + 0.5;
                let (n, t) = nearest_segment_point(p, a, b);
                let radius = lerp(start_radius, end_radius, t);
                if (n - p).length() <= radius {
                    self.set_pixel(x as u32, y as u32, color);
                }
            }
        }
    }
}

// How far from an arc, in pixels, a pixel's center may be for the arc to cross the pixel
// (half its diagonal, `surface_area`), and a little more: nearer than that, the coverage is
// computed as it always was; farther, it's 0 or 1 whatever the rounding of the comparison.
const RING: f32 = std::f32::consts::SQRT_2 / 2.0 + 0.01;

// `surface_area(dist, v.angle())`: the angle (an `atan2`) is only needed, and computed, for a
// pixel the boundary crosses.
fn boundary_coverage(dist: f32, v: Vec2) -> f32 {
    if dist.abs() > RING {
        if dist.is_sign_positive() { 0.0 } else { 1.0 }
    } else {
        surface_area(dist, v.angle())
    }
}

// How much of the pixel whose center is at `v` from the center of a disk of this `radius`
// the disk covers: `surface_area(v.length() - radius, v.angle())`, with squared distances
// first. Only the pixels of the ring the circle crosses pay for a square root and an `atan2`:
// a corner of radius r has about r² pixels and 1.4 r of those.
fn disk_coverage(v: Vec2, radius: f32) -> f32 {
    let d2 = v.x * v.x + v.y * v.y;
    let (outer, inner) = (radius + RING, radius - RING);
    if d2 > outer * outer {
        return 0.0;
    }
    if inner > 0.0 && d2 < inner * inner {
        return 1.0;
    }
    surface_area(v.length() - radius, v.angle())
}

// The opaque pixels of a row, gathered into runs `[start, end)`: each is one rectangle.
#[derive(Default)]
struct OpaqueRun(Option<(i32, i32)>);

impl OpaqueRun {
    // Adds the pixel `x`. Returns the run before it, when `x` doesn't follow it.
    fn push(&mut self, x: i32) -> Option<(i32, i32)> {
        match self.0 {
            Some((start, end)) if end == x => {
                self.0 = Some((start, x + 1));
                None
            },
            previous => {
                self.0 = Some((x, x + 1));
                previous
            },
        }
    }

    fn take(&mut self) -> Option<(i32, i32)> {
        self.0.take()
    }
}

// The part of row `y` of a rounded `rect` outside the corners (centers `*_c`): [a, b).
fn straight_span(rect: &Rectangle, y: i32, nw_c: Point, ne_c: Point, se_c: Point, sw_c: Point) -> (i32, i32) {
    let a = if y < nw_c.y { nw_c.x } else if y >= sw_c.y { sw_c.x } else { rect.min.x };
    let b = if y < ne_c.y { ne_c.x } else if y >= se_c.y { se_c.x } else { rect.max.x };
    (a.max(rect.min.x), b.min(rect.max.x))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{Color, GRAY07};
    use crate::geom::surface_area;

    // Reads past a pixmap's edges, or of one without data, are white, not another row's
    // pixel or a panic (an abort in the apps).
    #[test]
    fn pixels_outside_a_pixmap_are_white() {
        let mut gray = Pixmap::new(4, 3, 1);
        gray.set_pixel(0, 1, BLACK);
        gray.set_pixel(3, 2, BLACK);
        assert_eq!(gray.get_pixel(0, 1), BLACK);
        assert_eq!(gray.get_pixel(3, 2), BLACK);
        // (4, 0) would be (0, 1) one row down.
        assert_eq!(gray.get_pixel(4, 0), WHITE);
        assert_eq!(gray.get_pixel(0, 3), WHITE);
        assert_eq!(gray.get_pixel(u32::MAX, u32::MAX), WHITE);

        let mut rgb = Pixmap::new(4, 3, 3);
        rgb.set_pixel(3, 2, BLACK);
        assert_eq!(rgb.get_pixel(3, 2).gray(), 0);
        assert_eq!(rgb.get_pixel(4, 2), WHITE);
        assert_eq!(rgb.get_pixel(3, 3), WHITE);

        assert_eq!(Pixmap::empty(4, 3, 1).get_pixel(1, 1), WHITE);
        gray.data.truncate(5);
        assert_eq!(gray.get_pixel(0, 1), BLACK);
        assert_eq!(gray.get_pixel(1, 1), WHITE);
        rgb.data.truncate(35);
        assert_eq!(rgb.get_pixel(3, 2), WHITE);
    }

    // A pixmap without data, or a mask shorter than its size, draws nothing and leaves the
    // rest alone, through the trait's own loops and through Pixmap's.
    #[test]
    fn short_sources_draw_nothing() {
        let blank = Pixmap::new(8, 8, 1);
        for samples in [1, 3] {
            let mut fb = Pixmap::new(8, 8, samples);
            let before = fb.data.clone();
            let empty = Pixmap::empty(4, 4, 1);
            fb.draw_blended_pixmap(&empty, pt!(2, 2), BLACK);
            fb.draw_pixmap(&empty, pt!(2, 2));
            fb.draw_framed_pixmap(&blank, &rect![6, 6, 12, 12], pt!(0, 0));
            assert_eq!(fb.data, before);

            // 4 × 4 asked for, 6 values given: the first row and half of the second.
            fb.draw_alpha_mask(&[255; 6], 4, 4, pt!(2, 2), BLACK);
            let black: Vec<(u32, u32)> = (0..8).flat_map(|y| (0..8).map(move |x| (x, y)))
                                               .filter(|&(x, y)| fb.get_pixel(x, y).gray() == 0).collect();
            assert_eq!(black, [(2, 2), (3, 2), (4, 2), (5, 2), (2, 3), (3, 3)]);
        }
    }

    // The corners as they were drawn before the squared distances: every pixel of the
    // rectangle, an `atan2` and a `hypot` for each pixel of a corner, blended whatever the
    // coverage.
    fn radii(corners: &CornerSpec) -> (i32, i32, i32, i32) {
        match *corners {
            CornerSpec::Uniform(v) => (v, v, v, v),
            CornerSpec::North(v) => (v, v, 0, 0),
            CornerSpec::East(v) => (0, v, v, 0),
            CornerSpec::South(v) => (0, 0, v, v),
            CornerSpec::West(v) => (v, 0, 0, v),
            CornerSpec::Detailed { north_west, north_east, south_east, south_west } => (north_west, north_east, south_east, south_west),
        }
    }

    fn pole(rect: &Rectangle, corners: &CornerSpec, x: i32, y: i32) -> Option<(Point, i32)> {
        let (nw, ne, se, sw) = radii(corners);
        let nw_c = rect.min + nw;
        let ne_c = pt!(rect.max.x - ne, rect.min.y + ne);
        let se_c = rect.max - se;
        let sw_c = pt!(rect.min.x + sw, rect.max.y - sw);
        if x < nw_c.x && y < nw_c.y {
            Some((nw_c, nw))
        } else if x >= ne_c.x && y < ne_c.y {
            Some((ne_c, ne))
        } else if x >= se_c.x && y >= se_c.y {
            Some((se_c, se))
        } else if x < sw_c.x && y >= sw_c.y {
            Some((sw_c, sw))
        } else {
            None
        }
    }

    fn old_rounded_rectangle(fb: &mut Pixmap, rect: &Rectangle, corners: &CornerSpec, color: Color) {
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let mut alpha = 1.0;
                if let Some((center, radius)) = pole(rect, corners, x, y) {
                    let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                    alpha = surface_area(v.length() - radius as f32, v.angle());
                }
                fb.set_blended_pixel(x as u32, y as u32, color, alpha);
            }
        }
    }

    fn old_rounded_rectangle_with_border(fb: &mut Pixmap, rect: &Rectangle, corners: &CornerSpec, border: &BorderSpec,
                                         color: &dyn ColorSource) {
        let BorderSpec { thickness: border_thickness, color: border_color } = *border;
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let mut alpha = 1.0;
                let mut color = color.color(x, y);
                if let Some((center, radius)) = pole(rect, corners, x, y) {
                    let small_radius = radius - border_thickness as i32;
                    let mid_radius = 0.5 * (radius as f32 + small_radius as f32);
                    let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                    let angle = v.angle();
                    let dist = v.length();
                    if dist < mid_radius {
                        let delta_dist = small_radius as f32 - dist;
                        alpha = surface_area(delta_dist, angle);
                        color = color.lerp(border_color, alpha);
                        alpha = 1.0;
                    } else {
                        let delta_dist = dist - radius as f32;
                        color = border_color;
                        alpha = surface_area(delta_dist, angle);
                    }
                } else if x < rect.min.x + border_thickness as i32 ||
                          x >= rect.max.x - border_thickness as i32 ||
                          y < rect.min.y + border_thickness as i32 ||
                          y >= rect.max.y - border_thickness as i32 {
                    color = border_color;
                }
                fb.set_blended_pixel(x as u32, y as u32, color, alpha);
            }
        }
    }

    fn old_disk(fb: &mut Pixmap, center: Point, radius: i32, color: Color) {
        let rect = Rectangle::from_disk(center, radius);
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let v = vec2!((x - center.x) as f32, (y - center.y) as f32) + 0.5;
                let alpha = surface_area(v.length() - radius as f32, v.angle());
                fb.set_blended_pixel(x as u32, y as u32, color, alpha);
            }
        }
    }

    // Not a plain background: a blended pixel shows what was under it.
    fn canvas(samples: usize) -> Pixmap {
        let mut fb = Pixmap::new(260, 200, samples);
        for y in 0..200 {
            for x in 0..260 {
                fb.set_pixel(x, y, Color::Gray(((x * 7 + y * 13) % 256) as u8));
            }
        }
        fb
    }

    fn corner_specs(r: i32) -> Vec<CornerSpec> {
        vec![CornerSpec::Uniform(r), CornerSpec::North(r), CornerSpec::East(r), CornerSpec::South(r), CornerSpec::West(r),
             CornerSpec::Detailed { north_west: r, north_east: r / 2, south_east: 0, south_west: r / 3 }]
    }

    const RADII: [i32; 12] = [0, 1, 2, 3, 4, 5, 8, 13, 21, 34, 50, 90];

    #[test]
    fn rounded_rectangles_as_before() {
        for samples in [1, 3] {
            for r in RADII {
                for (rect, color) in [(rect![20, 10, 240, 190], BLACK), (rect![31, 17, 229, 198], GRAY07)] {
                    for corners in corner_specs(r) {
                        let (mut old, mut new) = (canvas(samples), canvas(samples));
                        old_rounded_rectangle(&mut old, &rect, &corners, color);
                        new.draw_rounded_rectangle(&rect, &corners, color);
                        assert!(old.data == new.data, "radius {} {:?} in {}, {} samples", r, corners, rect, samples);
                    }
                }
            }
        }
    }

    #[test]
    fn bordered_rounded_rectangles_as_before() {
        let gradient = |x: i32, y: i32| Color::Gray(((x + 2 * y) % 256) as u8);
        for samples in [1, 3] {
            for r in RADII {
                for thickness in [1, 2, 3, 7] {
                    let border = BorderSpec { thickness, color: BLACK };
                    let rect = rect![20, 10, 240, 190];
                    for corners in corner_specs(r) {
                        for uniform in [true, false] {
                            let (mut old, mut new) = (canvas(samples), canvas(samples));
                            if uniform {
                                old_rounded_rectangle_with_border(&mut old, &rect, &corners, &border, &WHITE);
                                new.draw_rounded_rectangle_with_border(&rect, &corners, &border, &WHITE);
                            } else {
                                old_rounded_rectangle_with_border(&mut old, &rect, &corners, &border, &gradient);
                                new.draw_rounded_rectangle_with_border(&rect, &corners, &border, &gradient);
                            }
                            assert!(old.data == new.data, "radius {} border {} {:?}, uniform {}, {} samples",
                                    r, thickness, corners, uniform, samples);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn disks_as_before() {
        for samples in [1, 3] {
            for r in [0, 1, 2, 3, 4, 5, 8, 13, 21, 34, 50, 90] {
                let (mut old, mut new) = (canvas(samples), canvas(samples));
                old_disk(&mut old, pt!(128, 99), r, BLACK);
                new.draw_disk(pt!(128, 99), r, BLACK);
                assert!(old.data == new.data, "radius {}, {} samples", r, samples);
            }
        }
    }

    // Away from the ring the circle crosses, no trigonometry and the same answer.
    #[test]
    fn coverage_without_trigonometry() {
        for radius in [1.0f32, 2.0, 7.0, 30.0, 400.0] {
            for i in 0..2000 {
                let v = vec2!((i % 97) as f32 * radius / 60.0 + 0.5, (i / 97) as f32 * radius / 14.0 + 0.5);
                assert_eq!(disk_coverage(v, radius), surface_area(v.length() - radius, v.angle()), "{:?} {}", v, radius);
                let dist = v.length() - radius;
                assert_eq!(boundary_coverage(dist, v), surface_area(dist, v.angle()));
            }
        }
    }

    #[test]
    fn opaque_runs() {
        let mut run = OpaqueRun::default();
        assert_eq!(run.push(3), None);
        assert_eq!(run.push(4), None);
        assert_eq!(run.push(9), Some((3, 5)));
        assert_eq!(run.take(), Some((9, 10)));
        assert_eq!(run.take(), None);
    }
}
