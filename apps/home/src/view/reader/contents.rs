//! The book's contents: a popup over the toolbar, a card as the `Aa` sheet's, with the book's
//! chapters, its bookmarks, its highlights and notes and the words looked up in it
//! (`crate::vocabulary`), a list each, page by page (no scrolling on e-ink).
//!
//! The reader gathers the lists when it opens the popup ([`Contents`]); the popup only shows
//! them. A tap on an entry asks the reader to go there and closes the popup; the bin of a
//! bookmark or a note removes it at once. Taps on the page close it, the toolbars keep
//! working under it, the page buttons and horizontal swipes turn the list's pages.

use crate::color::{Color, BLACK, WHITE, GRAY05, GRAY10, GRAY12, GRAY13, GRAY14};
use crate::context::Context;
use crate::document::book::{Pos, Target};
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{Rectangle, Point, Dir, CycleDir};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, ButtonCode, ButtonStatus};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, ViewId, EntryId};
use crate::view::ui::{style, px, metrics, draw_icon, draw_text, draw_text_right, draw_centered, hline,
                      rounded, text_width, wrap_words};
use super::chrome::{Action, top_height, bar_height, BAND_TOP, BAND_BOTTOM, CARD_SIDE, CARD_RADIUS, CARD_PAD,
                    CARD_HEAD, HEAD_GAP, SHEET_TAB, SHEET_TAB_ACTIVE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Chapters,
    Bookmarks,
    Notes,
    Words,
}

const TABS: [Tab; 4] = [Tab::Chapters, Tab::Bookmarks, Tab::Notes, Tab::Words];

/// An entry of the table of contents.
#[derive(Debug, Clone)]
pub struct ChapterItem {
    pub title: String,
    /// How deep in the table it is: 0 for the top entries.
    pub depth: usize,
    pub target: Target,
    /// Its page number and how far into the book it is ("12 · 8%"), when it could be found.
    pub page: Option<String>,
    /// The entry the reader is in.
    pub current: bool,
}

#[derive(Debug, Clone)]
pub struct BookmarkItem {
    pub location: usize,
    /// "p. 12 (8%)".
    pub label: String,
    pub chapter: String,
}

#[derive(Debug, Clone)]
pub struct NoteItem {
    pub selection: [Pos; 2],
    /// The passage, in quotes.
    pub text: String,
    /// The note written on it, empty without one.
    pub note: String,
    /// The page number and the chapter.
    pub chapter: String,
}

/// A word looked up in the book.
#[derive(Debug, Clone)]
pub struct WordItem {
    pub word: String,
    /// The start of its dictionary entry, on one line: looked up by the popup when the word's
    /// row is first shown (`fill_meanings`), not for every word each time the lists are made.
    pub meaning: Option<String>,
    pub location: Pos,
    /// It's in Flashcards.
    pub carded: bool,
}

/// What the popup shows, gathered by the reader.
#[derive(Debug, Clone, Default)]
pub struct Contents {
    pub chapters: Vec<ChapterItem>,
    pub bookmarks: Vec<BookmarkItem>,
    pub notes: Vec<NoteItem>,
    pub words: Vec<WordItem>,
    /// The entry of each list the reader is at or just after: the popup opens on its page.
    pub here: [Option<usize>; 4],
}

const PAGER_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const PILL_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const EMPTY_TITLE_STYLE: Style = style(Family::SansSerif, Variant::BOLD, 68);
const EMPTY_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 60);
const ROW_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 66);
const ROW_BOLD_STYLE: Style = style(Family::SansSerif, Variant::BOLD, 66);
const VALUE_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 58);
const VALUE_BOLD_STYLE: Style = style(Family::SansSerif, Variant::BOLD, 58);
const QUOTE_STYLE: Style = style(Family::Serif, Variant::REGULAR, 68);
const NOTE_STYLE: Style = style(Family::SansSerif, Variant::ITALIC, 58);
const META_STYLE: Style = style(Family::SansSerif, Variant::REGULAR, 54);

const PAGER_HEIGHT: f32 = 104.0;
/// The list's room: 6 chapters, 4 bookmarks or 2 notes upright; 4, 3 or 2 sideways.
const LIST_UPRIGHT: f32 = 624.0;
const LIST_SIDEWAYS: f32 = 472.0;
/// Between the card's edge and the rows.
const LIST_SIDE: f32 = 20.0;
const INDENT: f32 = 40.0;
const MAX_DEPTH: usize = 3;
// The rows of each list.
const CHAPTER_ROW: f32 = 104.0;
const BOOKMARK_ROW: f32 = 140.0;
const NOTE_ROW: f32 = 236.0;
const WORD_ROW: f32 = 150.0;
/// The bin, on the right of a bookmark or a note.
const BIN_WIDTH: f32 = 110.0;

pub struct ContentsDrawer {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    contents: Contents,
    tab: Tab,
    page: usize,
    // The reader's rectangle: taps on its toolbars go through.
    reader: Rectangle,
}

impl ContentsDrawer {
    /// Its place in the reader: across it, on the toolbar's items, as the `Aa` sheet, and as
    /// tall for every tab.
    fn frame(reader: Rectangle) -> Rectangle {
        let list = if reader.width() > reader.height() { LIST_SIDEWAYS } else { LIST_UPRIGHT };
        let card = px(2.0 * CARD_PAD + CARD_HEAD + HEAD_GAP + PAGER_HEIGHT) + px(list);
        let bottom = reader.max.y - bar_height();
        let height = px(BAND_TOP) + card + px(BAND_BOTTOM);
        rect![reader.min.x, (bottom - height).max(reader.min.y + top_height()), reader.max.x, bottom]
    }

    fn card(&self) -> Rectangle {
        let r = self.rect;
        rect![r.min.x + px(CARD_SIDE), r.min.y + px(BAND_TOP), r.max.x - px(CARD_SIDE), r.max.y - px(BAND_BOTTOM)]
    }

    pub fn new(reader: Rectangle, tab: Tab, contents: Contents) -> ContentsDrawer {
        let mut drawer = ContentsDrawer {
            id: ID_FEEDER.next(),
            rect: Self::frame(reader),
            children: Vec::new(),
            contents,
            tab,
            page: 0,
            reader,
        };
        drawer.page = drawer.here_page();
        drawer.fill_meanings(word_meaning);
        drawer
    }

    /// New lists (the pages changed), on the page of where the reader is.
    pub fn set_contents(&mut self, contents: Contents) {
        // The meanings already looked up are kept.
        let mut known: Vec<(String, String)> = std::mem::take(&mut self.contents.words).into_iter()
            .filter_map(|w| w.meaning.map(|m| (w.word, m))).collect();
        self.contents = contents;
        for w in self.contents.words.iter_mut().filter(|w| w.meaning.is_none()) {
            if let Some(i) = known.iter().position(|(word, _)| *word == w.word) {
                w.meaning = Some(known.swap_remove(i).1);
            }
        }
        self.page = self.here_page();
        self.fill_meanings(word_meaning);
    }

    // The meanings of the words on the page shown, if it's the Words tab's: a dictionary
    // lookup each, done once, when the row is first to be drawn.
    fn fill_meanings(&mut self, lookup: impl Fn(&str) -> String) {
        if self.tab != Tab::Words {
            return;
        }
        for (index, _) in self.visible() {
            let w = &mut self.contents.words[index];
            if w.meaning.is_none() {
                w.meaning = Some(lookup(&w.word));
            }
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Shows `tab`, on the page of where the reader is.
    pub fn set_tab(&mut self, tab: Tab, rq: &mut RenderQueue) {
        if self.tab != tab {
            self.tab = tab;
            self.page = self.here_page();
            self.fill_meanings(word_meaning);
            rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
        }
    }

    fn tab_index(tab: Tab) -> usize {
        TABS.iter().position(|t| *t == tab).unwrap_or(0)
    }

    fn len(&self) -> usize {
        match self.tab {
            Tab::Chapters => self.contents.chapters.len(),
            Tab::Bookmarks => self.contents.bookmarks.len(),
            Tab::Notes => self.contents.notes.len(),
            Tab::Words => self.contents.words.len(),
        }
    }

    fn row_height(&self) -> i32 {
        px(match self.tab {
            Tab::Chapters => CHAPTER_ROW,
            Tab::Bookmarks => BOOKMARK_ROW,
            Tab::Notes => NOTE_ROW,
            Tab::Words => WORD_ROW,
        })
    }

    fn per_page(&self) -> usize {
        (self.list_rect().height() as i32 / self.row_height().max(1)).max(1) as usize
    }

    fn pages(&self) -> usize {
        self.len().div_ceil(self.per_page()).max(1)
    }

    fn here_page(&self) -> usize {
        self.contents.here[Self::tab_index(self.tab)].map_or(0, |i| i / self.per_page())
    }

    // The tabs on the left, the close button on the right.
    fn header_rect(&self) -> Rectangle {
        let c = self.card();
        let pad = px(CARD_PAD);
        rect![c.min.x + pad, c.min.y + pad, c.max.x - pad, c.min.y + pad + px(CARD_HEAD)]
    }

    fn close_rect(&self) -> Rectangle {
        let h = self.header_rect();
        rect![h.max.x - px(100.0), h.min.y - px(CARD_PAD), h.max.x + px(CARD_PAD), h.max.y]
    }

    // The tabs, side by side, as wide as their labels.
    fn tab_rects(&self, fonts: &mut Fonts) -> Vec<Rectangle> {
        let h = self.header_rect();
        let mut x = h.min.x;
        TABS.iter().map(|t| {
            let w = text_width(fonts, &SHEET_TAB_ACTIVE, &self.tab_label(*t));
            let rect = rect![x, h.min.y, x + w, h.max.y];
            x += w + px(44.0);
            rect
        }).collect()
    }

    fn tab_label(&self, tab: Tab) -> String {
        match tab {
            Tab::Chapters => "Chapters".to_string(),
            Tab::Bookmarks => format!("Bookmarks ({})", self.contents.bookmarks.len()),
            Tab::Notes => format!("Notes ({})", self.contents.notes.len()),
            Tab::Words => format!("Words ({})", self.contents.words.len()),
        }
    }

    fn pager_rect(&self) -> Rectangle {
        let c = self.card();
        let pad = px(CARD_PAD);
        rect![c.min.x + pad, c.max.y - pad - px(PAGER_HEIGHT), c.max.x - pad, c.max.y - pad]
    }

    fn list_rect(&self) -> Rectangle {
        let c = self.card();
        let side = px(LIST_SIDE);
        rect![c.min.x + side, self.header_rect().max.y + px(HEAD_GAP), c.max.x - side, self.pager_rect().min.y]
    }

    /// The entries of the page shown and their rectangles.
    fn visible(&self) -> Vec<(usize, Rectangle)> {
        let list = self.list_rect();
        let h = self.row_height();
        let per_page = self.per_page();
        let start = self.page * per_page;
        (start..(start + per_page).min(self.len())).enumerate().map(|(i, index)| {
            let y = list.min.y + i as i32 * h;
            (index, rect![list.min.x, y, list.max.x, y + h])
        }).collect()
    }

    // Where the rows are drawn.
    fn inner(r: &Rectangle) -> Rectangle {
        *r
    }

    fn bin_rect(r: &Rectangle) -> Rectangle {
        let r = Self::inner(r);
        rect![r.max.x - px(BIN_WIDTH), r.min.y, r.max.x, r.max.y]
    }

    // A chapter: the one the reader is in on a gray band, with a bar on its left, in bold.
    fn render_chapter(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize, r: &Rectangle, last: bool) {
        let c = &self.contents.chapters[index];
        let row = Self::inner(r);
        let cy = row.center().y;
        let pad = px(24.0);
        if c.current {
            rounded(fb, &rect![row.min.x, row.min.y + px(4.0), row.max.x, row.max.y - px(4.0)], px(22.0), GRAY14, None);
        } else if !last {
            hline(fb, row.min.x, row.max.x, row.max.y - px(1.0), px(2.0), GRAY13);
        }
        let mut x = row.min.x + pad + c.depth.min(MAX_DEPTH) as i32 * px(INDENT);
        if c.current {
            rounded(fb, &rect![x, cy - px(24.0), x + px(9.0), cy + px(24.0)], px(4.0), BLACK, None);
            x += px(30.0);
        }
        let mut value_w = 0;
        if let Some(page) = &c.page {
            let style = if c.current { &VALUE_BOLD_STYLE } else { &VALUE_STYLE };
            let baseline = cy + metrics(fonts, style).cap_height / 2;
            draw_text_right(fb, fonts, style, page, row.max.x - pad, baseline, if c.current { BLACK } else { GRAY05 });
            value_w = text_width(fonts, style, page) + px(30.0);
        }
        let style = if c.current { &ROW_BOLD_STYLE } else { &ROW_STYLE };
        let color = if c.depth >= 2 && !c.current { GRAY05 } else { BLACK };
        let baseline = cy + metrics(fonts, style).cap_height / 2;
        draw_text(fb, fonts, style, &c.title, x, baseline, Some(row.max.x - pad - value_w - x), color);
    }

    // A bookmark: its page and its chapter, and the bin.
    fn render_bookmark(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize, r: &Rectangle, last: bool) {
        let b = &self.contents.bookmarks[index];
        let row = Self::inner(r);
        let bin = Self::bin_rect(r);
        let x = row.min.x + px(24.0);
        let width = Some(bin.min.x - x - px(52.0));
        draw_icon(fb, "bookmark-f", px(40.0), pt!(x + px(14.0), row.min.y + px(46.0)), BLACK);
        draw_text(fb, fonts, &ROW_BOLD_STYLE, &b.label, x + px(52.0), row.min.y + px(62.0), width, BLACK);
        if !b.chapter.is_empty() {
            draw_text(fb, fonts, &VALUE_STYLE, &b.chapter, x + px(52.0), row.min.y + px(112.0), width, GRAY05);
        }
        draw_icon(fb, "trash", px(46.0), bin.center(), GRAY05);
        if !last {
            hline(fb, row.min.x, row.max.x, row.max.y - px(1.0), px(2.0), GRAY13);
        }
    }

    // A highlight: the passage, the note in italics, the page and the chapter, a bar on the
    // left of them; and the bin.
    fn render_note(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize, r: &Rectangle, last: bool) {
        let n = &self.contents.notes[index];
        let row = Self::inner(r);
        let bin = Self::bin_rect(r);
        let bar_x = row.min.x + px(24.0);
        let x = bar_x + px(28.0);
        let width = bin.min.x - x;
        let line = metrics(fonts, &QUOTE_STYLE).ascender * 2 * 9 / 10;
        let top = row.min.y + px(22.0);
        let mut y = top + line * 3 / 4;
        let mut lines = wrap_words(fonts, &QUOTE_STYLE, &n.text, width);
        if lines.len() > 2 {
            lines.truncate(2);
            lines[1].push('…');
        }
        for l in &lines {
            draw_text(fb, fonts, &QUOTE_STYLE, l, x, y, Some(width), BLACK);
            y += line;
        }
        y += px(4.0);
        if !n.note.is_empty() {
            draw_text(fb, fonts, &NOTE_STYLE, &format!("Note: {}", n.note), x, y, Some(width), GRAY05);
            y += px(50.0);
        }
        draw_text(fb, fonts, &META_STYLE, &n.chapter, x, y, Some(width), GRAY05);
        fb.draw_rectangle(&rect![bar_x, top, bar_x + px(5.0), y + px(14.0)], BLACK);
        draw_icon(fb, "trash", px(46.0), bin.center(), GRAY05);
        if !last {
            hline(fb, row.min.x, row.max.x, row.max.y - px(1.0), px(2.0), GRAY13);
        }
    }

    // A word: in bold, with a check when it's in Flashcards; the start of its meaning under
    // it; and the bin.
    fn render_word(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize, r: &Rectangle, last: bool) {
        let w = &self.contents.words[index];
        let row = Self::inner(r);
        let bin = Self::bin_rect(r);
        let x = row.min.x + px(24.0);
        let width = bin.min.x - x;
        draw_text(fb, fonts, &ROW_BOLD_STYLE, &w.word, x, row.min.y + px(62.0), Some(width - px(60.0)), BLACK);
        if w.carded {
            let ww = text_width(fonts, &ROW_BOLD_STYLE, &w.word).min(width - px(60.0));
            draw_icon(fb, "check", px(36.0), pt!(x + ww + px(34.0), row.min.y + px(46.0)), GRAY05);
        }
        if let Some(meaning) = w.meaning.as_deref().filter(|m| !m.is_empty()) {
            draw_text(fb, fonts, &VALUE_STYLE, meaning, x, row.min.y + px(116.0), Some(width), GRAY05);
        }
        draw_icon(fb, "trash", px(46.0), bin.center(), GRAY05);
        if !last {
            hline(fb, row.min.x, row.max.x, row.max.y - px(1.0), px(2.0), GRAY13);
        }
    }

    /// The words not in Flashcards yet.
    fn uncarded(&self) -> usize {
        self.contents.words.iter().filter(|w| !w.carded).count()
    }

    // In the Words tab, between the pager's buttons: sends the words to Flashcards.
    fn flashcards_rect(&self) -> Option<Rectangle> {
        (self.tab == Tab::Words && self.uncarded() > 0).then(|| {
            let (prev, next) = (self.pill_rect(false), self.pill_rect(true));
            rect![prev.max.x + px(24.0), prev.min.y, next.min.x - px(24.0), prev.max.y]
        })
    }

    // The pager's buttons: Prev on the left, Next on the right.
    fn pill_rect(&self, next: bool) -> Rectangle {
        let p = self.pager_rect();
        let margin = 0;
        let (w, h) = (px(210.0), px(76.0));
        let cy = p.center().y;
        if next {
            rect![p.max.x - margin - w, cy - h / 2, p.max.x - margin, cy + h / 2]
        } else {
            rect![p.min.x + margin, cy - h / 2, p.min.x + margin + w, cy + h / 2]
        }
    }

    fn render_pill(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, next: bool, enabled: bool) {
        rounded(fb, r, px(22.0), GRAY14, None);
        let color: Color = if enabled { BLACK } else { GRAY10 };
        let cy = r.center().y;
        let baseline = cy + metrics(fonts, &PILL_STYLE).cap_height / 2;
        let icon = px(38.0);
        if next {
            draw_icon(fb, "chevron-right", icon, pt!(r.max.x - px(40.0), cy), color);
            draw_text_right(fb, fonts, &PILL_STYLE, "Next", r.max.x - px(68.0), baseline, color);
        } else {
            draw_icon(fb, "chevron-left", icon, pt!(r.min.x + px(40.0), cy), color);
            draw_text(fb, fonts, &PILL_STYLE, "Prev", r.min.x + px(68.0), baseline, None, color);
        }
    }

    fn go_to_page(&mut self, dir: CycleDir, rq: &mut RenderQueue) {
        let page = match dir {
            CycleDir::Next if self.page + 1 < self.pages() => self.page + 1,
            CycleDir::Previous if self.page > 0 => self.page - 1,
            _ => return,
        };
        self.page = page;
        self.fill_meanings(word_meaning);
        let r = rect![self.rect.min.x, self.list_rect().min.y, self.rect.max.x, self.card().max.y];
        rq.add(RenderData::new(self.id, r, UpdateMode::Gui));
    }

    fn close(bus: &mut Bus) {
        bus.push_back(Event::Reading(Action::Contents(None)));
    }

    fn tap(&mut self, pt: Point, bus: &mut Bus, rq: &mut RenderQueue, fonts: &mut Fonts) {
        if self.close_rect().includes(pt) {
            Self::close(bus);
            return;
        }
        if self.header_rect().includes(pt) {
            if let Some(i) = self.tab_rects(fonts).iter().position(|r| r.includes(pt)) {
                self.set_tab(TABS[i], rq);
            }
            return;
        }
        if let Some(r) = self.flashcards_rect().filter(|r| r.includes(pt)) {
            bus.push_back(Event::Reading(Action::WordsToFlashcards));
            for w in &mut self.contents.words {
                w.carded = true;
            }
            rq.add(RenderData::new(self.id, rect![self.rect.min.x, self.list_rect().min.y, self.rect.max.x, r.max.y], UpdateMode::Gui));
            return;
        }
        if self.pager_rect().includes(pt) {
            let dir = if pt.x < self.rect.center().x { CycleDir::Previous } else { CycleDir::Next };
            self.go_to_page(dir, rq);
            return;
        }
        let Some((index, r)) = self.visible().into_iter().find(|(_, r)| r.includes(pt)) else { return };
        let on_bin = Self::bin_rect(&r).includes(pt);
        match self.tab {
            Tab::Chapters => {
                let target = self.contents.chapters[index].target.clone();
                Self::close(bus);
                bus.push_back(Event::GoToTarget(target));
            },
            Tab::Bookmarks if on_bin => {
                let b = self.contents.bookmarks.remove(index);
                bus.push_back(Event::Reading(Action::RemoveBookmark(b.location)));
                self.removed(rq);
            },
            Tab::Bookmarks => {
                let location = self.contents.bookmarks[index].location;
                Self::close(bus);
                bus.push_back(Event::GoTo(location));
            },
            Tab::Notes if on_bin => {
                let n = self.contents.notes.remove(index);
                bus.push_back(Event::Select(EntryId::RemoveAnnotation(n.selection)));
                self.removed(rq);
            },
            Tab::Notes => {
                let pos = self.contents.notes[index].selection[0];
                Self::close(bus);
                bus.push_back(Event::GoTo(pos));
            },
            Tab::Words if on_bin => {
                self.contents.words.remove(index);
                bus.push_back(Event::Reading(Action::RemoveWord(index)));
                self.removed(rq);
            },
            Tab::Words => {
                let location = self.contents.words[index].location;
                Self::close(bus);
                bus.push_back(Event::GoTo(location));
            },
        }
    }

    // An entry is gone: the list (and the count in its tab) is drawn again.
    fn removed(&mut self, rq: &mut RenderQueue) {
        self.page = self.page.min(self.pages() - 1);
        self.fill_meanings(word_meaning);
        rq.add(RenderData::new(self.id, self.card(), UpdateMode::Gui));
    }

    fn render_empty(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let (title, text) = match self.tab {
            Tab::Chapters => ("No table of contents", "This book doesn't list its chapters."),
            Tab::Bookmarks => ("No bookmarks yet", "Tap the bookmark at the top to keep the page you're on."),
            Tab::Notes => ("No highlights or notes yet", "Hold a word, then drag, to highlight a passage."),
            Tab::Words => ("No words yet", "Tap a word, then Look Up: the words found in the dictionaries are kept here."),
        };
        let list = self.list_rect();
        let cy = list.min.y + list.height() as i32 / 3;
        let margin = px(CARD_PAD);
        let line = metrics(fonts, &EMPTY_STYLE).ascender * 2;
        let w = list.width() as i32 - 2 * margin;
        draw_centered(fb, fonts, &EMPTY_TITLE_STYLE, title,
                      &rect![list.min.x + margin, cy - line, list.max.x - margin, cy], BLACK);
        let lines = wrap_words(fonts, &EMPTY_STYLE, text, w);
        for (i, l) in lines.iter().enumerate() {
            let y = cy + i as i32 * line;
            draw_centered(fb, fonts, &EMPTY_STYLE, l, &rect![list.min.x + margin, y, list.max.x - margin, y + line], GRAY05);
        }
    }
}

impl View for ContentsDrawer {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(pt)) => {
                if self.rect.includes(pt) {
                    self.tap(pt, bus, rq, &mut context.fonts);
                    true
                } else if pt.y >= self.rect.max.y || pt.y < self.reader.min.y + top_height() {
                    // The toolbars open, switch or close the popup themselves.
                    false
                } else {
                    Self::close(bus);
                    true
                }
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) => {
                if self.rect.includes(start) {
                    match dir {
                        Dir::West => self.go_to_page(CycleDir::Next, rq),
                        Dir::East => self.go_to_page(CycleDir::Previous, rq),
                        _ => (),
                    }
                }
                true
            },
            // The page buttons turn the list's pages, and nothing else while it's open.
            Event::Device(DeviceEvent::Button { code: ButtonCode::Forward, status, .. }) => {
                if status == ButtonStatus::Pressed {
                    self.go_to_page(CycleDir::Next, rq);
                }
                true
            },
            Event::Device(DeviceEvent::Button { code: ButtonCode::Backward, status, .. }) => {
                if status == ButtonStatus::Pressed {
                    self.go_to_page(CycleDir::Previous, rq);
                }
                true
            },
            Event::Gesture(GestureEvent::HoldButtonShort(ButtonCode::Forward | ButtonCode::Backward, ..)) |
            Event::Gesture(GestureEvent::HoldButtonLong(ButtonCode::Forward | ButtonCode::Backward, ..)) => true,
            // Nothing reaches the page beside it: no selection, no page turns. The toolbars
            // still get theirs (the scrubber is under the popup).
            Event::Device(DeviceEvent::Finger { position, .. }) => position.y < self.rect.max.y &&
                                                                   position.y >= self.reader.min.y + top_height(),
            Event::Gesture(_) => true,
            _ => false,
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        // A band of the toolbar's white, and on it a card with a shadow, as the `Aa` sheet.
        fb.draw_rectangle(&self.rect, WHITE);
        hline(fb, self.rect.min.x, self.rect.max.x, self.rect.min.y, px(2.0), GRAY12);
        let card = self.card();
        let radius = px(CARD_RADIUS);
        rounded(fb, &rect![card.min.x, card.min.y + px(12.0), card.max.x, card.max.y + px(12.0)], radius, GRAY13, None);
        rounded(fb, &card, radius, WHITE, Some((px(4.0), BLACK)));

        let header = self.header_rect();
        hline(fb, header.min.x, header.max.x, header.max.y - px(2.0), px(2.0), GRAY12);
        for (r, tab) in self.tab_rects(fonts).iter().zip(TABS) {
            let active = tab == self.tab;
            let style = if active { &SHEET_TAB_ACTIVE } else { &SHEET_TAB };
            let text = rect![r.min.x, r.min.y, r.max.x, r.max.y - px(16.0)];
            draw_centered(fb, fonts, style, &self.tab_label(tab), &text, if active { BLACK } else { GRAY05 });
            if active {
                rounded(fb, &rect![r.min.x, r.max.y - px(6.0), r.max.x, r.max.y], px(3.0), BLACK, None);
            }
        }
        draw_icon(fb, "close", px(46.0), pt!(self.close_rect().center().x - px(CARD_PAD) / 2, header.center().y - px(8.0)), BLACK);

        if self.len() == 0 {
            self.render_empty(fb, fonts);
        } else {
            let visible = self.visible();
            let n = visible.len();
            for (k, (index, r)) in visible.into_iter().enumerate() {
                let last = k + 1 == n;
                match self.tab {
                    Tab::Chapters => self.render_chapter(fb, fonts, index, &r, last),
                    Tab::Bookmarks => self.render_bookmark(fb, fonts, index, &r, last),
                    Tab::Notes => self.render_note(fb, fonts, index, &r, last),
                    Tab::Words => self.render_word(fb, fonts, index, &r, last),
                }
            }
        }

        let pager = self.pager_rect();
        hline(fb, pager.min.x, pager.max.x, pager.min.y, px(2.0), GRAY13);
        let pages = self.pages();
        if let Some(r) = self.flashcards_rect() {
            rounded(fb, &r, px(22.0), BLACK, None);
            let label = format!("+ {} to Flashcards", self.uncarded());
            draw_centered(fb, fonts, &PILL_STYLE, &label, &r, WHITE);
        } else {
            draw_centered(fb, fonts, &PAGER_STYLE, &format!("Page {} of {}", self.page + 1, pages), &pager, GRAY05);
        }
        Self::render_pill(fb, fonts, &self.pill_rect(false), false, self.page > 0);
        Self::render_pill(fb, fonts, &self.pill_rect(true), true, self.page + 1 < pages);
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        self.reader = rect;
        self.rect = Self::frame(rect);
        self.page = self.page.min(self.pages() - 1);
        self.fill_meanings(word_meaning);
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
    fn view_id(&self) -> Option<ViewId> { Some(ViewId::TableOfContents) }
}

/// The start of a word's meaning in the dictionaries, on one line (empty: not found).
fn word_meaning(word: &str) -> String {
    crate::dictionary::lookup(word).first()
        .map(|e| crate::dictionary::card_meaning(e).split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn meanings_are_looked_up_for_the_rows_shown_only() {
        let words = (0..20).map(|i| WordItem { word: format!("word{}", i), meaning: None, location: i, carded: false }).collect();
        let contents = Contents { words, ..Default::default() };
        let mut drawer = ContentsDrawer::new(rect![0, 0, 1264, 1680], Tab::Chapters, contents);
        // Another tab: no word is looked up.
        assert!(drawer.contents.words.iter().all(|w| w.meaning.is_none()));

        let asked = RefCell::new(Vec::new());
        let lookup = |w: &str| { asked.borrow_mut().push(w.to_string()); format!("meaning of {}", w) };
        drawer.tab = Tab::Words;
        drawer.fill_meanings(&lookup);
        let per_page = drawer.per_page();
        assert!(per_page < 20);
        assert_eq!(asked.borrow().len(), per_page);
        assert_eq!(drawer.contents.words[0].meaning.as_deref(), Some("meaning of word0"));
        assert!(drawer.contents.words[per_page].meaning.is_none());
        // Shown again: not asked again. The next page: its rows.
        drawer.fill_meanings(&lookup);
        assert_eq!(asked.borrow().len(), per_page);
        drawer.page = 1;
        drawer.fill_meanings(&lookup);
        assert_eq!(asked.borrow().len(), 2 * per_page);
        assert_eq!(asked.borrow()[per_page], format!("word{}", per_page));
    }
}
