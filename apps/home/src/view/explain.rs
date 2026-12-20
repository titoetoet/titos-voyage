//! Popup with the meaning of the selected text: its entry in the offline dictionaries
//! (`crate::dictionary`, for a single word) or the AI's explanation (`crate::ai`).
//!
//! It covers the half of the screen away from the selection. A dictionary entry first shows
//! small, right under the word (over it near the bottom): its first lines only, "Tap for
//! more" when there's more, a tap then opening it whole. Tapping inside shows the next page
//! of the answer (when it doesn't fit), tapping outside or turning the page closes it.
//! Under the answer, "+ Flashcard" adds the word to the `Reading` deck of Flashcards
//! (see `crate::crossapp`); it then says "Saved" and does nothing more. A dictionary entry
//! also has "Ask AI" (the AI's explanation in context, in place of the entry).

use std::cell::{Cell, RefCell};
use crate::crossapp::{self, Saved};
use crate::dictionary::{self, Entry};
use crate::view::ui::{self as kit, px};
use crate::device::CURRENT_DEVICE;
use crate::geom::{Rectangle, CornerSpec, BorderSpec};
use crate::font::{Fonts, Font, Style, Family, Variant, font_from_style, FONT_SIZES, NORMAL_STYLE};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, ButtonCode, ButtonStatus};
use crate::color::{Color, BLACK, WHITE, GRAY08};
use crate::unit::scale_by_dpi;
use crate::context::Context;
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId, EntryId};
use super::{THICKNESS_LARGE, THICKNESS_MEDIUM, BORDER_RADIUS_MEDIUM};

const TITLE_STYLE: Style = Style { family: Family::SansSerif, variant: Variant::BOLD, size: FONT_SIZES[1] };
const SMALL_STYLE: Style = Style { family: Family::SansSerif, variant: Variant::REGULAR, size: FONT_SIZES[0] };

const BUTTON_STYLE: Style = kit::sans(72);
const BUTTON_HEIGHT: f32 = 92.0;
/// The lines of a dictionary entry shown at first, next to the word.
const COMPACT_LINES: i32 = 3;

enum Body {
    Loading,
    Answer(String),
    Error(String),
    /// No dictionary has the word.
    NotFound,
    /// There's no dictionary on the device (or they're still being read).
    NoDictionary(&'static str),
}

/// Where the answer comes from.
enum Source {
    Ai,
    /// The dictionaries' entries for the word (none: not found).
    Dictionary(Vec<Entry>),
}

#[derive(Debug, Copy, Clone, PartialEq)]
enum Action {
    AddCard,
    AskAi,
}

/// The flashcard button's state.
#[derive(Debug, Clone, PartialEq)]
enum Card {
    Unsaved,
    Saved,
    Failed,
}

pub struct Explain {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    /// Identifies the request, so a late answer for a closed popup is ignored.
    request: u64,
    selection: String,
    /// The sentence the selection is in, for the flashcard's front.
    sentence: String,
    body: Body,
    source: Source,
    card: Card,
    /// Where the buttons were drawn.
    buttons: RefCell<Vec<(Rectangle, Action)>>,
    page: usize,
    pages: Cell<usize>,
    /// Stuck to the bottom of the screen (else to the top), and the tallest it may get.
    at_bottom: bool,
    max_height: i32,
    /// Small, next to the word (`anchor`), until tapped.
    compact: bool,
    anchor: Rectangle,
}

impl Explain {
    /// `anchor` is the selection's rectangle: the popup goes in the other half of the screen.
    pub fn new(anchor: Rectangle, request: u64, selection: String, sentence: String, context: &mut Context) -> Explain {
        Explain::with_source(anchor, request, selection, sentence, Source::Ai, context)
    }

    /// The dictionaries' `entries` for the word `selection` (none: it isn't in them).
    pub fn dictionary(anchor: Rectangle, selection: String, sentence: String, entries: Vec<Entry>, context: &mut Context) -> Explain {
        Explain::with_source(anchor, 0, selection, sentence, Source::Dictionary(entries), context)
    }

    /// The dictionary popup when there's no dictionary to look in: how to add one, and Ask AI.
    pub fn no_dictionary(anchor: Rectangle, selection: String, sentence: String, message: &'static str, context: &mut Context) -> Explain {
        let mut explain = Explain::with_source(anchor, 0, selection, sentence, Source::Dictionary(Vec::new()), context);
        explain.body = Body::NoDictionary(message);
        let height = context.display.dims.1 as i32;
        explain.fit(&mut context.fonts, height);
        explain
    }

    fn with_source(anchor: Rectangle, request: u64, selection: String, sentence: String, source: Source, context: &mut Context) -> Explain {
        let (width, height) = context.display.dims;
        let (width, height) = (width as i32, height as i32);
        let margin = scale_by_dpi(18.0, CURRENT_DEVICE.dpi) as i32;
        let at_bottom = anchor.center().y < height / 2;
        // A dictionary entry starts small, next to the word.
        let source_kind = match &source {
            Source::Dictionary(entries) => Some(!entries.is_empty()),
            Source::Ai => None,
        };
        let mut explain = Explain {
            id: ID_FEEDER.next(),
            rect: rect![margin, 0, width - margin, 0],
            children: Vec::new(),
            request,
            selection,
            sentence,
            body: match &source {
                Source::Ai => Body::Loading,
                Source::Dictionary(entries) if entries.is_empty() => Body::NotFound,
                Source::Dictionary(entries) => Body::Answer(dictionary::display_text(entries)),
            },
            source,
            card: Card::Unsaved,
            buttons: RefCell::new(Vec::new()),
            page: 0,
            pages: Cell::new(1),
            at_bottom,
            max_height: height * 9 / 20,
            compact: matches!(&source_kind, Some(true)),
            anchor,
        };
        explain.fit(&mut context.fonts, height);
        explain
    }

    fn padding(&self) -> i32 {
        scale_by_dpi(24.0, CURRENT_DEVICE.dpi) as i32
    }

    fn text(&self) -> (String, Color) {
        match &self.body {
            Body::Loading => ("Asking Claude…".to_string(), GRAY08),
            Body::Answer(text) => (text.clone(), BLACK),
            Body::Error(message) => (format!("Couldn't explain: {}", message), BLACK),
            Body::NotFound => (format!("“{}” isn't in the dictionaries.", self.selection), GRAY08),
            Body::NoDictionary(message) => (message.to_string(), BLACK),
        }
    }

    /// The title line: the word (the dictionary's headword and pronunciation) or the selection.
    fn title(&self) -> String {
        match &self.source {
            Source::Dictionary(entries) if !entries.is_empty() => {
                let entry = &entries[0];
                match &entry.ipa {
                    Some(ipa) => format!("{}  {}", entry.word, ipa),
                    None => entry.word.clone(),
                }
            },
            _ => self.selection.split_whitespace().collect::<Vec<_>>().join(" "),
        }
    }

    /// Where the answer comes from, at the right of the title.
    fn source_label(&self) -> String {
        match &self.source {
            Source::Ai => "Claude".to_string(),
            Source::Dictionary(entries) => entries.first().map_or_else(|| "Dictionary".to_string(), |e| e.dictionary.clone()),
        }
    }

    fn actions(&self) -> Vec<Action> {
        match (&self.source, &self.body) {
            (Source::Ai, Body::Answer(_)) => vec![Action::AddCard],
            (Source::Ai, _) => Vec::new(),
            (Source::Dictionary(entries), _) if entries.is_empty() => vec![Action::AskAi],
            (Source::Dictionary(_), _) => vec![Action::AddCard, Action::AskAi],
        }
    }

    /// Heights of the title line, of a text line and of the footer line.
    fn metrics(fonts: &mut Fonts) -> (i32, i32, i32) {
        let dpi = CURRENT_DEVICE.dpi;
        (font_from_style(fonts, &TITLE_STYLE, dpi).line_height(),
         font_from_style(fonts, &NORMAL_STYLE, dpi).line_height(),
         font_from_style(fonts, &SMALL_STYLE, dpi).line_height())
    }

    /// Height of everything but the text lines.
    fn chrome_height(&self, fonts: &mut Fonts) -> i32 {
        let padding = self.padding();
        let thin = scale_by_dpi(THICKNESS_MEDIUM, CURRENT_DEVICE.dpi) as i32;
        let (title, _, footer) = Self::metrics(fonts);
        let footer = footer.max(px(BUTTON_HEIGHT));
        padding + title + padding / 2 + thin + padding / 2 + padding / 2 + footer + padding
    }

    fn button_label(&self, action: Action) -> &'static str {
        match action {
            Action::AddCard => match self.card {
                Card::Unsaved => "+ Flashcard",
                Card::Saved => "Saved",
                Card::Failed => "Couldn't save",
            },
            Action::AskAi => "Ask AI",
        }
    }

    /// Adds the word to the `Reading` deck, once.
    fn save_card(&mut self) {
        if self.card == Card::Saved {
            return;
        }
        let (front, back) = match (&self.source, &self.body) {
            (Source::Ai, Body::Answer(answer)) => crossapp::card_faces(&self.selection, &self.sentence, answer),
            (Source::Dictionary(entries), _) if !entries.is_empty() =>
                crossapp::dictionary_card_faces(&entries[0], &self.sentence),
            _ => return,
        };
        let dir = crossapp::flashcards_dir();
        self.card = match crossapp::add_card(&dir, crossapp::READING_DECK, &front, &back) {
            Ok(saved) => {
                eprintln!("Explain: {:?} {} {}.", self.selection,
                          if saved == Saved::Added { "added to" } else { "already in" },
                          dir.join(crossapp::READING_DECK).display());
                Card::Saved
            },
            Err(e) => {
                eprintln!("Explain: can't save {:?} in {}: {:#}.", self.selection, dir.display(), e);
                Card::Failed
            },
        };
    }

    /// Sizes the popup to its text (up to `max_height`) against the edge of the screen.
    fn fit(&mut self, fonts: &mut Fonts, screen_height: i32) {
        let width = self.rect.width() as i32 - 2 * self.padding();
        let (text, _) = self.text();
        let (_, line_height, _) = Self::metrics(fonts);
        let lines = wrap(font_from_style(fonts, &NORMAL_STYLE, CURRENT_DEVICE.dpi), &text, width).len() as i32;
        let margin = self.rect.min.x;
        if self.compact {
            let height = self.chrome_height(fonts) + lines.clamp(1, COMPACT_LINES) * line_height;
            let gap = px(16.0);
            if self.anchor.max.y + gap + height <= screen_height - margin {
                self.rect.min.y = self.anchor.max.y + gap;
                self.rect.max.y = self.rect.min.y + height;
            } else {
                self.rect.max.y = (self.anchor.min.y - gap).max(margin + height);
                self.rect.min.y = self.rect.max.y - height;
            }
            return;
        }
        let height = (self.chrome_height(fonts) + lines.max(2) * line_height).min(self.max_height);
        if self.at_bottom {
            self.rect.max.y = screen_height - margin;
            self.rect.min.y = self.rect.max.y - height;
        } else {
            self.rect.min.y = margin;
            self.rect.max.y = margin + height;
        }
    }
}

/// Splits `text` in lines no wider than `width`. Empty lines are kept (as `None`).
pub(crate) fn wrap(font: &mut Font, text: &str, width: i32) -> Vec<Option<crate::font::RenderPlan>> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            lines.push(None);
            continue;
        }
        let mut plan = font.plan(paragraph, None, None);
        while plan.width > width {
            let (index, usable_width) = font.cut_point(&plan, width);
            if index == 0 {
                break;
            }
            let mut rest = plan.split_off(index, usable_width);
            font.trim_left(&mut rest);
            lines.push(Some(plan));
            plan = rest;
        }
        font.crop_right(&mut plan, width);
        lines.push(Some(plan));
    }
    lines
}

impl View for Explain {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match evt {
            Event::Explained(request, result) if *request == self.request && matches!(self.source, Source::Ai) => {
                self.body = match result {
                    Ok(text) => Body::Answer(text.clone()),
                    Err(message) => Body::Error(message.clone()),
                };
                self.page = 0;
                eprintln!("Explain: answer for {:?} ({}).", self.selection, if result.is_ok() { "ok" } else { "error" });
                let old_rect = self.rect;
                self.fit(&mut context.fonts, context.display.dims.1 as i32);
                if !self.rect.contains(&old_rect) {
                    rq.add(RenderData::expose(old_rect, UpdateMode::Gui));
                }
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                true
            },
            Event::Gesture(GestureEvent::Tap(center)) if self.buttons.borrow().iter().any(|(r, _)| r.includes(*center)) => {
                let (rect, action) = self.buttons.borrow().iter().copied().find(|(r, _)| r.includes(*center)).unwrap();
                match action {
                    Action::AddCard => if self.card != Card::Saved {
                        self.save_card();
                        rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                    },
                    // The reader replaces this popup (the selection is still there).
                    Action::AskAi => { hub.send(Event::Select(EntryId::ExplainSelection)).ok(); },
                }
                true
            },
            // Small: opened whole, in the other half of the screen.
            Event::Gesture(GestureEvent::Tap(center)) if self.compact && self.rect.includes(*center) => {
                if self.pages.get() > 1 {
                    let old_rect = self.rect;
                    self.compact = false;
                    self.fit(&mut context.fonts, context.display.dims.1 as i32);
                    rq.add(RenderData::expose(old_rect, UpdateMode::Gui));
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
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
                // To the reader (by the bus), which also drops the selection.
                bus.push_back(Event::Close(ViewId::Explain));
                true
            },
            // A swipe turns the page, and closes it: it goes on to the reader.
            Event::Gesture(GestureEvent::Swipe { dir: crate::geom::Dir::West | crate::geom::Dir::East, .. }) => {
                bus.push_back(Event::Close(ViewId::Explain));
                false
            },
            Event::Gesture(..) => true,
            // The page-turn buttons close it and turn the page.
            Event::Device(DeviceEvent::Button { code: ButtonCode::Forward | ButtonCode::Backward,
                                                status: ButtonStatus::Pressed, .. }) => {
                // To the reader (by the bus), which also drops the selection.
                bus.push_back(Event::Close(ViewId::Explain));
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

        // Title: the word or the selection, on one line, and where the answer comes from.
        let mut y = self.rect.min.y + padding;
        {
            let (line_height, ascender) = {
                let font = font_from_style(fonts, &TITLE_STYLE, dpi);
                (font.line_height(), font.ascender())
            };
            let source = {
                let font = font_from_style(fonts, &SMALL_STYLE, dpi);
                let mut plan = font.plan(self.source_label(), None, None);
                font.crop_right(&mut plan, width / 3);
                let w = plan.width;
                font.render(fb, GRAY08, &plan, pt!(x0 + width - w, y + ascender));
                w
            };
            let font = font_from_style(fonts, &TITLE_STYLE, dpi);
            let mut plan = font.plan(self.title(), None, None);
            font.crop_right(&mut plan, width - source - px(20.0));
            font.render(fb, BLACK, &plan, pt!(x0, y + ascender));
            y += line_height + padding / 2;
        }
        fb.draw_rectangle(&rect![x0, y, x0 + width, y + thin], BLACK);
        y += thin + padding / 2;

        // Footer: page number and the source.
        let footer_height = font_from_style(fonts, &SMALL_STYLE, dpi).line_height().max(px(BUTTON_HEIGHT));
        let footer = rect![x0, self.rect.max.y - padding - footer_height, x0 + width, self.rect.max.y - padding];
        let footer_baseline = kit::centered_baseline(fonts, &SMALL_STYLE, &footer);

        let (text, color) = self.text();

        let font = font_from_style(fonts, &NORMAL_STYLE, dpi);
        let line_height = font.line_height();
        let ascender = font.ascender();
        let lines = wrap(font, &text, width);
        let body_height = self.rect.max.y - padding - footer_height - padding / 2 - y;
        let per_page = ((body_height / line_height).max(1)) as usize;
        let pages = lines.len().div_ceil(per_page).max(1);
        self.pages.set(pages);
        let page = self.page.min(pages - 1);

        for line in lines.iter().skip(page * per_page).take(per_page) {
            if let Some(plan) = line {
                font.render(fb, color, plan, pt!(x0, y + ascender));
            }
            y += line_height;
        }

        let font = font_from_style(fonts, &SMALL_STYLE, dpi);
        let label = match pages {
            1 => String::new(),
            _ if self.compact => "Tap for more".to_string(),
            _ => format!("tap for more  {}/{}", page + 1, pages),
        };
        let plan = font.plan(&label, None, None);
        font.render(fb, GRAY08, &plan, pt!(x0 + width - plan.width, footer_baseline));

        // The buttons, left to right.
        let mut buttons = Vec::new();
        let mut x = x0;
        let right = x0 + width - plan.width - px(20.0);
        for action in self.actions() {
            let label = self.button_label(action);
            let w = (kit::text_width(fonts, &BUTTON_STYLE, label) + px(60.0)).min(right - x);
            if w <= px(60.0) {
                break;
            }
            let r = rect![x, footer.min.y, x + w, footer.max.y];
            let enabled = action != Action::AddCard || self.card != Card::Saved;
            kit::draw_button(fb, fonts, &r, label, false, false, enabled);
            buttons.push((r, action));
            x += w + px(20.0);
        }
        *self.buttons.borrow_mut() = buttons;
    }

    // The reader gives its floating children the whole screen when it's rotated: fit
    // again against the new screen instead.
    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let margin = self.rect.min.x;
        let (width, height) = (rect.width() as i32, rect.height() as i32);
        self.rect = rect![margin, 0, width - margin, 0];
        self.max_height = height * 9 / 20;
        // The word moved: whole, away from it.
        self.compact = false;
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
        Some(ViewId::Explain)
    }
}
