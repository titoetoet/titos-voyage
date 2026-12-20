//! The on-screen keyboard of Titos and its apps (Notes, Settings, File Manager…), in the manner
//! of the Kindle's: white keys on a light gray panel, the function keys darker, under a strip
//! of word suggestions. Four layers: letters, digits, symbols and, for prose, emoji. Drawn and hit-tested by the
//! app (not a child view), so a key press only refreshes that key.
//!
//! The strip above the keys has the cursor's arrows on the left, the hide key on the right
//! and, in between, up to three words that complete the word being typed, in English and
//! in Vietnamese ([`crate::suggest`]): the app tells the keyboard that word
//! ([`Kbd::set_word`]) and puts in its place the word a tap gives ([`Out::Suggestion`]).
//!
//! What changes between apps is said when building it:
//! - [`Mode`]: the keys on both sides of the space bar (`,.` for text, `_.` for names, `/.`
//!   for addresses), or digits first.
//! - [`Enter`]: what the return key says (a new line, Search, or a word like "Join").
//! - [`Kbd::with_telex`]: a globe key that switches Telex; the space bar says which.
//! - [`Kbd::with_suggestions`]: the words in the strip.
//!
//! Holding backspace keeps deleting (`Event::Keyboard(Delete)` on the hub) until the
//! finger is lifted; holding any other key is a tap, so slow presses still type.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use crate::color::{Color, BLACK, WHITE, GRAY10, GRAY11, GRAY13};
use crate::font::Fonts;
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{LinearDir, Point, Rectangle};
use crate::suggest::{self, Lang};
use crate::view::{Event, Hub, KeyboardEvent, TextKind};
use crate::widgets::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Return,
    Shift,
    // Switches to a layer: 0 letters, 1 digits, 2 symbols, 3 emoji (on the emoji layer, back
    // to the layer before).
    Layer(u8),
    // A page of the emoji layer.
    Page(u8),
    Globe,
    Space,
    Left,
    Right,
    Hide,
    // A word of the strip, by its place.
    Word(u8),
}

/// What a tap on the keyboard asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Text(char),
    Backspace,
    Return,
    Left,
    Right,
    Globe,
    Hide,
    /// A suggested word, to put in place of the letters before the cursor (the word given to
    /// [`Kbd::set_word`]), followed by a space. Telex mustn't touch it.
    Suggestion(String),
    // The layer or the shift changed: redraw the keyboard.
    Redraw,
    // An empty place of the strip.
    Nothing,
}

/// What is typed, which picks the keys next to the space bar and the first layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Prose: `,` and `.`.
    Text,
    /// File and network names: `_` and `.`.
    Name,
    /// Addresses: `/` and `.`.
    Url,
    /// Opens on the digits.
    Number,
}

/// What the return key says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enter {
    /// A new line (the ⏎ icon).
    Newline,
    /// A magnifier.
    Search,
    /// A short word: "Done", "Join", "Next"…
    Label(&'static str),
}

// Rows of (key, width in key units), after a leading offset. The grid is 10 units wide.
type Row = (f32, Vec<(Key, f32)>);

const UNITS: f32 = 10.0;
// The words of the strip.
pub const WORDS: usize = 3;
// The emoji layer's pages, three rows of ten. Only emoji of one code point (a backspace
// deletes them whole) that have an image (tools/emoji-images.py: keep both lists the same).
const EMOJI: [&str; 7] = [
    "😀😃😄😁😆😅😂😊😇😉😍😘😗😙😚😋😛😜😝😎😏😌😐😑😒😓😔😕😖😞",
    "😟😠😡😢😣😤😥😦😧😨😩😪😫😬😭😮😯😰😱😲😳😴😵😶😷😸😹😻😽🙀",
    "👍👎👌👊✊✌✋👋👏🙌🙏💪👆👇👈👉👐👀👂👃👄👅👶👦👧👨👩👴👵👪",
    "💖💗💓💞💕💘💝💔💙💚💛💜💯💢💥💦💨💫💬💭💤✨⭐🌟🔥✅❌❓❗💡",
    "🌸🌹🌺🌻🌼🌷🌱🌲🌳🌴🍀🍁🍂🍃🌈☀🌙⛅☔❄🐶🐱🐭🐰🐻🐼🐨🐯🐷🐸",
    "🍎🍊🍋🍌🍉🍇🍓🍑🍒🍍🍅🍆🌽🍞🍕🍔🍟🍜🍣🍦🍩🍪🎂🍰🍫🍬☕🍵🍺🍷",
    "🎉🎊🎈🎁🎄🎃🏆⚽🏀🎮🎵🎶🎸📚📖✏📝📌📎📅⏰⌛📷📱💻📞✉🏠🚗✈",
];
// The emoji layer.
const EMOJI_LAYER: u8 = 3;

fn chars(s: &str, w: f32) -> Vec<(Key, f32)> {
    s.chars().map(|c| (Key::Char(c), w)).collect()
}

// The emoji layer: a page of emoji, then letters, the emoji key (back to the layer before),
// the pages (each by its first emoji) and backspace.
fn emoji_rows(page: u8) -> Vec<Row> {
    let all: Vec<char> = EMOJI[page as usize].chars().collect();
    let mut rows: Vec<Row> = all.chunks(10).map(|r| (0.0, r.iter().map(|&c| (Key::Char(c), 1.0)).collect())).collect();
    let mut bottom = vec![(Key::Layer(0), 1.5), (Key::Layer(EMOJI_LAYER), 1.0)];
    let w = (UNITS - 4.0) / EMOJI.len() as f32;
    bottom.extend((0..EMOJI.len() as u8).map(|p| (Key::Page(p), w)));
    bottom.push((Key::Backspace, 1.5));
    rows.push((0.0, bottom));
    rows
}

fn rows(layer: u8, page: u8, mode: Mode, globe: bool) -> Vec<Row> {
    if layer == EMOJI_LAYER {
        return emoji_rows(page);
    }
    let (before, after) = match mode {
        Mode::Name => ('_', '.'),
        Mode::Url => ('/', '.'),
        _ => (',', '.'),
    };
    let (r0, r1, r2, switch, back) = match layer {
        0 => ("qwertyuiop", "asdfghjkl", "zxcvbnm", Key::Shift, Key::Layer(1)),
        1 => ("1234567890", "-/:;()$&@\"", ".,?!'*#", Key::Layer(2), Key::Layer(0)),
        _ => ("[]{}#%^*+=", "_\\|~<>`€£•", "–…“”«»°", Key::Layer(1), Key::Layer(0)),
    };
    // Prose has the emoji key and no comma key (it's on the digits), for a wider space bar;
    // names, addresses and numbers have no emoji.
    let prose = mode == Mode::Text;
    let n2 = r2.chars().count() as f32;
    let mut row2 = vec![(switch, 1.5)];
    row2.extend(chars(r2, (UNITS - 3.0) / n2));
    row2.push((Key::Backspace, 1.5));
    let n1 = r1.chars().count() as f32;
    let mut bottom = vec![(back, 1.5)];
    if prose {
        bottom.push((Key::Layer(EMOJI_LAYER), 1.0));
    }
    if globe {
        bottom.push((Key::Globe, 1.0));
    }
    if !prose {
        bottom.push((Key::Char(before), 1.0));
    }
    let enter = if prose { 1.5 } else { 2.0 };
    let used: f32 = bottom.iter().map(|(_, w)| w).sum::<f32>() + 1.0 + enter;
    bottom.extend([(Key::Space, UNITS - used), (Key::Char(after), 1.0), (Key::Return, enter)]);
    vec![(0.0, chars(r0, 1.0)), ((UNITS - n1) / 2.0, chars(r1, 1.0)), (0.0, row2), (0.0, bottom)]
}

// The function keys, drawn darker.
fn is_function(key: Key) -> bool {
    !matches!(key, Key::Char(_) | Key::Space | Key::Word(_) | Key::Left | Key::Right | Key::Hide | Key::Page(_))
}

// The strip's keys: no key shape, a white cell.
fn in_strip(key: Key) -> bool {
    matches!(key, Key::Word(_) | Key::Left | Key::Right | Key::Hide)
}

pub struct Kbd {
    pub rect: Rectangle,
    mode: Mode,
    enter: Enter,
    // `None`: no globe key. `Some(on)`: Telex is on or off.
    telex: Option<bool>,
    suggestions: bool,
    // The words in the strip, for the word typed.
    words: Vec<String>,
    layer: u8,
    // The emoji layer's page, and the layer it was opened from.
    page: u8,
    before_emoji: u8,
    // 0 off, 1 for the next letter, 2 locked.
    shift: u8,
    keys: Vec<(Rectangle, Key)>,
    pressed: Option<usize>,
    // Set while backspace is held: cleared to stop the repeat.
    repeat: Option<Arc<AtomicBool>>,
}

const STRIP_H: f32 = 80.0;
const KEY_H: f32 = 86.0;
const GAP: f32 = 12.0;
const MARGIN: f32 = 8.0;
const RADIUS: f32 = 10.0;
// The keys' lower edge, a shade darker than the panel.
const SHADOW: f32 = 3.0;
// The width of the strip's arrows and hide key.
const TOOL_W: f32 = 112.0;
const PANEL: Color = GRAY13;
const FUNCTION: Color = GRAY11;
const SHADE: Color = GRAY10;
// After a hold (666 ms) deleted once: wait, then one more every step.
const REPEAT_WAIT: Duration = Duration::from_millis(350);
const REPEAT_STEP: Duration = Duration::from_millis(180);

impl Kbd {
    /// The keyboard's height.
    pub fn height() -> i32 {
        px(STRIP_H) + 4 * px(KEY_H) + 5 * px(GAP)
    }

    /// The rectangle of a keyboard at the bottom of `screen`.
    pub fn bottom_of(screen: Rectangle) -> Rectangle {
        rect![screen.min.x, screen.max.y - Kbd::height(), screen.max.x, screen.max.y]
    }

    pub fn new(rect: Rectangle, mode: Mode) -> Kbd {
        let layer = if mode == Mode::Number { 1 } else { 0 };
        let mut kbd = Kbd { rect, mode, enter: Enter::Newline, telex: None, suggestions: false, words: Vec::new(),
                            layer, page: 0, before_emoji: 0, shift: 0, keys: Vec::new(), pressed: None, repeat: None };
        kbd.layout();
        kbd
    }

    pub fn with_enter(mut self, enter: Enter) -> Kbd {
        self.enter = enter;
        self
    }

    /// Adds the globe key; `on` says whether Telex is on.
    pub fn with_telex(mut self, on: bool) -> Kbd {
        self.telex = Some(on);
        self.layout();
        self
    }

    /// Suggests words in the strip (prose only: not for names, addresses or numbers).
    pub fn with_suggestions(mut self) -> Kbd {
        if self.mode == Mode::Text {
            self.suggestions = true;
            suggest::preload();
        }
        self
    }

    /// The return key changes (redraw [`Kbd::enter_rect`]).
    pub fn set_enter(&mut self, enter: Enter) {
        self.enter = enter;
    }

    /// Telex was switched (redraw [`Kbd::space_rect`], and the strip if this says so: the
    /// suggestions' order follows the language).
    pub fn set_telex(&mut self, on: bool) {
        if self.telex.is_some() {
            self.telex = Some(on);
        }
    }

    /// The letters before the cursor changed: they're `typed` (empty when the cursor
    /// doesn't follow a word). Whether the strip's words changed (redraw [`Kbd::strip_rect`]).
    pub fn set_word(&mut self, typed: &str) -> bool {
        if !self.suggestions {
            return false;
        }
        let lang = if self.telex == Some(true) { Lang::Vietnamese } else { Lang::English };
        let words = suggest::suggest(typed, lang, WORDS);
        if words == self.words {
            return false;
        }
        self.words = words;
        true
    }

    /// The strip of words, the arrows and the hide key.
    pub fn strip_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(STRIP_H)]
    }

    fn layout(&mut self) {
        self.keys.clear();
        let strip = self.strip_rect();
        let tool = px(TOOL_W);
        let (x0, x1) = (strip.min.x, strip.max.x);
        self.keys.push((rect![x0, strip.min.y, x0 + tool, strip.max.y], Key::Left));
        self.keys.push((rect![x0 + tool, strip.min.y, x0 + 2 * tool, strip.max.y], Key::Right));
        let (w0, w1) = (x0 + 2 * tool, x1 - tool);
        for i in 0..WORDS {
            let a = w0 + (w1 - w0) * i as i32 / WORDS as i32;
            let b = w0 + (w1 - w0) * (i as i32 + 1) / WORDS as i32;
            self.keys.push((rect![a, strip.min.y, b, strip.max.y], Key::Word(i as u8)));
        }
        self.keys.push((rect![x1 - tool, strip.min.y, x1, strip.max.y], Key::Hide));

        let gap = px(GAP);
        let unit = (self.rect.width() as f32 - 2.0 * px(MARGIN) as f32 + gap as f32) / UNITS;
        let mut y = strip.max.y + gap;
        for (offset, row) in rows(self.layer, self.page, self.mode, self.telex.is_some()) {
            let mut x = self.rect.min.x as f32 + px(MARGIN) as f32 + offset * unit;
            for (key, w) in row {
                let x1 = x + w * unit - gap as f32;
                self.keys.push((rect![x.round() as i32, y, x1.round() as i32, y + px(KEY_H)], key));
                x += w * unit;
            }
            y += px(KEY_H) + gap;
        }
    }

    /// The key under `pt` (hits a little beyond the key, in the gaps).
    pub fn key_at(&self, pt: Point) -> Option<usize> {
        let g = px(GAP) / 2;
        self.keys.iter().position(|(r, _)| rect![r.min.x - g, r.min.y - g, r.max.x + g, r.max.y + g].includes(pt))
    }

    /// What to redraw for key `i` (its shadow too).
    pub fn key_rect(&self, i: usize) -> Rectangle {
        let (r, key) = self.keys[i];
        if in_strip(key) { r } else { rect![r.min.x, r.min.y, r.max.x, r.max.y + px(SHADOW)] }
    }

    /// What to refresh, and how, when key `i` is pressed: the white keys quickly, in black
    /// and white only (their rounded corners left out, they're gray); the darker ones with
    /// grays (a fast update over gray leaves ghosts).
    pub fn press_refresh(&self, i: usize) -> (Rectangle, UpdateMode) {
        let (r, key) = self.keys[i];
        if is_function(key) {
            return (self.key_rect(i), UpdateMode::Gui);
        }
        if in_strip(key) {
            return (r, UpdateMode::Fast);
        }
        let c = px(RADIUS);
        (rect![r.min.x + c, r.min.y + c, r.max.x - c, r.max.y - c], UpdateMode::Fast)
    }

    fn rect_of(&self, key: Key) -> Rectangle {
        self.keys.iter().find(|(_, k)| *k == key).map_or(self.rect, |(r, _)| *r)
    }

    pub fn enter_rect(&self) -> Rectangle {
        self.rect_of(Key::Return)
    }

    pub fn space_rect(&self) -> Rectangle {
        self.rect_of(Key::Space)
    }

    /// The finger went down on key `i` (drawn pressed), or was lifted (`None`, which
    /// also stops a held backspace).
    pub fn press(&mut self, i: Option<usize>) {
        // An empty place of the strip isn't a key.
        self.pressed = i.filter(|&i| !matches!(self.keys[i].1, Key::Word(w) if self.words.get(w as usize).is_none()));
        if i.is_none() {
            self.stop_repeat();
        }
    }

    /// The finger was lifted: stops a held backspace and returns the key that was drawn
    /// pressed (to redraw it).
    pub fn release(&mut self) -> Option<usize> {
        self.stop_repeat();
        self.pressed.take()
    }

    pub fn pressed(&self) -> Option<usize> {
        self.pressed
    }

    fn stop_repeat(&mut self) {
        if let Some(flag) = self.repeat.take() {
            flag.store(false, Ordering::Relaxed);
        }
    }

    pub fn tap(&mut self, i: usize) -> Out {
        match self.keys[i].1 {
            Key::Char(c) => {
                if self.layer == 0 && self.shift > 0 {
                    let upper = c.to_uppercase().next().unwrap_or(c);
                    if self.shift == 1 {
                        self.shift = 0;
                    }
                    return Out::Text(upper);
                }
                Out::Text(c)
            },
            Key::Space => Out::Text(' '),
            Key::Backspace => Out::Backspace,
            Key::Return => Out::Return,
            Key::Left => Out::Left,
            Key::Right => Out::Right,
            Key::Globe => Out::Globe,
            Key::Hide => Out::Hide,
            Key::Word(w) => match self.words.get(w as usize) {
                Some(word) => Out::Suggestion(word.clone()),
                None => Out::Nothing,
            },
            Key::Shift => {
                self.shift = (self.shift + 1) % 3;
                Out::Redraw
            },
            Key::Layer(l) => {
                self.layer = match l {
                    // The emoji key again: back to where it was opened.
                    EMOJI_LAYER if self.layer == EMOJI_LAYER => self.before_emoji,
                    EMOJI_LAYER => {
                        self.before_emoji = self.layer;
                        EMOJI_LAYER
                    },
                    _ => l,
                };
                self.shift = 0;
                self.layout();
                Out::Redraw
            },
            Key::Page(p) => {
                self.page = p;
                self.layout();
                Out::Redraw
            },
        }
    }

    /// The finger rests on key `i` (a short hold): backspace deletes once now and keeps
    /// deleting through `hub` until [`Kbd::press`]`(None)`; any other key is a tap.
    pub fn hold(&mut self, i: usize, hub: &Hub) -> Out {
        if self.keys[i].1 != Key::Backspace {
            return self.tap(i);
        }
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
        Out::Backspace
    }

    /// Whether a one-letter shift is waiting (if a tap clears it, redraw the keyboard).
    pub fn shift_once(&self) -> bool {
        self.shift == 1
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, clip: Rectangle) {
        let Some(area) = clip.intersection(&self.rect) else { return };
        let strip = self.strip_rect();
        if let Some(r) = area.intersection(&strip) {
            fb.draw_rectangle(&r, WHITE);
        }
        if let Some(r) = area.intersection(&rect![self.rect.min.x, strip.max.y, self.rect.max.x, self.rect.max.y]) {
            fb.draw_rectangle(&r, PANEL);
        }
        // The keyboard's top edge, and the strip's lower one.
        if area.min.y <= self.rect.min.y + px(2.0) {
            hline(fb, self.rect.min.x, self.rect.max.x, self.rect.min.y, px(2.0), GRAY10);
        }
        if area.overlaps(&rect![strip.min.x, strip.max.y - px(2.0), strip.max.x, strip.max.y]) {
            hline(fb, strip.min.x, strip.max.x, strip.max.y - px(2.0), px(2.0), GRAY11);
        }
        let label = sans(104);
        // Emoji larger than letters: a little picture should fill its key.
        let picture = sans(128);
        let small = sans(72);
        let word = sans(84);
        for (i, (r, key)) in self.keys.iter().enumerate() {
            if !self.key_rect(i).overlaps(&area) {
                continue;
            }
            let pressed = self.pressed == Some(i);
            let active = pressed || (*key == Key::Shift && self.shift == 2) || (*key == Key::Layer(EMOJI_LAYER) && self.layer == EMOJI_LAYER);
            let fg = if active { WHITE } else { BLACK };
            let c = r.center();
            if in_strip(*key) {
                if pressed {
                    fb.draw_rectangle(r, BLACK);
                }
                // A thin line between the strip's places, short of its edges.
                let inset = px(18.0);
                if !matches!(key, Key::Left | Key::Word(0)) {
                    vline(fb, r.min.x, r.min.y + inset, r.max.y - inset, px(2.0), GRAY11);
                }
            } else {
                let radius = px(RADIUS);
                let shadow = rect![r.min.x, r.min.y + px(SHADOW), r.max.x, r.max.y + px(SHADOW)];
                rounded(fb, &shadow, radius, SHADE, None);
                let fill = if active { BLACK } else if is_function(*key) || *key == Key::Page(self.page) { FUNCTION } else { WHITE };
                rounded(fb, r, radius, fill, None);
            }
            match *key {
                Key::Char(ch) => {
                    let ch = if self.layer == 0 && self.shift > 0 { ch.to_uppercase().next().unwrap_or(ch) } else { ch };
                    // An emoji sits higher than a letter (it's not on the x-height): moved down.
                    let (font, dy) = if self.layer == EMOJI_LAYER { (&picture, px(10.0)) } else { (&label, -px(4.0)) };
                    draw_centered(fb, fonts, font, &ch.to_string(), &rect![r.min.x, r.min.y + dy, r.max.x, r.max.y], fg);
                },
                Key::Space => {
                    let text = match self.telex {
                        Some(true) => "Tiếng Việt",
                        Some(false) => "English",
                        None => "space",
                    };
                    draw_centered(fb, fonts, &small, text, r, if active { WHITE } else { GRAY10 });
                },
                Key::Layer(EMOJI_LAYER) => draw_icon(fb, "smile", px(46.0), c, fg),
                Key::Page(p) => {
                    let first = EMOJI[p as usize].chars().next().unwrap_or(' ');
                    draw_centered(fb, fonts, &word, &first.to_string(), &rect![r.min.x, r.min.y - px(4.0), r.max.x, r.max.y], fg);
                },
                Key::Layer(l) => {
                    let text = match (self.layer, l) {
                        (_, 0) => "ABC",
                        (0, 1) => "?123",
                        (_, 1) => "123",
                        _ => "#+=",
                    };
                    draw_centered(fb, fonts, &small, text, r, fg);
                },
                Key::Return => match self.enter {
                    Enter::Newline => draw_icon(fb, "corner-down-left", px(46.0), c, fg),
                    Enter::Search => draw_icon(fb, "search", px(48.0), c, fg),
                    Enter::Label(text) => draw_centered(fb, fonts, &small, text, r, fg),
                },
                Key::Word(w) => {
                    if let Some(text) = self.words.get(w as usize) {
                        let pad = px(12.0);
                        draw_centered(fb, fonts, &word, text, &rect![r.min.x + pad, r.min.y, r.max.x - pad, r.max.y], fg);
                    }
                },
                Key::Backspace => draw_icon(fb, "delete", px(48.0), c, fg),
                Key::Shift => draw_icon(fb, if self.shift == 1 { "shift-on" } else { "shift" }, px(46.0), c, fg),
                Key::Globe => draw_icon(fb, "globe", px(46.0), c, fg),
                Key::Left => draw_icon(fb, "chevron-left", px(44.0), c, fg),
                Key::Right => draw_icon(fb, "chevron-right", px(44.0), c, fg),
                Key::Hide => draw_icon(fb, "keyboard-down", px(52.0), c, fg),
            }
        }
    }
}

impl Drop for Kbd {
    fn drop(&mut self) {
        self.stop_repeat();
    }
}

/// The letters right before byte `cursor` of `text` (what [`Kbd::set_word`] wants).
pub fn word_before(text: &str, cursor: usize) -> &str {
    let head = &text[..cursor];
    let start = head.char_indices().rev().take_while(|&(_, c)| c.is_alphabetic() || c == '\'')
                    .last().map_or(cursor, |(i, _)| i);
    &head[start..]
}

/// Puts `word` and a space in place of the letters before byte `cursor` of `text` (a tapped
/// suggestion), and moves `cursor` after them.
pub fn put_suggestion(text: &mut String, cursor: &mut usize, word: &str) {
    let start = *cursor - word_before(text, *cursor).len();
    // A space already after the cursor is kept instead of adding one.
    let space = if text[*cursor..].starts_with(' ') { "" } else { " " };
    text.replace_range(start..*cursor, &format!("{}{}", word, space));
    *cursor = start + word.len() + 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_before_the_cursor() {
        assert_eq!(word_before("xin chào", 9), "chào");
        assert_eq!(word_before("xin ", 4), "");
        assert_eq!(word_before("don't", 5), "don't");
        assert_eq!(word_before("a1b", 3), "b");
    }

    #[test]
    fn a_suggestion_replaces_the_word() {
        let mut text = "xin viet".to_string();
        let mut cursor = text.len();
        put_suggestion(&mut text, &mut cursor, "việt");
        assert_eq!(text, "xin việt ");
        assert_eq!(cursor, text.len());

        let mut text = "hel world".to_string();
        let mut cursor = 3;
        put_suggestion(&mut text, &mut cursor, "hello");
        assert_eq!(text, "hello world");
        assert_eq!(&text[cursor..], "world");
    }

    #[test]
    fn every_row_fills_the_grid() {
        for layer in 0..4 {
            for globe in [false, true] {
                for mode in [Mode::Text, Mode::Name] {
                    for (i, (offset, row)) in rows(layer, 0, mode, globe).into_iter().enumerate() {
                        let w: f32 = offset * 2.0 + row.iter().map(|(_, w)| w).sum::<f32>();
                        assert!((w - UNITS).abs() < 0.01, "layer {} row {} {:?}: {}", layer, i, mode, w);
                    }
                }
            }
        }
    }

    #[test]
    fn the_emoji_key_is_for_prose_only() {
        let has = |mode| rows(0, 0, mode, true).iter().any(|(_, row)| row.iter().any(|(k, _)| *k == Key::Layer(EMOJI_LAYER)));
        assert!(has(Mode::Text));
        assert!(!has(Mode::Name) && !has(Mode::Url) && !has(Mode::Number));
    }

    #[test]
    fn emoji_pages_are_full_and_have_their_images() {
        assert!(EMOJI.iter().all(|p| p.chars().count() == 30));
        let all: Vec<char> = EMOJI.concat().chars().collect();
        let images = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/emoji");
        for c in &all {
            assert!(std::path::Path::new(images).join(format!("{:x}.png", *c as u32)).exists(), "no image for {}", c);
        }
        let mut unique = all.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
    }

    #[test]
    fn the_emoji_key_toggles_and_every_page_fills_the_grid() {
        let mut kbd = Kbd::new(rect![0, 0, 1264, 600], Mode::Text);
        let emoji_key = |k: &Kbd| k.keys.iter().position(|(_, key)| *key == Key::Layer(EMOJI_LAYER)).unwrap();
        kbd.tap(kbd.keys.iter().position(|(_, key)| *key == Key::Layer(1)).unwrap());
        let i = emoji_key(&kbd);
        let place = kbd.keys[i].0;
        kbd.tap(i);
        assert_eq!(kbd.layer, EMOJI_LAYER);
        // The key stays where it was.
        let i = emoji_key(&kbd);
        assert_eq!(kbd.keys[i].0, place);
        kbd.tap(i);
        assert_eq!(kbd.layer, 1);
        for page in 0..EMOJI.len() as u8 {
            for (offset, row) in rows(EMOJI_LAYER, page, Mode::Text, true) {
                let w: f32 = offset * 2.0 + row.iter().map(|(_, w)| w).sum::<f32>();
                assert!((w - UNITS).abs() < 0.01);
            }
        }
    }
}
