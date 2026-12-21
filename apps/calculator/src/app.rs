//! The root view, with Titos' chrome (status bar, header with home on the left), then
//! the display (history, expression, result) and the keypad.
//!
//! Keys: tap to type; hold `sin`/`cos`/`tan` for their inverse, hold ⌫ to clear.
//! A history line tapped puts its result in the expression. While typing, the value
//! is shown in gray below the expression; `=` shows it in black and adds it to the
//! history. After `=`, an operator goes on from the result (`ans`), anything else
//! starts again.

use std::fs;
use ui::color::{Color, BLACK, WHITE, GRAY06, GRAY07, GRAY10, GRAY13};
use ui::context::Context;
use ui::font::Fonts;
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{DeviceEvent, FingerStatus};
use ui::widgets::*;
use ui::view::{Bus, Event, Hub, Id, KeyboardEvent, RenderData, RenderQueue, View, ID_FEEDER};
use ui::rect;
use crate::eval::{format_number, Angle, Expression, Tok};

// Text sizes, in tenths of a point.
const HISTORY_SIZE: u32 = 76;
const EXPR_SIZE: u32 = 120;
const RESULT_SIZE: u32 = 200;
const DIGIT_SIZE: u32 = 130;
const FUNC_SIZE: u32 = 96;
const HINT_SIZE: u32 = 54;

const HISTORY_PATH: &str = "history.txt";
const PREFS_PATH: &str = "calculator.prefs";
const HISTORY_MAX: usize = 100;
const TITLE: &str = "Calculator";

// Geometry, in pixels at 300 DPI (the status bar and the header are Titos').
const MARGIN: f32 = 34.0;
const KEY_H: f32 = 135.0;
const KEY_GAP: f32 = 18.0;
const KEY_RADIUS: f32 = 22.0;
const EXPR_H: f32 = 110.0;
const RESULT_H: f32 = 160.0;
const HISTORY_ROW: f32 = 84.0;
// History rows the display keeps room for: on a shorter screen (the Voyage's 1448 px) the
// keys get shorter, down to KEY_H_MIN, rather than the history disappearing.
const HISTORY_ROWS_MIN: f32 = 2.0;
const KEY_H_MIN: f32 = 96.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Digit(char),
    Op(char),
    Open,
    Close,
    Func(&'static str),
    Const(&'static str),
    Square,
    Fact,
    Back,
    Clear,
    Equals,
}

const ROWS: usize = 6;
const COLUMNS: usize = 5;
const KEYS: [[Key; COLUMNS]; ROWS] = [
    [Key::Func("sin"), Key::Func("cos"), Key::Func("tan"), Key::Func("ln"), Key::Func("log")],
    [Key::Func("sqrt"), Key::Square, Key::Op('^'), Key::Open, Key::Close],
    [Key::Digit('7'), Key::Digit('8'), Key::Digit('9'), Key::Op('÷'), Key::Back],
    [Key::Digit('4'), Key::Digit('5'), Key::Digit('6'), Key::Op('×'), Key::Clear],
    [Key::Digit('1'), Key::Digit('2'), Key::Digit('3'), Key::Op('−'), Key::Const("pi")],
    [Key::Digit('0'), Key::Digit('.'), Key::Const("ans"), Key::Op('+'), Key::Equals],
];

impl Key {
    fn label(self) -> &'static str {
        match self {
            Key::Digit(c) => match c {
                '0' => "0", '1' => "1", '2' => "2", '3' => "3", '4' => "4",
                '5' => "5", '6' => "6", '7' => "7", '8' => "8", '9' => "9",
                _ => ".",
            },
            Key::Op(c) => match c {
                '+' => "+", '−' => "−", '×' => "×", '÷' => "÷", _ => "xʸ",
            },
            Key::Open => "(",
            Key::Close => ")",
            Key::Func("sqrt") => "√",
            Key::Func(f) => f,
            Key::Const("pi") => "π",
            Key::Const(c) => c,
            Key::Square => "x²",
            Key::Fact => "n!",
            Key::Back => "",
            Key::Clear => "AC",
            Key::Equals => "=",
        }
    }

    /// What a hold does, shown in the key's corner.
    fn hold_hint(self) -> Option<&'static str> {
        match self {
            Key::Func("sin") => Some("asin"),
            Key::Func("cos") => Some("acos"),
            Key::Func("tan") => Some("atan"),
            Key::Func("ln") => Some("eˣ"),
            Key::Const("pi") => Some("e"),
            Key::Op('^') => Some("n!"),
            _ => None,
        }
    }

    fn held(self) -> Key {
        match self {
            Key::Func("sin") => Key::Func("asin"),
            Key::Func("cos") => Key::Func("acos"),
            Key::Func("tan") => Key::Func("atan"),
            Key::Func("ln") => Key::Func("exp"),
            Key::Const("pi") => Key::Const("e"),
            Key::Op('^') => Key::Fact,
            Key::Back => Key::Clear,
            k => k,
        }
    }

    /// Fill, text color, text size.
    fn look(self) -> (Color, Color, u32) {
        match self {
            Key::Digit(_) => (WHITE, BLACK, DIGIT_SIZE),
            Key::Op(_) => (GRAY13, BLACK, DIGIT_SIZE),
            Key::Equals => (BLACK, WHITE, DIGIT_SIZE),
            Key::Back | Key::Clear => (GRAY13, BLACK, FUNC_SIZE),
            _ => (WHITE, BLACK, FUNC_SIZE),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Quit,
    Angle,
    ClearHistory,
}

struct Entry {
    expr: String,
    value: f64,
}

struct Regions {
    status: Rectangle,
    header: Rectangle,
    display: Rectangle,
    keypad: Rectangle,
}

pub struct CalcApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    expr: Expression,
    // After `=` (or a failed `=`): what it gave.
    done: Option<Result<f64, String>>,
    ans: f64,
    angle: Angle,
    history: Vec<Entry>,
    pressed: Option<(usize, usize)>,
    // The header's button under the finger.
    header_pressed: Option<HeaderHit>,
}

impl CalcApp {
    pub fn new(rect: Rectangle) -> CalcApp {
        let angle = match fs::read_to_string(PREFS_PATH) {
            Ok(s) if s.contains("angle=rad") => Angle::Rad,
            _ => Angle::Deg,
        };
        let history: Vec<Entry> = fs::read_to_string(HISTORY_PATH).unwrap_or_default().lines().filter_map(|line| {
            let (value, expr) = line.split_once('\t')?;
            Some(Entry { expr: expr.to_string(), value: value.parse().ok()? })
        }).collect();
        let ans = history.last().map_or(0.0, |e| e.value);
        CalcApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            expr: Expression::default(),
            done: None,
            ans,
            angle,
            history,
            pressed: None,
            header_pressed: None,
        }
    }

    /// The history and the angle unit, in the current directory.
    pub fn save(&self) {
        let start = self.history.len().saturating_sub(HISTORY_MAX);
        let text: String = self.history[start..].iter().map(|e| format!("{:?}\t{}\n", e.value, e.expr)).collect();
        fs::write(HISTORY_PATH, text).map_err(|e| eprintln!("Can't write {}: {}.", HISTORY_PATH, e)).ok();
        let prefs = if self.angle == Angle::Rad { "angle=rad\n" } else { "angle=deg\n" };
        fs::write(PREFS_PATH, prefs).map_err(|e| eprintln!("Can't write {}: {}.", PREFS_PATH, e)).ok();
    }

    /// A key's height: KEY_H (Oasis), less when the screen is too short for the display to
    /// show HISTORY_ROWS_MIN history rows above the expression and the result.
    fn key_h(&self) -> i32 {
        let head = px(STATUS_BAR_HEIGHT) + px(HEADER_HEIGHT);
        let display = px(RESULT_H) + px(EXPR_H) + 2 * px(12.0) + px(HISTORY_ROWS_MIN * HISTORY_ROW);
        let room = self.rect.height() as i32 - head - px(MARGIN) - ROWS as i32 * px(KEY_GAP) - display;
        (room / ROWS as i32).clamp(px(KEY_H_MIN), px(KEY_H))
    }

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = r.min.y + px(STATUS_BAR_HEIGHT);
        let head = status + px(HEADER_HEIGHT);
        let keys_h = ROWS as i32 * self.key_h() + (ROWS as i32 - 1) * px(KEY_GAP);
        let keypad_top = r.max.y - px(MARGIN) - keys_h;
        Regions {
            status: rect![r.min.x, r.min.y, r.max.x, status],
            header: rect![r.min.x, status, r.max.x, head],
            display: rect![r.min.x, head, r.max.x, keypad_top - px(KEY_GAP)],
            keypad: rect![r.min.x, keypad_top - px(KEY_GAP), r.max.x, r.max.y],
        }
    }

    fn key_rect(&self, row: usize, col: usize) -> Rectangle {
        let keypad = self.regions().keypad;
        let m = px(MARGIN);
        let gap = px(KEY_GAP);
        let width = keypad.width() as i32 - 2 * m;
        let x0 = keypad.min.x + m + (width + gap) * col as i32 / COLUMNS as i32;
        let x1 = keypad.min.x + m + (width + gap) * (col as i32 + 1) / COLUMNS as i32 - gap;
        let key_h = self.key_h();
        let y0 = keypad.min.y + gap + row as i32 * (key_h + gap);
        rect![x0, y0, x1, y0 + key_h]
    }

    fn key_at(&self, point: Point) -> Option<(usize, usize)> {
        (0..ROWS).flat_map(|row| (0..COLUMNS).map(move |col| (row, col)))
                 .find(|&(row, col)| self.key_rect(row, col).includes(point))
    }

    /// Home, the title, the angle unit (a black chip, tapped to switch) and, with a
    /// history, the trash to clear it.
    fn header(&self) -> Header<'static> {
        let angle = if self.angle == Angle::Deg { "DEG" } else { "RAD" };
        let mut header = Header::new(TITLE).lead("home-o")
                                           .item(HeaderItem::Chip { label: angle, active: true })
                                           .pressed(self.header_pressed);
        if !self.history.is_empty() {
            header = header.item(HeaderItem::Icon("trash"));
        }
        header
    }

    fn header_hit(&self, fonts: &mut Fonts, point: Point) -> Option<HeaderHit> {
        self.header().hit(fonts, &self.regions().header, point)
    }

    fn header_action(hit: HeaderHit) -> Action {
        match hit {
            HeaderHit::Lead => Action::Quit,
            HeaderHit::Item(0) => Action::Angle,
            HeaderHit::Item(_) => Action::ClearHistory,
        }
    }

    fn header_hit_rect(&self, fonts: &mut Fonts, hit: HeaderHit) -> Rectangle {
        self.header().hit_rect(fonts, &self.regions().header, hit)
    }

    /// The display's lines, bottom up: the result, the expression, then the history
    /// (newest first) as long as there's room.
    fn display_lines(&self) -> (Rectangle, Rectangle, Vec<(Rectangle, usize)>) {
        let d = self.regions().display;
        let m = px(MARGIN);
        let result = rect![d.min.x + m, d.max.y - px(RESULT_H), d.max.x - m, d.max.y];
        let expr = rect![d.min.x + m, result.min.y - px(EXPR_H), d.max.x - m, result.min.y];
        let mut rows = Vec::new();
        let mut bottom = expr.min.y - px(12.0);
        for i in (0..self.history.len()).rev() {
            let top = bottom - px(HISTORY_ROW);
            if top < d.min.y + px(12.0) {
                break;
            }
            rows.push((rect![d.min.x + m, top, d.max.x - m, bottom], i));
            bottom = top;
        }
        (expr, result, rows)
    }

    fn refresh(&self, rect: Rectangle, rq: &mut RenderQueue) {
        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Gui));
    }

    fn press(&mut self, key: Key, rq: &mut RenderQueue) {
        let history_len = self.history.len();
        if let Some(done) = self.done.take() {
            match (done, key) {
                // On from the result.
                (Ok(_), Key::Op(_) | Key::Square | Key::Fact) => {
                    self.expr.clear();
                    self.expr.push(Tok::Const("ans"));
                },
                (Ok(_), Key::Back) => (),
                (Ok(v), Key::Equals) => {
                    self.done = Some(Ok(v));
                    return;
                },
                (Ok(_), _) => self.expr.clear(),
                // An error: back to the expression, to fix it.
                (Err(_), _) => (),
            }
        }
        match key {
            Key::Digit(c) => self.expr.push(Tok::Digit(c)),
            Key::Op(c) => self.expr.push(Tok::Op(c)),
            Key::Open => self.expr.push(Tok::Open),
            Key::Close => self.expr.push(Tok::Close),
            Key::Func(f) => self.expr.push(Tok::Func(f)),
            Key::Const(c) => self.expr.push(Tok::Const(c)),
            Key::Square => {
                // Only after something to square: alone, `^` is refused and a bare 2 stayed.
                if self.expr.ends_operand() {
                    self.expr.push(Tok::Op('^'));
                    self.expr.push(Tok::Digit('2'));
                }
            },
            Key::Fact => self.expr.push(Tok::Fact),
            Key::Back => self.expr.backspace(),
            Key::Clear => self.expr.clear(),
            Key::Equals => {
                if !self.expr.is_empty() {
                    let res = self.expr.eval(self.angle, self.ans);
                    if let Ok(v) = res {
                        self.ans = v;
                        self.history.push(Entry { expr: self.expr.display_closed(), value: v });
                        if self.history.len() > HISTORY_MAX {
                            self.history.remove(0);
                        }
                        self.save();
                    }
                    self.done = Some(res);
                }
            },
        }
        self.refresh(self.regions().display, rq);
        if self.history.len() != history_len {
            self.refresh(self.regions().header, rq);
        }
    }

    fn do_action(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue) {
        match action {
            Action::Quit => {
                hub.send(Event::Quit).ok();
            },
            Action::Angle => {
                // A result shown stays (computed in the other unit, as the history says);
                // the value being typed is computed again.
                self.angle = if self.angle == Angle::Deg { Angle::Rad } else { Angle::Deg };
                self.save();
                self.refresh(self.regions().header, rq);
                self.refresh(self.regions().display, rq);
            },
            Action::ClearHistory => {
                self.history.clear();
                self.save();
                self.refresh(self.regions().header, rq);
                self.refresh(self.regions().display, rq);
            },
        }
    }

    fn handle_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, fonts: &mut Fonts) {
        if let Some((row, col)) = self.key_at(point) {
            self.press(KEYS[row][col], rq);
            return;
        }
        if let Some(hit) = self.header_hit(fonts, point) {
            self.do_action(Self::header_action(hit), hub, rq);
            return;
        }
        let (_, _, rows) = self.display_lines();
        if let Some(&(_, i)) = rows.iter().find(|(r, _)| r.includes(point)) {
            let value = self.history[i].value;
            if let Some(Ok(_)) | Some(Err(_)) = self.done.take() {
                self.expr.clear();
            }
            // After a number: times it, as it's computed (it showed `53` and gave 15).
            if self.expr.ends_operand() {
                self.expr.push(Tok::Op('×'));
            }
            self.expr.push(Tok::Num(value));
            self.refresh(self.regions().display, rq);
        }
    }

    fn handle_char(&mut self, c: char, rq: &mut RenderQueue) {
        let key = match c {
            '0'..='9' | '.' => Key::Digit(c),
            ',' => Key::Digit('.'),
            '+' => Key::Op('+'),
            '-' | '−' => Key::Op('−'),
            '*' | 'x' | '×' => Key::Op('×'),
            '/' | ':' | '÷' => Key::Op('÷'),
            '^' => Key::Op('^'),
            '(' => Key::Open,
            ')' => Key::Close,
            'p' | 'π' => Key::Const("pi"),
            'e' => Key::Const("e"),
            'a' => Key::Const("ans"),
            's' => Key::Func("sin"),
            'c' => Key::Func("cos"),
            't' => Key::Func("tan"),
            'l' => Key::Func("ln"),
            'g' => Key::Func("log"),
            'r' | '√' => Key::Func("sqrt"),
            '!' => Key::Fact,
            '=' => Key::Equals,
            _ => return,
        };
        self.press(key, rq);
    }

    // ---------------------------------------------------------------- drawing

    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        draw_status_bar(fb, fonts, &r, &Status::now());
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, header: Rectangle) {
        self.header().draw(fb, fonts, &header);
    }

    fn render_display(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, display: Rectangle) {
        fb.draw_rectangle(&display, WHITE);
        let (expr_rect, result_rect, rows) = self.display_lines();

        let hist = sans(HISTORY_SIZE);
        for (r, i) in rows {
            let e = &self.history[i];
            let value = format!("= {}", format_number(e.value));
            let vw = text_width(fonts, &hist, &value);
            let gap = px(24.0);
            let expr = fit_tail(fonts, &hist, &e.expr, r.width() as i32 - vw - gap);
            let ew = text_width(fonts, &hist, &expr);
            draw_label(fb, fonts, &hist, &value, &r, r.max.x - vw, GRAY06);
            draw_label(fb, fonts, &hist, &expr, &r, r.max.x - vw - gap - ew, GRAY07);
        }

        // The expression: black while typing, gray once evaluated.
        let st = sans(EXPR_SIZE);
        let typing = self.done.is_none();
        let shown = if typing { self.expr.display() } else { self.expr.display_closed() };
        let mut text = fit_tail(fonts, &st, &shown, expr_rect.width() as i32);
        // The parentheses still open, as a hint of what `=` closes.
        let open = self.expr.open_count();
        let hint: String = if typing { ")".repeat(open) } else { String::new() };
        let hw = if hint.is_empty() { 0 } else { text_width(fonts, &st, &hint) };
        if hw > 0 {
            text = fit_tail(fonts, &st, &shown, expr_rect.width() as i32 - hw);
        }
        let tw = text_width(fonts, &st, &text);
        let x = expr_rect.max.x - tw - hw;
        draw_label(fb, fonts, &st, &text, &expr_rect, x, if typing { BLACK } else { GRAY07 });
        if hw > 0 {
            draw_label(fb, fonts, &st, &hint, &expr_rect, x + tw, GRAY10);
        }

        // The result: the value so far in gray while typing, black after `=`.
        let (text, style, color) = match &self.done {
            Some(Ok(v)) => (format_number(*v), bold(RESULT_SIZE), BLACK),
            Some(Err(e)) => (e.clone(), bold(EXPR_SIZE), BLACK),
            None if self.expr.is_empty() => ("0".to_string(), bold(RESULT_SIZE), GRAY10),
            None => match self.expr.eval(self.angle, self.ans) {
                Ok(v) => (format_number(v), sans(RESULT_SIZE), GRAY07),
                Err(_) => (String::new(), sans(RESULT_SIZE), GRAY07),
            },
        };
        if !text.is_empty() {
            let text = fit_tail(fonts, &style, &text, result_rect.width() as i32);
            let w = text_width(fonts, &style, &text);
            draw_label(fb, fonts, &style, &text, &result_rect, result_rect.max.x - w, color);
        }
    }

    fn render_key(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: usize, col: usize) {
        let key = KEYS[row][col];
        let r = self.key_rect(row, col);
        let (mut fill, mut fg, size) = key.look();
        let pressed = self.pressed == Some((row, col));
        if pressed {
            (fill, fg) = if fill == BLACK { (WHITE, BLACK) } else { (BLACK, WHITE) };
        }
        let radius = px(KEY_RADIUS);
        rounded(fb, &r, radius, fill, None);
        if fill == WHITE {
            outline(fb, &r, radius, px(3.0), GRAY10);
        }
        if key == Key::Back {
            draw_icon(fb, "delete", px(64.0), r.center(), fg);
        } else {
            draw_centered(fb, fonts, &sans(size), key.label(), &r, fg);
        }
        if let Some(hint) = key.hold_hint() {
            let st = sans(HINT_SIZE);
            let w = text_width(fonts, &st, hint);
            let m = metrics(fonts, &st);
            let color = if pressed { WHITE } else { GRAY07 };
            draw_text(fb, fonts, &st, hint, r.max.x - px(16.0) - w, r.min.y + px(10.0) + m.ascender, None, color);
        }
    }

    fn render_keypad(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, keypad: Rectangle, rect: Rectangle) {
        fb.draw_rectangle(&keypad.intersection(&rect).unwrap_or(keypad), WHITE);
        for row in 0..ROWS {
            for col in 0..COLUMNS {
                if self.key_rect(row, col).overlaps(&rect) {
                    self.render_key(fb, fonts, row, col);
                }
            }
        }
    }
}

/// The end of `text` that fits in `max_width`, after an ellipsis when cut.
fn fit_tail(fonts: &mut Fonts, style: &ui::font::Style, text: &str, max_width: i32) -> String {
    if text_width(fonts, style, text) <= max_width {
        return text.to_string();
    }
    let mut start = 0;
    let indices: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    for &i in &indices {
        start = i;
        let candidate = format!("…{}", &text[i..]);
        if text_width(fonts, style, &candidate) <= max_width {
            return candidate;
        }
    }
    format!("…{}", &text[start..])
}

impl View for CalcApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(point)) => {
                self.handle_tap(point, hub, rq, &mut context.fonts);
                true
            },
            Event::Gesture(GestureEvent::HoldFingerShort(point, _)) => {
                if let Some((row, col)) = self.key_at(point) {
                    self.press(KEYS[row][col].held(), rq);
                }
                true
            },
            // A key shows pressed while the finger is on it (fast waveform).
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down => {
                        if let Some(k) = self.key_at(position) {
                            self.pressed = Some(k);
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k.0, k.1), UpdateMode::Fast));
                        } else if let Some(hit) = self.header_hit(&mut context.fonts, position) {
                            self.header_pressed = Some(hit);
                            rq.add(RenderData::no_wait(self.id, self.header_hit_rect(&mut context.fonts, hit), UpdateMode::Fast));
                        }
                    },
                    FingerStatus::Up => {
                        if let Some(k) = self.pressed.take() {
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k.0, k.1), UpdateMode::Gui));
                        }
                        if let Some(hit) = self.header_pressed.take() {
                            rq.add(RenderData::no_wait(self.id, self.header_hit_rect(&mut context.fonts, hit), UpdateMode::Gui));
                        }
                    },
                    FingerStatus::Motion => {
                        if let Some(k) = self.pressed.filter(|&k| !self.key_rect(k.0, k.1).includes(position)) {
                            self.pressed = None;
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k.0, k.1), UpdateMode::Gui));
                        }
                    },
                }
                false
            },
            // The PC keyboard in the emulator.
            Event::Keyboard(KeyboardEvent::Append(c)) => {
                self.handle_char(c, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Submit) => {
                self.press(Key::Equals, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { dir: LinearDir::Backward, .. }) => {
                self.press(Key::Back, rq);
                true
            },
            // Back to Titos, as in every app (AC clears).
            Event::Back => {
                self.do_action(Action::Quit, hub, rq);
                true
            },
            Event::ClockTick => {
                rq.add(RenderData::no_wait(self.id, self.regions().status, UpdateMode::Gui));
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let r = self.regions();
        if r.status.overlaps(&rect) {
            self.render_status(fb, fonts, r.status);
        }
        if r.header.overlaps(&rect) {
            self.render_header(fb, fonts, r.header);
        }
        if r.display.overlaps(&rect) {
            self.render_display(fb, fonts, r.display);
        }
        if r.keypad.overlaps(&rect) {
            self.render_keypad(fb, fonts, r.keypad, rect);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        // A key alone (pressed), or whole regions.
        let r = self.regions();
        if r.keypad.contains(rect) {
            return *rect;
        }
        let mut covered: Option<Rectangle> = rect.intersection(&self.rect);
        for section in [r.status, r.header, r.display, r.keypad] {
            if section.overlaps(rect) {
                match covered.as_mut() {
                    Some(c) => c.absorb(&section),
                    None => covered = Some(section),
                }
            }
        }
        covered.unwrap_or(*rect)
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
    }

    fn is_background(&self) -> bool {
        true
    }

    fn might_rotate(&self) -> bool {
        false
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

// Sleep screen: the shell's (the title, and how to wake up).
impl ui::app::App for CalcApp {
    fn name(&self) -> &str {
        TITLE
    }

    fn on_quit(&mut self) {
        self.save();
    }
}
