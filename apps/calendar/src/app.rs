//! The root view, with Titos' chrome (status bar, header with home on the left), and two
//! screens:
//!
//! - the month: a tear-off calendar's page for the day chosen (its solar day big, its lunar
//!   day, month and year, the Can Chi of the day, the solar term, the holiday), the quote of
//!   that day, the month's grid (each day with its lunar day under it, dots for its events)
//!   and the day's events. ‹ › (or a swipe, or the page buttons) go to the months around;
//!   a day tapped is chosen, tapped again a new event on it. Today in the header comes back.
//! - an event: title and notes typed, all day or a time, how long, how it repeats (also
//!   every lunar month or year), its reminder. Back saves it; the trash deletes it. A note's
//!   reminder (made in Notes) opens its note.
//!
//! The events are in the calendar's shared file ([`calendar::store`]); the reminders are
//! shown by whichever app runs ([`ui::reminders`]). The ⋮ menu imports and exports `.ics`
//! files (Google Calendar's export) in `/mnt/us/calendar`.

use std::fs;
use std::path::PathBuf;
use calendar::event::{Event, EventTime, Reminders, Repeat};
use calendar::lunar::{self, LunarDate};
use calendar::quotes::{self, Quote};
use calendar::store::{Store, LOCAL, NOTES};
use ui::chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use ui::color::{BLACK, WHITE, GRAY04, GRAY06, GRAY07, GRAY10, GRAY13};
use ui::context::Context;
use ui::font::{Family, Fonts, Variant};
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Dir, LinearDir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use ui::kbd::{Enter, Kbd, Mode, Out};
use ui::picker::{DateTimePicker, PickerHit, WEEKDAYS};
use ui::view::{Bus, Event as UiEvent, Hub, Id, KeyboardEvent, RenderData, RenderQueue, View, ID_FEEDER};
use ui::widgets::*;
use ui::{pt, rect};

const TITLE: &str = "Calendar";
const PREFS_PATH: &str = "calendar.prefs";

// Geometry, in pixels at 300 DPI (the status bar and the header are Titos').
const MARGIN: f32 = 40.0;
const CARD_H: f32 = 300.0;
const QUOTE_H: f32 = 150.0;
const NAV_H: f32 = 84.0;
const WEEKDAYS_H: f32 = 52.0;
const ROW_H: f32 = 108.0;
// A short body (the Voyage's 1448 px): a one-line quote, and grid rows down to this.
const QUOTE_SHORT_H: f32 = 108.0;
const MIN_ROW_H: f32 = 84.0;
const DAY_TITLE_H: f32 = 64.0;
const AGENDA_ROW: f32 = 92.0;
const EDIT_ROW: f32 = 128.0;
const FIELD_H: f32 = 112.0;

const DURATIONS: [i64; 10] = [0, 15, 30, 45, 60, 90, 120, 180, 240, 480];
const TIMED_REMINDERS: [i64; 8] = [0, 5, 10, 15, 30, 60, 120, 1440];
// All-day reminders count from the day's midnight: 240 is 20:00 the day before.
const DAY_REMINDERS: [i64; 4] = [0, 240, 1440, 10080];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Quit,
    Today,
    New,
    More,
    Import,
    Export,
    /// The day's events take the grid's place (more than fit), and back.
    Expand(bool),
    Back,
    Delete,
    ConfirmDelete,
    Duration(i64),
    Repeat(Repeat),
    Reminder(Option<i64>),
    OpenNote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Notes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    Date,
    Time,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Title,
    Notes,
    AllDay,
    Date,
    Time,
    Duration,
    Repeat,
    Reminder,
    Note,
}

struct EditState {
    event: Event,
    is_new: bool,
    title: TextField,
    notes: TextField,
    focus: Option<Field>,
}

enum Screen {
    Month,
    Edit(Box<EditState>),
}

struct Regions {
    status: Rectangle,
    header: Rectangle,
    body: Rectangle,
}

pub struct CalendarApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    store: Store,
    quotes: Vec<Quote>,
    today: NaiveDate,
    month: NaiveDate,
    selected: NaiveDate,
    expanded: bool,
    screen: Screen,
    picker: Option<DateTimePicker<Pick>>,
    menu: Option<Menu<Action>>,
    dialog: Option<Dialog<Action>>,
    kbd: Option<Kbd>,
    telex: bool,
    header_pressed: Option<HeaderHit>,
    hub: Hub,
}

/// Where `.ics` files are imported from and exported to.
fn exchange_dir() -> PathBuf {
    if std::path::Path::new("/mnt/us").is_dir() {
        PathBuf::from("/mnt/us/calendar")
    } else {
        PathBuf::from("ics")
    }
}

fn notes_dir() -> PathBuf {
    std::env::var_os("NOTES_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/local/notes/data"))
}

fn minutes_label(m: i64) -> String {
    match m {
        0 => "None".to_string(),
        m if m < 60 => format!("{} min", m),
        m if m % 60 == 0 && m < 1440 => format!("{} hour{}", m / 60, if m == 60 { "" } else { "s" }),
        m if m < 1440 => format!("{}h {:02}", m / 60, m % 60),
        m => format!("{} day{}", m / 1440, if m == 1440 { "" } else { "s" }),
    }
}

fn reminder_label(m: Option<i64>, all_day: bool) -> String {
    match (m, all_day) {
        (None, _) => "None".to_string(),
        (Some(0), false) => "At the start".to_string(),
        (Some(0), true) => "On the day".to_string(),
        (Some(240), true) => "The day before, 20:00".to_string(),
        (Some(10080), _) => "1 week before".to_string(),
        (Some(m), _) => format!("{} before", minutes_label(m)),
    }
}

/// "Saturday 12 December" (and the year when not this one).
fn day_title(day: NaiveDate, today: NaiveDate) -> String {
    let base = day.format("%A %-d %B").to_string();
    let rel = match (day - today).num_days() {
        0 => " · Today",
        1 => " · Tomorrow",
        -1 => " · Yesterday",
        _ => "",
    };
    if day.year() == today.year() { format!("{}{}", base, rel) } else { format!("{} {}{}", base, day.year(), rel) }
}

impl CalendarApp {
    pub fn new(store: Store, rect: Rectangle, hub: &Hub) -> CalendarApp {
        let today = Local::now().date_naive();
        let dir = store.path.parent().map(PathBuf::from).unwrap_or_default();
        let telex = fs::read_to_string(PREFS_PATH).is_ok_and(|s| s.contains("telex=on"));
        CalendarApp {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            quotes: quotes::load(&dir),
            store,
            today,
            month: calendar::month_start(today),
            selected: today,
            expanded: false,
            screen: Screen::Month,
            picker: None,
            menu: None,
            dialog: None,
            kbd: None,
            telex,
            header_pressed: None,
            hub: hub.clone(),
        }
    }

    /// Opens on another day (`--date 2026-12-24`).
    pub fn select(&mut self, day: NaiveDate) {
        self.selected = day;
        self.month = calendar::month_start(day);
    }

    /// False if it couldn't be saved (said so).
    fn save_store(&self) -> bool {
        match self.try_save_store() {
            Ok(()) => true,
            Err(e) => {
                self.hub.send(UiEvent::Notify(e)).ok();
                false
            },
        }
    }

    fn try_save_store(&self) -> Result<(), String> {
        self.store.save().map_err(|e| {
            eprintln!("Can't save the calendar: {:#}.", e);
            format!("Can't save: {}", e)
        })
    }

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = r.min.y + px(STATUS_BAR_HEIGHT);
        let head = status + px(HEADER_HEIGHT);
        Regions {
            status: rect![r.min.x, r.min.y, r.max.x, status],
            header: rect![r.min.x, status, r.max.x, head],
            body: rect![r.min.x, head, r.max.x, r.max.y],
        }
    }

    fn refresh(&self, rect: Rectangle, rq: &mut RenderQueue) {
        rq.add(RenderData::no_wait(self.id, rect, UpdateMode::Gui));
    }

    fn refresh_body(&self, rq: &mut RenderQueue) {
        let r = self.regions();
        self.refresh(rect![r.header.min.x, r.header.min.y, r.body.max.x, r.body.max.y], rq);
    }

    // ---------------------------------------------------------------- header

    fn header_items(&self) -> (&'static str, Action, Vec<(HeaderItem<'static>, Action)>) {
        match &self.screen {
            Screen::Month if self.expanded => ("arrow-left", Action::Expand(false),
                                               vec![(HeaderItem::Icon("plus"), Action::New)]),
            Screen::Month => ("home-o", Action::Quit, vec![
                (HeaderItem::Chip { label: "Today", active: self.selected == self.today && self.month == calendar::month_start(self.today) }, Action::Today),
                (HeaderItem::Icon("plus"), Action::New),
                (HeaderItem::Icon("more-v"), Action::More),
            ]),
            Screen::Edit(es) => {
                let items = if es.is_new { Vec::new() } else { vec![(HeaderItem::Icon("trash"), Action::Delete)] };
                ("arrow-left", Action::Back, items)
            },
        }
    }

    fn header_title(&self) -> &'static str {
        match &self.screen {
            Screen::Month => TITLE,
            Screen::Edit(es) if es.is_new => "New event",
            Screen::Edit(es) if es.event.calendar_id == NOTES => "Reminder",
            Screen::Edit(_) => "Event",
        }
    }

    /// The calendar's file can't be read: said for as long as it is, the month looks empty.
    fn header_subtitle(&self) -> &'static str {
        match &self.screen {
            Screen::Month if self.store.unreadable().is_some() => "Can't be read",
            _ => "",
        }
    }

    fn header(&self) -> Header<'static> {
        let (lead, _, items) = self.header_items();
        Header::new(self.header_title()).subtitle(self.header_subtitle()).lead(lead).items(items.into_iter().map(|i| i.0)).pressed(self.header_pressed)
    }

    fn header_action(&self, hit: HeaderHit) -> Action {
        let (_, lead, items) = self.header_items();
        match hit {
            HeaderHit::Lead => lead,
            HeaderHit::Item(i) => items.get(i).map_or(Action::Quit, |i| i.1),
        }
    }

    // ---------------------------------------------------------------- month layout

    fn weeks(&self) -> Vec<[NaiveDate; 7]> {
        calendar::month_grid(self.month)
    }

    /// The heights of the quote and of the grid's rows: as drawn where six weeks and a row
    /// of the day's events fit below the tear-off page (Oasis), else (a short screen: the
    /// Voyage) a one-line quote and shorter rows. Six weeks whatever the month, so that the
    /// rows keep their height from a month to the next.
    fn month_sizes(&self) -> (i32, i32) {
        let b = self.regions().body;
        let fixed = px(24.0) + px(CARD_H) + px(NAV_H) + px(WEEKDAYS_H) + px(8.0) + px(DAY_TITLE_H) + px(AGENDA_ROW);
        let room = b.height() as i32 - fixed;
        if px(QUOTE_H) + 6 * px(ROW_H) <= room {
            return (px(QUOTE_H), px(ROW_H));
        }
        let quote = px(QUOTE_SHORT_H);
        (quote, ((room - quote) / 6).clamp(px(MIN_ROW_H), px(ROW_H)))
    }

    /// The tear-off page, the quote, the month bar, the weekdays, the grid, the day's events.
    fn month_layout(&self) -> (Rectangle, Rectangle, Rectangle, Rectangle, Rectangle, Rectangle) {
        let b = self.regions().body;
        let m = px(MARGIN);
        let (quote_h, row_h) = self.month_sizes();
        let card = rect![b.min.x + m, b.min.y + px(24.0), b.max.x - m, b.min.y + px(24.0) + px(CARD_H)];
        let quote = rect![b.min.x + m, card.max.y, b.max.x - m, card.max.y + quote_h];
        if self.expanded {
            let agenda = rect![b.min.x, quote.max.y, b.max.x, b.max.y];
            let none = rect![0, 0, 0, 0];
            return (card, quote, none, none, none, agenda);
        }
        let nav = rect![b.min.x + m, quote.max.y, b.max.x - m, quote.max.y + px(NAV_H)];
        let weekdays = rect![b.min.x + m, nav.max.y, b.max.x - m, nav.max.y + px(WEEKDAYS_H)];
        let grid = rect![b.min.x + m, weekdays.max.y, b.max.x - m, weekdays.max.y + self.weeks().len() as i32 * row_h];
        let agenda = rect![b.min.x, grid.max.y + px(8.0), b.max.x, b.max.y];
        (card, quote, nav, weekdays, grid, agenda)
    }

    fn nav_buttons(&self) -> (Rectangle, Rectangle) {
        let (_, _, nav, ..) = self.month_layout();
        let s = nav.height() as i32;
        (rect![nav.min.x, nav.min.y, nav.min.x + s + px(40.0), nav.max.y],
         rect![nav.max.x - s - px(40.0), nav.min.y, nav.max.x, nav.max.y])
    }

    fn day_cells(&self) -> Vec<(NaiveDate, Rectangle)> {
        let (.., grid, _) = self.month_layout();
        let row_h = self.month_sizes().1;
        let w = grid.width() as i32;
        let mut cells = Vec::new();
        for (row, week) in self.weeks().iter().enumerate() {
            for (col, day) in week.iter().enumerate() {
                let x0 = grid.min.x + w * col as i32 / 7;
                let x1 = grid.min.x + w * (col as i32 + 1) / 7;
                let y0 = grid.min.y + row as i32 * row_h;
                cells.push((*day, rect![x0, y0, x1, y0 + row_h]));
            }
        }
        cells
    }

    /// The day's events that fit (their index among the day's occurrences, their row), and
    /// the "more" row when some don't.
    fn agenda_rows(&self) -> (Vec<(usize, Rectangle)>, Option<Rectangle>) {
        let (.., agenda) = self.month_layout();
        let n = self.store.on_day(self.selected).len();
        let top = agenda.min.y + px(DAY_TITLE_H);
        let fit = ((agenda.max.y - top) / px(AGENDA_ROW)).max(0) as usize;
        let row = |i: usize| rect![agenda.min.x, top + i as i32 * px(AGENDA_ROW), agenda.max.x, top + (i as i32 + 1) * px(AGENDA_ROW)];
        if n <= fit {
            ((0..n).map(|i| (i, row(i))).collect(), None)
        } else {
            let shown = fit.saturating_sub(1);
            ((0..shown).map(|i| (i, row(i))).collect(), Some(row(shown)))
        }
    }

    // ---------------------------------------------------------------- edit layout

    fn edit_rows(&self) -> Vec<(Row, Rectangle)> {
        let Screen::Edit(es) = &self.screen else { return Vec::new() };
        let b = self.regions().body;
        let m = px(MARGIN);
        let mut y = b.min.y + px(24.0);
        let mut rows = Vec::new();
        for kind in [Row::Title, Row::Notes] {
            rows.push((kind, rect![b.min.x + m, y, b.max.x - m, y + px(FIELD_H)]));
            y += px(FIELD_H) + px(20.0);
        }
        y += px(12.0);
        let all_day = es.event.is_all_day();
        let mut kinds = vec![Row::AllDay, Row::Date];
        if !all_day {
            kinds.extend([Row::Time, Row::Duration]);
        }
        kinds.extend([Row::Repeat, Row::Reminder]);
        if es.event.note_file().is_some() {
            kinds.push(Row::Note);
        }
        for kind in kinds {
            rows.push((kind, rect![b.min.x, y, b.max.x, y + px(EDIT_ROW)]));
            y += px(EDIT_ROW);
        }
        rows
    }

    fn picker_place(&self) -> Rectangle {
        self.regions().body
    }

    fn dialog_place(&self) -> Place {
        Place::Center(self.regions().body)
    }

    // ---------------------------------------------------------------- actions

    fn go_month(&mut self, months: i32, rq: &mut RenderQueue) {
        self.month = calendar::add_months(self.month, months);
        // The same day of the month, or the month's last.
        let day = self.selected.day().min(calendar::add_months(self.month, 1).pred_opt().map_or(28, |d| d.day()));
        self.selected = self.month.with_day(day).unwrap_or(self.month);
        self.expanded = false;
        self.refresh_body(rq);
    }

    fn new_event(&mut self, day: NaiveDate, rq: &mut RenderQueue) {
        // The next round hour today, else 09:00.
        let now = Local::now().naive_local();
        let start = if day == now.date() && now.hour() < 23 {
            day.and_hms_opt(now.hour() + 1, 0, 0).unwrap_or(now)
        } else {
            day.and_hms_opt(9, 0, 0).unwrap_or(now)
        };
        let mut event = Event::new(LOCAL, "", EventTime::local(start), EventTime::local(start + Duration::hours(1)));
        event.reminders = Reminders::popup(15);
        self.open_editor(event, true, rq);
    }

    fn open_editor(&mut self, event: Event, is_new: bool, rq: &mut RenderQueue) {
        let title = TextField::new(&event.summary);
        let notes = TextField::new(&event.description);
        let focus = is_new.then_some(Field::Title);
        self.screen = Screen::Edit(Box::new(EditState { event, is_new, title, notes, focus }));
        self.set_keyboard(focus.is_some());
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    /// Back from the editor: saved if it has a title (a new one without is dropped). If it
    /// can't be saved, the editor stays, with the changes.
    /// Past midnight: today moves. Whether it did.
    fn follow_today(&mut self) -> bool {
        let today = Local::now().date_naive();
        if today == self.today {
            return false;
        }
        if self.selected == self.today {
            self.selected = today;
            self.month = calendar::month_start(today);
        }
        self.today = today;
        true
    }

    fn close_editor(&mut self, rq: &mut RenderQueue) {
        if let Screen::Edit(es) = std::mem::replace(&mut self.screen, Screen::Month) {
            let mut event = es.event.clone();
            event.summary = es.title.text.trim().to_string();
            event.description = es.notes.text.trim().to_string();
            if !event.summary.is_empty() {
                let day = event.start.naive().date();
                let old = self.store.get(&event.id).cloned();
                let changed = old.as_ref().is_none_or(|old| *old != event);
                if changed {
                    let id = event.id.clone();
                    self.store.upsert(event);
                    if !self.save_store() {
                        self.store.restore(&id, old);
                        self.screen = Screen::Edit(es);
                        return;
                    }
                }
                if es.is_new {
                    self.select(day);
                }
            }
        }
        self.kbd = None;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn set_keyboard(&mut self, on: bool) {
        if on == self.kbd.is_some() {
            return;
        }
        self.kbd = on.then(|| Kbd::new(Kbd::bottom_of(self.rect), Mode::Text)
                                  .with_enter(Enter::Label("Done")).with_telex(self.telex));
    }

    fn edit_mut(&mut self) -> Option<&mut EditState> {
        match &mut self.screen {
            Screen::Edit(es) => Some(es),
            Screen::Month => None,
        }
    }

    fn open_menu(&mut self, items: Vec<MenuItem<Action>>, anchor: Rectangle, fonts: &mut Fonts) {
        self.menu = Some(Menu::new(items, anchor, self.rect, fonts));
    }

    fn row_menu(&mut self, row: Row, anchor: Rectangle, fonts: &mut Fonts) {
        let Screen::Edit(es) = &self.screen else { return };
        let e = &es.event;
        let all_day = e.is_all_day();
        let items: Vec<MenuItem<Action>> = match row {
            Row::Duration => {
                let current = e.duration().num_minutes();
                DURATIONS.iter().map(|&m| MenuItem::new(if m == 0 { "No end".to_string() } else { minutes_label(m) }, Action::Duration(m))
                                                    .checked(m == current)).collect()
            },
            Row::Repeat => {
                let current = e.repeat();
                Repeat::ALL.iter().map(|&r| MenuItem::new(r.label(), Action::Repeat(r)).checked(r == current)).collect()
            },
            Row::Reminder => {
                let current = e.reminders.popup_minutes().next();
                let choices: &[i64] = if all_day { &DAY_REMINDERS } else { &TIMED_REMINDERS };
                std::iter::once(None).chain(choices.iter().map(|&m| Some(m)))
                    .map(|m| MenuItem::new(reminder_label(m, all_day), Action::Reminder(m)).checked(m == current))
                    .collect()
            },
            _ => return,
        };
        self.open_menu(items, anchor, fonts);
    }

    fn open_picker(&mut self, pick: Pick) {
        let Screen::Edit(es) = &self.screen else { return };
        let start = es.event.start.naive();
        let (title, time) = match pick {
            Pick::Date => ("Day", None),
            Pick::Time => ("Time", Some(start.time())),
        };
        self.picker = Some(DateTimePicker::new(title, start.date(), time, pick));
    }

    /// The picker's OK: the event moves, keeping its length.
    fn picked(&mut self, rq: &mut RenderQueue) {
        let Some(p) = self.picker.take() else { return };
        let value = p.value();
        if let Some(es) = self.edit_mut() {
            let e = &mut es.event;
            let duration = e.duration();
            if e.is_all_day() {
                let days = (duration.num_days()).max(1) as u64;
                e.start = EventTime::day(value.date());
                e.end = EventTime::day(value.date().checked_add_days(ui::chrono::Days::new(days)).unwrap_or(value.date()));
            } else {
                let time = if p.action == Pick::Time { value.time() } else { e.start.naive().time() };
                let start = value.date().and_time(time);
                e.start = EventTime::local(start);
                e.end = EventTime::local(start + duration);
            }
        }
        self.refresh_body(rq);
    }

    fn toggle_all_day(&mut self) {
        let Some(es) = self.edit_mut() else { return };
        let e = &mut es.event;
        let start = e.start.naive();
        let was_all_day = e.is_all_day();
        if was_all_day {
            let at = start.date().and_hms_opt(9, 0, 0).unwrap_or(start);
            e.start = EventTime::local(at);
            e.end = EventTime::local(at + Duration::hours(1));
        } else {
            e.start = EventTime::day(start.date());
            e.end = EventTime::day(start.date().succ_opt().unwrap_or(start.date()));
        }
        // The reminder's meaning changes with it: a sensible one of the other kind.
        if e.reminders.popup_minutes().next().is_some() {
            e.reminders = Reminders::popup(if was_all_day { 15 } else { 240 });
        }
    }

    fn import(&mut self) -> String {
        let dir = exchange_dir();
        let files: Vec<PathBuf> = fs::read_dir(&dir).into_iter().flatten().flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ics")))
            .filter(|p| p.file_name().is_none_or(|n| n != "titos-calendar.ics"))
            .collect();
        if files.is_empty() {
            return format!("No .ics file in {}", dir.display());
        }
        let (mut added, mut updated) = (0, 0);
        for path in files {
            let Ok(text) = fs::read_to_string(&path) else { continue };
            for mut e in calendar::ics::import(&text, LOCAL) {
                let existing = self.store.events().find(|o| o.ical_uid == e.ical_uid).map(|o| (o.id.clone(), o.calendar_id.clone()));
                match existing {
                    Some((id, calendar_id)) => {
                        e.id = id;
                        e.calendar_id = calendar_id;
                        updated += 1;
                    },
                    None => added += 1,
                }
                self.store.upsert(e);
            }
        }
        if let Err(e) = self.try_save_store() {
            // Nothing imported: what's on screen is what's in the file.
            self.store = Store::open_or_keep(&self.store.path.clone());
            return e;
        }
        format!("Imported: {} new, {} updated", added, updated)
    }

    fn export(&self) -> String {
        let dir = exchange_dir();
        let path = dir.join("titos-calendar.ics");
        let text = calendar::ics::export(self.store.events());
        match fs::create_dir_all(&dir).and_then(|_| fs::write(&path, text)) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Can't save {}: {}", path.display(), e),
        }
    }

    fn do_action(&mut self, action: Action, anchor: Rectangle, rq: &mut RenderQueue, context: &mut Context) {
        match action {
            Action::Quit => { self.hub.send(UiEvent::Quit).ok(); },
            Action::Today => {
                self.today = Local::now().date_naive();
                self.select(self.today);
                self.expanded = false;
                self.refresh_body(rq);
            },
            Action::New => self.new_event(self.selected, rq),
            Action::More => {
                let items = vec![
                    MenuItem::new("Import .ics files", Action::Import).icon("download"),
                    MenuItem::new("Export to .ics", Action::Export).icon("upload"),
                ];
                self.open_menu(items, anchor, &mut context.fonts);
                self.refresh(self.menu.as_ref().map_or(anchor, |m| m.rect), rq);
            },
            Action::Import => {
                let msg = self.import();
                self.hub.send(UiEvent::Notify(msg)).ok();
                self.refresh_body(rq);
            },
            Action::Export => {
                let msg = self.export();
                self.hub.send(UiEvent::Notify(msg)).ok();
            },
            Action::Expand(on) => {
                self.expanded = on;
                self.refresh_body(rq);
            },
            Action::Back => self.close_editor(rq),
            Action::Delete => {
                let what = match &self.screen {
                    Screen::Edit(es) if es.event.calendar_id == NOTES => "The note keeps no reminder.",
                    Screen::Edit(es) if es.event.repeat() != Repeat::Never => "Every time it repeats is deleted.",
                    _ => "",
                };
                self.dialog = Some(Dialog::new("Delete this event?", what, "Delete", Action::ConfirmDelete));
                self.set_keyboard(false);
                self.refresh_body(rq);
            },
            Action::ConfirmDelete => {
                self.dialog = None;
                if let Screen::Edit(es) = std::mem::replace(&mut self.screen, Screen::Month) {
                    let old = self.store.get(&es.event.id).cloned();
                    self.store.delete(&es.event.id);
                    if !self.save_store() {
                        self.store.restore(&es.event.id, old);
                        self.screen = Screen::Edit(es);
                    }
                }
                self.kbd = None;
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
            },
            Action::Duration(m) => {
                if let Some(es) = self.edit_mut() {
                    let start = es.event.start.naive();
                    es.event.end = EventTime::local(start + Duration::minutes(m));
                }
                self.refresh_body(rq);
            },
            Action::Repeat(r) => {
                if let Some(es) = self.edit_mut() {
                    es.event.set_repeat(r);
                }
                self.refresh_body(rq);
            },
            Action::Reminder(m) => {
                if let Some(es) = self.edit_mut() {
                    es.event.reminders = m.map(Reminders::popup).unwrap_or_default();
                }
                self.refresh_body(rq);
            },
            Action::OpenNote => {
                let Screen::Edit(es) = &self.screen else { return };
                let Some(file) = es.event.note_file() else { return };
                let path = notes_dir().join(file);
                if ui::handoff::available() {
                    self.close_editor(rq);
                    match ui::handoff::Handoff::open_with("notes", &path).write() {
                        Ok(()) => { self.hub.send(UiEvent::Quit).ok(); },
                        Err(e) => { self.hub.send(UiEvent::Notify(format!("Can't open Notes: {}", e))).ok(); },
                    }
                } else {
                    self.hub.send(UiEvent::Notify("Notes opens it, with Titos installed".to_string())).ok();
                }
            },
        }
    }

    // ---------------------------------------------------------------- taps

    fn tap(&mut self, pt: Point, rq: &mut RenderQueue, context: &mut Context) {
        // Overlays first: they take every tap.
        if let Some(menu) = self.menu.take() {
            let area = menu.rect;
            if let MenuHit::Item(&action) = menu.hit(pt) {
                self.refresh_body(rq);
                self.do_action(action, area, rq, context);
            } else {
                self.refresh_body(rq);
            }
            return;
        }
        if let Some(dialog) = self.dialog.as_ref() {
            match dialog.hit(pt, &mut context.fonts, self.dialog_place()) {
                DialogHit::Ok => {
                    let action = dialog.action;
                    self.do_action(action, Rectangle::default(), rq, context);
                },
                DialogHit::Cancel | DialogHit::Outside => {
                    self.dialog = None;
                    self.refresh_body(rq);
                },
                _ => (),
            }
            return;
        }
        let place = self.regions().body;
        if let Some(picker) = self.picker.as_mut() {
            match picker.hit(pt, &mut context.fonts, place) {
                PickerHit::Ok => self.picked(rq),
                PickerHit::Cancel | PickerHit::Outside => {
                    self.picker = None;
                    self.refresh_body(rq);
                },
                hit => if picker.apply(hit) {
                    let card = picker.rects(&mut context.fonts, place).card;
                    self.refresh(card, rq);
                },
            }
            return;
        }
        if let Some(kbd) = self.kbd.as_ref() {
            if let Some(i) = kbd.key_at(pt) {
                self.key(i, false, rq);
                return;
            }
            if kbd.rect.includes(pt) {
                return;
            }
        }
        let header = self.regions().header;
        if let Some(hit) = self.header().hit(&mut context.fonts, &header, pt) {
            let anchor = self.header().hit_rect(&mut context.fonts, &header, hit);
            let action = self.header_action(hit);
            self.do_action(action, anchor, rq, context);
            return;
        }
        match self.screen {
            Screen::Month => self.tap_month(pt, rq, context),
            Screen::Edit(_) => self.tap_edit(pt, rq, context),
        }
    }

    fn tap_month(&mut self, pt: Point, rq: &mut RenderQueue, context: &mut Context) {
        let (prev, next) = self.nav_buttons();
        if !self.expanded && prev.includes(pt) {
            return self.go_month(-1, rq);
        }
        if !self.expanded && next.includes(pt) {
            return self.go_month(1, rq);
        }
        if !self.expanded {
            if let Some((day, _)) = self.day_cells().into_iter().find(|(_, c)| c.includes(pt)) {
                if day == self.selected {
                    return self.new_event(day, rq);
                }
                let other_month = day.month() != self.month.month();
                self.selected = day;
                if other_month {
                    self.month = calendar::month_start(day);
                }
                self.refresh_body(rq);
                return;
            }
        }
        let (card, ..) = self.month_layout();
        if card.includes(pt) && self.selected != self.today {
            return self.do_action(Action::Today, card, rq, context);
        }
        let (rows, more) = self.agenda_rows();
        if more.is_some_and(|m| m.includes(pt)) {
            return self.do_action(Action::Expand(true), Rectangle::default(), rq, context);
        }
        if let Some((i, _)) = rows.into_iter().find(|(_, r)| r.includes(pt)) {
            let event = self.store.on_day(self.selected).get(i).map(|(e, _)| (*e).clone());
            if let Some(event) = event {
                self.open_editor(event, false, rq);
            }
        }
    }

    fn tap_edit(&mut self, pt: Point, rq: &mut RenderQueue, context: &mut Context) {
        let Some((row, r)) = self.edit_rows().into_iter().find(|(_, r)| r.includes(pt)) else {
            // Elsewhere: typing is done.
            if self.kbd.is_some() {
                if let Some(es) = self.edit_mut() {
                    es.focus = None;
                }
                self.set_keyboard(false);
                self.refresh_body(rq);
            }
            return;
        };
        match row {
            Row::Title | Row::Notes => {
                let field = if row == Row::Title { Field::Title } else { Field::Notes };
                if let Some(es) = self.edit_mut() {
                    es.focus = Some(field);
                }
                self.set_keyboard(true);
            },
            Row::AllDay => self.toggle_all_day(),
            Row::Date => self.open_picker(Pick::Date),
            Row::Time => self.open_picker(Pick::Time),
            Row::Duration | Row::Repeat | Row::Reminder => {
                let anchor = rect![r.max.x - px(500.0), r.min.y, r.max.x - px(MARGIN), r.max.y];
                self.row_menu(row, anchor, &mut context.fonts);
            },
            Row::Note => return self.do_action(Action::OpenNote, r, rq, context),
        }
        self.refresh_body(rq);
    }

    /// A key of the on-screen keyboard: types into the field being edited.
    fn key(&mut self, i: usize, hold: bool, rq: &mut RenderQueue) {
        let Some(kbd) = self.kbd.as_mut() else { return };
        let was_shift = kbd.shift_once();
        let out = if hold { kbd.hold(i, &self.hub) } else { kbd.tap(i) };
        let kbd_rect = kbd.rect;
        if was_shift && !kbd.shift_once() {
            self.refresh(kbd_rect, rq);
        }
        match out {
            Out::Text(c) => self.type_char(c, rq),
            Out::Backspace => self.edit_field(rq, TextField::backspace),
            Out::Left => self.edit_field(rq, TextField::left),
            Out::Right => self.edit_field(rq, TextField::right),
            Out::Return | Out::Hide => {
                if let Some(es) = self.edit_mut() {
                    es.focus = None;
                }
                self.set_keyboard(false);
                self.refresh_body(rq);
            },
            Out::Globe => {
                self.telex = !self.telex;
                if let Some(kbd) = self.kbd.as_mut() {
                    kbd.set_telex(self.telex);
                    let r = kbd.space_rect();
                    self.refresh(r, rq);
                }
                fs::write(PREFS_PATH, if self.telex { "telex=on\n" } else { "telex=off\n" }).ok();
            },
            Out::Redraw => self.refresh(kbd_rect, rq),
            Out::Suggestion(_) | Out::Nothing => (),
        }
    }

    fn type_char(&mut self, c: char, rq: &mut RenderQueue) {
        let telex = self.telex;
        self.edit_field(rq, |f| f.insert(c, telex));
    }

    fn edit_field(&mut self, rq: &mut RenderQueue, f: impl FnOnce(&mut TextField)) {
        let rows = self.edit_rows();
        let Some(es) = self.edit_mut() else { return };
        let (field, row) = match es.focus {
            Some(Field::Title) => (&mut es.title, Row::Title),
            Some(Field::Notes) => (&mut es.notes, Row::Notes),
            None => return,
        };
        f(field);
        if let Some((_, r)) = rows.into_iter().find(|(k, _)| *k == row) {
            rq.add(RenderData::no_wait(self.id, r, UpdateMode::Fast));
        }
    }

    // ---------------------------------------------------------------- drawing

    fn render_card(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, card: Rectangle) {
        let day = self.selected;
        let l = LunarDate::from_solar(day);
        rounded(fb, &card, px(28.0), WHITE, None);
        outline(fb, &card, px(28.0), px(3.0), BLACK);
        let mid = card.min.x + card.width() as i32 * 47 / 100;
        vline(fb, mid, card.min.y + px(28.0), card.max.y - px(28.0), px(2.0), GRAY10);

        // Solar: the weekday, the day, the month; the holiday under it.
        let left = rect![card.min.x, card.min.y, mid, card.max.y];
        let off = lunar::is_day_off(day) || day.weekday() == ui::chrono::Weekday::Sun;
        let top = rect![left.min.x, left.min.y + px(18.0), left.max.x, left.min.y + px(78.0)];
        draw_centered(fb, fonts, &sans(64), &day.format("%A").to_string(), &top, GRAY06);
        let big = rect![left.min.x, top.max.y, left.max.x, top.max.y + px(140.0)];
        draw_centered(fb, fonts, &bold(if off { 210 } else { 200 }), &day.day().to_string(), &big, BLACK);
        let under = rect![left.min.x, big.max.y, left.max.x, big.max.y + px(48.0)];
        draw_centered(fb, fonts, &sans(58), &day.format("%B %Y").to_string(), &under, GRAY04);
        if let Some(h) = lunar::holiday(day) {
            let r = rect![left.min.x + px(20.0), under.max.y, left.max.x - px(20.0), card.max.y - px(6.0)];
            draw_centered(fb, fonts, &bold(56), h, &r, BLACK);
        }

        // Lunar: the day, the month and year, the day's Can Chi and the solar term.
        let right = rect![mid, card.min.y, card.max.x, card.max.y];
        let top = rect![right.min.x, right.min.y + px(18.0), right.max.x, right.min.y + px(78.0)];
        draw_centered(fb, fonts, &sans(58), "Âm lịch", &top, GRAY06);
        let big = rect![right.min.x, top.max.y, right.max.x, top.max.y + px(110.0)];
        draw_centered(fb, fonts, &bold(150), &l.day.to_string(), &big, BLACK);
        let length = if l.month_length() == 30 { "đủ" } else { "thiếu" };
        let lines = [
            (format!("{} ({}) · năm {}", l.month_label(), length, lunar::year_name(l.year)), sans(54), GRAY04),
            (format!("Ngày {} · {}", lunar::day_name(day), lunar::solar_term(day)), sans(50), GRAY06),
        ];
        let mut y = big.max.y + px(4.0);
        for (text, st, color) in lines {
            let r = rect![right.min.x + px(16.0), y, right.max.x - px(16.0), y + px(46.0)];
            draw_centered(fb, fonts, &st, &text, &r, color);
            y += px(46.0);
        }
    }

    fn render_quote(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, area: Rectangle) {
        fb.draw_rectangle(&area, WHITE);
        let Some(q) = quotes::of_day(&self.quotes, self.selected) else { return };
        let st = style(Family::Serif, Variant::ITALIC, 64);
        let pad = px(24.0);
        let width = area.width() as i32 - 2 * pad;
        let mut lines = wrap_words(fonts, &st, &format!("“{}”", q.text), width);
        let m = metrics(fonts, &st);
        let line_h = px(56.0);
        // One line where the quote is short (`month_sizes`).
        let max_lines = if area.height() as i32 >= px(QUOTE_H) { 2 } else { 1 };
        if lines.len() > max_lines {
            lines.truncate(max_lines);
            if let Some(last) = lines.last_mut() {
                last.push('…');
            }
        }
        let author_h = if q.author.is_empty() { 0 } else { px(48.0) };
        let total = lines.len() as i32 * line_h + author_h;
        let mut y = area.min.y + (area.height() as i32 - total) / 2 + m.ascender;
        for line in &lines {
            let w = text_width(fonts, &st, line);
            draw_text(fb, fonts, &st, line, area.center().x - w / 2, y, None, BLACK);
            y += line_h;
        }
        if !q.author.is_empty() {
            let a = format!("— {}", q.author);
            let st = sans(52);
            let w = text_width(fonts, &st, &a);
            draw_text(fb, fonts, &st, &a, area.max.x - pad - w, y - px(6.0), None, GRAY06);
        }
    }

    fn render_nav(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, nav: Rectangle) {
        fb.draw_rectangle(&nav, WHITE);
        let (prev, next) = self.nav_buttons();
        draw_icon(fb, "chevron-left", px(58.0), prev.center(), BLACK);
        draw_icon(fb, "chevron-right", px(58.0), next.center(), BLACK);
        let lunar_span = lunar::month_span(self.month);
        let label = self.month.format("%B %Y").to_string();
        let middle = rect![prev.max.x, nav.min.y, next.min.x, nav.max.y];
        let st = bold(76);
        let sub = sans(54);
        let w1 = text_width(fonts, &st, &label);
        let sep = "  ·  ";
        let w2 = text_width(fonts, &sub, &format!("{}{}", sep, lunar_span));
        let x = middle.center().x - (w1 + w2) / 2;
        draw_label(fb, fonts, &st, &label, &middle, x, BLACK);
        draw_label(fb, fonts, &sub, &format!("{}{}", sep, lunar_span), &middle, x + w1, GRAY06);
    }

    fn render_weekdays(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, row: Rectangle) {
        fb.draw_rectangle(&row, WHITE);
        let w = row.width() as i32;
        for (i, name) in WEEKDAYS.iter().enumerate() {
            let cell = rect![row.min.x + w * i as i32 / 7, row.min.y, row.min.x + w * (i as i32 + 1) / 7, row.max.y];
            draw_centered(fb, fonts, &if i == 6 { bold(56) } else { sans(56) }, name, &cell, GRAY06);
        }
        hline(fb, row.min.x, row.max.x, row.max.y - px(2.0), px(2.0), GRAY10);
    }

    fn render_grid(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, grid: Rectangle) {
        fb.draw_rectangle(&grid, WHITE);
        let last = calendar::add_months(self.month, 1);
        let occurrences = self.store.occurrences(self.weeks()[0][0], self.weeks().last().map_or(last, |w| w[6] + Duration::days(1)));
        let num = sans(70);
        let num_bold = bold(70);
        let small = sans(44);
        let small_bold = bold(44);
        // The offsets inside a cell follow its height (shorter rows on a short screen).
        let at = |cell: &Rectangle, y: f32| cell.min.y + (px(y) as i64 * cell.height() as i64 / px(ROW_H) as i64) as i32;
        for (day, cell) in self.day_cells() {
            let inside = day.month() == self.month.month();
            let today = day == self.today;
            let selected = day == self.selected;
            let pill = rect![cell.min.x + px(8.0), cell.min.y + px(6.0), cell.max.x - px(8.0), cell.max.y - px(6.0)];
            if today {
                rounded(fb, &pill, px(20.0), BLACK, None);
            } else if selected {
                outline(fb, &pill, px(20.0), px(4.0), BLACK);
            }
            let holiday = lunar::holiday(day).is_some();
            let off = lunar::is_day_off(day) || day.weekday() == ui::chrono::Weekday::Sun;
            let fg = if today { WHITE } else if inside { BLACK } else { GRAY10 };
            let top = rect![cell.min.x, at(&cell, 10.0), cell.max.x, at(&cell, 66.0)];
            draw_centered(fb, fonts, if off || today { &num_bold } else { &num }, &day.day().to_string(), &top, fg);
            let l = LunarDate::from_solar(day);
            let (text, st) = if l.day == 1 || l.day == 15 { (l.short(), &small_bold) } else { (l.day.to_string(), &small) };
            let lf = if today { GRAY13 } else if inside { GRAY06 } else { GRAY10 };
            let lunar_r = rect![cell.min.x, at(&cell, 62.0), cell.max.x, at(&cell, 96.0)];
            draw_centered(fb, fonts, st, &text, &lunar_r, lf);
            // Events: dots in the top right corner; a holiday: a small star at the top left.
            let n = occurrences.iter().filter(|(_, o)| o.start.date() <= day && (o.end.date() > day || o.start.date() == day)).count();
            let dot_color = if today { WHITE } else { BLACK };
            for k in 0..n.min(3) {
                let c = pt!(pill.max.x - px(18.0) - k as i32 * px(16.0), pill.min.y + px(16.0));
                disk(fb, c, px(5.5), dot_color, None);
            }
            if holiday && inside {
                draw_icon(fb, "star-filled", px(24.0), pt!(pill.min.x + px(18.0), pill.min.y + px(18.0)), if today { WHITE } else { GRAY06 });
            }
        }
    }

    fn render_agenda(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, agenda: Rectangle) {
        fb.draw_rectangle(&agenda, WHITE);
        let m = px(MARGIN);
        let title = rect![agenda.min.x + m, agenda.min.y, agenda.max.x - m, agenda.min.y + px(DAY_TITLE_H)];
        draw_label(fb, fonts, &bold(66), &day_title(self.selected, self.today), &title, title.min.x, BLACK);
        let occurrences = self.store.on_day(self.selected);
        if occurrences.is_empty() {
            let r = rect![agenda.min.x + m, title.max.y, agenda.max.x - m, title.max.y + px(AGENDA_ROW)];
            if self.store.unreadable().is_some() {
                draw_label(fb, fonts, &bold(62), "Your events can't be read, so none are shown.", &r, r.min.x, BLACK);
                let r = rect![r.min.x, r.min.y + px(60.0), r.max.x, r.max.y + px(60.0)];
                draw_label(fb, fonts, &sans(62), "They are still in their file: nothing was erased.", &r, r.min.x, GRAY06);
                return;
            }
            draw_label(fb, fonts, &sans(62), "Nothing planned — tap the day again to add.", &r, r.min.x, GRAY07);
            return;
        }
        let (rows, more) = self.agenda_rows();
        let time_w = px(230.0);
        for (i, r) in rows {
            let (e, o) = &occurrences[i];
            let time = if o.all_day {
                "All day".to_string()
            } else if o.start.date() < self.selected {
                "…".to_string()
            } else {
                o.start.format("%H:%M").to_string()
            };
            let tr = rect![r.min.x + m, r.min.y, r.min.x + m + time_w, r.max.y];
            draw_label(fb, fonts, &sans(62), &time, &tr, tr.min.x, GRAY04);
            let mut icons: Vec<&str> = Vec::new();
            if e.note_file().is_some() {
                icons.push("notebook-pen");
            }
            if e.repeat() != Repeat::Never {
                icons.push("refresh");
            }
            if e.reminders.popup_minutes().next().is_some() {
                icons.push("clock");
            }
            let icons_w = icons.len() as i32 * px(60.0);
            let max = r.width() as i32 - 2 * m - time_w - icons_w - px(16.0);
            let st = sans(68);
            let summary = fit(fonts, &st, &e.summary, max);
            draw_label(fb, fonts, &st, &summary, &r, tr.max.x, BLACK);
            for (k, icon) in icons.iter().enumerate() {
                draw_icon(fb, icon, px(40.0), pt!(r.max.x - m - px(20.0) - k as i32 * px(60.0), r.center().y), GRAY06);
            }
            hline(fb, tr.max.x, r.max.x - m, r.max.y - px(1.0), px(1.5), GRAY13);
        }
        if let Some(r) = more {
            let extra = occurrences.len() - self.agenda_rows().0.len();
            let r2 = rect![r.min.x + m + time_w, r.min.y, r.max.x - m, r.max.y];
            draw_label(fb, fonts, &bold(60), &format!("{} more…", extra), &r2, r2.min.x, GRAY04);
        }
    }

    fn render_month(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, clip: Rectangle) {
        let (card, quote, nav, weekdays, grid, agenda) = self.month_layout();
        let body = self.regions().body;
        if card.overlaps(&clip) || quote.overlaps(&clip) {
            fb.draw_rectangle(&rect![body.min.x, body.min.y, body.max.x, quote.max.y], WHITE);
            self.render_card(fb, fonts, card);
            self.render_quote(fb, fonts, quote);
        }
        if !self.expanded {
            if nav.overlaps(&clip) {
                self.render_nav(fb, fonts, nav);
            }
            if weekdays.overlaps(&clip) {
                self.render_weekdays(fb, fonts, weekdays);
            }
            if grid.overlaps(&clip) {
                let full = rect![body.min.x, grid.min.y, body.max.x, agenda.min.y];
                fb.draw_rectangle(&full, WHITE);
                self.render_grid(fb, fonts, grid);
            }
        }
        if agenda.overlaps(&clip) {
            self.render_agenda(fb, fonts, agenda);
        }
    }

    fn render_edit(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, es: &EditState, clip: Rectangle) {
        let body = self.regions().body;
        let bottom = self.kbd.as_ref().map_or(body.max.y, |k| k.rect.min.y);
        let area = rect![body.min.x, body.min.y, body.max.x, bottom];
        if let Some(c) = area.intersection(&clip) {
            fb.draw_rectangle(&c, WHITE);
        }
        let e = &es.event;
        let start = e.start.naive();
        for (row, r) in self.edit_rows() {
            if !r.overlaps(&clip) || r.min.y >= bottom {
                continue;
            }
            match row {
                Row::Title | Row::Notes => {
                    let (field, focused, hint) = match row {
                        Row::Title => (&es.title, es.focus == Some(Field::Title), "Title"),
                        _ => (&es.notes, es.focus == Some(Field::Notes), "Notes"),
                    };
                    fb.draw_rectangle(&r, WHITE);
                    rounded(fb, &r, px(22.0), if focused { WHITE } else { GRAY13 }, None);
                    if focused {
                        outline(fb, &r, px(22.0), px(3.0), BLACK);
                    }
                    if field.text.is_empty() && !focused {
                        draw_label(fb, fonts, &sans(76), hint, &r, r.min.x + px(30.0), GRAY07);
                    } else {
                        field.render_text(fb, fonts, &r, focused, false);
                    }
                },
                Row::AllDay => {
                    ListRow::new("All day").icon("sun").control(Control::Switch(e.is_all_day())).draw(fb, fonts, &r);
                },
                Row::Date => {
                    let l = LunarDate::from_solar(start.date());
                    let sub = format!("Âm lịch {} {} · {}", l.short(), lunar::year_name(l.year), lunar::day_name(start.date()));
                    let value = start.format("%a %-d %b %Y").to_string();
                    ListRow::new("Day").icon("calendar").subtitle(sub.as_str()).value(value.as_str()).chevron().draw(fb, fonts, &r);
                },
                Row::Time => {
                    let end = e.end.naive();
                    let value = if end > start { format!("{} – {}", start.format("%H:%M"), end.format("%H:%M")) }
                                else { start.format("%H:%M").to_string() };
                    ListRow::new("Time").icon("clock").value(value.as_str()).chevron().draw(fb, fonts, &r);
                },
                Row::Duration => {
                    let m = e.duration().num_minutes();
                    let value = if m == 0 { "No end".to_string() } else { minutes_label(m) };
                    ListRow::new("Lasts").icon("history").value(value.as_str()).chevron().draw(fb, fonts, &r);
                },
                Row::Repeat => {
                    ListRow::new("Repeat").icon("refresh").value(e.repeat().label()).chevron().draw(fb, fonts, &r);
                },
                Row::Reminder => {
                    let value = reminder_label(e.reminders.popup_minutes().next(), e.is_all_day());
                    ListRow::new("Reminder").icon("clock").value(value.as_str()).chevron().draw(fb, fonts, &r);
                },
                Row::Note => {
                    let title = e.source.as_ref().map(|s| s.title.as_str()).filter(|t| !t.is_empty()).unwrap_or("The note");
                    ListRow::new("Open in Notes").icon("notebook-pen").subtitle(title).chevron().draw(fb, fonts, &r);
                },
            }
        }
    }

    fn render_overlays(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        if let Some(p) = &self.picker {
            p.render(fb, fonts, self.picker_place());
        }
        if let Some(d) = &self.dialog {
            d.render(fb, fonts, self.dialog_place());
        }
        if let Some(m) = &self.menu {
            m.render(fb, fonts);
        }
    }
}

/// `text` cut with an ellipsis to fit `max` pixels.
fn fit(fonts: &mut Fonts, style: &ui::font::Style, text: &str, max: i32) -> String {
    if text_width(fonts, style, text) <= max {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        let s: String = chars[..n].iter().collect::<String>() + "…";
        if text_width(fonts, style, &s) <= max {
            return s;
        }
        n -= 1;
    }
    "…".to_string()
}

impl View for CalendarApp {
    fn handle_event(&mut self, evt: &UiEvent, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            UiEvent::Gesture(GestureEvent::Tap(pt)) => {
                self.tap(pt, rq, context);
                true
            },
            UiEvent::Gesture(GestureEvent::HoldFingerShort(pt, _)) => {
                if let Some(i) = self.kbd.as_ref().and_then(|k| k.key_at(pt)) {
                    self.key(i, true, rq);
                } else if matches!(self.screen, Screen::Month) && self.picker.is_none() && self.menu.is_none() && self.dialog.is_none() {
                    // A day held: a new event on it.
                    if let Some((day, _)) = self.day_cells().into_iter().find(|(_, c)| c.includes(pt)) {
                        self.new_event(day, rq);
                    }
                } else {
                    self.tap(pt, rq, context);
                }
                true
            },
            UiEvent::Gesture(GestureEvent::Swipe { dir, start, .. }) => {
                if self.kbd.as_ref().is_some_and(|k| k.rect.includes(start)) {
                    return true;
                }
                if let (Screen::Month, None, None, None) = (&self.screen, &self.picker, &self.menu, &self.dialog) {
                    match dir {
                        Dir::West => self.go_month(1, rq),
                        Dir::East => self.go_month(-1, rq),
                        _ => (),
                    }
                }
                true
            },
            UiEvent::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                if let (Screen::Month, None) = (&self.screen, &self.picker) {
                    match code {
                        ButtonCode::Forward => self.go_month(1, rq),
                        ButtonCode::Backward => self.go_month(-1, rq),
                        _ => (),
                    }
                }
                true
            },
            UiEvent::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down => {
                        if let Some(i) = self.kbd.as_ref().and_then(|k| k.key_at(position)) {
                            if let Some(kbd) = self.kbd.as_mut() {
                                kbd.press(Some(i));
                                if kbd.pressed().is_some() {
                                    let (r, mode) = kbd.press_refresh(i);
                                    rq.add(RenderData::no_wait(self.id, r, mode));
                                }
                            }
                        } else if let Some(r) = self.menu.as_mut().and_then(|m| m.press(position)) {
                            rq.add(RenderData::no_wait(self.id, r, UpdateMode::Fast));
                        } else if let Some(r) = { let body = self.regions().body; self.picker.as_mut().and_then(|p| p.press(position, &mut context.fonts, body)) } {
                            rq.add(RenderData::no_wait(self.id, r, UpdateMode::Fast));
                        } else if self.menu.is_none() && self.picker.is_none() && self.dialog.is_none() {
                            let header = self.regions().header;
                            if let Some(hit) = self.header().hit(&mut context.fonts, &header, position) {
                                self.header_pressed = Some(hit);
                                let r = self.header().hit_rect(&mut context.fonts, &header, hit);
                                rq.add(RenderData::no_wait(self.id, r, UpdateMode::Fast));
                            }
                        }
                    },
                    FingerStatus::Up => {
                        if let Some(i) = self.kbd.as_mut().and_then(|k| k.release()) {
                            let r = self.kbd.as_ref().map(|k| k.key_rect(i)).unwrap_or_default();
                            self.refresh(r, rq);
                        }
                        if let Some(r) = self.menu.as_mut().and_then(|m| m.release()) {
                            self.refresh(r, rq);
                        }
                        let body = self.regions().body;
                        if let Some(r) = self.picker.as_mut().and_then(|p| p.release(&mut context.fonts, body)) {
                            self.refresh(r, rq);
                        }
                        if let Some(hit) = self.header_pressed.take() {
                            let header = self.regions().header;
                            let r = self.header().hit_rect(&mut context.fonts, &header, hit);
                            self.refresh(r, rq);
                        }
                    },
                    FingerStatus::Motion => (),
                }
                false
            },
            // The emulator's PC keyboard and scripted typing.
            UiEvent::Keyboard(KeyboardEvent::Append(c)) => {
                self.type_char(c, rq);
                true
            },
            UiEvent::Keyboard(KeyboardEvent::Delete { dir: LinearDir::Backward, .. }) => {
                self.edit_field(rq, TextField::backspace);
                true
            },
            UiEvent::Keyboard(KeyboardEvent::Submit) => {
                if let Some(es) = self.edit_mut() {
                    es.focus = None;
                }
                self.set_keyboard(false);
                self.refresh_body(rq);
                true
            },
            UiEvent::Back => {
                if self.menu.take().is_some() || self.picker.take().is_some() || self.dialog.take().is_some() {
                    self.refresh_body(rq);
                } else {
                    let (_, lead, _) = self.header_items();
                    self.do_action(lead, Rectangle::default(), rq, context);
                }
                let _ = hub;
                true
            },
            UiEvent::ClockTick => {
                self.refresh(self.regions().status, rq);
                if self.follow_today() {
                    self.refresh_body(rq);
                }
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let r = self.regions();
        if r.status.overlaps(&rect) {
            draw_status_bar(fb, fonts, &r.status, &Status::now());
        }
        if r.header.overlaps(&rect) {
            fb.draw_rectangle(&r.header, WHITE);
            self.header().draw(fb, fonts, &r.header);
        }
        if r.body.overlaps(&rect) {
            // The margins beside the parts too: the screen holds what was there before
            // (Titos' Applications sheet), white only in the emulator.
            if let Some(area) = r.body.intersection(&rect) {
                fb.draw_rectangle(&area, WHITE);
            }
            match &self.screen {
                Screen::Month => self.render_month(fb, fonts, rect),
                Screen::Edit(es) => self.render_edit(fb, fonts, es, rect),
            }
            if let Some(kbd) = &self.kbd {
                if kbd.rect.overlaps(&rect) {
                    kbd.render(fb, fonts, rect);
                }
            }
            self.render_overlays(fb, fonts);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        // Overlays drawn last cover what's under them: a change under one draws it whole.
        let mut out = *rect;
        let mut overlays = Vec::new();
        if let Some(m) = &self.menu {
            overlays.push(m.rect);
        }
        if self.picker.is_some() || self.dialog.is_some() {
            overlays.push(self.regions().body);
        }
        for o in overlays {
            if o.overlaps(rect) {
                out.absorb(&o);
            }
        }
        out
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        if self.kbd.is_some() {
            self.kbd = None;
            self.set_keyboard(true);
        }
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

impl ui::app::App for CalendarApp {
    fn name(&self) -> &str {
        TITLE
    }

    /// Woken on another day: today moves now, not at the next minute.
    fn on_wake(&mut self) {
        self.follow_today();
    }

    /// An event being edited is kept, as Back would.
    fn on_quit(&mut self) {
        let mut saved = false;
        if let Screen::Edit(es) = &self.screen {
            let mut event = es.event.clone();
            event.summary = es.title.text.trim().to_string();
            event.description = es.notes.text.trim().to_string();
            let old = self.store.get(&event.id).cloned();
            if !event.summary.is_empty() && old.as_ref().is_none_or(|old| *old != event) {
                let id = event.id.clone();
                self.store.upsert(event);
                saved = self.save_store();
                // Still only in the editor, for Back to save after a sleep.
                if !saved {
                    self.store.restore(&id, old);
                }
            }
        }
        // Saved by a sleep: no longer new, the bin is there to take it out again.
        if let (true, Screen::Edit(es)) = (saved, &mut self.screen) {
            es.is_new = false;
        }
    }
}

/// The day of `--date YYYY-MM-DD`, if given.
pub fn date_arg() -> Option<NaiveDate> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == "--date")?;
    NaiveDate::parse_from_str(args.get(i + 1)?, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(minutes_label(90), "1h 30");
        assert_eq!(minutes_label(120), "2 hours");
        assert_eq!(reminder_label(Some(15), false), "15 min before");
        assert_eq!(reminder_label(Some(1440), true), "1 day before");
        let d = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        assert_eq!(day_title(d, d), "Saturday 12 December · Today");
    }

    /// The app on a folder of its own, headless.
    fn bench(name: &str) -> (PathBuf, CalendarApp, Context, std::sync::mpsc::Receiver<UiEvent>) {
        static ASSETS: std::sync::Once = std::sync::Once::new();
        ASSETS.call_once(|| std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")).unwrap());
        let dir = std::env::temp_dir().join(format!("titos-calendar-app-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (w, h) = ui::device::CURRENT_DEVICE.dims;
        let context = ui::app::build_context(Box::new(ui::framebuffer::Pixmap::new(w, h, 1)),
                                             Box::new(ui::battery::FakeBattery::new())).unwrap();
        let (hub, rx) = std::sync::mpsc::channel();
        let app = CalendarApp::new(Store::open_or_keep(&dir.join("calendar.json")), context.fb.rect(), &hub);
        (dir, app, context, rx)
    }

    /// The calendar's folder takes no new file (as when the partition is full), or does again.
    fn full(dir: &std::path::Path, full: bool) {
        use std::os::unix::fs::PermissionsExt;
        ui::testing::obey_permissions();
        fs::set_permissions(dir, fs::Permissions::from_mode(if full { 0o555 } else { 0o755 })).unwrap();
    }

    #[test]
    fn an_event_a_sleep_couldnt_save_is_saved_by_back() {
        use ui::app::App;
        let (dir, mut app, _context, rx) = bench("sleep");
        let mut rq = RenderQueue::new();
        app.new_event(app.selected, &mut rq);
        app.edit_mut().unwrap().title = TextField::new("Dentist");
        full(&dir, true);
        app.on_sleep();
        assert_eq!(rx.try_iter().count(), 1, "said");
        assert_eq!(app.store.events().count(), 0, "nothing in the calendar that isn't in its file");
        // Still full: the editor stays, with the event.
        app.close_editor(&mut rq);
        assert!(matches!(app.screen, Screen::Edit(_)));
        full(&dir, false);
        app.close_editor(&mut rq);
        assert!(matches!(app.screen, Screen::Month));
        let saved = Store::open(&dir.join("calendar.json")).unwrap();
        assert_eq!(saved.events().map(|e| e.summary.as_str()).collect::<Vec<_>>(), ["Dentist"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreadable_calendar_is_not_shown_as_an_empty_one() {
        let (dir, app, _context, _rx) = bench("unreadable");
        assert_eq!(app.header().subtitle, "");
        let path = dir.join("calendar.json");
        fs::write(&path, b"{ not json").unwrap();
        let (hub, _rx) = std::sync::mpsc::channel();
        let app = CalendarApp::new(Store::open_or_keep(&path), app.rect, &hub);
        assert_eq!(app.header().subtitle, "Can't be read");
        assert!(!app.save_store());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_change_that_cant_be_saved_leaves_the_event_as_it_was() {
        use ui::app::App;
        let (dir, mut app, mut context, _rx) = bench("undo");
        let mut rq = RenderQueue::new();
        let mut event = Event::new(LOCAL, "Dentist", EventTime::day(app.today), EventTime::day(app.today));
        event.sequence = 2;
        app.store.file.events.push(event.clone());
        app.open_editor(event.clone(), false, &mut rq);
        app.edit_mut().unwrap().title = TextField::new("Doctor");
        full(&dir, true);
        app.on_sleep();
        assert_eq!(app.store.file.events, [event.clone()]);
        app.close_editor(&mut rq);
        assert_eq!(app.store.file.events, [event.clone()]);
        app.do_action(Action::ConfirmDelete, Rectangle::default(), &mut rq, &mut context);
        assert_eq!(app.store.file.events, [event]);
        full(&dir, false);
        fs::remove_dir_all(&dir).unwrap();
    }
}
