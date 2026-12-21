//! Flashcards' screens: Review (one card at a time, four answers with their next interval),
//! Decks and Stats, under Titos' status bar and a header with the three tabs.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use ui::color::{Color, BLACK, WHITE, GRAY05, GRAY06, GRAY08, GRAY10, GRAY12, GRAY13, GRAY14};
use ui::context::Context;
use ui::font::{Family, Fonts, Style, Variant};
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Dir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent};
use ui::widgets::{self, bold, draw_icon, draw_text, draw_text_centered, draw_text_right, hline,
                          metrics, px, rounded, sans, style, text_width, Header, HeaderHit, HeaderItem,
                          HEADER_HEIGHT, HEADER_TITLE_STYLE};
use ui::view::{Bus, Event, Hub, Id, RenderData, RenderQueue, View, ID_FEEDER};
use ui::{pt, rect};
use crate::store::{format_interval, CardRef, CardState, Rating, Store, RATINGS};

/// A full (flashing) refresh after this many answers, against e-ink ghosting.
const FULL_REFRESH_EVERY: usize = 8;

// Geometry, in pixels at 300 DPI.
const MARGIN: f32 = 48.0;
const DECK_ROW_H: f32 = 96.0;
const CONTROL_H: f32 = 104.0;
const RATING_H: f32 = 172.0;
const FOOTER_H: f32 = 120.0;
const GAP: f32 = 40.0;
const LIST_ROW: f32 = 156.0;

const TITLE: &str = "Flashcards";
/// The header's tabs, in order.
const TABS: [(Tab, &str, &str); 3] = [(Tab::Review, "play", "Review"), (Tab::Decks, "layers", "Decks"),
                                      (Tab::Stats, "chart", "Stats")];
const UI: Style = sans(84);
const UI_BOLD: Style = bold(84);
const SMALL: Style = sans(70);
const HEADING: Style = bold(100);

fn serif(size: u32) -> Style {
    style(Family::Serif, Variant::REGULAR, size)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Tab {
    Review,
    Decks,
    Stats,
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Tab(Tab),
    Menu,
    ImportList,
    Import(PathBuf),
    Reload,
    Exit,
    Reveal,
    Rate(Rating),
    Undo,
    CardMenu,
    Star,
    Bury,
    Skip,
    Focus,
    SelectDeck(Option<usize>),
    Page(bool),
}

type Popup = widgets::Menu<Action>;

struct UndoStep {
    card: CardRef,
    previous: Option<CardState>,
    /// When the card was answered.
    time: i64,
    queue: VecDeque<CardRef>,
    done: usize,
}

/// Regions of the Review screen.
struct Layout {
    status: Rectangle,
    header: Option<Rectangle>,
    deck_row: Rectangle,
    card: Rectangle,
    controls: Rectangle,
    ratings: Rectangle,
    footer: Option<Rectangle>,
    body: Rectangle,
}

pub struct FlashApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    store: Store,
    import_dir: PathBuf,
    tab: Tab,
    deck: Option<usize>,
    queue: VecDeque<CardRef>,
    done: usize,
    revealed: bool,
    focus: bool,
    undo: Option<UndoStep>,
    popup: Option<Popup>,
    deck_page: usize,
    answered: usize,
    day: i64,
    /// The last save failed (said once until one succeeds again).
    save_failed: bool,
    /// Exit was asked while the reviews couldn't be saved: asked again, it quits anyway.
    exit_unsaved: bool,
}

pub fn now() -> i64 {
    ui::chrono::Local::now().timestamp()
}

impl FlashApp {
    /// Copies a deck into the decks directory (a new name if it's taken) and selects it.
    pub fn import(&mut self, path: &Path, hub: &Hub) {
        self.save_or_notify(hub);
        match self.store.import(path) {
            Ok((name, count)) => {
                hub.send(Event::Notify(format!("Imported {} cards into {}.", count, name))).ok();
                self.deck = self.store.decks.iter().position(|d| d.name == name);
                self.rebuild_queue();
            },
            Err(e) => { hub.send(Event::Notify(format!("{:#}", e))).ok(); },
        }
    }

    /// `--import <path>` (File Manager, through the hand-off): the deck imported, its cards
    /// to review.
    pub fn import_at_start(&mut self, path: &Path, hub: &Hub) {
        // Already one of the decks: just that one, no copy. That very file (Words.tsv, not
        // Words.txt beside it).
        let wanted = path.canonicalize().ok();
        match self.store.decks.iter().position(|d| wanted.is_some() && d.path.canonicalize().ok() == wanted) {
            Some(deck) => {
                self.deck = Some(deck);
                self.rebuild_queue();
            },
            None => self.import(path, hub),
        }
        self.tab = Tab::Review;
    }

    pub fn new(store: Store, import_dir: &Path, context: &mut Context) -> FlashApp {
        let rect = context.fb.rect();
        let mut app = FlashApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            store,
            import_dir: import_dir.to_path_buf(),
            tab: Tab::Review,
            deck: None,
            queue: VecDeque::new(),
            done: 0,
            revealed: false,
            focus: false,
            undo: None,
            popup: None,
            deck_page: 0,
            answered: 0,
            day: crate::store::day_of(now()),
            save_failed: false,
            exit_unsaved: false,
        };
        app.rebuild_queue();
        app
    }

    pub fn save(&mut self) -> Result<(), String> {
        match self.store.save() {
            Ok(()) => {
                self.save_failed = false;
                Ok(())
            },
            Err(e) => {
                eprintln!("Can't save the schedule: {:#}.", e);
                self.save_failed = true;
                Err(format!("Can't save the reviews: {:#}.", e))
            },
        }
    }

    /// Says which decks share their progress for sharing a name (`Store::same_names`).
    pub fn warn_same_names(&self, hub: &Hub) {
        let same = self.store.same_names();
        if !same.is_empty() {
            hub.send(Event::Notify(format!("Two deck files are named {}: they share their progress. Rename one.",
                                           same.join(", ")))).ok();
        }
    }

    /// Saves, saying so when it fails (once, not at every clock tick while it keeps failing).
    fn save_or_notify(&mut self, hub: &Hub) -> bool {
        let was_failing = self.save_failed;
        match self.save() {
            Ok(()) => true,
            Err(msg) => {
                if !was_failing {
                    hub.send(Event::Notify(msg)).ok();
                }
                false
            },
        }
    }

    fn rebuild_queue(&mut self) {
        self.queue = self.store.queue(self.deck, now());
        self.done = 0;
        self.revealed = false;
        self.undo = None;
    }

    fn current(&self) -> Option<CardRef> {
        self.queue.front().copied()
    }

    // ------------------------------------------------------------------ Layout

    fn layout(&self) -> Layout {
        let r = self.rect;
        let m = px(MARGIN);
        let status = rect![r.min.x, r.min.y, r.max.x, r.min.y + px(widgets::STATUS_BAR_HEIGHT)];
        let header = (!self.focus).then(|| rect![r.min.x, status.max.y, r.max.x, status.max.y + px(HEADER_HEIGHT)]);
        let top = header.map_or(status.max.y, |h| h.max.y);
        let footer = (!self.focus).then(|| rect![r.min.x, r.max.y - px(FOOTER_H), r.max.x, r.max.y]);
        let bottom = footer.map_or(r.max.y - m, |f| f.min.y - px(GAP));
        let ratings = rect![r.min.x + m, bottom - px(RATING_H), r.max.x - m, bottom];
        let controls = rect![r.min.x + m, ratings.min.y - px(GAP) - px(CONTROL_H), r.max.x - m, ratings.min.y - px(GAP)];
        let deck_row = rect![r.min.x + m, top + px(18.0), r.max.x - m, top + px(18.0) + px(DECK_ROW_H)];
        let card = rect![r.min.x + m, deck_row.max.y + px(16.0), r.max.x - m, controls.min.y - px(GAP)];
        let body = rect![r.min.x, top, r.max.x, r.max.y];
        Layout { status, header, deck_row, card, controls, ratings, footer, body }
    }

    /// Header: home, the title (when there's room), the three tabs and the menu.
    fn header(&self, fonts: &mut Fonts, r: &Rectangle) -> Header<'static> {
        let header = Header::new(TITLE).lead("home-o")
            .items(TABS.iter().map(|&(tab, icon, label)| HeaderItem::Tab { icon, label, active: tab == self.tab }))
            .item(HeaderItem::Icon("more"));
        if text_width(fonts, &HEADER_TITLE_STYLE, TITLE) > header.layout(fonts, r).title.width() as i32 {
            Header { title: "", ..header }
        } else {
            header
        }
    }

    /// The menu button's rectangle, to anchor menus below it.
    fn more_rect(&self, fonts: &mut Fonts, r: &Rectangle) -> Rectangle {
        self.header(fonts, r).hit_rect(fonts, r, HeaderHit::Item(TABS.len()))
    }

    fn controls_items(&self, l: &Layout) -> [(Rectangle, Action); 3] {
        let c = l.controls;
        let s = c.height() as i32;
        let undo = rect![c.min.x, c.min.y, c.min.x + s, c.max.y];
        let more = rect![c.max.x - s, c.min.y, c.max.x, c.max.y];
        let w = px(480.0);
        let mid = rect![c.center().x - w / 2, c.min.y, c.center().x + w / 2, c.max.y];
        [(undo, Action::Undo), (mid, Action::Reveal), (more, Action::CardMenu)]
    }

    fn rating_rects(&self, l: &Layout) -> Vec<(Rectangle, Rating)> {
        let r = l.ratings;
        let gap = px(22.0);
        let w = (r.width() as i32 - 3 * gap) / 4;
        RATINGS.iter().enumerate().map(|(i, &rating)| {
            let x = r.min.x + i as i32 * (w + gap);
            (rect![x, r.min.y, x + w, r.max.y], rating)
        }).collect()
    }

    fn star_rect(&self, l: &Layout) -> Rectangle {
        let c = l.card;
        rect![c.min.x + px(20.0), c.min.y + px(20.0), c.min.x + px(124.0), c.min.y + px(124.0)]
    }

    fn focus_rect(&self, l: &Layout) -> Rectangle {
        let d = l.deck_row;
        rect![d.max.x - px(84.0), d.min.y, d.max.x, d.max.y]
    }

    /// Rows of the Decks screen: "All decks", then each deck (one page).
    fn deck_rows(&self, l: &Layout) -> (Vec<(Rectangle, Option<usize>)>, usize) {
        let m = px(MARGIN);
        let top = l.body.min.y + px(150.0);
        let bottom = l.footer.map_or(l.body.max.y, |f| f.min.y) - px(150.0);
        let row = px(LIST_ROW);
        let per_page = ((bottom - top) / (row + px(18.0))).max(1) as usize;
        let entries: Vec<Option<usize>> = std::iter::once(None).chain((0..self.store.decks.len()).map(Some)).collect();
        let pages = entries.len().div_ceil(per_page).max(1);
        let page = self.deck_page.min(pages - 1);
        let rows = entries.into_iter().skip(page * per_page).take(per_page).enumerate().map(|(i, d)| {
            let y = top + i as i32 * (row + px(18.0));
            (rect![self.rect.min.x + m, y, self.rect.max.x - m, y + row], d)
        }).collect();
        (rows, pages)
    }

    fn import_button(&self, l: &Layout) -> Rectangle {
        let m = px(MARGIN);
        let bottom = l.footer.map_or(l.body.max.y, |f| f.min.y) - px(30.0);
        rect![self.rect.min.x + m, bottom - px(CONTROL_H), self.rect.min.x + m + px(620.0), bottom]
    }

    fn action_at(&self, p: Point, fonts: &mut Fonts) -> Option<Action> {
        if let Some(popup) = &self.popup {
            return Some(match popup.hit(p) {
                widgets::MenuHit::Item(a) => a.clone(),
                _ => Action::Menu,
            });
        }

        let l = self.layout();
        if let Some(header) = l.header.filter(|h| h.includes(p)) {
            return match self.header(fonts, &header).hit(fonts, &header, p) {
                Some(HeaderHit::Lead) => Some(Action::Exit),
                Some(HeaderHit::Item(i)) => Some(TABS.get(i).map_or(Action::Menu, |&(tab, ..)| Action::Tab(tab))),
                None => None,
            };
        }
        match self.tab {
            Tab::Review => {
                if self.focus_rect(&l).includes(p) {
                    return Some(Action::Focus);
                }
                if self.current().is_some() && self.star_rect(&l).includes(p) {
                    return Some(Action::Star);
                }
                if self.current().is_some() && l.card.includes(p) {
                    return Some(Action::Reveal);
                }
                if let Some((_, a)) = self.controls_items(&l).into_iter().find(|(r, _)| r.includes(p)) {
                    return Some(a);
                }
                // Rated only once the answer was seen: a tap meant for the card or a stray one
                // mustn't schedule a card blind.
                if self.current().is_some() && self.revealed {
                    if let Some((_, rating)) = self.rating_rects(&l).into_iter().find(|(r, _)| r.includes(p)) {
                        return Some(Action::Rate(rating));
                    }
                }
                None
            },
            Tab::Decks => {
                if self.import_button(&l).includes(p) {
                    return Some(Action::ImportList);
                }
                let (rows, _) = self.deck_rows(&l);
                rows.into_iter().find(|(r, _)| r.includes(p)).map(|(_, d)| Action::SelectDeck(d))
            },
            Tab::Stats => None,
        }
    }

    // ------------------------------------------------------------------ Actions

    fn refresh(&self, rq: &mut RenderQueue, mode: UpdateMode) {
        rq.add(RenderData::new(self.id, self.rect, mode));
    }

    fn show_popup(&mut self, items: Vec<(String, Action)>, anchor: Rectangle, above: bool, fonts: &mut Fonts) {
        let items = items.into_iter().map(|(t, a)| widgets::MenuItem::new(t, a)).collect();
        let menu = widgets::Menu::new(items, anchor, self.rect, fonts);
        self.popup = Some(if above { menu.above(anchor) } else { menu });
    }

    fn do_action(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        let had_popup = self.popup.take().is_some();
        let n = now();
        match action {
            Action::Tab(tab) => {
                if tab == Tab::Review && self.tab == Tab::Review && self.queue.is_empty() {
                    self.rebuild_queue();
                }
                self.tab = tab;
                self.refresh(rq, UpdateMode::Full);
                return;
            },
            Action::Menu => {
                if !had_popup {
                    let l = self.layout();
                    if let Some(header) = l.header {
                        let more = self.more_rect(&mut context.fonts, &header);
                        let items = vec![
                            ("Import from Documents".to_string(), Action::ImportList),
                            ("Reload decks".to_string(), Action::Reload),
                            ("Exit".to_string(), Action::Exit),
                        ];
                        self.show_popup(items, more, false, &mut context.fonts);
                    }
                }
            },
            Action::ImportList => {
                let mut files: Vec<PathBuf> = fs::read_dir(&self.import_dir).into_iter().flatten().flatten()
                    .map(|e| e.path())
                    .filter(|p| crate::store::is_deck_file(p))
                    .collect();
                files.sort();
                if files.is_empty() {
                    hub.send(Event::Notify(format!("No .tsv or .txt in {}.", self.import_dir.display()))).ok();
                } else {
                    let items = files.into_iter().take(10).map(|p| {
                        let name = p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                        (name, Action::Import(p))
                    }).collect();
                    let l = self.layout();
                    let anchor = match self.tab {
                        Tab::Decks => self.import_button(&l),
                        _ => l.header.map(|h| self.more_rect(&mut context.fonts, &h)).unwrap_or(l.deck_row),
                    };
                    let above = self.tab == Tab::Decks;
                    self.show_popup(items, anchor, above, &mut context.fonts);
                    if above {
                        // Left-aligned with the button it opens from.
                        if let Some(p) = self.popup.as_mut() {
                            let w = p.rect.width() as i32;
                            p.rect = rect![anchor.min.x, p.rect.min.y, anchor.min.x + w, p.rect.max.y];
                        }
                    }
                }
            },
            Action::Import(path) => self.import(&path, hub),
            Action::Reload => {
                // Reloading drops what isn't saved.
                if !self.save_or_notify(hub) {
                    return;
                }
                let name = self.deck.and_then(|d| self.store.decks.get(d)).map(|d| d.name.clone());
                self.store.reload();
                self.deck = name.and_then(|n| self.store.decks.iter().position(|d| d.name == n));
                self.rebuild_queue();
                hub.send(Event::Notify(format!("{} decks.", self.store.decks.len()))).ok();
                self.warn_same_names(hub);
            },
            Action::Exit => {
                if let Err(msg) = self.save() {
                    if !self.exit_unsaved {
                        self.exit_unsaved = true;
                        hub.send(Event::Notify(format!("{} Exit again to leave without them.", msg))).ok();
                        return;
                    }
                }
                hub.send(Event::Quit).ok();
                return;
            },
            Action::Reveal => {
                if self.current().is_some() {
                    self.revealed = !self.revealed;
                    let l = self.layout();
                    let mut r = l.card;
                    r.absorb(&l.controls);
                    // The rating buttons turn on and off with the answer.
                    r.absorb(&l.ratings);
                    rq.add(RenderData::new(self.id, r, UpdateMode::Gui));
                }
                return;
            },
            Action::Rate(rating) => {
                let Some(card) = self.current().filter(|_| self.revealed) else { return };
                let previous = self.store.state(card).cloned();
                let step = UndoStep { card, previous, time: n, queue: self.queue.clone(), done: self.done };
                match self.store.answer(card, rating, n) {
                    Ok(interval) => {
                        self.undo = Some(step);
                        self.queue.pop_front();
                        self.done += 1;
                        // Under a day: back later in this session (a few cards on).
                        if interval < 1.0 {
                            let at = self.queue.len().min(3);
                            self.queue.insert(at, card);
                        }
                        self.revealed = false;
                        self.answered += 1;
                        if self.answered.is_multiple_of(20) {
                            self.save_or_notify(hub);
                        }
                    },
                    Err(e) => { hub.send(Event::Notify(format!("{:#}", e))).ok(); },
                }
                let mode = if self.answered.is_multiple_of(FULL_REFRESH_EVERY) { UpdateMode::Full } else { UpdateMode::Gui };
                self.refresh(rq, mode);
                return;
            },
            Action::Undo => {
                if let Some(step) = self.undo.take() {
                    self.store.undo(step.card, step.previous, step.time);
                    self.queue = step.queue;
                    self.done = step.done;
                    self.revealed = false;
                }
            },
            Action::CardMenu => {
                if !had_popup && self.current().is_some() {
                    let starred = self.current().and_then(|c| self.store.state(c)).is_some_and(|s| s.starred);
                    let items = vec![
                        (if starred { "Unstar" } else { "Star" }.to_string(), Action::Star),
                        ("Skip for now".to_string(), Action::Skip),
                        ("Bury until tomorrow".to_string(), Action::Bury),
                    ];
                    let anchor = self.controls_items(&self.layout())[2].0;
                    self.show_popup(items, anchor, true, &mut context.fonts);
                }
            },
            Action::Star => {
                if let Some(card) = self.current() {
                    self.store.toggle_star(card);
                    if !had_popup {
                        rq.add(RenderData::new(self.id, self.star_rect(&self.layout()), UpdateMode::Gui));
                        return;
                    }
                }
            },
            Action::Skip => {
                if let Some(card) = self.queue.pop_front() {
                    self.queue.push_back(card);
                    self.revealed = false;
                }
            },
            Action::Bury => {
                if let Some(card) = self.queue.pop_front() {
                    self.store.bury(card, n);
                    self.queue.retain(|c| *c != card);
                    self.revealed = false;
                    self.undo = None;
                }
            },
            Action::Focus => {
                self.focus = !self.focus;
                self.refresh(rq, UpdateMode::Full);
                return;
            },
            Action::SelectDeck(deck) => {
                self.deck = deck;
                self.tab = Tab::Review;
                self.rebuild_queue();
                self.refresh(rq, UpdateMode::Full);
                return;
            },
            Action::Page(forward) => {
                let (_, pages) = self.deck_rows(&self.layout());
                self.deck_page = if forward {
                    (self.deck_page + 1).min(pages - 1)
                } else {
                    self.deck_page.saturating_sub(1)
                };
            },
        }
        self.refresh(rq, UpdateMode::Gui);
    }

    /// The page turn buttons: on Review, forward shows the answer, then answers Good;
    /// backward answers Again once the answer is shown, and takes back the last answer
    /// before.
    fn page_button(&mut self, forward: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        match self.tab {
            Tab::Review if self.current().is_some() || !forward => {
                let action = match (forward, self.revealed) {
                    (true, false) => Action::Reveal,
                    (true, true) => Action::Rate(Rating::Good),
                    (false, true) => Action::Rate(Rating::Again),
                    (false, false) => Action::Undo,
                };
                self.do_action(action, hub, rq, context);
            },
            Tab::Decks => self.do_action(Action::Page(forward), hub, rq, context),
            _ => (),
        }
    }

    // ------------------------------------------------------------------ Drawing

    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        widgets::draw_status_bar(fb, fonts, &r, &widgets::Status::now());
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        self.header(fonts, &r).draw(fb, fonts, &r);
    }

    fn render_deck_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        let cy = r.center().y;
        draw_icon(fb, "layers", px(50.0), pt!(r.min.x + px(40.0), cy), BLACK);
        let name = match self.current() {
            Some(c) if self.deck.is_none() => format!("All decks · {}", self.store.decks[c.deck].name),
            _ => self.deck.and_then(|d| self.store.decks.get(d)).map_or("All decks".to_string(), |d| d.name.clone()),
        };
        let focus = self.focus_rect(&self.layout());
        draw_icon(fb, if self.focus { "minimize" } else { "maximize" }, px(46.0), focus.center(), BLACK);
        let total = self.done + self.queue.len();
        let counter = if total == 0 { "0 / 0".to_string() } else { format!("{} / {}", (self.done + 1).min(total), total) };
        let base = widgets::centered_baseline(fonts, &UI, &r);
        let w = draw_text_right(fb, fonts, &UI, &counter, focus.min.x - px(16.0), base, BLACK);
        let x = r.min.x + px(86.0);
        draw_text(fb, fonts, &UI, &name, x, base, Some(focus.min.x - px(56.0) - w - x), BLACK);
    }

    fn render_card(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        rounded(fb, &r, px(44.0), WHITE, Some((px(3.0), BLACK)));
        let pad = px(90.0);
        let inner = rect![r.min.x + pad, r.min.y + px(120.0), r.max.x - pad, r.max.y - px(90.0)];
        let Some(card) = self.current() else {
            let (title, lines) = self.empty_message();
            let mut y = r.center().y - px(60.0);
            draw_text_centered(fb, fonts, &bold(120), title, r.center().x, y, BLACK);
            y += px(40.0);
            for line in lines {
                y += metrics(fonts, &UI).line_height;
                draw_line_with_more(fb, fonts, &line, r.center().x, y, GRAY06);
            }
            return;
        };
        let starred = self.store.state(card).is_some_and(|s| s.starred);
        draw_icon(fb, if starred { "star-filled" } else { "star" }, px(58.0), self.star_rect(&self.layout()).center(), BLACK);
        let c = self.store.card(card);
        if !self.revealed {
            draw_fitted(fb, fonts, &c.front, &[150, 130, 112, 96, 84, 72], inner, BLACK);
        } else {
            let h = inner.height() as i32;
            let front = rect![inner.min.x, r.min.y + px(110.0), inner.max.x, inner.min.y + h * 3 / 10];
            let used = draw_fitted(fb, fonts, &c.front, &[96, 84, 72, 64], front, GRAY05);
            let line_y = used.max.y + px(36.0);
            hline(fb, r.min.x + px(60.0), r.max.x - px(60.0), line_y, px(2.0), GRAY12);
            let back = rect![inner.min.x, line_y + px(36.0), inner.max.x, inner.max.y];
            draw_fitted(fb, fonts, &c.back, &[140, 120, 104, 92, 80, 70, 62], back, BLACK);
        }
    }

    fn empty_message(&self) -> (&'static str, Vec<String>) {
        if self.store.decks.is_empty() {
            return ("No decks yet", vec![
                "Copy a .tsv file (front <tab> back)".to_string(),
                "to Documents, then {more} › Import from Documents.".to_string(),
            ]);
        }
        let stats = self.store.stats(now());
        let tomorrow = stats.forecast[1];
        let mut lines = vec![if self.done > 0 {
            format!("{} cards reviewed in this session.", self.done)
        } else {
            "Nothing due right now.".to_string()
        }];
        lines.push(match tomorrow {
            0 => "Nothing due tomorrow.".to_string(),
            1 => "1 card due tomorrow.".to_string(),
            n => format!("{} cards due tomorrow.", n),
        });
        ("All caught up", lines)
    }

    fn render_controls(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, l: &Layout) {
        fb.draw_rectangle(&l.controls, WHITE);
        let has_card = self.current().is_some();
        for (rect, action) in self.controls_items(l) {
            let enabled = match action {
                Action::Undo => self.undo.is_some(),
                _ => has_card,
            };
            let color = if enabled { BLACK } else { GRAY10 };
            rounded(fb, &rect, px(24.0), WHITE, Some((px(3.0), color)));
            match action {
                Action::Undo => draw_icon(fb, "undo", px(52.0), rect.center(), color),
                Action::CardMenu => draw_icon(fb, "dots", px(56.0), rect.center(), color),
                _ => {
                    let label = if self.revealed { "Hide answer" } else { "Show answer" };
                    let w = px(56.0) + px(20.0) + text_width(fonts, &UI_BOLD, label);
                    let x = rect.center().x - w / 2;
                    draw_icon(fb, "eye", px(56.0), pt!(x + px(28.0), rect.center().y), color);
                    let base = widgets::centered_baseline(fonts, &UI_BOLD, &rect);
                    draw_text(fb, fonts, &UI_BOLD, label, x + px(76.0), base, None, color);
                },
            }
        }
    }

    fn render_ratings(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, l: &Layout) {
        fb.draw_rectangle(&l.ratings, WHITE);
        let next = self.current().and_then(|c| self.store.preview(c, now()).ok());
        for (rect, rating) in self.rating_rects(l) {
            let enabled = next.is_some() && self.revealed;
            let color = if enabled { BLACK } else { GRAY10 };
            rounded(fb, &rect, px(24.0), WHITE, Some((px(3.0), color)));
            let (label, icon, days) = match rating {
                Rating::Again => ("Again", "x", next.as_ref().map(|n| n.again.interval)),
                Rating::Hard => ("Hard", "tilde", next.as_ref().map(|n| n.hard.interval)),
                Rating::Good => ("Good", "check", next.as_ref().map(|n| n.good.interval)),
                Rating::Easy => ("Easy", "chevrons", next.as_ref().map(|n| n.easy.interval)),
            };
            let cx = rect.center().x;
            draw_icon(fb, icon, px(48.0), pt!(cx, rect.min.y + px(42.0)), color);
            draw_text_centered(fb, fonts, &UI_BOLD, label, cx, rect.min.y + px(110.0), color);
            if let Some(days) = days {
                let text = format!("~ {}", format_interval(days)).replace("~ <", "<");
                draw_text_centered(fb, fonts, &SMALL, &text, cx, rect.min.y + px(152.0), GRAY05);
            }
        }
    }

    fn render_footer(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        let m = px(MARGIN);
        hline(fb, r.min.x + m / 2, r.max.x - m / 2, r.min.y, px(2.0), BLACK);
        let cy = r.center().y;
        let base = widgets::centered_baseline(fonts, &UI, &r);
        let n = now();
        let today = self.store.reviews_today(n);
        let goal = today + self.queue.len();
        draw_icon(fb, "target", px(52.0), pt!(r.min.x + m + px(26.0), cy), BLACK);
        let x = r.min.x + m + px(76.0);
        let w = draw_text(fb, fonts, &UI, &format!("Today: {} / {}", today, goal), x, base, None, BLACK);
        let streak = self.store.streak(n);
        let streak_text = if streak == 1 { "Streak: 1 day".to_string() } else { format!("Streak: {} days", streak) };
        let sw = draw_text_right(fb, fonts, &UI, &streak_text, r.max.x - m, base, BLACK);
        let cal_x = r.max.x - m - sw - px(46.0);
        draw_icon(fb, "calendar", px(50.0), pt!(cal_x, cy), BLACK);
        let (x0, x1) = (x + w + px(40.0), cal_x - px(60.0));
        if x1 - x0 > px(80.0) {
            let h = px(22.0);
            let bar = rect![x0, cy - h / 2, x1, cy + h - h / 2];
            rounded(fb, &bar, h / 2, GRAY13, None);
            if goal > 0 && today > 0 {
                let fill = x0 + ((x1 - x0) as f32 * today as f32 / goal as f32).round() as i32;
                rounded(fb, &rect![x0, bar.min.y, fill.max(x0 + h), bar.max.y], h / 2, BLACK, None);
            }
        }
    }

    fn render_review(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle, l: &Layout) {
        // The gaps between the parts (and what focus mode moved away).
        let body = rect![l.body.min.x, l.body.min.y, l.body.max.x, l.footer.map_or(l.body.max.y, |f| f.min.y)];
        if let Some(clear) = rect.intersection(&body) {
            fb.draw_rectangle(&clear, WHITE);
        }
        if l.deck_row.overlaps(rect) {
            self.render_deck_row(fb, fonts, l.deck_row);
        }
        if l.card.overlaps(rect) {
            self.render_card(fb, fonts, l.card);
        }
        if l.controls.overlaps(rect) {
            self.render_controls(fb, fonts, l);
        }
        if l.ratings.overlaps(rect) {
            self.render_ratings(fb, fonts, l);
        }
    }

    fn render_decks(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, l: &Layout) {
        let m = px(MARGIN);
        let n = now();
        let x = self.rect.min.x + m;
        let y = l.body.min.y + px(90.0);
        draw_text(fb, fonts, &HEADING, "Decks", x, y, None, BLACK);
        let total: usize = self.store.decks.iter().map(|d| d.cards.len()).sum();
        let due = self.store.queue(None, n).len();
        draw_text_right(fb, fonts, &UI, &format!("{} cards · {} to review today", total, due),
                        self.rect.max.x - m, y, GRAY06);
        let (rows, pages) = self.deck_rows(l);
        for (rect, deck) in rows {
            let selected = deck == self.deck;
            rounded(fb, &rect, px(24.0), if selected { GRAY14 } else { WHITE },
                    Some((px(if selected { 5.0 } else { 3.0 }), BLACK)));
            let (name, counts) = match deck {
                None => {
                    let mut c = crate::store::DeckCounts::default();
                    for d in 0..self.store.decks.len() {
                        let dc = self.store.deck_counts(d, n);
                        c.total += dc.total;
                        c.new += dc.new;
                        c.due += dc.due;
                    }
                    ("All decks".to_string(), c)
                },
                Some(d) => (self.store.decks[d].name.clone(), self.store.deck_counts(d, n)),
            };
            let tx = rect.min.x + px(36.0);
            let right = rect.max.x - px(120.0);
            draw_text(fb, fonts, &UI_BOLD, &name, tx, rect.min.y + px(66.0), Some(right - tx), BLACK);
            let sub = format!("{} new · {} due · {} cards", counts.new, counts.due, counts.total);
            draw_text(fb, fonts, &SMALL, &sub, tx, rect.min.y + px(124.0), Some(right - tx), GRAY06);
            draw_icon(fb, "play", px(52.0), pt!(rect.max.x - px(64.0), rect.center().y), BLACK);
        }
        let button = self.import_button(l);
        rounded(fb, &button, px(24.0), WHITE, Some((px(3.0), BLACK)));
        draw_icon(fb, "download", px(52.0), pt!(button.min.x + px(60.0), button.center().y), BLACK);
        let base = widgets::centered_baseline(fonts, &UI_BOLD, &button);
        draw_text(fb, fonts, &UI_BOLD, "Import from Documents", button.min.x + px(110.0), base, None, BLACK);
        if pages > 1 {
            let page = self.deck_page.min(pages - 1) + 1;
            let base = widgets::centered_baseline(fonts, &UI, &button);
            draw_text_right(fb, fonts, &UI, &format!("Page {} / {}", page, pages), self.rect.max.x - m, base, GRAY06);
        }
    }

    fn render_stats(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, l: &Layout) {
        let m = px(MARGIN);
        let s = self.store.stats(now());
        let x0 = self.rect.min.x + m;
        let y = l.body.min.y + px(90.0);
        draw_text(fb, fonts, &HEADING, "Stats", x0, y, None, BLACK);
        let retention = s.retention.map_or("–".to_string(), |r| format!("{:.0}%", r));
        let tiles = [
            ("Reviewed today", s.reviews_today.to_string()),
            ("Streak", if s.streak == 1 { "1 day".to_string() } else { format!("{} days", s.streak) }),
            ("Recalled (30 days)", retention),
            ("Cards", s.total.to_string()),
            ("New · Young · Mature", format!("{} · {} · {}", s.new, s.young, s.mature)),
            ("Starred", s.starred.to_string()),
        ];
        let gap = px(28.0);
        let w = (self.rect.width() as i32 - 2 * m - gap) / 2;
        let top = y + px(50.0);
        let bottom = l.footer.map_or(l.body.max.y - m, |f| f.min.y - px(30.0));
        let label_h = px(60.0);
        // The tiles are 200 px tall (Oasis), shorter on a shorter screen (Voyage) so that the
        // chart below keeps CHART_MIN px for its bars.
        const CHART_MIN: f32 = 220.0;
        let room = bottom - label_h - px(CHART_MIN) - px(110.0) - px(40.0) - top;
        let h = (room / 3 - gap).clamp(px(150.0), px(200.0));
        for (i, (label, value)) in tiles.iter().enumerate() {
            let x = x0 + (i as i32 % 2) * (w + gap);
            let ty = top + (i as i32 / 2) * (h + gap);
            let r = rect![x, ty, x + w, ty + h];
            rounded(fb, &r, px(24.0), WHITE, Some((px(3.0), BLACK)));
            draw_text(fb, fonts, &SMALL, label, x + px(36.0), ty + h * px(66.0) / px(200.0), Some(w - px(72.0)), GRAY06);
            draw_text(fb, fonts, &bold(130), value, x + px(36.0), ty + h * px(158.0) / px(200.0), Some(w - px(72.0)), BLACK);
        }
        // Next 7 days: cards due per day.
        let chart_top = top + 3 * (h + gap) + px(40.0);
        draw_text(fb, fonts, &UI_BOLD, "Due in the next 7 days", x0, chart_top + px(40.0), None, BLACK);
        let area = rect![x0, chart_top + px(110.0), self.rect.max.x - m, bottom - label_h];
        let max = s.forecast.iter().copied().max().unwrap_or(0).max(1);
        let bw = area.width() as i32 / 7;
        let today = ui::chrono::Local::now();
        for (i, &count) in s.forecast.iter().enumerate() {
            let cx = area.min.x + bw * i as i32 + bw / 2;
            let bh = ((area.height() as i32 - px(60.0)) as f32 * count as f32 / max as f32).round() as i32;
            let bar = rect![cx - bw / 3, area.max.y - bh.max(px(4.0)), cx + bw / 3, area.max.y];
            rounded(fb, &bar, px(10.0), if count > 0 { BLACK } else { GRAY12 }, None);
            draw_text_centered(fb, fonts, &SMALL, &count.to_string(), cx, bar.min.y - px(16.0), BLACK);
            let day = today + ui::chrono::Duration::days(i as i64);
            let label = if i == 0 { "Today".to_string() } else { day.format("%a").to_string() };
            draw_text_centered(fb, fonts, &SMALL, &label, cx, area.max.y + px(52.0), GRAY06);
        }
    }

}

/// A line of UI text centered on `cx`, where `{more}` is drawn as the header's menu icon (the
/// fonts on the Kindle have no `⋮`: NotoSans lacks U+22EE, and so do the fallback fonts the app
/// ships, while the emulator loads every fallback font).
fn draw_line_with_more(fb: &mut dyn Framebuffer, fonts: &mut Fonts, line: &str, cx: i32, base: i32, color: Color) {
    let Some((before, after)) = line.split_once("{more}") else {
        draw_text_centered(fb, fonts, &UI, line, cx, base, color);
        return;
    };
    // The icon's dots are narrow: it takes the room of a narrow glyph, not its square.
    let (icon, room) = (px(46.0), px(20.0));
    let space = text_width(fonts, &UI, " ");
    let (wb, wa) = (text_width(fonts, &UI, before.trim_end()), text_width(fonts, &UI, after.trim_start()));
    let x = cx - (wb + space + room + space + wa) / 2;
    draw_text(fb, fonts, &UI, before.trim_end(), x, base, None, color);
    let ix = x + wb + space;
    let cy = base - metrics(fonts, &UI).cap_height / 2;
    draw_icon(fb, "more", icon, pt!(ix + room / 2, cy), color);
    draw_text(fb, fonts, &UI, after.trim_start(), ix + room + space, base, None, color);
}

/// Draws `text` (paragraphs split at line breaks) centered in `area`, at the largest of
/// `sizes` (tenths of a point, serif) at which it fits. Returns the rectangle covered.
fn draw_fitted(fb: &mut dyn Framebuffer, fonts: &mut Fonts, text: &str, sizes: &[u32], area: Rectangle, color: Color) -> Rectangle {
    let width = area.width() as i32;
    let height = area.height() as i32;
    let mut chosen = None;
    for &size in sizes {
        let st = serif(size);
        let lines = wrap(fonts, &st, text, width);
        let lh = metrics(fonts, &st).line_height;
        chosen = Some((st, lines.clone(), lh));
        if lines.len() as i32 * lh <= height {
            break;
        }
    }
    let Some((st, mut lines, lh)) = chosen else { return area };
    let max_lines = (height / lh).max(1) as usize;
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    let m = metrics(fonts, &st);
    let total = lines.len() as i32 * lh;
    let top = area.min.y + (height - total).max(0) / 2;
    for (i, line) in lines.iter().enumerate() {
        let w = text_width(fonts, &st, line).min(width);
        let base = top + m.ascender + i as i32 * lh;
        draw_text(fb, fonts, &st, line, area.center().x - w / 2, base, Some(width), color);
    }
    rect![area.min.x, top, area.max.x, top + total]
}

/// Greedy word wrapping, paragraph by paragraph.
fn wrap(fonts: &mut Fonts, st: &Style, text: &str, max_width: i32) -> Vec<String> {
    let font = widgets::font(fonts, st);
    let space = font.plan(" ", None, None).width;
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut width = 0;
        for word in para.split_whitespace() {
            let w = font.plan(word, None, None).width;
            if !line.is_empty() && width + space + w > max_width {
                lines.push(std::mem::take(&mut line));
                width = 0;
            }
            if !line.is_empty() {
                line.push(' ');
                width += space;
            }
            line.push_str(word);
            width += w;
        }
        lines.push(line);
    }
    lines
}

impl View for FlashApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(point)) => {
                if let Some(action) = self.action_at(point, &mut context.fonts) {
                    self.do_action(action, hub, rq, context);
                } else if self.popup.take().is_some() {
                    self.refresh(rq, UpdateMode::Gui);
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, .. }) if self.tab == Tab::Decks => {
                match dir {
                    Dir::West | Dir::North => self.do_action(Action::Page(true), hub, rq, context),
                    Dir::East | Dir::South => self.do_action(Action::Page(false), hub, rq, context),
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                match code {
                    ButtonCode::Forward => self.page_button(true, hub, rq, context),
                    ButtonCode::Backward => self.page_button(false, hub, rq, context),
                    _ => return false,
                }
                true
            },
            Event::Back => {
                if self.popup.take().is_some() {
                    self.refresh(rq, UpdateMode::Gui);
                } else if self.tab != Tab::Review {
                    self.do_action(Action::Tab(Tab::Review), hub, rq, context);
                } else if self.focus {
                    self.do_action(Action::Focus, hub, rq, context);
                } else {
                    // Back to Titos, as in every app.
                    self.do_action(Action::Exit, hub, rq, context);
                }
                true
            },
            Event::ClockTick => {
                self.save_or_notify(hub);
                let day = crate::store::day_of(now());
                if day != self.day {
                    // A new day: new cards and today's reviews.
                    self.day = day;
                    self.rebuild_queue();
                    self.refresh(rq, UpdateMode::Full);
                } else {
                    rq.add(RenderData::no_wait(self.id, self.layout().status, UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let l = self.layout();
        if l.status.overlaps(&rect) {
            self.render_status(fb, fonts, l.status);
        }
        if let Some(h) = l.header.filter(|h| h.overlaps(&rect)) {
            self.render_header(fb, fonts, h);
        }
        match self.tab {
            Tab::Review => self.render_review(fb, fonts, &rect, &l),
            Tab::Decks | Tab::Stats => {
                let body = rect![l.body.min.x, l.body.min.y, l.body.max.x, l.footer.map_or(l.body.max.y, |f| f.min.y)];
                if body.overlaps(&rect) {
                    fb.draw_rectangle(&body, WHITE);
                    if self.tab == Tab::Decks {
                        self.render_decks(fb, fonts, &l);
                    } else {
                        self.render_stats(fb, fonts, &l);
                    }
                }
            },
        }
        if let Some(f) = l.footer.filter(|f| f.overlaps(&rect)) {
            self.render_footer(fb, fonts, f);
        }
        if let Some(popup) = self.popup.as_ref().filter(|p| p.rect.overlaps(&rect)) {
            popup.render(fb, fonts);
        }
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

impl ui::app::App for FlashApp {
    fn name(&self) -> &str { "Flashcards" }
    fn on_quit(&mut self) { self.save().ok(); }

    /// With the logo, drawn straight to the framebuffer before `powerd` suspends.
    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let rect = fb.rect();
        fb.draw_rectangle(&rect, WHITE);
        let c = rect.center();
        draw_icon(fb, "logo", px(160.0), pt!(c.x, c.y - px(200.0)), BLACK);
        draw_text_centered(fb, fonts, &HEADING, self.name(), c.x, c.y, BLACK);
        draw_text_centered(fb, fonts, &UI, "Sleeping — press the power button to wake up", c.x, c.y + px(100.0), GRAY08);
    }
}

/// Where the decks live: `$FLASHCARDS_DIR`, or `default`.
pub fn decks_dir(default: &str) -> PathBuf {
    std::env::var_os("FLASHCARDS_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(default).to_path_buf())
}
