//! A picture of the book on the whole screen (a tap or a hold on it in the reader): fit to the
//! screen, turned a quarter (its top to the left) when it's wider than tall on a portrait screen
//! (or taller than wide on a landscape one), so that it's read with the Kindle on its side.
//!
//! A tap on the picture doubles its size around that point (×2, ×4, then back to fit); a spread
//! zooms in, a pinch out; a swipe moves a zoomed picture. A tap beside the picture, Close, the
//! Home button or a page-turn button closes it.

use crate::view::ui::{self as kit, px};
use crate::geom::{Rectangle, Point};
use crate::font::{Fonts, Style};
use crate::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, ButtonCode, ButtonStatus};
use crate::color::{BLACK, WHITE};
use crate::context::Context;
use crate::document::image::Image;
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

const ZOOMS: [f32; 3] = [1.0, 2.0, 4.0];
/// Most memory a zoomed picture may take while it's made (the Kindle has 512 MB in all, and a
/// failed allocation aborts Titos): ×4 of a picture that fills the screen is 34 M pixels. The
/// picture shown stays while the next zoom is made, so twice this at most.
const MAX_BYTES: f32 = 20.0e6;
const BUTTON_STYLE: Style = kit::sans(72);

/// What the picture's thread sends back.
enum Reply {
    /// The picture is read: its size in points (not turned), whether it's an SVG, the screen
    /// size and turn it was fit for, and its pixmap at fit.
    Loaded { dims: (f32, f32), svg: bool, fit_for: (u32, u32), turned: bool, pixmap: Pixmap },
    /// A pixmap at the zoom asked for (`None`: it couldn't be made).
    Zoomed { zoom: usize, pixmap: Option<Pixmap> },
    /// The picture can't be read.
    Failed,
}

/// A zoom to make: its index, scale (pixels per point) and turn.
type Request = (usize, f32, bool);

pub struct Picture {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    /// The picture's size in points (not turned), once it's read.
    size: Option<(f32, f32)>,
    svg: bool,
    /// Turned a quarter counterclockwise.
    turned: bool,
    zoom: usize,
    /// The point of the picture at the middle of the screen, from 0 to 1 (turned picture).
    center: (f32, f32),
    pixmap: Pixmap,
    /// The screen is inverted: the picture is drawn inverted back (as in the reader).
    inverted: bool,
    /// The picture is read and resized on its own thread (a big one takes seconds on the
    /// Kindle): what to make goes there, the pixmaps come back (with `Event::PictureReady`).
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// The zoom being made and the center it's for; the picture shown meanwhile is the last one.
    pending: Option<(usize, (f32, f32))>,
}

/// Wider than tall on a portrait screen (or the other way round).
fn turned_for((w, h): (f32, f32), rect: &Rectangle) -> bool {
    (w > h) != (rect.width() > rect.height())
}

/// The scale fitting a picture of `size` points, turned or not, to `rect`.
fn fit_scale_for((w, h): (f32, f32), turned: bool, rect: &Rectangle) -> f32 {
    let (w, h) = if turned { (h, w) } else { (w, h) };
    (rect.width() as f32 / w).min(rect.height() as f32 / h)
}

fn make_pixmap(image: &Image, scale: f32, turned: bool) -> Option<Pixmap> {
    let pixmap = image.pixmap(scale, 1)?;
    Some(if turned { turn(&pixmap) } else { pixmap })
}

/// The picture's thread: reads it, fits it to `rect`, then makes the zooms asked for until the
/// view is gone.
fn work(path: String, bytes: Vec<u8>, rect: Rectangle, requests: Receiver<Request>, replies: Sender<Reply>, hub: Hub) {
    let reply = |r: Reply| {
        if replies.send(r).is_ok() {
            hub.send(Event::PictureReady).ok();
        }
    };
    let Some(image) = Image::gray_from_memory(&path, &bytes).map(flatten) else {
        eprintln!("Picture: can't read {}.", path);
        return reply(Reply::Failed);
    };
    drop(bytes);
    let dims = image.dims();
    let turned = turned_for(dims, &rect);
    let Some(pixmap) = make_pixmap(&image, fit_scale_for(dims, turned, &rect), turned) else {
        return reply(Reply::Failed);
    };
    eprintln!("Picture: {} ({}×{} pt){}.", path, dims.0.round(), dims.1.round(), if turned { ", turned" } else { "" });
    let svg = matches!(image, Image::Svg(_));
    reply(Reply::Loaded { dims, svg, fit_for: (rect.width(), rect.height()), turned, pixmap });
    for (zoom, scale, turned) in requests {
        reply(Reply::Zoomed { zoom, pixmap: make_pixmap(&image, scale, turned) });
    }
}

impl Picture {
    /// The picture `path` of the book (its file's `bytes`), read in the background: the screen
    /// is blank until it's there.
    pub fn new(rect: Rectangle, path: String, bytes: Vec<u8>, hub: &Hub, context: &mut Context) -> Picture {
        let (requests, worker_requests) = channel();
        let (worker_replies, replies) = channel();
        let hub2 = hub.clone();
        thread::spawn(move || work(path, bytes, rect, worker_requests, worker_replies, hub2));
        Picture {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            size: None,
            svg: false,
            turned: false,
            zoom: 0,
            center: (0.5, 0.5),
            pixmap: Pixmap::new(1, 1, 1),
            inverted: context.fb.inverted(),
            requests,
            replies,
            pending: None,
        }
    }

    /// The picture's size in points, turned.
    fn dims(&self) -> (f32, f32) {
        let (w, h) = self.size.unwrap_or((1.0, 1.0));
        if self.turned { (h, w) } else { (w, h) }
    }

    fn fit_scale(&self) -> f32 {
        fit_scale_for(self.size.unwrap_or((1.0, 1.0)), self.turned, &self.rect)
    }

    /// The highest zoom whose picture isn't too big.
    fn max_zoom(&self) -> usize {
        let (w, h) = self.dims();
        let fit = self.fit_scale();
        zoom_limit(w * h * fit * fit, bytes_per_pixel(self.svg, self.turned))
    }

    /// Asks for the picture at `zoom`, centered on `center`, from the picture's thread.
    fn request(&mut self, zoom: usize, center: (f32, f32)) {
        if self.requests.send((zoom, self.fit_scale() * ZOOMS[zoom], self.turned)).is_ok() {
            self.pending = Some((zoom, center));
        }
    }

    fn set_zoom(&mut self, zoom: usize, at: Option<Point>) {
        // One at a time: the gestures made while a zoom is made are dropped.
        if self.size.is_none() || self.pending.is_some() {
            return;
        }
        let zoom = zoom.min(self.max_zoom());
        if zoom == self.zoom {
            return;
        }
        let mut center = self.center;
        if let Some(at) = at {
            // The point tapped goes to the middle of the screen.
            if let Some(point) = self.to_picture(at) {
                center = point;
            }
        }
        if zoom == 0 {
            center = (0.5, 0.5);
        }
        self.request(zoom, center);
    }

    /// What the picture's thread sent.
    fn receive(&mut self, hub: &Hub, rq: &mut RenderQueue) {
        while let Ok(reply) = self.replies.try_recv() {
            match reply {
                Reply::Loaded { dims, svg, fit_for, turned, pixmap } => {
                    self.size = Some(dims);
                    self.svg = svg;
                    self.turned = turned;
                    self.pixmap = pixmap;
                    // The screen turned meanwhile: fit again.
                    if fit_for != (self.rect.width(), self.rect.height()) {
                        self.turned = turned_for(dims, &self.rect);
                        self.request(0, (0.5, 0.5));
                    }
                },
                Reply::Zoomed { zoom, pixmap } => {
                    let Some((wanted, center)) = self.pending.take() else { continue };
                    match pixmap {
                        Some(pixmap) if zoom == wanted => {
                            self.pixmap = pixmap;
                            self.zoom = zoom;
                            self.center = center;
                            eprintln!("Picture: zoom ×{}.", ZOOMS[zoom]);
                        },
                        _ => eprintln!("Picture: can't zoom to ×{}.", ZOOMS[wanted]),
                    }
                },
                Reply::Failed => {
                    self.close(hub, rq);
                    return;
                },
            }
            self.clamp_center();
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
        }
    }

    /// The center kept where the picture covers the screen.
    fn clamp_center(&mut self) {
        let (pw, ph) = (self.pixmap.width as f32, self.pixmap.height as f32);
        let (sw, sh) = (self.rect.width() as f32, self.rect.height() as f32);
        let clamp = |c: f32, p: f32, s: f32| if p <= s { 0.5 } else { c.clamp(s / 2.0 / p, 1.0 - s / 2.0 / p) };
        self.center = (clamp(self.center.0, pw, sw), clamp(self.center.1, ph, sh));
    }

    /// The part of the pixmap shown, and where it is on the screen.
    fn frame(&self) -> (Rectangle, Point) {
        let (pw, ph) = (self.pixmap.width as i32, self.pixmap.height as i32);
        let (sw, sh) = (self.rect.width() as i32, self.rect.height() as i32);
        let axis = |p: i32, s: i32, c: f32, origin: i32| {
            if p <= s {
                (0, p, origin + (s - p) / 2)
            } else {
                let start = ((c * p as f32) as i32 - s / 2).clamp(0, p - s);
                (start, start + s, origin)
            }
        };
        let (x0, x1, sx) = axis(pw, sw, self.center.0, self.rect.min.x);
        let (y0, y1, sy) = axis(ph, sh, self.center.1, self.rect.min.y);
        (rect![x0, y0, x1, y1], pt!(sx, sy))
    }

    /// Where `pt` of the screen is in the picture (0 to 1), if it's on it.
    fn to_picture(&self, pt: Point) -> Option<(f32, f32)> {
        let (frame, origin) = self.frame();
        let shown = rect![origin.x, origin.y, origin.x + frame.width() as i32, origin.y + frame.height() as i32];
        if !shown.includes(pt) {
            return None;
        }
        let x = (frame.min.x + pt.x - origin.x) as f32 / self.pixmap.width as f32;
        let y = (frame.min.y + pt.y - origin.y) as f32 / self.pixmap.height as f32;
        Some((x, y))
    }

    /// Closed by the app (`Event::Close`); the page under it comes back with a full refresh, as
    /// the picture would ghost through it.
    fn close(&self, hub: &Hub, rq: &mut RenderQueue) {
        eprintln!("Picture: closed.");
        hub.send(Event::Close(ViewId::PictureZoom)).ok();
        rq.add(RenderData::expose(self.rect, UpdateMode::Full));
    }

    fn close_rect(&self, fonts: &mut Fonts) -> Rectangle {
        let margin = px(24.0);
        let w = kit::text_width(fonts, &BUTTON_STYLE, "Close") + px(60.0);
        let h = px(92.0);
        rect![self.rect.max.x - margin - w, self.rect.min.y + margin, self.rect.max.x - margin, self.rect.min.y + margin + h]
    }
}

/// The memory a picture of one pixel takes while it's made: the gray pixmap, its turned copy,
/// and for an SVG the RGBA canvas it's drawn on.
fn bytes_per_pixel(svg: bool, turned: bool) -> f32 {
    let svg = if svg { 4.0 } else { 0.0 };
    1.0 + if turned { 1.0 } else { 0.0 } + svg
}

/// The highest zoom (index in `ZOOMS`) of a picture of `pixels` at fit that stays in `MAX_BYTES`.
fn zoom_limit(pixels: f32, bytes_per_pixel: f32) -> usize {
    (0..ZOOMS.len()).rev()
        .find(|&z| pixels * ZOOMS[z] * ZOOMS[z] * bytes_per_pixel <= MAX_BYTES)
        .unwrap_or(0)
}

/// A picture with transparency made gray on white once, at its own size: `Image::pixmap` would
/// otherwise resize it in RGBA (four bytes a pixel) at every zoom.
fn flatten(image: Image) -> Image {
    use image::{DynamicImage, GrayImage};
    match image {
        Image::Raster(img) if img.color().has_alpha() => {
            let (w, h) = (img.width(), img.height());
            let la = img.to_luma_alpha8();
            let data = la.pixels().map(|p| {
                let [l, a] = p.0;
                let (l, a) = (l as u32, a as u32);
                ((l * a + 255 * (255 - a) + 127) / 255) as u8
            }).collect();
            match GrayImage::from_raw(w, h, data) {
                Some(gray) => Image::Raster(DynamicImage::ImageLuma8(gray)),
                None => Image::Raster(img),
            }
        },
        other => other,
    }
}

/// `pixmap` turned a quarter counterclockwise (gray).
fn turn(pixmap: &Pixmap) -> Pixmap {
    let (w, h) = (pixmap.width as usize, pixmap.height as usize);
    let mut turned = Pixmap::new(h as u32, w as u32, 1);
    // Destination row `dy` is source column `w - 1 - dy`, read top to bottom.
    for dy in 0..w {
        let sx = w - 1 - dy;
        let row = &mut turned.data[dy * h..(dy + 1) * h];
        for (dx, px) in row.iter_mut().enumerate() {
            *px = pixmap.data[dx * w + sx];
        }
    }
    turned
}

impl View for Picture {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match evt {
            Event::Gesture(GestureEvent::Tap(center)) => {
                if self.close_rect(&mut context.fonts).includes(*center) || self.to_picture(*center).is_none() {
                    self.close(hub, rq);
                } else {
                    let next = if self.zoom + 1 > self.max_zoom() { 0 } else { self.zoom + 1 };
                    self.set_zoom(next, Some(*center));
                }
                true
            },
            Event::Gesture(GestureEvent::Spread { center, .. }) => {
                self.set_zoom(self.zoom + 1, Some(*center));
                true
            },
            Event::Gesture(GestureEvent::Pinch { .. }) => {
                self.set_zoom(self.zoom.saturating_sub(1), None);
                true
            },
            Event::PictureReady => {
                self.receive(hub, rq);
                true
            },
            Event::Gesture(GestureEvent::Swipe { start, end, .. }) |
            Event::Gesture(GestureEvent::Arrow { start, end, .. }) if self.zoom > 0 && self.pending.is_none() => {
                let (dx, dy) = ((end.x - start.x) as f32, (end.y - start.y) as f32);
                self.center.0 -= dx / self.pixmap.width as f32;
                self.center.1 -= dy / self.pixmap.height as f32;
                self.clamp_center();
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Partial));
                true
            },
            Event::Gesture(GestureEvent::Cross(..)) => {
                self.close(hub, rq);
                true
            },
            Event::Gesture(..) => true,
            Event::Device(DeviceEvent::Button { code: ButtonCode::Forward | ButtonCode::Backward | ButtonCode::Home,
                                                status, .. }) => {
                if *status == ButtonStatus::Pressed {
                    self.close(hub, rq);
                }
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.rect, WHITE);
        if self.size.is_none() {
            kit::draw_centered(fb, fonts, &BUTTON_STYLE, "Loading…", &self.rect, BLACK);
        }
        let (frame, origin) = self.frame();
        fb.draw_framed_pixmap(&self.pixmap, &frame, origin);
        if self.inverted {
            let shown = rect![origin.x, origin.y, origin.x + frame.width() as i32, origin.y + frame.height() as i32];
            fb.invert_region(&shown);
        }
        let close = self.close_rect(fonts);
        kit::draw_button(fb, fonts, &close, "Close", false, false, true);
        if self.zoom > 0 {
            let label = format!("×{}", ZOOMS[self.zoom]);
            let w = kit::text_width(fonts, &BUTTON_STYLE, &label) + px(48.0);
            let r = rect![close.min.x - px(16.0) - w, close.min.y, close.min.x - px(16.0), close.max.y];
            kit::draw_button(fb, fonts, &r, &label, false, false, true);
        }
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        // Fit again (the picture shown meanwhile is the last one); while it's read, it's fit
        // when it comes.
        if let Some(size) = self.size {
            self.turned = turned_for(size, &rect);
            self.pending = None;
            self.zoom = 0;
            self.request(0, (0.5, 0.5));
        }
        self.clamp_center();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
    }

    fn rect(&self) -> &Rectangle {
        &self.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.rect
    }

    fn children(&self) -> &Vec<Box<dyn View>> {
        &self.children
    }

    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> {
        &mut self.children
    }

    fn id(&self) -> Id {
        self.id
    }

    fn view_id(&self) -> Option<ViewId> {
        Some(ViewId::PictureZoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_stays_in_memory() {
        // A picture filling the Oasis' 1264×1680 screen.
        let full = 1264.0 * 1680.0;
        assert_eq!(zoom_limit(full, 1.0), 1);
        assert_eq!(zoom_limit(full, 2.0), 1);
        assert_eq!(zoom_limit(full, 6.0), 0);
        // A narrow one (a tenth of the screen) may go to ×4.
        assert_eq!(zoom_limit(full / 10.0, 2.0), 2);
        // The Voyage's 1072×1448: smaller, never less zoom than on the Oasis.
        let voyage = 1072.0 * 1448.0;
        for bpp in [1.0, 2.0, 5.0, 6.0] {
            assert!(zoom_limit(voyage, bpp) >= zoom_limit(full, bpp));
        }
        for full in [full, voyage] {
            for z in 0..ZOOMS.len() {
                for bpp in [1.0, 2.0, 5.0, 6.0] {
                    if zoom_limit(full, bpp) == z && z > 0 {
                        assert!(full * ZOOMS[z] * ZOOMS[z] * bpp <= MAX_BYTES);
                    }
                }
            }
        }
    }

    #[test]
    fn transparency_is_made_gray_on_white() {
        use image::{DynamicImage, RgbaImage, Rgba};
        let mut rgba = RgbaImage::from_pixel(4, 2, Rgba([0, 0, 0, 0]));
        rgba.put_pixel(0, 0, Rgba([0, 0, 0, 255]));
        rgba.put_pixel(1, 0, Rgba([0, 0, 0, 128]));
        let Image::Raster(DynamicImage::ImageLuma8(gray)) = flatten(Image::Raster(DynamicImage::ImageRgba8(rgba))) else {
            panic!("not gray");
        };
        assert_eq!(gray.get_pixel(0, 0).0, [0]);
        assert!((126..=128).contains(&gray.get_pixel(1, 0).0[0]));
        assert_eq!(gray.get_pixel(3, 1).0, [255]);
    }

    #[test]
    fn turning_puts_the_top_to_the_left() {
        // 3×2: a b c / d e f.
        let mut p = Pixmap::new(3, 2, 1);
        p.data = vec![1, 2, 3, 4, 5, 6];
        let t = turn(&p);
        assert_eq!((t.width, t.height), (2, 3));
        // c f / b e / a d.
        assert_eq!(t.data, vec![3, 6, 2, 5, 1, 4]);
    }
}
