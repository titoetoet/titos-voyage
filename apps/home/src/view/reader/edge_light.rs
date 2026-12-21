//! The light from the page's edges, as on Kobo and KOReader: a finger sliding up or down
//! a narrow strip along the left edge sets the brightness, along the right edge the
//! warmth. A gauge beside the strip shows the value while the finger moves.
//!
//! A touch in the strip is a light change only once it has gone some way up or down, more
//! than sideways; until then it is left to the page (a tap there still turns the page).
//! The gauge is drawn in fast (DU) mode and only when the level changes, which powerd
//! counts in 24 steps; the page under it comes back with one GUI update when the finger
//! lifts.

use std::time::{Duration, Instant};
use crate::color::{BLACK, WHITE};
use crate::context::Context;
use crate::device::CURRENT_DEVICE;
use crate::font::{Fonts, Family, Variant, Style};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::frontlight::{percent_to_level, level_to_percent, LEVEL_MAX};
use crate::geom::{Point, Rectangle};
use crate::input::{DeviceEvent, FingerStatus};
use crate::unit::mm_to_px;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use crate::view::ui::{self as kit, px, style, draw_icon, draw_text_centered, rounded};

/// The strips' width, as a share of the page's.
const STRIP: f32 = 0.08;
/// The strips' ends left out, as a share of the page's height: the corners belong to the
/// corner gestures (the light presets' L in the bottom left…).
const CORNER: f32 = 0.12;
/// How far the finger goes up or down before the light follows it.
const ENGAGE_MM: f32 = 4.0;
/// The page's height a finger goes over for the light's whole range.
const RANGE: f32 = 0.6;
/// How long after a light change the gesture made from it is ignored (the swipe, or the
/// tap, it ends as).
const SWALLOW: Duration = Duration::from_millis(800);
/// How far sideways (in engage distances) a followed finger goes before the stroke counts
/// as having turned.
const TURN: i32 = 3;

const VALUE: Style = style(Family::SansSerif, Variant::BOLD, 84);

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Kind {
    Brightness,
    Warmth,
}

#[derive(Debug)]
struct Drag {
    id: i32,
    kind: Kind,
    start: Point,
    // Where the finger was when the light started following it, and the level then.
    anchor: Option<(i32, u32)>,
    level: u32,
    // Whether powerd's automatic brightness was on (and was turned off by this drag).
    auto: bool,
    gauge: Option<(Id, Rectangle)>,
}

#[derive(Debug, Default)]
pub struct EdgeLight {
    drag: Option<Drag>,
    swallow_until: Option<Instant>,
}

impl EdgeLight {
    /// The finger the light follows, once it does.
    pub fn following(&self) -> Option<i32> {
        self.drag.as_ref().filter(|d| d.anchor.is_some()).map(|d| d.id)
    }

    /// Handles the reader's finger events and gestures. Returns whether `evt` was the
    /// light's (and so isn't the page's).
    pub fn handle(&mut self, evt: &Event, page: Rectangle, idle: bool, children: &mut Vec<Box<dyn View>>,
                  rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(_) if self.following().is_some() => true,
            Event::Gesture(_) => {
                match self.swallow_until.take() {
                    Some(until) => Instant::now() < until,
                    None => false,
                }
            },
            Event::Device(DeviceEvent::Finger { status: FingerStatus::Down, position, id, .. }) => {
                // Another finger (or a palm) ends the light's; what it set stays.
                let interrupted = self.end(children, rq);
                self.swallow_until = interrupted.then(|| Instant::now() + SWALLOW);
                if interrupted || !idle || !context.settings.reader.edge_light {
                    return false;
                }
                let Some(kind) = Self::strip_at(page, position) else { return false };
                // The status row's pull-down and what's over the page keep their touches.
                if position.y < page.min.y + px(kit::STATUS_BAR_HEIGHT)
                   || children.iter().any(|c| c.rect().includes(position)) {
                    return false;
                }
                self.drag = Some(Drag { id, kind, start: position, anchor: None, level: 0, auto: false, gauge: None });
                false
            },
            Event::Device(DeviceEvent::Finger { status: FingerStatus::Motion, position, id, .. }) => {
                let Some(drag) = self.drag.as_mut().filter(|d| d.id == id) else { return false };
                let engage = mm_to_px(ENGAGE_MM, CURRENT_DEVICE.dpi) as i32;
                let dx = (position.x - drag.start.x).abs();
                let Some((anchor_y, anchor_level)) = drag.anchor else {
                    let dy = (position.y - drag.start.y).abs();
                    if dx >= engage && dx * 2 > dy {
                        // Sideways: a page turn.
                        self.drag = None;
                    } else if dy >= engage && dy > dx * 2 {
                        let level = Self::current_level(drag.kind, context);
                        // A brightness chosen by hand turns the automatic one off (asked of
                        // powerd once, not at each step).
                        if drag.kind == Kind::Brightness && context.frontlight.auto() == Some(true) {
                            context.frontlight.set_auto(false);
                            drag.auto = true;
                        }
                        drag.anchor = Some((position.y, level));
                        drag.level = level;
                        Self::show(drag, page, children, rq);
                    }
                    return false;
                };
                if dx >= engage * TURN {
                    // The stroke turned: an arrow or a corner drawn from the edge, not a
                    // light change. The light goes back as it was and the gesture is the page's.
                    if drag.level != anchor_level {
                        Self::apply(drag.kind, anchor_level, context);
                    }
                    if drag.auto {
                        context.frontlight.set_auto(true);
                    }
                    self.end(children, rq);
                    return false;
                }
                let step = (page.height() as f32 * RANGE / LEVEL_MAX as f32).max(1.0);
                let delta = ((anchor_y - position.y) as f32 / step).round() as i32;
                let level = (anchor_level as i32 + delta).clamp(0, LEVEL_MAX as i32) as u32;
                if level != drag.level {
                    drag.level = level;
                    Self::apply(drag.kind, level, context);
                    Self::show(drag, page, children, rq);
                }
                true
            },
            Event::Device(DeviceEvent::Finger { status: FingerStatus::Up, id, .. }) => {
                if self.drag.as_ref().is_none_or(|d| d.id != id) {
                    return false;
                }
                if self.end(children, rq) {
                    self.swallow_until = Some(Instant::now() + SWALLOW);
                    return true;
                }
                false
            },
            _ => false,
        }
    }

    // Drops the drag, taking its gauge off the page. Returns whether the light was
    // following the finger.
    fn end(&mut self, children: &mut Vec<Box<dyn View>>, rq: &mut RenderQueue) -> bool {
        let Some(drag) = self.drag.take() else { return false };
        if let Some((gauge, rect)) = drag.gauge {
            children.retain(|c| c.id() != gauge);
            rq.add(RenderData::expose(rect, UpdateMode::Gui));
        }
        drag.anchor.is_some()
    }

    // Left: brightness; right: warmth, on a Kindle that has it.
    fn strip_at(page: Rectangle, pt: Point) -> Option<Kind> {
        let corner = (page.height() as f32 * CORNER).round() as i32;
        if !page.includes(pt) || pt.y < page.min.y + corner || pt.y >= page.max.y - corner {
            return None;
        }
        let w = (page.width() as f32 * STRIP).round() as i32;
        if pt.x < page.min.x + w {
            Some(Kind::Brightness)
        } else if pt.x >= page.max.x - w && CURRENT_DEVICE.has_natural_light() {
            Some(Kind::Warmth)
        } else {
            None
        }
    }

    fn current_level(kind: Kind, context: &mut Context) -> u32 {
        let levels = context.frontlight.levels();
        match kind {
            Kind::Brightness if !context.settings.frontlight => 0,
            Kind::Brightness => percent_to_level(levels.intensity),
            Kind::Warmth => percent_to_level(levels.warmth),
        }
    }

    // Through powerd, as the Light sheet does.
    fn apply(kind: Kind, level: u32, context: &mut Context) {
        let percent = level_to_percent(level);
        match kind {
            Kind::Brightness => context.set_brightness(percent),
            Kind::Warmth => context.frontlight.set_warmth(percent),
        }
    }

    // Puts up (or redraws) the gauge beside the strip, drawn alone in fast mode.
    fn show(drag: &mut Drag, page: Rectangle, children: &mut Vec<Box<dyn View>>, rq: &mut RenderQueue) {
        let rect = drag.gauge.map(|(_, r)| r).unwrap_or_else(|| Gauge::frame(page, drag.kind));
        if let Some((old, _)) = drag.gauge {
            children.retain(|c| c.id() != old);
        }
        let gauge = Gauge::new(rect, drag.kind, drag.level);
        let id = gauge.id;
        children.push(Box::new(gauge) as Box<dyn View>);
        drag.gauge = Some((id, rect));
        rq.add(RenderData::new(id, rect, UpdateMode::Fast));
    }
}

/// The value while the finger moves: an icon, the value, and a bar filled from below.
pub struct Gauge {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    kind: Kind,
    level: u32,
}

impl Gauge {
    fn new(rect: Rectangle, kind: Kind, level: u32) -> Gauge {
        Gauge { id: ID_FEEDER.next(), rect, children: Vec::new(), kind, level }
    }

    fn frame(page: Rectangle, kind: Kind) -> Rectangle {
        let (w, h) = (px(150.0), px(640.0).min(page.height() as i32 * 2 / 3));
        let gap = (page.width() as f32 * STRIP).round() as i32 + px(24.0);
        let y0 = page.min.y + (page.height() as i32 - h) / 2;
        let x0 = match kind {
            Kind::Brightness => page.min.x + gap,
            Kind::Warmth => page.max.x - gap - w,
        };
        rect![x0, y0, x0 + w, y0 + h]
    }
}

impl View for Gauge {
    fn handle_event(&mut self, _evt: &Event, _hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        false
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        let r = self.rect;
        let border = px(4.0);
        rounded(fb, &r, px(36.0), WHITE, Some((border, BLACK)));
        let cx = r.center().x;
        let icon = match self.kind { Kind::Brightness => "sun", Kind::Warmth => "thermometer" };
        draw_icon(fb, icon, px(56.0), pt!(cx, r.min.y + px(56.0)), BLACK);
        let value = match self.kind {
            Kind::Brightness => format!("{}%", level_to_percent(self.level).round() as i32),
            Kind::Warmth => format!("{}", self.level),
        };
        draw_text_centered(fb, fonts, &VALUE, &value, cx, r.min.y + px(150.0), BLACK);
        // The bar.
        let bar_w = px(44.0);
        let bar = rect![cx - bar_w / 2, r.min.y + px(186.0), cx + bar_w / 2, r.max.y - px(28.0)];
        rounded(fb, &bar, bar_w / 2, WHITE, Some((px(3.0), BLACK)));
        let fill_h = (bar.height() as f32 * self.level as f32 / LEVEL_MAX as f32).round() as i32;
        if fill_h > 0 {
            let fill = rect![bar.min.x, bar.max.y - fill_h.max(bar_w), bar.max.x, bar.max.y];
            rounded(fb, &fill, bar_w / 2, BLACK, None);
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_are_narrow() {
        // The Oasis' and the Voyage's pages, upright and on their side.
        for (w, h) in [(1264, 1680), (1680, 1264), (1072, 1448), (1448, 1072)] {
            let page = rect![0, 0, w, h];
            assert_eq!(EdgeLight::strip_at(page, pt!(40, h / 2)), Some(Kind::Brightness), "{}×{}", w, h);
            assert_eq!(EdgeLight::strip_at(page, pt!(w / 10, h / 2)), None, "{}×{}", w, h);
            assert_eq!(EdgeLight::strip_at(page, pt!(w / 2, h / 2)), None);
            // The corners are the corner gestures'.
            assert_eq!(EdgeLight::strip_at(page, pt!(40, h - 80)), None);
            assert_eq!(EdgeLight::strip_at(page, pt!(40, 100)), None);
        }
    }
}
