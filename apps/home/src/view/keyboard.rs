//! The on-screen keyboard of the Home screen and the Reader: the apps' keyboard
//! ([`ui::kbd::Kbd`], with Telex and word suggestions) in a view. It sends `Event::Keyboard`s
//! to the focused [`InputField`](super::input_field::InputField), which applies Telex
//! ([`telex_on`]) and says which word the cursor follows (`Event::TypedWord`), for the
//! suggestions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use ::ui::kbd::{Enter, Kbd, Mode, Out};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, FingerStatus};
use super::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, KeyboardEvent, TextKind};
use crate::font::Fonts;
use crate::context::Context;
use crate::geom::{LinearDir, Rectangle};

// Telex is on until the globe key turns it off, for every field (like Global Search).
static TELEX: AtomicBool = AtomicBool::new(true);

/// Whether the letters typed go through Telex.
pub fn telex_on() -> bool {
    TELEX.load(Ordering::Relaxed)
}

// A held backspace: once now, then after a wait, one more every step.
const REPEAT_WAIT: Duration = Duration::from_millis(350);
const REPEAT_STEP: Duration = Duration::from_millis(180);

// Addresses and file names have no globe key: Telex never goes into them (the field
// says so too, `InputField::kind`).
fn make_kbd(rect: Rectangle, mode: Mode) -> Kbd {
    let enter = if mode == Mode::Number { Enter::Label("Go") } else { Enter::Label("Done") };
    let kbd = Kbd::new(rect, mode).with_enter(enter).with_suggestions();
    if matches!(mode, Mode::Text | Mode::Number) {
        kbd.with_telex(telex_on())
    } else {
        kbd
    }
}

pub struct Keyboard {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    kbd: Kbd,
    mode: Mode,
    // The letters before the focused field's cursor (`Event::TypedWord`).
    word: String,
    // Set while backspace is held: cleared to stop the repeat.
    repeat: Option<Arc<AtomicBool>>,
}

impl Keyboard {
    /// A keyboard at the bottom of `rect`, which takes its height (`number`: it opens on
    /// the digits).
    pub fn new(rect: &mut Rectangle, number: bool, context: &mut Context) -> Keyboard {
        Keyboard::with_mode(rect, if number { Mode::Number } else { Mode::Text }, context)
    }

    /// A keyboard for what the field takes: `Mode::Url` has `/` next to `m`, `Mode::Name`
    /// `_`, and neither the globe key.
    pub fn with_mode(rect: &mut Rectangle, mode: Mode, context: &mut Context) -> Keyboard {
        rect.min.y = rect.max.y - Kbd::height();
        context.kb_rect = *rect;
        Keyboard { id: ID_FEEDER.next(), rect: *rect, children: Vec::new(), kbd: make_kbd(*rect, mode),
                   mode, word: String::new(), repeat: None }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Another field took the focus: its keys (the whole keyboard is redrawn).
    pub fn set_mode(&mut self, mode: Mode, rq: &mut RenderQueue) {
        if mode != self.mode {
            self.stop_repeat();
            self.mode = mode;
            self.kbd = make_kbd(self.rect, mode);
            self.kbd.set_word(&self.word);
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
        }
    }

    fn stop_repeat(&mut self) {
        if let Some(flag) = self.repeat.take() {
            flag.store(false, Ordering::Relaxed);
        }
    }

    fn start_repeat(&mut self, hub: &Hub) {
        self.stop_repeat();
        let flag = Arc::new(AtomicBool::new(true));
        self.repeat = Some(flag.clone());
        let hub = hub.clone();
        thread::spawn(move || {
            thread::sleep(REPEAT_WAIT);
            while flag.load(Ordering::Relaxed) {
                let evt = Event::Keyboard(KeyboardEvent::Delete { target: TextKind::Char, dir: LinearDir::Backward });
                if hub.send(evt).is_err() {
                    break;
                }
                thread::sleep(REPEAT_STEP);
            }
        });
    }

    fn key(&mut self, i: usize, hold: bool, hub: &Hub, rq: &mut RenderQueue) {
        let once = self.kbd.shift_once();
        let out = self.kbd.tap(i);
        // A one-letter shift was used: the letters go back to lower case.
        if once && !self.kbd.shift_once() && matches!(out, Out::Text(_)) {
            rq.add(RenderData::no_wait(self.id, self.rect, UpdateMode::Gui));
        }
        let evt = match out {
            Out::Text(c) => KeyboardEvent::Append(c),
            Out::Backspace => {
                if hold {
                    self.start_repeat(hub);
                }
                KeyboardEvent::Delete { target: TextKind::Char, dir: LinearDir::Backward }
            },
            Out::Return => KeyboardEvent::Submit,
            Out::Left => KeyboardEvent::Move { target: TextKind::Char, dir: LinearDir::Backward },
            Out::Right => KeyboardEvent::Move { target: TextKind::Char, dir: LinearDir::Forward },
            Out::Globe => {
                let on = !telex_on();
                TELEX.store(on, Ordering::Relaxed);
                self.kbd.set_telex(on);
                rq.add(RenderData::no_wait(self.id, self.kbd.space_rect(), UpdateMode::Gui));
                // The other language's words come first now.
                if self.kbd.set_word(&self.word) {
                    rq.add(RenderData::no_wait(self.id, self.kbd.strip_rect(), UpdateMode::Gui));
                }
                return;
            },
            // The field then says which word follows (none: the strip empties).
            Out::Suggestion(word) => KeyboardEvent::Word(word),
            Out::Nothing => return,
            Out::Hide => {
                hub.send(Event::HideKeyboard).ok();
                return;
            },
            Out::Redraw => {
                rq.add(RenderData::no_wait(self.id, self.rect, UpdateMode::Gui));
                return;
            },
        };
        hub.send(Event::Keyboard(evt)).ok();
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.stop_repeat();
    }
}

impl View for Keyboard {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(i) = self.kbd.key_at(center) {
                    self.key(i, false, hub, rq);
                }
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(center, ..)) if self.rect.includes(center) => {
                if let Some(i) = self.kbd.key_at(center) {
                    self.key(i, true, hub, rq);
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { start, .. }) if self.rect.includes(start) => true,
            Event::TypedWord(ref word) => {
                self.word.clone_from(word);
                if self.kbd.set_word(word) {
                    rq.add(RenderData::no_wait(self.id, self.kbd.strip_rect(), UpdateMode::Gui));
                }
                false
            },
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down if self.rect.includes(position) => {
                        if let Some(i) = self.kbd.key_at(position) {
                            self.kbd.press(Some(i));
                            if self.kbd.pressed().is_some() {
                                let (rect, mode) = self.kbd.press_refresh(i);
                                rq.add(RenderData::no_wait(self.id, rect, mode));
                            }
                        }
                        true
                    },
                    FingerStatus::Up => {
                        self.stop_repeat();
                        if let Some(i) = self.kbd.release() {
                            rq.add(RenderData::no_wait(self.id, self.kbd.key_rect(i), UpdateMode::Gui));
                        }
                        self.rect.includes(position)
                    },
                    _ => self.rect.includes(position),
                }
            },
            _ => false,
        }
    }

    fn might_skip(&self, evt: &Event) -> bool {
        !matches!(*evt, Event::Gesture(..) | Event::Device(DeviceEvent::Finger { .. }) | Event::TypedWord(..))
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        self.kbd.render(fb, fonts, rect);
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, context: &mut Context) {
        let mut rect = rect;
        rect.min.y = rect.max.y - Kbd::height();
        self.stop_repeat();
        self.kbd = make_kbd(rect, self.mode);
        self.kbd.set_word(&self.word);
        self.rect = rect;
        context.kb_rect = rect;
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
}
