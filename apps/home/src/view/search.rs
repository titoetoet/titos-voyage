//! The global search screen: a search field, then what `crate::search` finds in the books,
//! highlights, notes and saved feed articles, grouped by kind, page by page. It searches as
//! you type (the shared keyboard of the ui crate, with Telex) and opens what is tapped:
//! - a book: `Event::Open` (the reader, pushed over this screen: back comes here);
//! - a highlight: the same, then `Event::GoTo` its position;
//! - a saved article: `Event::OpenHtml` with its page, like the Feeds tab;
//! - a note: [`open_note_event`], for the app to hand it to Notes.
//!
//! It's a whole screen of its own: the app pushes it like a reader (see `Event::OpenHtml`
//! in `app.rs`) and `Event::Back` (the header's arrow) takes it away.

use std::path::{Path, PathBuf};
use crate::color::{BLACK, WHITE, GRAY07, GRAY08};
use crate::context::Context;
use crate::crossapp;
use crate::feeds::{article_html, FeedStore};
use crate::font::Fonts;
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::geom::{CycleDir, Dir, Rectangle};
use crate::gesture::GestureEvent;
use crate::input::{ButtonCode, ButtonStatus, DeviceEvent};
use crate::metadata::{Info, Status as BookStatus};
use crate::search::{Group, Hit, History, Index, Kind, Order, Scope, SCOPES, Target};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData, EntryId, EntryKind, KeyboardEvent, ViewId};
use crate::view::common::locate_by_id;
use crate::view::home::{book_cover, draw_cover, HomeQuickPanel, QuickAction, Action as HomeAction};
use crate::view::menu::{Menu, MenuKind};
use crate::view::ui::{self as kit, px, Header, HeaderHit, HeaderItem, ListRow, TextField, Status};
use ::ui::geom::LinearDir;
use ::ui::kbd::{Enter, Kbd, Mode, Out};

/// Hits shown per kind (the group says how many there are in all).
const PER_GROUP: usize = 30;
const FIELD_HEIGHT: f32 = 112.0;
const SECTION_HEIGHT: f32 = 96.0;
const PAGER_HEIGHT: f32 = 96.0;
/// A section's title on the first screen (Quick search, Recent searches, Suggestions).
const TITLE_HEIGHT: f32 = 92.0;
const CHIP_HEIGHT: f32 = 88.0;
const CHIP_GAP: f32 = 18.0;
const SUGGESTIONS: usize = 5;
const HINT: &str = "Search books, notes, highlights, articles…";
/// The queries searched last, in Titos' folder.
const HISTORY_FILE: &str = "search-history.txt";

/// The event asking the app to open the note at `path` in Notes (the hand-off to
/// `titos.sh`: `notes --open <path>`, in `app.rs`).
pub fn open_note_event(path: &Path) -> Event {
    Event::Select(EntryId::OpenNote(path.to_path_buf()))
}

/// A line of the results: a group's title or one of its hits.
#[derive(Debug, Clone)]
enum Row {
    Section(Kind, usize),
    Hit(Hit),
}

/// Where the parts of the screen are, under the field.
struct Layout {
    /// "Quick search", on the first screen only.
    quick_title: Option<Rectangle>,
    chips: Rectangle,
    /// "Recent searches" and its row, when there are some (first screen).
    recent: Option<(Rectangle, Rectangle)>,
    /// "Suggestions" and the covers (first screen).
    suggestions: Option<(Rectangle, Rectangle)>,
    list: Rectangle,
}

pub struct SearchView {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    index: Index,
    field: TextField,
    /// Only this kind, if any.
    scope: Option<Scope>,
    order: Order,
    groups: Vec<Group>,
    /// Per kind, the hits of the query in all kinds (the counts on the buttons).
    totals: Vec<(Kind, usize)>,
    rows: Vec<Row>,
    /// Where each page starts in `rows`.
    pages: Vec<usize>,
    page: usize,
    kbd: Option<Kbd>,
    telex: bool,
    history: History,
    history_path: PathBuf,
    /// Books to start, with where their covers are.
    suggestions: Vec<(Info, PathBuf)>,
    /// The notes and the articles, read in the background (`Event::SearchIndexed`).
    pending: Option<std::sync::mpsc::Receiver<Vec<crate::search::Entry>>>,
}

impl SearchView {
    /// The screen, searching for `query` (may be empty), over the library, the notes and the
    /// saved feed articles as they are now.
    pub fn new(rect: Rectangle, query: &str, hub: &Hub, context: &mut Context) -> SearchView {
        // The library is in memory; the notes and the saved articles are files to read.
        let mut index = Index::default();
        index.add_library(&context.library);
        let (tx, rx) = std::sync::mpsc::channel();
        let hub2 = hub.clone();
        std::thread::spawn(move || {
            if tx.send(Index::files(&crossapp::notes_dir(), &FeedStore::load())).is_ok() {
                hub2.send(Event::SearchIndexed).ok();
            }
        });
        let mut view = Self::with_index(rect, query, index, hub);
        view.pending = Some(rx);
        view.history_path = PathBuf::from(HISTORY_FILE);
        view.history = History::load(&view.history_path);
        let (books, _) = context.library.list(&context.library.home, None, false);
        view.suggestions = suggestions(books).into_iter()
            .map(|info| { let cover = book_cover(&info, hub, context); (info, cover) })
            .collect();
        view
    }

    pub fn with_index(rect: Rectangle, query: &str, index: Index, hub: &Hub) -> SearchView {
        let telex = true;
        let mut view = SearchView {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            index,
            field: TextField::new(query),
            scope: None,
            order: Order::BestMatch,
            groups: Vec::new(),
            totals: Vec::new(),
            rows: Vec::new(),
            pages: vec![0],
            page: 0,
            kbd: Some(Self::keyboard(rect, telex)),
            telex,
            history: History::default(),
            history_path: PathBuf::new(),
            suggestions: Vec::new(),
            pending: None,
        };
        view.refresh_results();
        hub.send(Event::Update(UpdateMode::Gui)).ok();
        view
    }

    fn toggle_quick_panel(&mut self, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = self.children.iter().position(|c| c.is::<HomeQuickPanel>()) {
            let panel = self.children.remove(index);
            rq.add(RenderData::new(self.id, *panel.rect(), UpdateMode::Gui));
            rq.add(RenderData::new(self.id, self.status_rect(), UpdateMode::Gui));
        } else {
            let panel = HomeQuickPanel::new(&self.rect, self.status_rect().max.y, context);
            rq.add(RenderData::new(panel.id(), *panel.rect(), UpdateMode::Gui));
            self.children.push(Box::new(panel) as Box<dyn View>);
        }
    }

    fn keyboard(rect: Rectangle, telex: bool) -> Kbd {
        Kbd::new(Kbd::bottom_of(rect), Mode::Text).with_enter(Enter::Search).with_telex(telex).with_suggestions()
    }

    fn status_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(kit::STATUS_BAR_HEIGHT)]
    }

    fn header_rect(&self) -> Rectangle {
        let top = self.status_rect().max.y;
        rect![self.rect.min.x, top, self.rect.max.x, top + px(kit::HEADER_HEIGHT)]
    }

    fn field_rect(&self) -> Rectangle {
        let top = self.header_rect().max.y + px(24.0);
        let margin = px(kit::LIST_MARGIN);
        rect![self.rect.min.x + margin, top, self.rect.max.x - margin, top + px(FIELD_HEIGHT)]
    }

    /// The clear button at the end of the field, when there's text.
    fn clear_rect(&self) -> Option<Rectangle> {
        if self.field.text.is_empty() {
            return None;
        }
        let f = self.field_rect();
        Some(rect![f.max.x - f.height() as i32, f.min.y, f.max.x, f.max.y])
    }

    /// Where the screen ends: above the keyboard or the pager.
    fn body_bottom(&self) -> i32 {
        match self.kbd {
            Some(ref kbd) => kbd.rect.min.y,
            None => self.rect.max.y - px(PAGER_HEIGHT),
        }
    }

    /// The first screen: nothing typed, every kind.
    fn first_screen(&self) -> bool {
        self.field.text.trim().is_empty() && self.scope.is_none()
    }

    fn layout(&self) -> Layout {
        let (x0, x1) = (self.rect.min.x, self.rect.max.x);
        let bottom = self.body_bottom();
        let mut y = self.field_rect().max.y + px(16.0);
        let title_h = px(TITLE_HEIGHT);
        let chips_h = px(CHIP_HEIGHT) + px(16.0);
        let first = self.first_screen();
        let quick_title = first.then(|| {
            let r = rect![x0, y, x1, y + title_h];
            y += title_h;
            r
        });
        let chips = rect![x0, y, x1, y + chips_h];
        y += chips_h;
        let recent = (first && !self.history.queries.is_empty()).then(|| {
            let t = rect![x0, y, x1, y + title_h];
            let row = rect![x0, y + title_h, x1, y + title_h + chips_h];
            y += title_h + chips_h;
            (t, row)
        });
        let suggestions = (first && !self.suggestions.is_empty() && bottom - y > title_h + px(160.0)).then(|| {
            let t = rect![x0, y, x1, y + title_h];
            (t, rect![x0, y + title_h, x1, bottom - px(16.0)])
        });
        Layout { quick_title, chips, recent, suggestions, list: rect![x0, y, x1, bottom.max(y)] }
    }

    /// Where the results go.
    fn list_rect(&self) -> Rectangle {
        self.layout().list
    }

    fn pager_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.max.y - px(PAGER_HEIGHT), self.rect.max.x, self.rect.max.y]
    }

    fn header(&self) -> Header<'static> {
        Header::new("Search").lead("arrow-left").item(HeaderItem::Icon("sliders"))
    }

    /// The buttons of the kinds, their labels, and whether they show their icons.
    fn chips(&self, fonts: &mut Fonts, r: &Rectangle) -> (Vec<(Rectangle, Scope, String)>, bool) {
        let counted = !self.field.text.trim().is_empty();
        let label = |scope: Scope, count: bool| {
            if count { format!("{}  {}", scope.label(), self.scope_total(scope)) } else { scope.label().to_string() }
        };
        let style = kit::sans(64);
        let margin = px(kit::LIST_MARGIN);
        let width = r.width() as i32 - 2 * margin;
        let (pad, icon) = (px(26.0), px(40.0) + px(14.0));
        let gap = px(CHIP_GAP);
        let mut fit = |icons: bool, count: bool| -> Option<Vec<(i32, String)>> {
            let chips: Vec<(i32, String)> = SCOPES.iter().map(|&k| {
                let text = label(k, count);
                (2 * pad + if icons { icon } else { 0 } + kit::text_width(fonts, &style, &text), text)
            }).collect();
            let total: i32 = chips.iter().map(|c| c.0).sum::<i32>() + gap * (chips.len() as i32 - 1);
            (total <= width).then_some(chips)
        };
        let (chips, icons) = match fit(true, counted) {
            Some(c) => (c, true),
            None => match fit(false, counted) {
                Some(c) => (c, false),
                None => (fit(false, false).unwrap_or_default(), false),
            },
        };
        // Across the whole row.
        let used: i32 = chips.iter().map(|c| c.0).sum::<i32>() + gap * (chips.len() as i32 - 1);
        let extra = (width - used).max(0) / chips.len().max(1) as i32;
        let mut x = r.min.x + margin;
        let y = r.min.y + (r.height() as i32 - px(CHIP_HEIGHT)) / 2;
        let rects = chips.into_iter().zip(SCOPES).map(|((w, text), kind)| {
            let c = rect![x, y, x + w + extra, y + px(CHIP_HEIGHT)];
            x += w + extra + gap;
            (c, kind, text)
        }).collect();
        (rects, icons)
    }

    /// How many things of `scope` the query finds.
    fn scope_total(&self, scope: Scope) -> usize {
        self.totals.iter().filter(|(k, _)| scope.kinds().contains(k)).map(|t| t.1).sum()
    }

    /// The recent searches that fit on their row.
    fn recent_chips(&self, fonts: &mut Fonts, r: &Rectangle) -> Vec<(Rectangle, usize)> {
        let style = kit::sans(64);
        let margin = px(kit::LIST_MARGIN);
        let (pad, icon, gap) = (px(26.0), px(36.0) + px(14.0), px(CHIP_GAP));
        let max_text = r.width() as i32 / 2;
        let mut x = r.min.x + margin;
        let y = r.min.y + (r.height() as i32 - px(CHIP_HEIGHT)) / 2;
        let mut out = Vec::new();
        for (i, q) in self.history.queries.iter().enumerate() {
            let w = 2 * pad + icon + kit::text_width(fonts, &style, q).min(max_text);
            if x + w > r.max.x - margin {
                break;
            }
            out.push((rect![x, y, x + w, y + px(CHIP_HEIGHT)], i));
            x += w + gap;
        }
        out
    }

    /// "Clear", on the right of the recent searches' title.
    fn clear_history_rect(&self, title: &Rectangle) -> Rectangle {
        rect![title.max.x - px(kit::LIST_MARGIN) - px(160.0), title.min.y, title.max.x, title.max.y]
    }

    /// The covers of the suggestions in `r`.
    fn covers(&self, r: &Rectangle) -> Vec<(Rectangle, usize)> {
        let margin = px(kit::LIST_MARGIN);
        let gap = px(24.0);
        let n = SUGGESTIONS as i32;
        let w = (r.width() as i32 - 2 * margin - gap * (n - 1)) / n;
        let h = (w * 4 / 3).min(r.height() as i32);
        let w = w.min(h * 3 / 4).max(1);
        self.suggestions.iter().take(SUGGESTIONS).enumerate().map(|(i, _)| {
            let x = r.min.x + margin + i as i32 * (w + gap);
            (rect![x, r.min.y, x + w, r.min.y + h], i)
        }).collect()
    }

    fn row_height(row: &Row) -> i32 {
        match row {
            Row::Section(..) => px(SECTION_HEIGHT),
            Row::Hit(hit) => Self::list_row(hit).height(),
        }
    }

    fn list_row(hit: &Hit) -> ListRow<'_> {
        let row = ListRow::new(&hit.title).icon(hit.kind.icon());
        if hit.subtitle.is_empty() { row } else { row.subtitle(hit.subtitle.as_str()) }
    }

    /// Searches again (or lists the kind chosen, when nothing is typed) and lays the
    /// results out in pages.
    fn refresh_results(&mut self) {
        let query = self.field.text.clone();
        self.groups = match self.scope {
            Some(scope) if query.trim().is_empty() => self.index.browse(scope.kinds(), PER_GROUP),
            scope => self.index.search_in(&query, scope.map(Scope::kinds), self.order, PER_GROUP),
        };
        self.totals = if self.scope.is_none() {
            self.groups.iter().map(|g| (g.kind, g.total)).collect()
        } else {
            self.index.search_in(&query, None, self.order, 0).iter().map(|g| (g.kind, g.total)).collect()
        };
        self.rows.clear();
        for group in &self.groups {
            self.rows.push(Row::Section(group.kind, group.total));
            self.rows.extend(group.hits.iter().cloned().map(Row::Hit));
        }
        self.paginate();
        self.page = 0;
    }

    fn paginate(&mut self) {
        let height = self.list_rect().height() as i32;
        self.pages = vec![0];
        let mut used = 0;
        for (i, row) in self.rows.iter().enumerate() {
            let h = Self::row_height(row);
            // A group's title doesn't stay alone at the bottom of a page.
            let need = match (row, self.rows.get(i + 1)) {
                (Row::Section(..), Some(next)) => h + Self::row_height(next),
                _ => h,
            };
            if used > 0 && used + need > height {
                self.pages.push(i);
                used = 0;
            }
            used += h;
        }
    }

    fn page_rows(&self) -> &[Row] {
        let start = self.pages.get(self.page).copied().unwrap_or(0);
        let end = self.pages.get(self.page + 1).copied().unwrap_or(self.rows.len());
        &self.rows[start.min(end)..end]
    }

    /// The rows of the page and their rectangles.
    fn row_rects(&self) -> Vec<(Rectangle, &Row)> {
        let list = self.list_rect();
        let mut y = list.min.y;
        self.page_rows().iter().map(|row| {
            let h = Self::row_height(row);
            let r = rect![list.min.x, y, list.max.x, y + h];
            y += h;
            (r, row)
        }).collect()
    }

    fn go_to_page(&mut self, dir: CycleDir, rq: &mut RenderQueue) {
        let page = match dir {
            CycleDir::Next if self.page + 1 < self.pages.len() => self.page + 1,
            CycleDir::Previous if self.page > 0 => self.page - 1,
            _ => return,
        };
        self.page = page;
        rq.add(RenderData::new(self.id, self.list_rect(), UpdateMode::Gui));
        if self.kbd.is_none() {
            rq.add(RenderData::new(self.id, self.pager_rect(), UpdateMode::Gui));
        }
    }

    /// Everything under the header, down to the keyboard (or the screen's bottom).
    fn redraw_body(&self, rq: &mut RenderQueue) {
        let top = self.header_rect().min.y;
        let bottom = self.kbd.as_ref().map_or(self.rect.max.y, |k| k.rect.min.y);
        rq.add(RenderData::no_wait(self.id, rect![self.rect.min.x, top, self.rect.max.x, bottom], UpdateMode::Gui));
    }

    fn toggle_keyboard(&mut self, show: bool, rq: &mut RenderQueue) {
        if show == self.kbd.is_some() {
            return;
        }
        self.kbd = show.then(|| Self::keyboard(self.rect, self.telex));
        if let Some(kbd) = self.kbd.as_mut() {
            kbd.set_word(self.field.word());
        }
        let page_start = self.pages.get(self.page).copied().unwrap_or(0);
        self.paginate();
        // Stay on the page with the first row that was shown.
        self.page = self.pages.iter().rposition(|&p| p <= page_start).unwrap_or(0);
        let top = self.field_rect().min.y;
        rq.add(RenderData::new(self.id, rect![self.rect.min.x, top, self.rect.max.x, self.rect.max.y], UpdateMode::Gui));
    }

    fn text_changed(&mut self, rq: &mut RenderQueue) {
        self.refresh_results();
        self.redraw_body(rq);
        self.word_changed(rq);
    }

    /// The keyboard's suggestions follow the word before the cursor.
    fn word_changed(&mut self, rq: &mut RenderQueue) {
        if let Some(kbd) = self.kbd.as_mut() {
            if kbd.set_word(self.field.word()) {
                rq.add(RenderData::no_wait(self.id, kbd.strip_rect(), UpdateMode::Gui));
            }
        }
    }

    /// Keeps the query among the recent searches.
    fn remember_query(&mut self) {
        if self.field.text.trim().is_empty() || self.history_path.as_os_str().is_empty() {
            return;
        }
        self.history.remember(&self.field.text);
        self.history.save(&self.history_path);
    }

    fn open_book(&self, path: &Path, context: &mut Context, hub: &Hub) -> bool {
        let (books, _) = context.library.list(&context.library.home, None, false);
        let Some(info) = books.into_iter().find(|i| i.file.path == *path) else {
            eprintln!("Search: {} isn't in the library any more.", path.display());
            return false;
        };
        hub.send(Event::Open(Box::new(info))).ok();
        true
    }

    fn open(&mut self, hit: &Hit, hub: &Hub, context: &mut Context) {
        eprintln!("Search: opening {:?}.", hit.target);
        self.remember_query();
        match hit.target {
            Target::Book(ref path) | Target::Highlight { book: ref path, .. } => {
                if self.open_book(path, context, hub) {
                    if let Target::Highlight { position, .. } = hit.target {
                        hub.send(Event::GoTo(position)).ok();
                    }
                }
            },
            Target::Article(ref id) => {
                let store = FeedStore::load();
                let Some(item) = store.item(id) else { return };
                let html = article_html(item, &store.source(item));
                // Marked read by Home, in its own store: saving this one would undo what Home
                // saves meanwhile, and Home's would undo this.
                if !item.read {
                    hub.send(Event::Home(crate::view::home::Action::ArticleRead(id.clone()))).ok();
                }
                hub.send(Event::OpenHtml(html, None)).ok();
            },
            Target::Note(ref path) => {
                hub.send(open_note_event(path)).ok();
            },
        }
    }

    fn type_char(&mut self, c: char, rq: &mut RenderQueue) {
        self.field.insert(c, self.telex);
        self.text_changed(rq);
    }

    fn backspace(&mut self, rq: &mut RenderQueue) {
        self.field.backspace();
        self.text_changed(rq);
    }

    fn set_query(&mut self, query: &str, rq: &mut RenderQueue) {
        self.field = TextField::new(query);
        self.text_changed(rq);
    }

    fn handle_key(&mut self, i: usize, rq: &mut RenderQueue) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let shift_once = kbd.shift_once();
        let out = kbd.tap(i);
        let kbd_rect = kbd.rect;
        match out {
            Out::Text(c) => {
                self.type_char(c, rq);
                if shift_once {
                    rq.add(RenderData::new(self.id, kbd_rect, UpdateMode::Gui));
                }
            },
            Out::Backspace => self.backspace(rq),
            Out::Left => {
                self.field.left();
                rq.add(RenderData::new(self.id, self.field_rect(), UpdateMode::Gui));
                self.word_changed(rq);
            },
            Out::Right => {
                self.field.right();
                rq.add(RenderData::new(self.id, self.field_rect(), UpdateMode::Gui));
                self.word_changed(rq);
            },
            Out::Globe => {
                self.telex = !self.telex;
                if let Some(kbd) = self.kbd.as_mut() {
                    kbd.set_telex(self.telex);
                    kbd.set_word(self.field.word());
                }
                rq.add(RenderData::new(self.id, kbd_rect, UpdateMode::Gui));
            },
            Out::Suggestion(word) => {
                self.field.put_word(&word);
                self.text_changed(rq);
            },
            Out::Nothing => (),
            Out::Return => {
                self.remember_query();
                self.toggle_keyboard(false, rq);
            },
            Out::Hide => self.toggle_keyboard(false, rq),
            Out::Redraw => rq.add(RenderData::new(self.id, kbd_rect, UpdateMode::Gui)),
        }
    }

    fn toggle_order_menu(&mut self, rq: &mut RenderQueue, context: &mut Context) {
        if let Some(index) = locate_by_id(self, ViewId::SortMenu) {
            rq.add(RenderData::expose(*self.children[index].rect(), UpdateMode::Gui));
            self.children.remove(index);
            return;
        }
        let anchor = self.header().hit_rect(&mut context.fonts, &self.header_rect(), HeaderHit::Item(0));
        let recent = self.order == Order::MostRecent;
        let entries = vec![
            EntryKind::RadioButton("Best match".to_string(), EntryId::SearchOrder(false), !recent),
            EntryKind::RadioButton("Most recent".to_string(), EntryId::SearchOrder(true), recent),
        ];
        let menu = Menu::new(anchor, ViewId::SortMenu, MenuKind::DropDown, entries, context);
        rq.add(RenderData::new(menu.id(), *menu.rect(), UpdateMode::Gui));
        self.children.push(Box::new(menu) as Box<dyn View>);
    }

    /// A tap below the field: a button, a recent search, a cover or a hit.
    fn tap_body(&mut self, center: crate::geom::Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let layout = self.layout();
        if layout.chips.includes(center) {
            let (chips, _) = self.chips(&mut context.fonts, &layout.chips);
            if let Some(&(_, kind, _)) = chips.iter().find(|(r, ..)| r.includes(center)) {
                self.scope = if self.scope == Some(kind) { None } else { Some(kind) };
                self.text_changed(rq);
            }
            return;
        }
        if let Some((title, row)) = layout.recent {
            if self.clear_history_rect(&title).includes(center) {
                self.history.queries.clear();
                self.history.save(&self.history_path);
                self.redraw_body(rq);
                return;
            }
            if row.includes(center) {
                let chips = self.recent_chips(&mut context.fonts, &row);
                if let Some(q) = chips.iter().find(|(r, _)| r.includes(center)).map(|&(_, i)| self.history.queries[i].clone()) {
                    self.set_query(&q, rq);
                }
                return;
            }
        }
        if let Some((_, covers)) = layout.suggestions {
            if covers.includes(center) {
                if let Some(path) = self.covers(&covers).iter().find(|(r, _)| r.includes(center))
                                       .map(|&(_, i)| self.suggestions[i].0.file.path.clone()) {
                    self.open_book(&path, context, hub);
                }
                return;
            }
        }
        if let Some(hit) = self.row_rects().into_iter().find(|(r, _)| r.includes(center))
                               .and_then(|(_, row)| match row { Row::Hit(hit) => Some(hit.clone()), _ => None }) {
            self.open(&hit, hub, context);
        }
    }

    fn draw_title(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, icon: &str, title: &str) {
        let x = r.min.x + px(kit::LIST_MARGIN);
        let size = px(44.0);
        let style = kit::bold(70);
        let baseline = kit::centered_baseline(fonts, &style, r);
        kit::draw_icon(fb, icon, size, pt!(x + size / 2, r.center().y), BLACK);
        kit::draw_text(fb, fonts, &style, title, x + size + px(20.0), baseline, None, BLACK);
    }

    /// A button: a kind's (rounded, its content centered) or a recent search (a pill).
    /// `dim` grays the text (a kind without hits).
    #[allow(clippy::too_many_arguments)]
    fn draw_chip(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, icon: Option<&str>, text: &str,
                 selected: bool, pill: bool, dim: bool) {
        let radius = if pill { r.height() as i32 / 2 } else { px(20.0) };
        let (fill, ink) = if selected { (BLACK, WHITE) } else { (WHITE, BLACK) };
        kit::rounded(fb, r, radius, fill, Some((px(2.0).max(1), if selected { BLACK } else { GRAY07 })));
        let style = kit::sans(64);
        let size = if pill { px(36.0) } else { px(40.0) };
        let mut x = if pill {
            r.min.x + px(26.0)
        } else {
            let content = icon.map_or(0, |_| size + px(14.0)) + kit::text_width(fonts, &style, text);
            (r.center().x - content / 2).max(r.min.x + px(26.0))
        };
        if let Some(icon) = icon {
            kit::draw_icon(fb, icon, size, pt!(x + size / 2, r.center().y), ink);
            x += size + px(14.0);
        }
        let baseline = kit::centered_baseline(fonts, &style, r);
        let ink = if dim && !selected { GRAY08 } else { ink };
        kit::draw_text(fb, fonts, &style, text, x, baseline, Some(r.max.x - px(26.0) - x), ink);
    }

    fn draw_field(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let r = self.field_rect();
        let focused = self.kbd.is_some();
        let (thickness, color) = if focused { (px(3.0), BLACK) } else { (px(2.0), GRAY07) };
        kit::rounded(fb, &r, r.height() as i32 / 2, WHITE, Some((thickness.max(1), color)));
        let icon = px(48.0);
        let x = r.min.x + px(36.0);
        kit::draw_icon(fb, "search", icon, pt!(x + icon / 2, r.center().y), BLACK);
        let right = self.clear_rect().map_or(r.max.x - px(20.0), |c| c.min.x);
        // `render_text` pads its text by 30 px.
        let text = rect![x + icon, r.min.y, right, r.max.y];
        if self.field.text.is_empty() {
            let style = kit::sans(72);
            let baseline = kit::centered_baseline(fonts, &style, &r);
            kit::draw_text(fb, fonts, &style, HINT, text.min.x + px(40.0), baseline,
                           Some(text.width() as i32 - px(50.0)), GRAY08);
            if focused {
                let cx = text.min.x + px(28.0);
                fb.draw_rectangle(&rect![cx, r.min.y + px(28.0), cx + px(3.0), r.max.y - px(28.0)], BLACK);
            }
        } else {
            self.field.render_text(fb, fonts, &text, focused, false);
        }
        if let Some(c) = self.clear_rect() {
            kit::draw_icon(fb, "x", px(44.0), c.center(), BLACK);
        }
    }
}

/// Books to start: those not opened yet, the latest added first, then those left in
/// progress the longest.
fn suggestions(books: Vec<Info>) -> Vec<Info> {
    let (mut new, mut reading): (Vec<Info>, Vec<Info>) = books.into_iter()
        .filter(|i| !matches!(i.status(), BookStatus::Finished))
        .partition(|i| matches!(i.status(), BookStatus::New));
    new.sort_by(|a, b| b.added.cmp(&a.added));
    reading.sort_by_key(|i| i.reader.as_ref().map(|r| r.opened));
    new.into_iter().chain(reading).take(SUGGESTIONS).collect()
}

impl View for SearchView {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            // The clock and the battery in the status bar.
            Event::ClockTick | Event::BatteryTick => {
                rq.add(RenderData::new(self.id, self.status_rect(), UpdateMode::Gui));
                false
            },
            // A tap on the status bar or a pull down from it: the Quick Panel, as on Home.
            Event::Gesture(GestureEvent::Tap(center)) if self.children.is_empty() && self.status_rect().includes(center) => {
                self.toggle_quick_panel(rq, context);
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start, .. })
                if self.children.is_empty() && self.status_rect().includes(start) => {
                self.toggle_quick_panel(rq, context);
                true
            },
            Event::Home(HomeAction::Quick(action)) => {
                self.toggle_quick_panel(rq, context);
                if let QuickAction::Refresh = action {
                    rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
                }
                true
            },
            Event::SearchIndexed => {
                if let Some(entries) = self.pending.take().and_then(|rx| rx.try_recv().ok()) {
                    self.index.entries.extend(entries);
                    let page = self.page;
                    self.refresh_results();
                    self.page = page.min(self.pages.len().saturating_sub(1));
                    self.redraw_body(rq);
                }
                true
            },
            Event::Gesture(GestureEvent::Tap(center)) if self.rect.includes(center) => {
                if let Some(i) = self.kbd.as_ref().filter(|k| k.rect.includes(center)).and_then(|k| k.key_at(center)) {
                    self.handle_key(i, rq);
                } else if self.kbd.as_ref().is_some_and(|k| k.rect.includes(center)) {
                    // Between the keys.
                } else if self.header_rect().includes(center) {
                    match self.header().hit(&mut context.fonts, &self.header_rect(), center) {
                        Some(HeaderHit::Lead) => { hub.send(Event::Back).ok(); },
                        Some(HeaderHit::Item(0)) => self.toggle_order_menu(rq, context),
                        _ => (),
                    }
                } else if self.clear_rect().is_some_and(|c| c.includes(center)) {
                    self.set_query("", rq);
                    self.toggle_keyboard(true, rq);
                } else if self.field_rect().includes(center) {
                    self.toggle_keyboard(true, rq);
                } else if self.kbd.is_none() && self.pager_rect().includes(center) {
                    let dir = if center.x < self.rect.center().x { CycleDir::Previous } else { CycleDir::Next };
                    self.go_to_page(dir, rq);
                } else {
                    self.tap_body(center, hub, rq, context);
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, start, .. }) if self.list_rect().includes(start) => {
                match dir {
                    Dir::West => self.go_to_page(CycleDir::Next, rq),
                    Dir::East => self.go_to_page(CycleDir::Previous, rq),
                    _ => (),
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                match code {
                    ButtonCode::Forward => self.go_to_page(CycleDir::Next, rq),
                    ButtonCode::Backward => self.go_to_page(CycleDir::Previous, rq),
                    _ => return false,
                }
                true
            },
            Event::Select(EntryId::SearchOrder(recent)) => {
                self.order = if recent { Order::MostRecent } else { Order::BestMatch };
                self.text_changed(rq);
                true
            },
            Event::Close(ViewId::SortMenu) => {
                if let Some(index) = locate_by_id(self, ViewId::SortMenu) {
                    rq.add(RenderData::expose(*self.children[index].rect(), UpdateMode::Gui));
                    self.children.remove(index);
                }
                true
            },
            // A cover made in the background.
            Event::RefreshBookPreview(ref path, _) => {
                if let Some((_, covers)) = self.layout().suggestions {
                    if self.suggestions.iter().any(|(i, _)| i.file.path == *path) {
                        rq.add(RenderData::new(self.id, covers, UpdateMode::Gui));
                    }
                }
                true
            },
            // A physical keyboard (the emulator's, its scripts).
            Event::Keyboard(KeyboardEvent::Append(c)) => {
                self.type_char(c, rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { dir: LinearDir::Backward, .. }) => {
                self.backspace(rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Delete { dir: LinearDir::Forward, .. }) => {
                self.field.delete();
                self.text_changed(rq);
                true
            },
            Event::Keyboard(KeyboardEvent::Submit) => {
                self.remember_query();
                self.toggle_keyboard(false, rq);
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        fb.draw_rectangle(&rect, WHITE);
        let status = self.status_rect();
        if status.overlaps(&rect) {
            kit::draw_status_bar(fb, fonts, &status, &Status::now());
        }
        let header_rect = self.header_rect();
        if header_rect.overlaps(&rect) {
            let subtitle = match self.groups.iter().map(|g| g.total).sum::<usize>() {
                0 => String::new(),
                1 => "1 result".to_string(),
                n => format!("{} results", n),
            };
            self.header().subtitle(&subtitle).draw(fb, fonts, &header_rect);
        }
        if self.field_rect().overlaps(&rect) {
            self.draw_field(fb, fonts);
        }

        let layout = self.layout();
        if let Some(t) = layout.quick_title.filter(|t| t.overlaps(&rect)) {
            Self::draw_title(fb, fonts, &t, "bolt", "Quick search");
        }
        if layout.chips.overlaps(&rect) {
            let (chips, icons) = self.chips(fonts, &layout.chips);
            let counted = !self.field.text.trim().is_empty();
            for (r, kind, text) in chips {
                let none = counted && self.scope_total(kind) == 0;
                Self::draw_chip(fb, fonts, &r, icons.then_some(kind.icon()), &text, self.scope == Some(kind), false, none);
            }
        }
        if let Some((title, row)) = layout.recent {
            if title.overlaps(&rect) {
                Self::draw_title(fb, fonts, &title, "clock", "Recent searches");
                let style = kit::sans(64);
                let clear = self.clear_history_rect(&title);
                let w = kit::text_width(fonts, &style, "Clear");
                let baseline = kit::centered_baseline(fonts, &style, &clear);
                kit::draw_text(fb, fonts, &style, "Clear", clear.max.x - px(kit::LIST_MARGIN) - w, baseline, None, BLACK);
            }
            if row.overlaps(&rect) {
                for (r, i) in self.recent_chips(fonts, &row) {
                    Self::draw_chip(fb, fonts, &r, Some("clock"), &self.history.queries[i], false, true, false);
                }
            }
        }
        if let Some((title, covers)) = layout.suggestions {
            if title.overlaps(&rect) {
                Self::draw_title(fb, fonts, &title, "star", "Suggestions");
            }
            if covers.overlaps(&rect) {
                for (r, i) in self.covers(&covers) {
                    let (ref info, ref cover) = self.suggestions[i];
                    draw_cover(fb, fonts, &r, Some(cover), info);
                }
            }
        }

        let list = layout.list;
        if list.overlaps(&rect) && !self.first_screen() {
            if self.rows.is_empty() {
                let message = match self.scope {
                    _ if !self.field.text.trim().is_empty() => format!("No results for “{}”", self.field.text.trim()),
                    Some(kind) => format!("No {} yet", kind.label().to_lowercase()),
                    None => String::new(),
                };
                let r = rect![list.min.x, list.min.y, list.max.x, list.min.y + px(160.0)];
                kit::draw_centered(fb, fonts, &kit::sans(76), &message, &r, GRAY08);
            }
            for (r, row) in self.row_rects() {
                match row {
                    Row::Section(kind, total) => {
                        let title = if *total > PER_GROUP {
                            format!("{} · {} of {}", kind.label(), PER_GROUP, total)
                        } else {
                            format!("{} · {}", kind.label(), total)
                        };
                        kit::draw_section(fb, fonts, &r, &title);
                    },
                    Row::Hit(hit) => {
                        Self::list_row(hit).draw(fb, fonts, &r);
                    },
                }
            }
        }

        match self.kbd {
            Some(ref kbd) => {
                if kbd.rect.overlaps(&rect) {
                    kit::hline(fb, kbd.rect.min.x, kbd.rect.max.x, kbd.rect.min.y, px(2.0), BLACK);
                    kbd.render(fb, fonts, rect);
                }
            },
            None => {
                let pager = self.pager_rect();
                if pager.overlaps(&rect) && self.pages.len() > 1 {
                    let style = kit::sans(68);
                    let label = format!("{} / {}", self.page + 1, self.pages.len());
                    kit::draw_centered(fb, fonts, &style, &label, &pager, BLACK);
                    let icon = px(52.0);
                    let cy = pager.center().y;
                    let margin = px(kit::LIST_MARGIN) + icon / 2;
                    if self.page > 0 {
                        kit::draw_icon(fb, "chevron-left", icon, pt!(pager.min.x + margin, cy), BLACK);
                    }
                    if self.page + 1 < self.pages.len() {
                        kit::draw_icon(fb, "chevron-right", icon, pt!(pager.max.x - margin, cy), BLACK);
                    }
                }
            },
        }
    }

    // It draws itself under its menu (the order).
    fn is_background(&self) -> bool {
        true
    }

    // Parts are drawn on their own (a key, the field, the list), each refreshing its rectangle.
    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        *rect
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        if self.kbd.is_some() {
            self.kbd = Some(Self::keyboard(rect, self.telex));
        }
        self.paginate();
        self.page = self.page.min(self.pages.len() - 1);
        rq.add(RenderData::new(self.id, rect, UpdateMode::Full));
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
