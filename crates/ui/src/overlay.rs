//! What the apps put over their screen: a popup menu, a dialog (a question with Cancel
//! and OK, and maybe a text field) and the text field itself. Re-exported by `ui`.
//!
//! Like the keyboard, they are drawn and hit-tested by the app, not child views: the app
//! keeps an `Option<Menu<A>>` or `Option<Dialog<A>>`, asks it what a tap hit, and draws
//! it last. `A` is the app's own action type.
//!
//! The look is File Manager's: a white card with a black outline and a soft shadow; menu
//! rows with an icon, a check mark, dimmed when disabled, inverted while pressed; Cancel
//! outlined and OK filled.

use crate::color::{Color, BLACK, WHITE, GRAY06, GRAY10, GRAY13, GRAY14};
use crate::font::Fonts;
use crate::framebuffer::Framebuffer;
use crate::geom::{Point, Rectangle};
use crate::widgets::*;

const MENU_ROW: f32 = 104.0;
const MENU_PAD: f32 = 12.0;
const MENU_MIN_W: f32 = 420.0;
const MENU_SIZE: u32 = 76;

/// A card: white, outlined in black, with a soft shadow below.
pub fn draw_card(fb: &mut dyn Framebuffer, r: &Rectangle, radius: i32) {
    let shadow = rect![r.min.x + px(4.0), r.min.y + px(10.0), r.max.x + px(4.0), r.max.y + px(10.0)];
    rounded(fb, &shadow, radius, GRAY13, None);
    rounded(fb, r, radius, WHITE, None);
    outline(fb, r, radius, px(3.0), BLACK);
}

/// A button: `filled` black with white text, or outlined; inverted while `pressed`.
pub fn draw_button(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, label: &str,
                   filled: bool, pressed: bool, enabled: bool) {
    let dark = filled != pressed;
    if dark {
        rounded(fb, r, px(22.0), if enabled { BLACK } else { GRAY10 }, None);
    } else {
        rounded(fb, r, px(22.0), WHITE, None);
        outline(fb, r, px(22.0), px(2.5), if enabled { BLACK } else { GRAY10 });
    }
    let fg: Color = if dark { WHITE } else if enabled { BLACK } else { GRAY10 };
    draw_centered(fb, fonts, &if filled { bold(72) } else { sans(72) }, label, r, fg);
}

// ------------------------------------------------------------------ Menu

pub struct MenuItem<A> {
    pub label: String,
    pub action: A,
    pub icon: Option<&'static str>,
    pub checked: bool,
    pub enabled: bool,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<String>, action: A) -> MenuItem<A> {
        MenuItem { label: label.into(), action, icon: None, checked: false, enabled: true }
    }

    pub fn icon(mut self, name: &'static str) -> MenuItem<A> {
        self.icon = Some(name);
        self
    }

    pub fn checked(mut self, checked: bool) -> MenuItem<A> {
        self.checked = checked;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> MenuItem<A> {
        self.enabled = enabled;
        self
    }
}

/// What a tap on the screen hit while a menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuHit<'a, A> {
    /// An enabled item.
    Item(&'a A),
    /// The menu, but nothing to do (a disabled item, the padding).
    Inside,
    /// Outside the menu: it should close.
    Outside,
}

pub struct Menu<A> {
    pub rect: Rectangle,
    pub items: Vec<MenuItem<A>>,
    pressed: Option<usize>,
}

impl<A> Menu<A> {
    /// A menu for `anchor` (the button that opened it, or the place held), right-aligned
    /// with it and below it, above it if it doesn't fit in `bounds` below.
    pub fn new(items: Vec<MenuItem<A>>, anchor: Rectangle, bounds: Rectangle, fonts: &mut Fonts) -> Menu<A> {
        let style = sans(MENU_SIZE);
        let icons = items.iter().any(|it| it.icon.is_some());
        let checks = items.iter().any(|it| it.checked);
        let text = items.iter().map(|it| text_width(fonts, &style, &it.label)).max().unwrap_or(0);
        let w = (px(40.0) + if icons { px(64.0) } else { 0 } + text + if checks { px(96.0) } else { px(48.0) })
                .max(px(MENU_MIN_W))
                .min(bounds.width() as i32 - 2 * px(24.0));
        let h = items.len() as i32 * px(MENU_ROW) + 2 * px(MENU_PAD);
        let margin = px(24.0);
        let x1 = anchor.max.x.clamp(bounds.min.x + margin + w, bounds.max.x - margin);
        let below = anchor.max.y + px(4.0);
        let y0 = if below + h <= bounds.max.y - margin {
            below
        } else {
            (anchor.min.y - px(12.0) - h).max(bounds.min.y + margin)
        };
        Menu { rect: rect![x1 - w, y0, x1, y0 + h], items, pressed: None }
    }

    /// The menu placed above `anchor` (for a bar at the bottom of the screen).
    pub fn above(mut self, anchor: Rectangle) -> Menu<A> {
        let h = self.rect.height() as i32;
        let y1 = anchor.min.y - px(12.0);
        self.rect = rect![self.rect.min.x, y1 - h, self.rect.max.x, y1];
        self
    }

    pub fn row(&self, i: usize) -> Rectangle {
        let y = self.rect.min.y + px(MENU_PAD) + i as i32 * px(MENU_ROW);
        rect![self.rect.min.x + px(8.0), y, self.rect.max.x - px(8.0), y + px(MENU_ROW)]
    }

    /// The row under `pt`, enabled or not.
    pub fn index_at(&self, pt: Point) -> Option<usize> {
        if !self.rect.includes(pt) {
            return None;
        }
        (0..self.items.len()).find(|&i| self.row(i).includes(pt))
    }

    pub fn hit(&self, pt: Point) -> MenuHit<'_, A> {
        if !self.rect.includes(pt) {
            return MenuHit::Outside;
        }
        match self.index_at(pt) {
            Some(i) if self.items[i].enabled => MenuHit::Item(&self.items[i].action),
            _ => MenuHit::Inside,
        }
    }

    /// The finger went down at `pt`: the row under it is drawn pressed. Returns the
    /// rectangle to refresh.
    pub fn press(&mut self, pt: Point) -> Option<Rectangle> {
        let i = self.index_at(pt).filter(|&i| self.items[i].enabled)?;
        self.pressed = Some(i);
        Some(self.row(i))
    }

    /// The finger was lifted: returns the rectangle of the row that was pressed.
    pub fn release(&mut self) -> Option<Rectangle> {
        self.pressed.take().map(|i| self.row(i))
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        draw_card(fb, &self.rect, px(28.0));
        let style = sans(MENU_SIZE);
        let icons = self.items.iter().any(|it| it.icon.is_some());
        for (i, it) in self.items.iter().enumerate() {
            let row = self.row(i);
            let pressed = self.pressed == Some(i);
            if pressed {
                rounded(fb, &row, px(18.0), BLACK, None);
            }
            let fg = if pressed { WHITE } else if it.enabled { BLACK } else { GRAY10 };
            if let Some(icon) = it.icon {
                draw_icon(fb, icon, px(46.0), pt!(row.min.x + px(52.0), row.center().y), fg);
            }
            let x = row.min.x + if icons { px(104.0) } else { px(40.0) };
            draw_label(fb, fonts, &style, &it.label, &row, x, fg);
            if it.checked {
                draw_icon(fb, "check", px(46.0), pt!(row.max.x - px(48.0), row.center().y), fg);
            }
        }
    }
}

// ------------------------------------------------------------------ Text field

/// Text being typed, the cursor counted in characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextField {
    pub text: String,
    pub cursor: usize,
}

impl TextField {
    /// `text`, the cursor at its end.
    pub fn new(text: &str) -> TextField {
        TextField { text: text.to_string(), cursor: text.chars().count() }
    }

    fn byte(&self, chars: usize) -> usize {
        self.text.char_indices().nth(chars).map_or(self.text.len(), |(i, _)| i)
    }

    /// Types `c` at the cursor, through Telex if `telex`.
    pub fn insert(&mut self, c: char, telex: bool) {
        let mut at = self.byte(self.cursor);
        crate::telex::insert(&mut self.text, &mut at, c, telex);
        self.cursor = self.text[..at].chars().count();
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            let (a, b) = (self.byte(self.cursor - 1), self.byte(self.cursor));
            self.text.replace_range(a..b, "");
            self.cursor -= 1;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.chars().count() {
            let (a, b) = (self.byte(self.cursor), self.byte(self.cursor + 1));
            self.text.replace_range(a..b, "");
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.text.chars().count());
    }

    /// The letters the cursor follows, for the keyboard's suggestions ([`crate::kbd::Kbd::set_word`]):
    /// none in the middle of a word.
    pub fn word(&self) -> &str {
        let at = self.byte(self.cursor);
        if self.text[at..].chars().next().is_some_and(char::is_alphabetic) {
            return "";
        }
        crate::kbd::word_before(&self.text, at)
    }

    /// A suggestion tapped: `word` and a space in place of [`TextField::word`].
    pub fn put_word(&mut self, word: &str) {
        let mut at = self.byte(self.cursor);
        crate::kbd::put_suggestion(&mut self.text, &mut at, word);
        self.cursor = self.text[..at].chars().count();
    }

    /// Draws the field in `r`: outlined in black with a cursor when `focused`, filled
    /// light gray otherwise. `secret` shows dots instead of the text. When the text is
    /// wider than the field, it scrolls so that the cursor stays in view.
    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, focused: bool, secret: bool) {
        if focused {
            rounded(fb, r, px(20.0), WHITE, None);
            outline(fb, r, px(20.0), px(3.0), BLACK);
        } else {
            rounded(fb, r, px(20.0), GRAY14, None);
        }
        self.render_text(fb, fonts, r, focused, secret);
    }

    /// The text alone, and the cursor when `focused`, in `r`: for a field drawn otherwise
    /// (the search screen's pill).
    pub fn render_text(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, focused: bool, secret: bool) {
        let style = sans(80);
        let shown: String = if secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() };
        let pad = px(30.0);
        let max = r.width() as i32 - 2 * pad;
        // One shaping gives the x of every character: the first one shown is the first that
        // lets the cursor fit, the last one the last that fits.
        let chars: Vec<char> = shown.chars().collect();
        let x = char_offsets(fonts, &style, &shown);
        let cursor = self.cursor.min(chars.len());
        let start = (0..=cursor).find(|&s| x[cursor] - x[s] <= max).unwrap_or(cursor);
        let end = (start..=chars.len()).rev().find(|&e| x[e] - x[start] <= max).unwrap_or(start);
        let visible: String = chars[start..end].iter().collect();
        let tx = r.min.x + pad;
        draw_label(fb, fonts, &style, &visible, r, tx, BLACK);
        if focused {
            let cx = tx + (x[cursor] - x[start]).min(max);
            fb.draw_rectangle(&rect![cx, r.min.y + px(24.0), cx + px(3.0), r.max.y - px(24.0)], BLACK);
        }
    }
}

// ------------------------------------------------------------------ Dialog

/// Where a dialog goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Centered in this rectangle (the app's body).
    Center(Rectangle),
    /// Its bottom at this y (just above the keyboard), across `Rectangle`.
    Above(Rectangle, i32),
}

/// What a tap hit while a dialog is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogHit {
    Ok,
    Cancel,
    Field,
    /// The card, but nothing to do.
    Inside,
    /// Outside the card: the app may close it.
    Outside,
}

/// The rectangles of a laid out dialog.
#[derive(Debug, Clone, Copy)]
pub struct DialogRects {
    pub card: Rectangle,
    pub field: Option<Rectangle>,
    pub cancel: Rectangle,
    pub ok: Rectangle,
}

/// A question: a title, a gray message, maybe a text field, Cancel and OK. `action`
/// says what OK does.
pub struct Dialog<A> {
    pub title: String,
    pub message: String,
    pub ok: String,
    pub action: A,
    pub field: Option<TextField>,
    /// Shown under the field (or the message): what's wrong with the answer.
    pub error: Option<String>,
    pressed: Option<DialogHit>,
    // The message wrapped at a width (`rects` and `render` both need it): width, message, lines.
    wrapped: std::cell::RefCell<Option<(i32, String, Vec<String>)>>,
}

const SIDE: f32 = 70.0;
const PAD: f32 = 56.0;
const MAX_W: f32 = 1100.0;
const MSG_SIZE: u32 = 74;
const MSG_LINE: f32 = 64.0;
const MSG_LINES: usize = 6;

impl<A> Dialog<A> {
    pub fn new(title: impl Into<String>, message: impl Into<String>, ok: impl Into<String>, action: A) -> Dialog<A> {
        Dialog { title: title.into(), message: message.into(), ok: ok.into(), action,
                 field: None, error: None, pressed: None, wrapped: Default::default() }
    }

    /// Adds a text field holding `text`.
    pub fn with_field(mut self, field: TextField) -> Dialog<A> {
        self.field = Some(field);
        self
    }

    fn message_lines(&self, fonts: &mut Fonts, w: i32) -> Vec<String> {
        if self.message.is_empty() {
            return Vec::new();
        }
        if let Some((cw, cm, lines)) = self.wrapped.borrow().as_ref() {
            if *cw == w && *cm == self.message {
                return lines.clone();
            }
        }
        let mut lines = wrap_words(fonts, &sans(MSG_SIZE), &self.message, w - 2 * px(PAD));
        lines.truncate(MSG_LINES);
        *self.wrapped.borrow_mut() = Some((w, self.message.clone(), lines.clone()));
        lines
    }

    pub fn rects(&self, fonts: &mut Fonts, place: Place) -> DialogRects {
        let across = match place { Place::Center(r) | Place::Above(r, _) => r };
        let w = (across.width() as i32 - 2 * px(SIDE)).min(px(MAX_W));
        let lines = self.message_lines(fonts, w).len() as i32;
        let mut h = px(PAD) + px(80.0) + lines * px(MSG_LINE) + px(36.0) + px(100.0) + px(48.0);
        if self.field.is_some() {
            h += px(116.0) + px(56.0);
        } else if self.error.is_some() {
            h += px(MSG_LINE);
        }
        let cx = across.center().x;
        let y0 = match place {
            Place::Center(r) => r.center().y - h / 2,
            Place::Above(_, bottom) => bottom - px(40.0) - h,
        };
        let card = rect![cx - w / 2, y0, cx + w / 2, y0 + h];
        let field = self.field.as_ref().map(|_| {
            let y = card.min.y + px(PAD) + px(80.0) + lines * px(MSG_LINE) + px(10.0);
            rect![card.min.x + px(PAD), y, card.max.x - px(PAD), y + px(116.0)]
        });
        let (bw, bh) = (px(250.0), px(100.0));
        let ok = rect![card.max.x - px(48.0) - bw, card.max.y - px(48.0) - bh, card.max.x - px(48.0), card.max.y - px(48.0)];
        let cancel = rect![ok.min.x - px(20.0) - bw, ok.min.y, ok.min.x - px(20.0), ok.max.y];
        DialogRects { card, field, cancel, ok }
    }

    pub fn hit(&self, pt: Point, fonts: &mut Fonts, place: Place) -> DialogHit {
        let r = self.rects(fonts, place);
        if r.ok.includes(pt) {
            DialogHit::Ok
        } else if r.cancel.includes(pt) {
            DialogHit::Cancel
        } else if r.field.is_some_and(|f| f.includes(pt)) {
            DialogHit::Field
        } else if r.card.includes(pt) {
            DialogHit::Inside
        } else {
            DialogHit::Outside
        }
    }

    /// The finger went down at `pt`: a button under it is drawn pressed. Returns the
    /// rectangle to refresh.
    pub fn press(&mut self, pt: Point, fonts: &mut Fonts, place: Place) -> Option<Rectangle> {
        let r = self.rects(fonts, place);
        let (hit, rect) = if r.ok.includes(pt) {
            (DialogHit::Ok, r.ok)
        } else if r.cancel.includes(pt) {
            (DialogHit::Cancel, r.cancel)
        } else {
            return None;
        };
        self.pressed = Some(hit);
        Some(rect)
    }

    /// The finger was lifted: returns the rectangle of the button that was pressed.
    pub fn release(&mut self, fonts: &mut Fonts, place: Place) -> Option<Rectangle> {
        let r = self.rects(fonts, place);
        match self.pressed.take()? {
            DialogHit::Ok => Some(r.ok),
            _ => Some(r.cancel),
        }
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, place: Place) {
        let r = self.rects(fonts, place);
        draw_card(fb, &r.card, px(36.0));
        let x = r.card.min.x + px(PAD);
        let tw = r.card.width() as i32 - 2 * px(PAD);
        draw_text(fb, fonts, &bold(88), &self.title, x, r.card.min.y + px(PAD) + px(62.0), Some(tw), BLACK);
        let msg = sans(MSG_SIZE);
        let lines = self.message_lines(fonts, r.card.width() as i32);
        let msg_top = r.card.min.y + px(PAD) + px(80.0) + px(50.0);
        for (k, line) in lines.iter().enumerate() {
            draw_text(fb, fonts, &msg, line, x, msg_top + k as i32 * px(MSG_LINE), None, GRAY06);
        }
        if let (Some(f), Some(field)) = (r.field, self.field.as_ref()) {
            field.render(fb, fonts, &f, true, false);
            if let Some(err) = &self.error {
                draw_text(fb, fonts, &sans(64), err, f.min.x, f.max.y + px(46.0), Some(tw), BLACK);
            }
        } else if let Some(err) = &self.error {
            draw_text(fb, fonts, &sans(64), err, x, msg_top + lines.len() as i32 * px(MSG_LINE), Some(tw), BLACK);
        }
        draw_button(fb, fonts, &r.cancel, "Cancel", false, self.pressed == Some(DialogHit::Cancel), true);
        draw_button(fb, fonts, &r.ok, &self.ok, true, self.pressed == Some(DialogHit::Ok), true);
    }
}
