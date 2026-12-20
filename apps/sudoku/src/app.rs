//! The root view, with Titos' chrome (status bar, header with home on the left and the
//! levels on the right), then the grid and the keypad (digits, then undo, erase, notes, hint).
//!
//! Tap a cell, then a digit: the digit again erases it. With Notes on, digits are pencil
//! notes. Digits that clash with their row, column or box are shown inverted. Tapping a
//! level starts a new game (twice when a game is under way). The game is saved when
//! Sudoku quits or the Kindle sleeps, and comes back the next time.

use std::fs;
use ui::color::{BLACK, WHITE, GRAY06, GRAY07, GRAY08, GRAY10, GRAY12, GRAY13, GRAY14};
use ui::context::Context;
use ui::device::CURRENT_DEVICE;
use ui::font::{Family, Fonts, Style, Variant};
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{DeviceEvent, FingerStatus};
use ui::widgets::*;
use ui::view::{Bus, Event, Hub, Id, KeyboardEvent, RenderData, RenderQueue, View, ID_FEEDER};
use ui::{pt, rect};
use crate::game::{Game, Level};

// Text sizes, in tenths of a point.
const KEY_DIGIT_SIZE: u32 = 150;
const KEY_LABEL_SIZE: u32 = 64;
const COUNT_SIZE: u32 = 48;

const STATE_PATH: &str = "sudoku.state";
const TITLE: &str = "Sudoku";

// Geometry, in pixels at 300 DPI (the status bar and the header are Titos').
const MARGIN: f32 = 34.0;
const DIGIT_H: f32 = 150.0;
const ACTION_H: f32 = 120.0;
const KEY_GAP: f32 = 16.0;
const KEY_RADIUS: f32 = 22.0;
const BOARD_GAP: f32 = 30.0;
const THIN: f32 = 2.0;
const THICK: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Key {
    Digit(u8),
    Undo,
    Erase,
    Notes,
    Hint,
}

const ACTIONS: [Key; 4] = [Key::Undo, Key::Erase, Key::Notes, Key::Hint];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Quit,
    Level(Level),
}

struct Regions {
    status: Rectangle,
    header: Rectangle,
    board: Rectangle,
    keypad: Rectangle,
}

pub struct SudokuApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    game: Game,
    selected: Option<(usize, usize)>,
    notes_mode: bool,
    // A level tapped once while a game is under way: tapped again, a new game.
    confirm: Option<Level>,
    pressed: Option<Key>,
    // The header's button under the finger.
    header_pressed: Option<HeaderHit>,
}

/// A text style whose em is `em` pixels (its size in 1/64 pt).
fn style_for(variant: Variant, em: i32) -> Style {
    Style { family: Family::SansSerif, variant, size: (em as f32 * 72.0 * 64.0 / CURRENT_DEVICE.dpi as f32) as u32 }
}

impl SudokuApp {
    pub fn new(rect: Rectangle) -> SudokuApp {
        let game = fs::read_to_string(STATE_PATH).ok()
                      .and_then(|s| Game::from_text(&s))
                      .unwrap_or_else(|| Game::new(Level::Medium));
        SudokuApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            game,
            selected: None,
            notes_mode: false,
            confirm: None,
            pressed: None,
            header_pressed: None,
        }
    }

    /// The game, in the current directory. The clock stops (quitting or going to sleep).
    pub fn save(&mut self) {
        self.game.pause();
        self.store();
    }

    /// The clock goes on (waking up).
    pub fn resume(&mut self) {
        self.game.resume();
    }

    fn store(&self) {
        fs::write(STATE_PATH, self.game.to_text()).map_err(|e| eprintln!("Can't write {}: {}.", STATE_PATH, e)).ok();
    }

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = r.min.y + px(STATUS_BAR_HEIGHT);
        let head = status + px(HEADER_HEIGHT);
        let keys_h = px(DIGIT_H) + px(KEY_GAP) + px(ACTION_H);
        let keypad_top = r.max.y - px(MARGIN) - keys_h - px(BOARD_GAP);
        Regions {
            status: rect![r.min.x, r.min.y, r.max.x, status],
            header: rect![r.min.x, status, r.max.x, head],
            board: rect![r.min.x, head, r.max.x, keypad_top],
            keypad: rect![r.min.x, keypad_top, r.max.x, r.max.y],
        }
    }

    /// The grid's square, centered in the board region, and a cell's side.
    fn grid(&self) -> (Rectangle, i32) {
        let b = self.regions().board;
        let avail = (b.width() as i32 - 2 * px(MARGIN)).min(b.height() as i32 - 2 * px(BOARD_GAP));
        let cell = avail / 9;
        let side = cell * 9;
        let x0 = b.center().x - side / 2;
        let y0 = b.min.y + (b.height() as i32 - side) / 2;
        (rect![x0, y0, x0 + side, y0 + side], cell)
    }

    fn cell_rect(&self, r: usize, c: usize) -> Rectangle {
        let (g, s) = self.grid();
        let (x, y) = (g.min.x + c as i32 * s, g.min.y + r as i32 * s);
        rect![x, y, x + s, y + s]
    }

    fn cell_at(&self, p: Point) -> Option<(usize, usize)> {
        let (g, s) = self.grid();
        if !g.includes(p) {
            return None;
        }
        let (r, c) = (((p.y - g.min.y) / s) as usize, ((p.x - g.min.x) / s) as usize);
        (r < 9 && c < 9).then_some((r, c))
    }

    fn key_rect(&self, key: Key) -> Rectangle {
        let k = self.regions().keypad;
        let m = px(MARGIN);
        let gap = px(KEY_GAP);
        let width = k.width() as i32 - 2 * m;
        let (col, cols, y0, h) = match key {
            Key::Digit(d) => (d as i32 - 1, 9, k.min.y + px(BOARD_GAP), px(DIGIT_H)),
            _ => {
                let i = ACTIONS.iter().position(|&a| a == key).unwrap_or(0) as i32;
                (i, ACTIONS.len() as i32, k.min.y + px(BOARD_GAP) + px(DIGIT_H) + gap, px(ACTION_H))
            },
        };
        let x0 = k.min.x + m + (width + gap) * col / cols;
        let x1 = k.min.x + m + (width + gap) * (col + 1) / cols - gap;
        rect![x0, y0, x1, y0 + h]
    }

    fn keys() -> impl Iterator<Item = Key> {
        (1..=9).map(Key::Digit).chain(ACTIONS)
    }

    fn key_at(&self, p: Point) -> Option<Key> {
        SudokuApp::keys().find(|&k| self.key_rect(k).includes(p))
    }

    /// Home, the title, then a chip per level (the game's in black): tapped, a new game.
    fn header(&self) -> Header<'static> {
        Header::new(TITLE).lead("home-o")
              .items(Level::ALL.map(|level| HeaderItem::Chip { label: level.label(), active: level == self.game.level }))
              .pressed(self.header_pressed)
    }

    fn header_hit(&self, fonts: &mut Fonts, point: Point) -> Option<HeaderHit> {
        self.header().hit(fonts, &self.regions().header, point)
    }

    fn header_hit_rect(&self, fonts: &mut Fonts, hit: HeaderHit) -> Rectangle {
        self.header().hit_rect(fonts, &self.regions().header, hit)
    }

    fn refresh(&self, rect: Rectangle, rq: &mut RenderQueue) {
        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Gui));
    }

    fn refresh_all(&self, rq: &mut RenderQueue) {
        let r = self.regions();
        self.refresh(r.status, rq);
        self.refresh(r.board, rq);
        self.refresh(r.keypad, rq);
    }

    fn new_game(&mut self, level: Level, rq: &mut RenderQueue) {
        self.game = Game::new(level);
        self.selected = None;
        self.confirm = None;
        self.store();
        let r = self.regions();
        rq.add(RenderData::no_wait(self.id, rect![r.status.min.x, r.status.min.y, r.keypad.max.x, r.keypad.max.y], UpdateMode::Full));
    }

    fn after_move(&mut self, hub: &Hub, rq: &mut RenderQueue) {
        self.store();
        if self.game.is_solved() {
            self.selected = None;
            let mins = (self.game.played().as_secs() + 30) / 60;
            hub.send(Event::Notify(format!("Solved in {} min. Tap a level for a new game.", mins))).ok();
        }
        self.refresh_all(rq);
    }

    fn press(&mut self, key: Key, hub: &Hub, rq: &mut RenderQueue) {
        self.confirm = None;
        match key {
            Key::Digit(d) => {
                let Some((r, c)) = self.selected else {
                    hub.send(Event::Notify("Tap a cell first.".to_string())).ok();
                    return;
                };
                let changed = if self.notes_mode && self.game.value(r, c) == 0 {
                    self.game.toggle_note(r, c, d)
                } else {
                    self.game.set(r, c, d)
                };
                if changed {
                    self.after_move(hub, rq);
                }
            },
            Key::Erase => {
                if let Some((r, c)) = self.selected {
                    if self.game.value(r, c) != 0 || self.game.notes(r, c) != 0 {
                        let d = self.game.value(r, c);
                        if d != 0 {
                            self.game.set(r, c, d);
                        } else {
                            self.game.set(r, c, 0);
                        }
                        self.after_move(hub, rq);
                    }
                }
            },
            Key::Undo => {
                if let Some(cell) = self.game.undo() {
                    self.selected = Some(cell);
                    self.after_move(hub, rq);
                }
            },
            Key::Notes => {
                self.notes_mode = !self.notes_mode;
                self.refresh(self.key_rect(Key::Notes), rq);
            },
            Key::Hint => {
                if let Some(cell) = self.game.hint(self.selected) {
                    self.selected = Some(cell);
                    self.after_move(hub, rq);
                }
            },
        }
    }

    fn select(&mut self, cell: (usize, usize), rq: &mut RenderQueue) {
        self.confirm = None;
        if self.selected != Some(cell) {
            self.selected = Some(cell);
            self.refresh(self.regions().board, rq);
        }
    }

    fn do_action(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue) {
        match action {
            Action::Quit => {
                hub.send(Event::Quit).ok();
            },
            Action::Level(level) => {
                if !self.game.has_progress() || self.game.is_solved() || self.confirm == Some(level) {
                    self.new_game(level, rq);
                } else {
                    self.confirm = Some(level);
                    hub.send(Event::Notify(format!("Tap {} again to start a new game.", level.label()))).ok();
                }
            },
        }
    }

    fn handle_tap(&mut self, point: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(cell) = self.cell_at(point) {
            self.select(cell, rq);
        } else if let Some(key) = self.key_at(point) {
            self.press(key, hub, rq);
        } else if let Some(hit) = self.header_hit(&mut context.fonts, point) {
            let action = match hit {
                HeaderHit::Lead => Action::Quit,
                HeaderHit::Item(i) => Action::Level(Level::ALL[i]),
            };
            self.do_action(action, hub, rq);
        }
    }

    fn move_selection(&mut self, dr: i32, dc: i32, rq: &mut RenderQueue) {
        let (r, c) = self.selected.unwrap_or((4, 4));
        let cell = (((r as i32 + dr).rem_euclid(9)) as usize, ((c as i32 + dc).rem_euclid(9)) as usize);
        self.select(cell, rq);
    }

    fn handle_char(&mut self, ch: char, hub: &Hub, rq: &mut RenderQueue) {
        match ch {
            '1'..='9' => self.press(Key::Digit(ch as u8 - b'0'), hub, rq),
            '0' | ' ' => self.press(Key::Erase, hub, rq),
            'n' => self.press(Key::Notes, hub, rq),
            'u' => self.press(Key::Undo, hub, rq),
            'h' => self.press(Key::Hint, hub, rq),
            'w' | 'k' => self.move_selection(-1, 0, rq),
            's' | 'j' => self.move_selection(1, 0, rq),
            'a' => self.move_selection(0, -1, rq),
            'd' | 'l' => self.move_selection(0, 1, rq),
            _ => (),
        }
    }

    // ---------------------------------------------------------------- drawing

    fn status_text(&self) -> String {
        let mins = self.game.played().as_secs() / 60;
        if self.game.is_solved() {
            format!("Solved · {} min", mins.max(1))
        } else {
            format!("{} · {} min · {}/81", self.game.level.label(), mins, self.game.filled())
        }
    }

    /// Titos' status bar, with the game in the middle (unless something plays there).
    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        draw_status_bar(fb, fonts, &r, &Status::now());
        if now_playing().is_none() {
            let area = now_playing_area(&r);
            let line = px(1.5).max(1);
            let baseline = centered_baseline(fonts, &STATUS_STYLE, &rect![r.min.x, r.min.y, r.max.x, r.max.y - line]);
            let text = self.status_text();
            let tw = text_width(fonts, &STATUS_STYLE, &text).min(area.width() as i32);
            draw_text(fb, fonts, &STATUS_STYLE, &text, area.center().x - tw / 2, baseline, Some(tw), GRAY06);
        }
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, header: Rectangle) {
        self.header().draw(fb, fonts, &header);
    }

    fn render_board(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, board: Rectangle) {
        fb.draw_rectangle(&board, WHITE);
        let (g, s) = self.grid();
        let sel = self.selected;
        let sel_digit = sel.map_or(0, |(r, c)| self.game.value(r, c));
        let digit_em = s * 72 / 100;
        let (given_st, user_st) = (style_for(Variant::BOLD, digit_em), style_for(Variant::REGULAR, digit_em));
        let note_st = style_for(Variant::REGULAR, s * 26 / 100);

        for r in 0..9 {
            for c in 0..9 {
                let cell = self.cell_rect(r, c);
                let v = self.game.value(r, c);
                let fill = match sel {
                    Some(p) if p == (r, c) => GRAY10,
                    _ if v != 0 && v == sel_digit => GRAY12,
                    Some((sr, sc)) if sr == r || sc == c || (sr / 3 == r / 3 && sc / 3 == c / 3) => GRAY14,
                    _ => WHITE,
                };
                if fill != WHITE {
                    fb.draw_rectangle(&cell, fill);
                }
                if v != 0 {
                    let given = self.game.is_given(r, c);
                    if !given && self.game.conflicts(r, c) {
                        let inset = s / 8;
                        let mark = rect![cell.min.x + inset, cell.min.y + inset, cell.max.x - inset, cell.max.y - inset];
                        rounded(fb, &mark, px(14.0), BLACK, None);
                        draw_centered(fb, fonts, &user_st, &v.to_string(), &cell, WHITE);
                    } else {
                        draw_centered(fb, fonts, if given { &given_st } else { &user_st }, &v.to_string(), &cell, BLACK);
                    }
                } else {
                    let notes = self.game.notes(r, c);
                    if notes != 0 {
                        let t = s / 3;
                        for d in 1..=9u8 {
                            if notes & (1 << d) != 0 {
                                let (i, j) = (((d - 1) / 3) as i32, ((d - 1) % 3) as i32);
                                let small = rect![cell.min.x + j * t, cell.min.y + i * t, cell.min.x + (j + 1) * t, cell.min.y + (i + 1) * t];
                                draw_centered(fb, fonts, &note_st, &d.to_string(), &small, GRAY06);
                            }
                        }
                    }
                }
            }
        }

        // Lines: thin between cells, thick around boxes and the grid.
        let (thin, thick) = (px(THIN).max(1), px(THICK).max(2));
        for i in 0..=9 {
            let (t, color) = if i % 3 == 0 { (thick, BLACK) } else { (thin, GRAY07) };
            let off = (i * s - t / 2).clamp(0, 9 * s - t);
            fb.draw_rectangle(&rect![g.min.x + off, g.min.y, g.min.x + off + t, g.max.y], color);
            fb.draw_rectangle(&rect![g.min.x, g.min.y + off, g.max.x, g.min.y + off + t], color);
        }
    }

    fn render_key(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, key: Key) {
        let r = self.key_rect(key);
        let pressed = self.pressed == Some(key);
        let active = key == Key::Notes && self.notes_mode;
        let (mut fill, mut fg) = match key {
            Key::Digit(_) => (WHITE, BLACK),
            _ if active => (BLACK, WHITE),
            _ => (GRAY13, BLACK),
        };
        if pressed {
            (fill, fg) = if fill == BLACK { (WHITE, BLACK) } else { (BLACK, WHITE) };
        }
        let radius = px(KEY_RADIUS);
        rounded(fb, &r, radius, fill, None);
        if fill == WHITE {
            outline(fb, &r, radius, px(3.0), GRAY10);
        }
        match key {
            Key::Digit(d) => {
                let left = 9usize.saturating_sub(self.game.count(d));
                let color = if left == 0 && !pressed { GRAY10 } else { fg };
                draw_centered(fb, fonts, &sans(KEY_DIGIT_SIZE), &d.to_string(), &r, color);
                if left > 0 {
                    let st = sans(COUNT_SIZE);
                    let text = left.to_string();
                    let w = text_width(fonts, &st, &text);
                    let m = metrics(fonts, &st);
                    draw_text(fb, fonts, &st, &text, r.max.x - px(14.0) - w, r.min.y + px(8.0) + m.ascender, None,
                              if pressed { WHITE } else { GRAY07 });
                }
            },
            _ => {
                let (icon, label) = match key {
                    Key::Undo => ("undo", "Undo"),
                    Key::Erase => ("eraser", "Erase"),
                    Key::Notes => ("pencil", if self.notes_mode { "Notes on" } else { "Notes" }),
                    _ => ("lightbulb", "Hint"),
                };
                let st = sans(KEY_LABEL_SIZE);
                let isz = px(50.0);
                let gap = px(14.0);
                let w = isz + gap + text_width(fonts, &st, label);
                let x = r.center().x - w / 2;
                let dim = key == Key::Undo && !self.game.can_undo() && !pressed;
                let color = if dim { GRAY08 } else { fg };
                draw_icon(fb, icon, isz, pt!(x + isz / 2, r.center().y), color);
                draw_label(fb, fonts, &st, label, &r, x + isz + gap, color);
            },
        }
    }

    fn render_keypad(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, keypad: Rectangle, rect: Rectangle) {
        fb.draw_rectangle(&keypad.intersection(&rect).unwrap_or(keypad), WHITE);
        for key in SudokuApp::keys() {
            if self.key_rect(key).overlaps(&rect) {
                self.render_key(fb, fonts, key);
            }
        }
    }
}

impl View for SudokuApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(point)) => {
                self.handle_tap(point, hub, rq, context);
                true
            },
            // A key shows pressed while the finger is on it (fast waveform).
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down => {
                        if let Some(k) = self.key_at(position) {
                            self.pressed = Some(k);
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k), UpdateMode::Fast));
                        } else if let Some(hit) = self.header_hit(&mut context.fonts, position) {
                            self.header_pressed = Some(hit);
                            rq.add(RenderData::no_wait(self.id, self.header_hit_rect(&mut context.fonts, hit), UpdateMode::Fast));
                        }
                    },
                    FingerStatus::Up => {
                        if let Some(k) = self.pressed.take() {
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k), UpdateMode::Gui));
                        }
                        if let Some(hit) = self.header_pressed.take() {
                            rq.add(RenderData::no_wait(self.id, self.header_hit_rect(&mut context.fonts, hit), UpdateMode::Gui));
                        }
                    },
                    FingerStatus::Motion => {
                        if let Some(k) = self.pressed.filter(|&k| !self.key_rect(k).includes(position)) {
                            self.pressed = None;
                            rq.add(RenderData::no_wait(self.id, self.key_rect(k), UpdateMode::Gui));
                        }
                    },
                }
                false
            },
            // The PC keyboard in the emulator.
            Event::Keyboard(KeyboardEvent::Append(c)) => {
                self.handle_char(c, hub, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { .. }) => {
                self.press(Key::Erase, hub, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Move { dir, .. }) => {
                self.move_selection(0, if dir == LinearDir::Backward { -1 } else { 1 }, rq);
                true
            },
            // Back to Titos, as in every app (the game is kept; Undo has its key).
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
        if r.board.overlaps(&rect) {
            self.render_board(fb, fonts, r.board);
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
        for section in [r.status, r.header, r.board, r.keypad] {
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
impl ui::app::App for SudokuApp {
    fn name(&self) -> &str {
        TITLE
    }

    fn on_quit(&mut self) {
        self.save();
    }

    fn on_wake(&mut self) {
        self.resume();
    }
}
