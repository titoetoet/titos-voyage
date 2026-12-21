//! A date and time picker over the app's screen, as a [`crate::overlay::Dialog`] is: a card
//! with a title, quick choices (chips: "Tomorrow 09:00"…), a month (each day with its lunar
//! day under it, ‹ › to go to the months around), the time (hours and minutes, − and +) when
//! there is one, then Remove (when asked for), Cancel and OK.
//!
//! The app keeps an `Option<DateTimePicker<A>>`, asks it what a tap hit ([`DateTimePicker::hit`]),
//! lets it [`apply`](DateTimePicker::apply) what changes its state, and draws it last.
//! Calendar picks an event's day and time with it, Notes a note's reminder.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use calendar::lunar::LunarDate;
use crate::color::{BLACK, WHITE, GRAY06, GRAY07, GRAY10, GRAY13};
use crate::font::Fonts;
use crate::framebuffer::Framebuffer;
use crate::geom::{Point, Rectangle};
use crate::overlay::{draw_button, draw_card};
use crate::widgets::*;

const PAD: f32 = 44.0;
const TITLE_H: f32 = 92.0;
const CHIP_H: f32 = 80.0;
const GAP: f32 = 18.0;
const NAV_H: f32 = 96.0;
const WEEKDAYS_H: f32 = 56.0;
const ROW_H: f32 = 96.0;
const TIME_H: f32 = 118.0;
const BUTTON_H: f32 = 104.0;
const MAX_W: f32 = 1120.0;
// Two columns, in landscape.
const MAX_W_WIDE: f32 = 1560.0;

pub const WEEKDAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

/// What a tap hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerHit {
    PrevMonth,
    NextMonth,
    Day(NaiveDate),
    /// Hours (±1) or minutes (±5).
    Hour(i32),
    Minute(i32),
    Quick(usize),
    Ok,
    Cancel,
    Remove,
    /// The card, but nothing to do.
    Inside,
    Outside,
}

/// Where its parts are.
#[derive(Debug, Clone)]
pub struct PickerRects {
    pub card: Rectangle,
    pub title: Rectangle,
    pub quick: Vec<Rectangle>,
    pub prev: Rectangle,
    pub next: Rectangle,
    pub month: Rectangle,
    pub weekdays: Rectangle,
    /// The days shown, with their cells.
    pub days: Vec<(NaiveDate, Rectangle)>,
    pub time: Option<Rectangle>,
    /// Hour −, hour +, minute −, minute +.
    pub steps: Vec<(PickerHit, Rectangle)>,
    pub remove: Option<Rectangle>,
    pub cancel: Rectangle,
    pub ok: Rectangle,
}

pub struct DateTimePicker<A> {
    pub title: String,
    pub date: NaiveDate,
    /// None: a day (all day).
    pub time: Option<NaiveTime>,
    /// The first day of the month shown.
    pub month: NaiveDate,
    pub quick: Vec<(String, NaiveDateTime)>,
    pub removable: bool,
    pub ok_label: String,
    /// What OK does, for the app.
    pub action: A,
    pressed: Option<PickerHit>,
}

impl<A> DateTimePicker<A> {
    pub fn new(title: impl Into<String>, date: NaiveDate, time: Option<NaiveTime>, action: A) -> DateTimePicker<A> {
        DateTimePicker { title: title.into(), date, time, month: calendar::month_start(date), quick: Vec::new(),
                         removable: false, ok_label: "OK".into(), action, pressed: None }
    }

    /// Quick choices, as chips above the month.
    pub fn with_quick(mut self, quick: Vec<(String, NaiveDateTime)>) -> Self {
        self.quick = quick;
        self
    }

    /// With a Remove button (a reminder to take away).
    pub fn removable(mut self, removable: bool) -> Self {
        self.removable = removable;
        self
    }

    pub fn ok_label(mut self, label: impl Into<String>) -> Self {
        self.ok_label = label.into();
        self
    }

    /// The day and time chosen (midnight for a day).
    pub fn value(&self) -> NaiveDateTime {
        self.date.and_time(self.time.unwrap_or(NaiveTime::MIN))
    }

    /// The quick choices of a reminder, from `now`: in an hour, this evening at 20:00 (if
    /// before 19:00), tomorrow at 09:00, next Monday at 09:00.
    pub fn reminder_choices(now: NaiveDateTime) -> Vec<(String, NaiveDateTime)> {
        let today = now.date();
        let at = |d: NaiveDate, h: u32| d.and_hms_opt(h, 0, 0).unwrap_or(now);
        let in_hour = now + Duration::hours(1);
        let in_hour = in_hour.with_minute(in_hour.minute() / 5 * 5).and_then(|t| t.with_second(0)).unwrap_or(in_hour);
        let mut out = vec![("In 1 hour".to_string(), in_hour)];
        if now.hour() < 19 {
            out.push(("Tonight 20:00".to_string(), at(today, 20)));
        }
        let tomorrow = today.succ_opt().unwrap_or(today);
        out.push(("Tomorrow 09:00".to_string(), at(tomorrow, 9)));
        let monday = today + Duration::days(7 - today.weekday().num_days_from_monday() as i64);
        out.push(("Next Monday".to_string(), at(monday, 9)));
        out
    }

    // The quick choices' chips, `widths` wide, in rows filling `inner`.
    fn quick_rows(widths: &[i32], inner: Rectangle) -> Vec<Rectangle> {
        let mut rects = Vec::new();
        let (mut x, mut y) = (inner.min.x, inner.min.y);
        for &w in widths {
            if x + w > inner.max.x && x > inner.min.x {
                x = inner.min.x;
                y += px(CHIP_H) + px(GAP);
            }
            rects.push(rect![x, y, x + w, y + px(CHIP_H)]);
            x += w + px(GAP);
        }
        rects
    }

    pub fn rects(&self, fonts: &mut Fonts, place: Rectangle) -> PickerRects {
        let style = sans(64);
        let widths: Vec<i32> = self.quick.iter().map(|(label, _)| text_width(fonts, &style, label) + px(56.0)).collect();
        self.layout(&widths, place)
    }

    // `rects`, the quick choices' chips `quick` wide. It fits in `place`: in one column (the
    // month's rows shorter if need be) or, in landscape, two.
    fn layout(&self, quick: &[i32], place: Rectangle) -> PickerRects {
        let pad = px(PAD);
        let margin = px(16.0);
        let room = place.height() as i32 - 2 * margin;
        let weeks = calendar::month_grid(self.month).len() as i32;
        let time_h = if self.time.is_some() { px(TIME_H) } else { px(GAP) };
        let bottom = px(GAP) + px(BUTTON_H) + pad;
        let grid = |row_h: i32| px(NAV_H) + px(WEEKDAYS_H) + weeks * row_h;
        // One column, as on a portrait screen.
        let w = (place.width() as i32 - 2 * px(32.0)).min(px(MAX_W));
        let quick_h = Self::quick_height(quick, w - 2 * pad);
        let h = pad + px(TITLE_H) + quick_h + grid(px(ROW_H)) + time_h + bottom;
        let wide = place.width() > place.height();
        if h <= room || !wide {
            let row_h = Self::row_height(room - (h - weeks * px(ROW_H)), weeks);
            return self.one_column(quick, place, w, row_h);
        }
        // Landscape, too short for it (a reminder in Notes turned sideways): the title, the
        // quick choices and the time on the left, the month on the right, the buttons under both.
        let w = (place.width() as i32 - 2 * px(32.0)).min(px(MAX_W_WIDE));
        let inner_w = w - 2 * pad;
        let col_w = (inner_w - pad) / 2;
        let quick_h = Self::quick_height(quick, col_w);
        let left = px(TITLE_H) + quick_h + time_h;
        let fixed = pad + bottom;
        let row_h = Self::row_height(room - fixed - grid(0), weeks);
        let h = fixed + left.max(grid(row_h));
        let c = place.center();
        let top = (c.y - h / 2).max(place.min.y + margin);
        let card = rect![c.x - w / 2, top, c.x + w / 2, top + h];
        let (x0, x1) = (card.min.x + pad, card.max.x - pad);
        let (lx1, rx0) = (x0 + col_w, x1 - col_w);
        let y0 = card.min.y + pad;
        let title = rect![x0, y0, lx1, y0 + px(TITLE_H) - px(16.0)];
        let quick = Self::quick_rows(quick, rect![x0, y0 + px(TITLE_H), lx1, y0 + px(TITLE_H) + 10_000]);
        let (time, steps) = self.time_row(x0, lx1, y0 + px(TITLE_H) + quick_h);
        let (prev, next, month, weekdays, days) = self.month_grid(rx0, x1, y0, row_h);
        let by = card.max.y - pad - px(BUTTON_H);
        let (remove, cancel, ok) = self.buttons(x0, x1, by);
        PickerRects { card, title, quick, prev, next, month, weekdays, days, time, steps, remove, cancel, ok }
    }

    // The rows of the month: as tall as they're meant to be, shorter where there's no room
    // (never under two thirds).
    fn row_height(room: i32, weeks: i32) -> i32 {
        (room / weeks.max(1)).clamp(px(ROW_H) * 2 / 3, px(ROW_H))
    }

    fn quick_height(quick: &[i32], inner_w: i32) -> i32 {
        Self::quick_rows(quick, rect![0, 0, inner_w, 10_000]).last().map_or(0, |r| r.max.y + px(GAP) + px(8.0))
    }

    fn one_column(&self, quick_w: &[i32], place: Rectangle, w: i32, row_h: i32) -> PickerRects {
        let pad = px(PAD);
        let inner_w = w - 2 * pad;
        let quick_h = Self::quick_height(quick_w, inner_w);
        let weeks = calendar::month_grid(self.month).len() as i32;
        let h = pad + px(TITLE_H) + quick_h + px(NAV_H) + px(WEEKDAYS_H) + weeks * row_h
                + if self.time.is_some() { px(TIME_H) } else { px(GAP) } + px(GAP) + px(BUTTON_H) + pad;
        let c = place.center();
        let top = (c.y - h / 2).max(place.min.y + px(16.0));
        let card = rect![c.x - w / 2, top, c.x + w / 2, top + h];
        let x0 = card.min.x + pad;
        let x1 = card.max.x - pad;
        let title = rect![x0, card.min.y + pad, x1, card.min.y + pad + px(TITLE_H) - px(16.0)];
        let mut y = card.min.y + pad + px(TITLE_H);
        let quick = Self::quick_rows(quick_w, rect![x0, y, x1, y + 10_000]);
        y += quick_h;
        let (prev, next, month, weekdays, days) = self.month_grid(x0, x1, y, row_h);
        y += px(NAV_H) + px(WEEKDAYS_H) + weeks * row_h;
        let (time, steps) = self.time_row(x0, x1, y);
        y += if self.time.is_some() { px(TIME_H) } else { px(GAP) };
        let (remove, cancel, ok) = self.buttons(x0, x1, y + px(GAP));
        PickerRects { card, title, quick, prev, next, month, weekdays, days, time, steps, remove, cancel, ok }
    }

    #[allow(clippy::type_complexity)]
    fn month_grid(&self, x0: i32, x1: i32, y: i32, row_h: i32)
                  -> (Rectangle, Rectangle, Rectangle, Rectangle, Vec<(NaiveDate, Rectangle)>) {
        let nav = rect![x0, y, x1, y + px(NAV_H)];
        let b = px(NAV_H);
        let prev = rect![nav.min.x, nav.min.y, nav.min.x + b, nav.max.y];
        let next = rect![nav.max.x - b, nav.min.y, nav.max.x, nav.max.y];
        let month = rect![prev.max.x, nav.min.y, next.min.x, nav.max.y];
        let weekdays = rect![x0, nav.max.y, x1, nav.max.y + px(WEEKDAYS_H)];
        let y = weekdays.max.y;
        let inner_w = x1 - x0;
        let mut days = Vec::new();
        for (row, week) in calendar::month_grid(self.month).iter().enumerate() {
            for (col, day) in week.iter().enumerate() {
                let cx0 = x0 + inner_w * col as i32 / 7;
                let cx1 = x0 + inner_w * (col as i32 + 1) / 7;
                let cy0 = y + row as i32 * row_h;
                days.push((*day, rect![cx0, cy0, cx1, cy0 + row_h]));
            }
        }
        (prev, next, month, weekdays, days)
    }

    // [−] HH [+]  :  [−] MM [+], centered between `x0` and `x1`, closer together when narrow.
    fn time_row(&self, x0: i32, x1: i32, y: i32) -> (Option<Rectangle>, Vec<(PickerHit, Rectangle)>) {
        if self.time.is_none() {
            return (None, Vec::new());
        }
        let r = rect![x0, y + px(GAP), x1, y + px(TIME_H)];
        let s = px(88.0);
        let cy = r.center().y;
        let (mut digits, mut colon) = (px(120.0), px(70.0));
        let natural = 4 * s + 2 * digits + colon;
        if natural > r.width() as i32 {
            let spare = (r.width() as i32 - 4 * s).max(0);
            digits = spare * 120 / 310;
            colon = spare - 2 * digits;
        }
        let group = 2 * s + digits;
        let total = 2 * group + colon;
        let gx = r.center().x - total / 2;
        let mk = |x: i32| rect![x, cy - s / 2, x + s, cy + s / 2];
        let steps = vec![
            (PickerHit::Hour(-1), mk(gx)),
            (PickerHit::Hour(1), mk(gx + s + digits)),
            (PickerHit::Minute(-5), mk(gx + group + colon)),
            (PickerHit::Minute(5), mk(gx + group + colon + s + digits)),
        ];
        (Some(r), steps)
    }

    fn buttons(&self, x0: i32, x1: i32, by: i32) -> (Option<Rectangle>, Rectangle, Rectangle) {
        let bw = px(250.0);
        let ok = rect![x1 - bw, by, x1, by + px(BUTTON_H)];
        let cancel = rect![ok.min.x - px(24.0) - bw, by, ok.min.x - px(24.0), by + px(BUTTON_H)];
        let remove = self.removable.then(|| rect![x0, by, x0 + bw, by + px(BUTTON_H)]);
        (remove, cancel, ok)
    }

    pub fn hit(&self, pt: Point, fonts: &mut Fonts, place: Rectangle) -> PickerHit {
        let r = self.rects(fonts, place);
        if !r.card.includes(pt) {
            return PickerHit::Outside;
        }
        if let Some(i) = r.quick.iter().position(|q| q.includes(pt)) {
            return PickerHit::Quick(i);
        }
        if r.prev.includes(pt) {
            return PickerHit::PrevMonth;
        }
        if r.next.includes(pt) {
            return PickerHit::NextMonth;
        }
        if let Some((d, _)) = r.days.iter().find(|(_, c)| c.includes(pt)) {
            return PickerHit::Day(*d);
        }
        if let Some((h, _)) = r.steps.iter().find(|(_, c)| c.includes(pt)) {
            return *h;
        }
        if r.remove.is_some_and(|b| b.includes(pt)) {
            return PickerHit::Remove;
        }
        if r.cancel.includes(pt) {
            return PickerHit::Cancel;
        }
        if r.ok.includes(pt) {
            return PickerHit::Ok;
        }
        PickerHit::Inside
    }

    /// Changes the state for a hit that does (a day, a month, the time, a quick choice).
    /// Returns whether it did: the card is to be drawn again.
    pub fn apply(&mut self, hit: PickerHit) -> bool {
        match hit {
            PickerHit::PrevMonth => self.month = calendar::add_months(self.month, -1),
            PickerHit::NextMonth => self.month = calendar::add_months(self.month, 1),
            PickerHit::Day(d) => {
                self.date = d;
                self.month = calendar::month_start(d);
            },
            PickerHit::Hour(n) => if let Some(t) = self.time {
                self.time = Some(t.overflowing_add_signed(Duration::hours(n as i64)).0);
            },
            PickerHit::Minute(n) => if let Some(t) = self.time {
                // To the next multiple of 5 first.
                let m = t.minute() as i32;
                let target = if m % 5 != 0 { if n > 0 { m + 5 - m % 5 } else { m - m % 5 } } else { m + n };
                let hours = target.div_euclid(60);
                let t = t.with_minute(target.rem_euclid(60) as u32).unwrap_or(t);
                self.time = Some(t.overflowing_add_signed(Duration::hours(hours as i64)).0);
            },
            PickerHit::Quick(i) => {
                let Some(&(_, at)) = self.quick.get(i) else { return false };
                self.date = at.date();
                self.month = calendar::month_start(at.date());
                if self.time.is_some() {
                    self.time = Some(at.time());
                }
            },
            _ => return false,
        }
        true
    }

    /// The finger went down: a button or a step is drawn pressed. The rectangle to refresh.
    pub fn press(&mut self, pt: Point, fonts: &mut Fonts, place: Rectangle) -> Option<Rectangle> {
        let hit = self.hit(pt, fonts, place);
        let r = self.rects(fonts, place);
        let rect = match hit {
            PickerHit::Ok => r.ok,
            PickerHit::Cancel => r.cancel,
            PickerHit::Remove => r.remove?,
            PickerHit::Hour(_) | PickerHit::Minute(_) => r.steps.iter().find(|(h, _)| *h == hit)?.1,
            _ => return None,
        };
        self.pressed = Some(hit);
        Some(rect)
    }

    pub fn release(&mut self, fonts: &mut Fonts, place: Rectangle) -> Option<Rectangle> {
        let hit = self.pressed.take()?;
        let r = self.rects(fonts, place);
        match hit {
            PickerHit::Ok => Some(r.ok),
            PickerHit::Cancel => Some(r.cancel),
            PickerHit::Remove => r.remove,
            _ => r.steps.iter().find(|(h, _)| *h == hit).map(|s| s.1),
        }
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, place: Rectangle) {
        let r = self.rects(fonts, place);
        draw_card(fb, &r.card, px(32.0));
        draw_label(fb, fonts, &bold(84), &self.title, &r.title, r.title.min.x, BLACK);

        let chosen = self.value();
        for (i, q) in r.quick.iter().enumerate() {
            let on = self.quick[i].1.date() == chosen.date()
                     && (self.time.is_none() || self.quick[i].1.time() == chosen.time());
            if on {
                rounded(fb, q, q.height() as i32 / 2, BLACK, None);
            } else {
                outline(fb, q, q.height() as i32 / 2, px(2.5), GRAY07);
            }
            draw_centered(fb, fonts, &sans(64), &self.quick[i].0, q, if on { WHITE } else { BLACK });
        }

        draw_icon(fb, "chevron-left", px(54.0), r.prev.center(), BLACK);
        draw_icon(fb, "chevron-right", px(54.0), r.next.center(), BLACK);
        let label = self.month.format("%B %Y").to_string();
        let span = format!("  ·  {}", calendar::lunar::month_span(self.month));
        let (st, sub) = (bold(72), sans(52));
        let (w1, w2) = (text_width(fonts, &st, &label), text_width(fonts, &sub, &span));
        // Too wide (a narrow column): from the left of its place, the lunar months cut short.
        let x = (r.month.center().x - (w1 + w2) / 2).max(r.month.min.x);
        draw_label(fb, fonts, &st, &label, &r.month, x, BLACK);
        draw_label(fb, fonts, &sub, &span, &r.month, x + w1, GRAY06);

        let wd = sans(56);
        for (i, name) in WEEKDAYS.iter().enumerate() {
            let w = r.weekdays.width() as i32;
            let cell = rect![r.weekdays.min.x + w * i as i32 / 7, r.weekdays.min.y,
                             r.weekdays.min.x + w * (i as i32 + 1) / 7, r.weekdays.max.y];
            draw_centered(fb, fonts, &wd, name, &cell, GRAY06);
        }
        let today = Local::now().date_naive();
        let num = sans(70);
        let num_bold = bold(70);
        let small = sans(44);
        for (day, cell) in &r.days {
            let inside = day.month() == self.month.month();
            let selected = *day == self.date;
            let pill = rect![cell.min.x + px(6.0), cell.min.y + px(4.0), cell.max.x - px(6.0), cell.max.y - px(4.0)];
            if selected {
                rounded(fb, &pill, px(18.0), BLACK, None);
            } else if *day == today {
                outline(fb, &pill, px(18.0), px(3.0), BLACK);
            }
            let fg = if selected { WHITE } else if inside { BLACK } else { GRAY10 };
            let top = rect![cell.min.x, cell.min.y + px(6.0), cell.max.x, cell.min.y + px(60.0)];
            draw_centered(fb, fonts, if *day == today { &num_bold } else { &num }, &day.day().to_string(), &top, fg);
            let l = LunarDate::from_solar(*day);
            let lunar = if l.day == 1 { l.short() } else { l.day.to_string() };
            let bottom = rect![cell.min.x, cell.min.y + px(56.0), cell.max.x, cell.max.y - px(6.0)];
            let lf = if selected { GRAY13 } else if inside { GRAY07 } else { GRAY10 };
            draw_centered(fb, fonts, &small, &lunar, &bottom, lf);
        }

        if let (Some(row), Some(t)) = (r.time, self.time) {
            for (hit, b) in &r.steps {
                let pressed = self.pressed == Some(*hit);
                rounded(fb, b, b.height() as i32 / 2, if pressed { BLACK } else { WHITE }, None);
                outline(fb, b, b.height() as i32 / 2, px(2.5), BLACK);
                let icon = if matches!(hit, PickerHit::Hour(-1) | PickerHit::Minute(-5)) { "minus" } else { "plus" };
                draw_icon(fb, icon, px(46.0), b.center(), if pressed { WHITE } else { BLACK });
            }
            let big = bold(110);
            let hour = rect![r.steps[0].1.max.x, row.min.y, r.steps[1].1.min.x, row.max.y];
            let minute = rect![r.steps[2].1.max.x, row.min.y, r.steps[3].1.min.x, row.max.y];
            let colon = rect![r.steps[1].1.max.x, row.min.y, r.steps[2].1.min.x, row.max.y];
            draw_centered(fb, fonts, &big, &format!("{:02}", t.hour()), &hour, BLACK);
            draw_centered(fb, fonts, &big, ":", &colon, BLACK);
            draw_centered(fb, fonts, &big, &format!("{:02}", t.minute()), &minute, BLACK);
        }

        if let Some(b) = r.remove {
            draw_button(fb, fonts, &b, "Remove", false, self.pressed == Some(PickerHit::Remove), true);
        }
        draw_button(fb, fonts, &r.cancel, "Cancel", false, self.pressed == Some(PickerHit::Cancel), true);
        draw_button(fb, fonts, &r.ok, &self.ok_label, true, self.pressed == Some(PickerHit::Ok), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_quick() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let mut p = DateTimePicker::new("t", d, NaiveTime::from_hms_opt(23, 57, 0), ());
        assert!(p.apply(PickerHit::Minute(5)));
        assert_eq!(p.time, NaiveTime::from_hms_opt(0, 0, 0));
        p.apply(PickerHit::Minute(-5));
        assert_eq!(p.time, NaiveTime::from_hms_opt(23, 55, 0));
        p.apply(PickerHit::Hour(1));
        assert_eq!(p.time, NaiveTime::from_hms_opt(0, 55, 0));
        p.apply(PickerHit::NextMonth);
        assert_eq!(p.month, NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
        let now = d.and_hms_opt(10, 7, 0).unwrap();
        let q = DateTimePicker::<()>::reminder_choices(now);
        assert_eq!(q[0].1, d.and_hms_opt(11, 5, 0).unwrap());
        // 2026-12-12 is a Saturday: next Monday is the 14th.
        assert_eq!(q.last().unwrap().1, NaiveDate::from_ymd_opt(2026, 12, 14).unwrap().and_hms_opt(9, 0, 0).unwrap());
        p.quick = q;
        p.apply(PickerHit::Quick(2));
        assert_eq!(p.value(), NaiveDate::from_ymd_opt(2026, 12, 13).unwrap().and_hms_opt(9, 0, 0).unwrap());
    }

    // Every part inside the card, the card on the screen, the month clear of the time and
    // the buttons: Oasis 3 and Voyage, portrait and landscape, a month of 6 weeks, a reminder
    // (quick choices, time, Remove).
    #[test]
    fn fits_the_screen() {
        let d = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        assert_eq!(calendar::month_grid(calendar::month_start(d)).len(), 6);
        let now = d.and_hms_opt(10, 0, 0).unwrap();
        let p = DateTimePicker::new("Remind me", d, NaiveTime::from_hms_opt(9, 0, 0), ())
                    .with_quick(DateTimePicker::<()>::reminder_choices(now)).removable(true);
        let widths = vec![px(330.0), px(380.0), px(400.0), px(370.0)];
        let inside = |outer: &Rectangle, r: &Rectangle| outer.contains(r);
        for (w, h) in [(1264, 1680), (1680, 1264), (1072, 1448), (1448, 1072)] {
            let place = rect![0, 0, w, h];
            let r = p.layout(&widths, place);
            assert!(inside(&place, &r.card), "{}x{}: {:?}", w, h, r.card);
            let mut parts = vec![r.title, r.prev, r.next, r.month, r.weekdays, r.cancel, r.ok, r.time.unwrap()];
            parts.extend(r.quick.iter().copied());
            parts.extend(r.days.iter().map(|d| d.1));
            parts.extend(r.steps.iter().map(|s| s.1));
            parts.extend(r.remove);
            for part in &parts {
                assert!(inside(&r.card, part), "{}x{}: {:?} out of {:?}", w, h, part, r.card);
            }
            let mut month = r.weekdays;
            r.days.iter().for_each(|d| month.absorb(&d.1));
            for other in r.steps.iter().map(|s| s.1).chain([r.cancel, r.ok, r.remove.unwrap()]).chain(r.quick.iter().copied()) {
                assert!(!month.overlaps(&other), "{}x{}: {:?} over the month", w, h, other);
            }
            for pair in r.steps.windows(2) {
                assert!(pair[0].1.max.x < pair[1].1.min.x);
            }
            assert!(!r.cancel.overlaps(&r.remove.unwrap()) && !r.cancel.overlaps(&r.ok));
            // Portrait: one column, the month's rows as tall as ever.
            if h > w {
                assert_eq!(r.days[0].1.height() as i32, px(ROW_H));
            }
        }
    }
}
