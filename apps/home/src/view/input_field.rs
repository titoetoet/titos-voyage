use crate::device::CURRENT_DEVICE;
use crate::framebuffer::{Framebuffer, UpdateMode};
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, KeyboardEvent, ViewId, EntryId, TextKind};
use super::THICKNESS_MEDIUM;
use crate::gesture::GestureEvent;
use crate::font::{Fonts, font_from_style, NORMAL_STYLE, FONT_SIZES};
use crate::geom::{Rectangle, Point, LinearDir, BorderSpec, halves};
use crate::color::{TEXT_NORMAL, BLACK};
use crate::context::Context;
use crate::unit::scale_by_dpi;
pub use ::ui::kbd::Mode;

pub struct InputField {
    id: Id,
    pub rect: Rectangle,
    children: Vec<Box<dyn View>>,
    view_id: ViewId,
    text: String,
    partial: String,
    placeholder: String,
    cursor: usize,
    border: bool,
    focused: bool,
    // What is typed: Telex only goes into text (not addresses or file names).
    kind: Mode,
}

fn closest_char_boundary(text: &str, index: usize, dir: LinearDir) -> Option<usize> {
    match dir {
        LinearDir::Backward => {
            if index == 0 {
                return Some(index);
            }
            (0..index).rev().find(|&i| text.is_char_boundary(i))
        },
        LinearDir::Forward => {
            if index == text.len() {
                return Some(index);
            }
            (index+1..=text.len()).find(|&i| text.is_char_boundary(i))
        },
    }
}

fn word_boundary(text: &str, index: usize, dir: LinearDir) -> usize {
    match dir {
        LinearDir::Backward => {
            if index == 0 {
                return index; 
            }
            text[..index].rfind(|c: char| !c.is_alphanumeric())
                .and_then(|prev_index| closest_char_boundary(text, prev_index, LinearDir::Forward)
                .map(|next_index| {
                    if index != next_index {
                        next_index
                    } else {
                        word_boundary(text, prev_index, dir)
                    }
                })).unwrap_or(0)
        },
        LinearDir::Forward => {
            if index == text.len() {
                return index;
            }
            text[index..].find(|c: char| !c.is_alphanumeric())
                .map(|next_index| {
                    if next_index == 0 {
                        // Past that character, which may be more than a byte (é, —).
                        let len = text[index..].chars().next().map_or(1, char::len_utf8);
                        word_boundary(text, index + len, dir)
                    } else {
                        index + next_index
                    }
                }).unwrap_or_else(|| text.len())
        }
    }
}

// TODO: hidden chars (password…)
impl InputField {
    pub fn new(rect: Rectangle, view_id: ViewId) -> InputField {
        InputField {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            view_id,
            text: "".to_string(),
            partial: "".to_string(),
            placeholder: "".to_string(),
            cursor: 0,
            border: true,
            focused: false,
            kind: Mode::Text,
        }
    }

    /// What the field takes: `Mode::Url` and `Mode::Name` are typed as they are, without
    /// Telex (a feed address, a file name), whatever the globe key says.
    pub fn kind(mut self, kind: Mode) -> InputField {
        self.kind = kind;
        self
    }

    pub fn set_kind(&mut self, kind: Mode) {
        self.kind = kind;
    }

    pub fn border(mut self, border: bool) -> InputField {
        self.border = border;
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> InputField {
        self.placeholder = placeholder.to_string();
        self
    }

    pub fn text(mut self, text: &str, context: &mut Context) -> InputField {
        self.text = text.to_string();
        self.cursor = self.text.len();
        context.record_input(text, self.view_id);
        self
    }

    pub fn set_text(&mut self, text: &str, move_cursor: bool, rq: &mut RenderQueue, context: &mut Context) {
        if self.text != text {
            self.text = text.to_string();
            context.record_input(text, self.view_id);
            if move_cursor {
                self.cursor = self.text.len();
            }
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
        }
    }

    fn char_move(&mut self, dir: LinearDir) {
        if let Some(index) = closest_char_boundary(&self.text, self.cursor, dir) {
            self.cursor = index;
        }
    }

    fn char_delete(&mut self, dir: LinearDir) {
            match dir {
                LinearDir::Backward if self.cursor > 0 => {
                    if let Some(index) = closest_char_boundary(&self.text, self.cursor, dir) {
                        self.cursor = index;
                        self.text.remove(index);
                    }
                },
                LinearDir::Forward if self.cursor < self.text.len() => {
                    self.text.remove(self.cursor);
                },
                _ => (),
            }
    }

    fn word_move(&mut self, dir: LinearDir) {
        self.cursor = word_boundary(&self.text, self.cursor, dir);
    }

    fn word_delete(&mut self, dir: LinearDir) {
        let next_cursor = word_boundary(&self.text, self.cursor, dir);
        match dir {
            LinearDir::Backward => {
                self.text.drain(next_cursor..self.cursor);
                self.cursor = next_cursor;
            },
            LinearDir::Forward => {
                self.text.drain(self.cursor..next_cursor);
            }
        }
    }

    fn extremum_move(&mut self, dir: LinearDir) {
        match dir {
            LinearDir::Backward => self.cursor = 0,
            LinearDir::Forward => self.cursor = self.text.len(),
        }
    }

    fn extremum_delete(&mut self, dir: LinearDir) {
        match dir {
            LinearDir::Backward => {
                self.text.drain(0..self.cursor);
                self.cursor = 0;
            },
            LinearDir::Forward => {
                let len = self.text.len();
                self.text.drain(self.cursor..len);
            },
        }
    }

    /// Tells the keyboard which letters the cursor follows (its suggestions). Not for
    /// names and addresses, nor for a word followed by more letters (the cursor in its middle).
    fn send_word(&self, hub: &Hub) {
        let after = self.text[self.cursor..].chars().next();
        let word = if self.kind == Mode::Text && !after.is_some_and(char::is_alphabetic) {
            ::ui::kbd::word_before(&self.text, self.cursor)
        } else {
            ""
        };
        hub.send(Event::TypedWord(word.to_string())).ok();
    }

    fn index_from_position(&self, position: Point, fonts: &mut Fonts) -> usize {
        if self.text.is_empty() {
            return 0;
        }
        let dpi = CURRENT_DEVICE.dpi;
        let font = font_from_style(fonts, &NORMAL_STYLE, dpi);
        let padding = font.em() as i32;
        let max_width = self.rect.width().saturating_sub(2 * padding as u32) as i32;
        let mut plan = font.plan(&self.text, None, Some(&["-liga".to_string()]));
        let full = plan.clone();
        // In glyphs, not characters: a letter with its marks can be one.
        let index = plan.glyphs_before(self.cursor);
        let lower_index = font.crop_around(&mut plan, index, max_width);
        let glyph = lower_index.saturating_sub(1) + plan.index_from_advance(position.x - self.rect.min.x - padding);
        full.glyph_offset(glyph, self.text.len())
    }
}

impl View for InputField {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if !self.focused {
                    hub.send(Event::Focus(Some(self.view_id))).ok();
                } else {
                    // A byte offset between glyphs: never between a letter and its marks.
                    self.cursor = self.index_from_position(center, &mut context.fonts);
                    self.send_word(hub);
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, _)) if self.rect.includes(center) => {
                hub.send(Event::ToggleInputHistoryMenu(self.view_id, self.rect)).ok();
                true
            },
            Event::Focus(id_opt) => {
                let focused = id_opt.is_some() && id_opt.unwrap() == self.view_id;
                if self.focused != focused {
                    self.focused = focused;
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                    if focused {
                        self.send_word(hub);
                    }
                }
                false
            },
            Event::Keyboard(ref kbd_evt) if self.focused => {
                match *kbd_evt {
                    KeyboardEvent::Append(c) => {
                        // Telex may change the word before the cursor (moves the cursor past it).
                        let telex = super::keyboard::telex_on() && matches!(self.kind, Mode::Text | Mode::Number);
                        ::ui::telex::insert(&mut self.text, &mut self.cursor, c, telex);
                        self.partial.clear();
                    },
                    KeyboardEvent::Word(ref word) => {
                        ::ui::kbd::put_suggestion(&mut self.text, &mut self.cursor, word);
                        self.partial.clear();
                    },
                    KeyboardEvent::Partial(c) => {
                        self.partial.push(c);
                    },
                    KeyboardEvent::Move { target, dir } => {
                        match target {
                            TextKind::Char => self.char_move(dir),
                            TextKind::Word => self.word_move(dir),
                            TextKind::Extremum => self.extremum_move(dir),
                        }
                    },
                    KeyboardEvent::Delete { target, dir } => {
                        match target {
                            TextKind::Char => self.char_delete(dir),
                            TextKind::Word => self.word_delete(dir),
                            TextKind::Extremum => self.extremum_delete(dir),
                        }
                    },
                    KeyboardEvent::Submit => {
                        bus.push_back(Event::Submit(self.view_id, self.text.clone()));
                        context.record_input(&self.text, self.view_id);
                    },
                };
                self.send_word(hub);
                rq.add(RenderData::no_wait(self.id, self.rect, UpdateMode::Gui));
                true
            },
            Event::Select(EntryId::SetInputText(view_id, ref text)) => {
                if self.view_id == view_id {
                    self.set_text(text, true, rq, context);
                    if !self.focused {
                        bus.push_back(Event::Submit(self.view_id, self.text.clone()));
                    }
                    true
                } else {
                    false
                }
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        let dpi = CURRENT_DEVICE.dpi;
        let font = font_from_style(fonts, &NORMAL_STYLE, dpi);
        let padding = font.em() as i32;
        let x_height = font.x_heights.0 as i32;
        let cursor_height = 2 * x_height;
        let max_width = self.rect.width().saturating_sub(2 * padding as u32) as i32;

        fb.draw_rectangle(&self.rect, TEXT_NORMAL[0]);

        let thickness = scale_by_dpi(THICKNESS_MEDIUM, dpi) as i32;

        if self.border {
            fb.draw_rectangle_outline(&self.rect,
                                      &BorderSpec { thickness: thickness as u16, color: BLACK });
        }

        let (mut plan, foreground) = if self.text.is_empty() {
            (font.plan(&self.placeholder, Some(max_width), None),
             TEXT_NORMAL[2])
        } else {
            (font.plan(&self.text, None, Some(&["-liga".to_string()])),
            TEXT_NORMAL[1])
        };

        let dy = (self.rect.height() as i32 - x_height) / 2;
        let pt = pt!(self.rect.min.x + padding, self.rect.max.y - dy);
        
        let mut index = plan.glyphs_before(self.cursor);
        let lower_index = font.crop_around(&mut plan, index, max_width);

        font.render(fb, foreground, &plan, pt);

        if !self.focused {
            return;
        }

        if lower_index > 0 {
            index += 1;
        }

        let mut dx = plan.total_advance(index.saturating_sub(lower_index));

        let (small_dy, big_dy) = halves(self.rect.height() as i32 - cursor_height);

        if self.text.is_empty() {
            dx -= 3 * thickness;
        }

        fb.draw_rectangle(&rect![self.rect.min.x + padding + dx,
                                 self.rect.min.y + small_dy,
                                 self.rect.min.x + padding + dx + thickness,
                                 self.rect.max.y - big_dy],
                          BLACK);

        if !self.partial.is_empty() {
            font.set_size(FONT_SIZES[0], dpi);
            let x_height = font.x_heights.0 as i32;
            let plan = font.plan(&self.partial, None, None);
            let pt = pt!(self.rect.min.x + padding + dx + 3 * thickness,
                         self.rect.max.y - big_dy + x_height);
            font.render(fb, TEXT_NORMAL[1], &plan, pt);
        }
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
}

#[cfg(test)]
mod tests {
    use super::word_boundary;
    use crate::geom::LinearDir;

    #[test]
    fn word_boundaries_past_multibyte_punctuation() {
        let text = "a—«bé» c";
        // From the dash (3 bytes) forward: no slicing inside it.
        assert_eq!(word_boundary(text, 1, LinearDir::Forward), "a—«bé".len());
        assert_eq!(word_boundary(text, text.len(), LinearDir::Backward), "a—«bé» ".len());
    }
}
