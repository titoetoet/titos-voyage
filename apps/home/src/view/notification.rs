//! Titos' notification: the apps' one ([`ui::notification`]), its look shared, with a view id.

use std::thread;
use std::time::Duration;
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::Rectangle;
use crate::font::Fonts;
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId};
use crate::gesture::GestureEvent;
use crate::input::DeviceEvent;
use crate::context::Context;
use ::ui::notification::Card;

const NOTIFICATION_CLOSE_DELAY: Duration = Duration::from_secs(4);

pub struct Notification {
    id: Id,
    view_id: ViewId,
    card: Card,
    children: Vec<Box<dyn View>>,
    index: u8,
}

impl Notification {
    pub fn new(text: String, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        Notification::build(text, Some(NOTIFICATION_CLOSE_DELAY), None, hub, rq, context)
    }

    /// One that stays until tapped (a reminder: the Kindle may be away from the eyes).
    pub fn sticky(text: String, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        Notification::build(text, None, None, hub, rq, context)
    }

    /// One in the top third of the screen, with `icon`: Home's greeting ([`crate::view::home::greetings`]).
    pub fn centered(text: String, icon: &'static str, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        Notification::build(text, Some(NOTIFICATION_CLOSE_DELAY), Some(icon), hub, rq, context)
    }

    fn build(text: String, delay: Option<Duration>, centered: Option<&'static str>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        let id = ID_FEEDER.next();
        let view_id = ViewId::MessageNotif(id);
        let hub2 = hub.clone();
        let index = context.notification_index;

        if let Some(delay) = delay {
            thread::spawn(move || {
                thread::sleep(delay);
                hub2.send(Event::Close(view_id)).ok();
            });
        }

        let mut card = Card::new(&text, delay.is_none(), index, context.display.dims, &mut context.fonts);
        if let Some(icon) = centered {
            card = card.centered(icon, context.display.dims);
        }
        rq.add(RenderData::new(id, card.rect, UpdateMode::Gui));
        context.notification_index = index.wrapping_add(1);

        Notification { id, view_id, card, children: Vec::new(), index }
    }
}

impl View for Notification {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            // A tap closes it before its time.
            Event::Gesture(GestureEvent::Tap(center)) if self.card.rect.includes(center) => {
                hub.send(Event::Close(self.view_id)).ok();
                true
            },
            Event::Gesture(GestureEvent::Swipe { start, .. }) if self.card.rect.includes(start) => true,
            Event::Device(DeviceEvent::Finger { position, .. }) if self.card.rect.includes(position) => true,
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        self.card.draw(fb, fonts);
    }

    fn resize(&mut self, _rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, context: &mut Context) {
        self.card = self.card.moved(self.index, context.display.dims, &mut context.fonts);
    }

    fn rect(&self) -> &Rectangle {
        &self.card.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.card.rect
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
        Some(self.view_id)
    }
}
