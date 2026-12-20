//! A message near the top of the screen (Plato's notification, for the apps), and its look,
//! which Titos' own notification shares ([`Card`]).
//!
//! A card centered under the status bar and the header: a black disk with the message's
//! icon on the left, the message (at most three lines) beside it, a title above it when
//! the message is "Title · rest" (the calendar's "Reminder · 14:00: …"), a small × on the
//! right, a soft gray shadow under the card. One that stays until tapped (a reminder) says
//! so under its message.

use std::thread;
use std::time::Duration;
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::Rectangle;
use crate::font::{Fonts, Style};
use crate::color::{BLACK, WHITE, GRAY06, GRAY07, GRAY11, GRAY13};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use crate::gesture::GestureEvent;
use crate::input::DeviceEvent;
use crate::context::Context;
use crate::widgets::{self, px, sans, bold};

const NOTIFICATION_CLOSE_DELAY: Duration = Duration::from_secs(4);

// At 300 DPI.
const BODY_STYLE: Style = sans(76);
const TITLE_STYLE: Style = bold(60);
const HINT_STYLE: Style = sans(56);
const MAX_LINES: usize = 3;
/// Around the screen and between the cards.
const MARGIN: f32 = 40.0;
const MAX_WIDTH: f32 = 1040.0;
const MIN_WIDTH: f32 = 560.0;
const PAD_X: f32 = 32.0;
const PAD_Y: f32 = 30.0;
const BADGE: f32 = 92.0;
const BADGE_ICON: f32 = 48.0;
const GAP: f32 = 28.0;
const CLOSE: f32 = 36.0;
const RADIUS: f32 = 30.0;
const BORDER: f32 = 3.0;
const SHADOW: f32 = 10.0;

/// Where a notification is and what it shows: computed once, drawn on each render.
#[derive(Debug, Clone)]
pub struct Card {
    /// The card and its shadow: what is drawn, and where a tap closes it.
    pub rect: Rectangle,
    icon: &'static str,
    title: Option<String>,
    lines: Vec<String>,
    sticky: bool,
    /// In the top third of the screen rather than under the header (Titos' greeting).
    centered: bool,
}

impl Card {
    /// The card of the `index`th notification (they take three places, one under the
    /// other), on a screen `dims` wide and high.
    pub fn new(text: &str, sticky: bool, index: u8, dims: (u32, u32), fonts: &mut Fonts) -> Card {
        let (title, body) = split_title(text);
        let icon = icon_for(text, sticky);
        let screen_w = dims.0 as i32;
        let max_w = (screen_w - 2 * px(MARGIN) - px(SHADOW) / 2).min(px(MAX_WIDTH));
        let text_max = max_w - text_x_offset() - px(PAD_X) - px(CLOSE) - px(GAP);
        let mut lines = widgets::wrap_words(fonts, &BODY_STYLE, body, text_max);
        if lines.len() > MAX_LINES {
            lines.truncate(MAX_LINES);
            lines[MAX_LINES - 1].push('…');
        }
        let mut text_w = lines.iter().map(|l| widgets::text_width(fonts, &BODY_STYLE, l)).max().unwrap_or(0);
        if let Some(t) = &title {
            text_w = text_w.max(widgets::text_width(fonts, &TITLE_STYLE, &t.to_uppercase()));
        }
        // The shadow juts out on the right.
        let width = (text_x_offset() + text_w.min(text_max) + px(GAP) + px(CLOSE) + px(PAD_X))
            .clamp(px(MIN_WIDTH).min(max_w), max_w) + px(SHADOW) / 2;
        let mut card = Card { rect: Rectangle::default(), icon, title, lines, sticky, centered: false };
        let height = card.card_height(fonts) + px(SHADOW);
        // Three places for the tallest card that can be, so they never overlap.
        let slot = card.slot_height(fonts) + px(SHADOW) + px(MARGIN) / 2;
        let top = top() + px(MARGIN) / 2 + (index % 3) as i32 * slot;
        let left = (screen_w - width) / 2;
        card.rect = rect![left, top, left + width, top + height];
        card
    }

    /// The same card in the middle of the top third of a screen of `dims` (never over the
    /// status bar), with `icon` (a greeting).
    pub fn centered(mut self, icon: &'static str, dims: (u32, u32)) -> Card {
        self.icon = icon;
        self.centered = true;
        let (w, h) = (self.rect.width() as i32, self.rect.height() as i32);
        let top = ((dims.1 as i32 / 3 - h) / 2).max(top() + px(MARGIN) / 2);
        let left = (dims.0 as i32 - w) / 2;
        self.rect = rect![left, top, left + w, top + h];
        self
    }

    /// The same card, placed again on a screen of `dims` (turned).
    pub fn moved(&self, index: u8, dims: (u32, u32), fonts: &mut Fonts) -> Card {
        if self.centered {
            return self.clone().centered(self.icon, dims);
        }
        let mut card = self.clone();
        let width = self.rect.width() as i32;
        let slot = card.slot_height(fonts) + px(SHADOW) + px(MARGIN) / 2;
        let top = top() + px(MARGIN) / 2 + (index % 3) as i32 * slot;
        let left = (dims.0 as i32 - width) / 2;
        card.rect = rect![left, top, left + width, top + self.rect.height() as i32];
        card
    }

    fn text_height(&self, fonts: &mut Fonts, lines: usize) -> i32 {
        let body = widgets::metrics(fonts, &BODY_STYLE);
        let mut h = lines as i32 * body.line_height;
        if self.title.is_some() {
            h += widgets::metrics(fonts, &TITLE_STYLE).line_height;
        }
        if self.sticky {
            h += widgets::metrics(fonts, &HINT_STYLE).line_height + px(6.0);
        }
        h
    }

    fn card_height(&self, fonts: &mut Fonts) -> i32 {
        self.text_height(fonts, self.lines.len().max(1)).max(px(BADGE)) + 2 * px(PAD_Y)
    }

    fn slot_height(&self, fonts: &mut Fonts) -> i32 {
        let tallest = Card { title: Some(String::new()), sticky: true, ..self.clone() };
        tallest.text_height(fonts, MAX_LINES).max(px(BADGE)) + 2 * px(PAD_Y)
    }

    pub fn draw(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let r = self.rect;
        let card = rect![r.min.x, r.min.y, r.max.x - px(SHADOW) / 2, r.max.y - px(SHADOW)];
        let shadow = rect![card.min.x + px(SHADOW) / 2, card.min.y + px(SHADOW), card.max.x + px(SHADOW) / 2, card.max.y + px(SHADOW)];
        widgets::rounded(fb, &shadow, px(RADIUS), GRAY11, None);
        widgets::rounded(fb, &card, px(RADIUS), WHITE, Some((px(BORDER).max(1), BLACK)));

        // The text, centered in the card's height when short, beside the badge.
        let text_h = self.text_height(fonts, self.lines.len().max(1));
        let inner = card.height() as i32 - 2 * px(PAD_Y);
        let mut y = card.min.y + px(PAD_Y) + (inner - text_h).max(0) / 2;
        let x = card.min.x + text_x_offset();
        let max_w = card.max.x - px(PAD_X) - px(CLOSE) - px(GAP) - x;

        // The badge, level with the first line of the message when it is long.
        let badge_y = if text_h > px(BADGE) { y + px(BADGE) / 2 } else { card.min.y + card.height() as i32 / 2 };
        let badge = pt!(card.min.x + px(PAD_X) + px(BADGE) / 2, badge_y);
        widgets::disk(fb, badge, px(BADGE) / 2, BLACK, None);
        widgets::draw_icon(fb, self.icon, px(BADGE_ICON), badge, WHITE);

        if let Some(title) = &self.title {
            let m = widgets::metrics(fonts, &TITLE_STYLE);
            widgets::draw_text(fb, fonts, &TITLE_STYLE, &title.to_uppercase(), x, y + m.ascender, Some(max_w), GRAY06);
            y += m.line_height;
        }
        let m = widgets::metrics(fonts, &BODY_STYLE);
        for line in &self.lines {
            widgets::draw_text(fb, fonts, &BODY_STYLE, line, x, y + m.ascender, Some(max_w), BLACK);
            y += m.line_height;
        }
        if self.sticky {
            let m = widgets::metrics(fonts, &HINT_STYLE);
            y += px(6.0);
            widgets::draw_text(fb, fonts, &HINT_STYLE, "Tap to dismiss", x, y + m.ascender, Some(max_w), GRAY07);
        }

        // The ×, in a light ring, at the badge's height.
        let close = pt!(card.max.x - px(PAD_X) - px(CLOSE) / 2, badge.y);
        widgets::disk(fb, close, px(CLOSE) / 2 + px(8.0), GRAY13, None);
        widgets::draw_icon(fb, "x", px(CLOSE) - px(8.0), close, GRAY06);
    }
}

/// From the card's left edge to its text.
fn text_x_offset() -> i32 {
    px(PAD_X) + px(BADGE) + px(GAP)
}

/// Below the status bar and a header, which it used to cover.
fn top() -> i32 {
    px(widgets::STATUS_BAR_HEIGHT + widgets::HEADER_HEIGHT)
}

/// "Reminder · 14:00: Call" → ("Reminder", "14:00: Call"); a short first part only.
fn split_title(text: &str) -> (Option<String>, &str) {
    match text.split_once(" · ") {
        Some((title, rest)) if !rest.trim().is_empty() && title.chars().count() <= 24 =>
            (Some(title.to_string()), rest),
        _ => (None, text),
    }
}

/// The icon of a message, from its words (the messages are plain strings).
fn icon_for(text: &str, sticky: bool) -> &'static str {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if sticky || t.starts_with("reminder") {
        "calendar"
    } else if has(&["can't", "couldn't", "cannot", "invalid", "failed", "error", "unable"]) {
        "circle-x"
    } else if has(&["battery", "charg"]) {
        "battery"
    } else if has(&["wi-fi", "wifi", "network", "online", "offline"]) {
        "wifi"
    } else if has(&["bluetooth"]) {
        "bluetooth"
    } else if has(&["usb", "ssh"]) {
        "usb"
    } else if has(&["lock"]) {
        "lock"
    } else if has(&["download"]) {
        "download"
    } else if has(&["search"]) {
        "search"
    } else if has(&["saved", "copied", "added", "done", "updated", "deleted", "removed"]) {
        "circle-check"
    } else {
        "info"
    }
}

pub struct Notification {
    id: Id,
    card: Card,
    children: Vec<Box<dyn View>>,
    index: u8,
}

impl Notification {
    pub fn new(text: String, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        Notification::build(text, Some(NOTIFICATION_CLOSE_DELAY), hub, rq, context)
    }

    /// One that stays until tapped (a reminder: the Kindle may be away from the eyes).
    pub fn sticky(text: String, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        Notification::build(text, None, hub, rq, context)
    }

    fn build(text: String, delay: Option<Duration>, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Notification {
        let id = ID_FEEDER.next();
        let hub2 = hub.clone();
        let index = context.notification_index;

        if let Some(delay) = delay {
            thread::spawn(move || {
                thread::sleep(delay);
                hub2.send(Event::Close(id)).ok();
            });
        }

        let card = Card::new(&text, delay.is_none(), index, context.display.dims, &mut context.fonts);
        rq.add(RenderData::new(id, card.rect, UpdateMode::Gui));
        context.notification_index = index.wrapping_add(1);

        Notification { id, card, children: Vec::new(), index }
    }
}

impl View for Notification {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            // A tap closes it before its time.
            Event::Gesture(GestureEvent::Tap(center)) if self.card.rect.includes(center) => {
                hub.send(Event::Close(self.id)).ok();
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(split_title("Reminder · 14:00: Call"), (Some("Reminder".to_string()), "14:00: Call"));
        assert_eq!(split_title("No search results."), (None, "No search results."));
        assert_eq!(split_title("A very long sentence that is not a title · rest"),
                   (None, "A very long sentence that is not a title · rest"));
    }

    #[test]
    fn icons() {
        assert_eq!(icon_for("Reminder · 9:00: x", false), "calendar");
        assert_eq!(icon_for("Couldn't take screenshot", false), "circle-x");
        assert_eq!(icon_for("The battery capacity is getting low.", false), "battery");
        assert_eq!(icon_for("Saved screenshot.png.", false), "circle-check");
        assert_eq!(icon_for("No next page.", false), "info");
    }
}
