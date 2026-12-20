//! Popup with the text of a footnote or endnote, over the page (see `document::book::Book::note`).
//!
//! It covers the half of the screen away from the link. Tapping inside shows the next page of
//! the note (when it doesn't fit), tapping outside or turning the page closes it. "Go to note"
//! jumps to the note in the book, as a tap on the link did before ("← p. N" leads back).

use std::cell::Cell;
use crate::view::ui::{self as kit, px};
use crate::view::explain::wrap;
use crate::device::CURRENT_DEVICE;
use crate::geom::{Rectangle, CornerSpec, BorderSpec};
use crate::font::{Fonts, Style, Family, Variant, font_from_style, FONT_SIZES, NORMAL_STYLE};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, ButtonCode, ButtonStatus};
use crate::color::{BLACK, WHITE, GRAY08};
use crate::unit::scale_by_dpi;
use crate::context::Context;
use crate::document::book::Pos;
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId};
use super::{THICKNESS_LARGE, THICKNESS_MEDIUM, BORDER_RADIUS_MEDIUM};

const TITLE_STYLE: Style = Style { family: Family::SansSerif, variant: Variant::BOLD, size: FONT_SIZES[1] };
const SMALL_STYLE: Style = Style { family: Family::SansSerif, variant: Variant::REGULAR, size: FONT_SIZES[0] };
const BUTTON_STYLE: Style = kit::sans(72);
const BUTTON_HEIGHT: f32 = 92.0;

pub struct Footnote {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    /// The link's text ("3", "[12]"…), for the title.
    label: String,
    text: String,
    /// Where the note is in the book.
    location: Pos,
    /// Where "Go to note" was drawn.
    button: Cell<Rectangle>,
    page: usize,
    pages: Cell<usize>,
    at_bottom: bool,
    max_height: i32,
}

impl Footnote {
    /// `anchor` is the link's rectangle: the popup goes in the other half of the screen.
    pub fn new(anchor: Rectangle, label: String, text: String, location: Pos, context: &mut Context) -> Footnote {
        let (width, height) = context.display.dims;
        let (width, height) = (width as i32, height as i32);
        let margin = scale_by_dpi(18.0, CURRENT_DEVICE.dpi) as i32;
        let mut footnote = Footnote {
            id: ID_FEEDER.next(),
            rect: rect![margin, 0, width - margin, 0],
            children: Vec::new(),
            label,
            text,
            location,
            button: Cell::new(Rectangle::default()),
            page: 0,
            pages: Cell::new(1),
            at_bottom: anchor.center().y < height / 2,
            max_height: height / 2,
        };
        footnote.fit(&mut context.fonts, height);
        footnote
    }

    fn padding(&self) -> i32 {
        scale_by_dpi(24.0, CURRENT_DEVICE.dpi) as i32
    }

    fn title(&self) -> String {
        let label = self.label.trim().trim_matches(|c: char| "[]()".contains(c));
        if label.is_empty() || label.chars().count() > 8 {
            "Note".to_string()
        } else {
            format!("Note {}", label)
        }
    }

    /// Height of everything but the text lines.
    fn chrome_height(&self, fonts: &mut Fonts) -> i32 {
        let dpi = CURRENT_DEVICE.dpi;
        let padding = self.padding();
        let thin = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
        let title = font_from_style(fonts, &TITLE_STYLE, dpi).line_height();
        let footer = font_from_style(fonts, &SMALL_STYLE, dpi).line_height().max(px(BUTTON_HEIGHT));
        padding + title + padding / 2 + thin + padding / 2 + padding / 2 + footer + padding
    }

    /// Sizes the popup to its text (up to `max_height`) against the edge of the screen.
    fn fit(&mut self, fonts: &mut Fonts, screen_height: i32) {
        let width = self.rect.width() as i32 - 2 * self.padding();
        let font = font_from_style(fonts, &NORMAL_STYLE, CURRENT_DEVICE.dpi);
        let line_height = font.line_height();
        let lines = wrap(font, &self.text, width).len() as i32;
        let height = (self.chrome_height(fonts) + lines.max(1) * line_height).min(self.max_height);
        let margin = self.rect.min.x;
        if self.at_bottom {
            self.rect.max.y = screen_height - margin;
            self.rect.min.y = self.rect.max.y - height;
        } else {
            self.rect.min.y = margin;
            self.rect.max.y = margin + height;
        }
    }
}

impl View for Footnote {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.button.get().includes(*center) => {
                eprintln!("Footnote: go to the note ({}).", self.location);
                hub.send(Event::Close(ViewId::Footnote)).ok();
                hub.send(Event::GoTo(self.location)).ok();
                true
            },
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(*center) => {
                let pages = self.pages.get();
                if pages > 1 {
                    self.page = (self.page + 1) % pages;
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
                true
            },
            Event::Gesture(GestureEvent::Tap(..)) => {
                hub.send(Event::Close(ViewId::Footnote)).ok();
                true
            },
            // A swipe turns the page, and closes it: it goes on to the reader.
            Event::Gesture(GestureEvent::Swipe { dir: crate::geom::Dir::West | crate::geom::Dir::East, .. }) => {
                hub.send(Event::Close(ViewId::Footnote)).ok();
                false
            },
            Event::Gesture(..) => true,
            // The page-turn buttons close it and turn the page.
            Event::Device(DeviceEvent::Button { code: ButtonCode::Forward | ButtonCode::Backward,
                                                status: ButtonStatus::Pressed, .. }) => {
                hub.send(Event::Close(ViewId::Footnote)).ok();
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        let dpi = CURRENT_DEVICE.dpi;
        let border_radius = scale_by_dpi(BORDER_RADIUS_MEDIUM, dpi) as i32;
        let border_thickness = scale_by_dpi(THICKNESS_LARGE, dpi) as u16;
        let thin = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;
        let padding = self.padding();

        fb.draw_rounded_rectangle_with_border(&self.rect,
                                              &CornerSpec::Uniform(border_radius),
                                              &BorderSpec { thickness: border_thickness, color: BLACK },
                                              &WHITE);

        let x0 = self.rect.min.x + padding;
        let width = self.rect.width() as i32 - 2 * padding;

        let mut y = self.rect.min.y + padding;
        {
            let font = font_from_style(fonts, &TITLE_STYLE, dpi);
            let mut plan = font.plan(&self.title(), None, None);
            font.crop_right(&mut plan, width);
            font.render(fb, BLACK, &plan, pt!(x0, y + font.ascender()));
            y += font.line_height() + padding / 2;
        }
        fb.draw_rectangle(&rect![x0, y, x0 + width, y + thin], BLACK);
        y += thin + padding / 2;

        let footer_height = font_from_style(fonts, &SMALL_STYLE, dpi).line_height().max(px(BUTTON_HEIGHT));
        let footer = rect![x0, self.rect.max.y - padding - footer_height, x0 + width, self.rect.max.y - padding];

        let font = font_from_style(fonts, &NORMAL_STYLE, dpi);
        let line_height = font.line_height();
        let ascender = font.ascender();
        let lines = wrap(font, &self.text, width);
        let body_height = footer.min.y - padding / 2 - y;
        let per_page = (body_height / line_height).max(1) as usize;
        let pages = lines.len().div_ceil(per_page).max(1);
        self.pages.set(pages);
        let page = self.page.min(pages - 1);
        for line in lines.iter().skip(page * per_page).take(per_page) {
            if let Some(plan) = line {
                font.render(fb, BLACK, plan, pt!(x0, y + ascender));
            }
            y += line_height;
        }

        if pages > 1 {
            let font = font_from_style(fonts, &SMALL_STYLE, dpi);
            let label = format!("Tap for more  {}/{}", page + 1, pages);
            let plan = font.plan(&label, None, None);
            let baseline = kit::centered_baseline(fonts, &SMALL_STYLE, &footer);
            let font = font_from_style(fonts, &SMALL_STYLE, dpi);
            font.render(fb, GRAY08, &plan, pt!(x0 + width - plan.width, baseline));
        }

        let label = "Go to note";
        let w = kit::text_width(fonts, &BUTTON_STYLE, label) + px(60.0);
        let r = rect![x0, footer.min.y, x0 + w, footer.max.y];
        kit::draw_button(fb, fonts, &r, label, false, false, true);
        self.button.set(r);
    }

    // The reader gives its floating children the whole screen when it's rotated: fit again.
    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let margin = self.rect.min.x;
        let (width, height) = (rect.width() as i32, rect.height() as i32);
        self.rect = rect![margin, 0, width - margin, 0];
        self.max_height = height / 2;
        self.fit(&mut context.fonts, height);
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn is_background(&self) -> bool {
        true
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
        Some(ViewId::Footnote)
    }
}
