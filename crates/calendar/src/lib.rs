//! Calendar data for Titos and its apps, without drawing:
//! - [`lunar`]: the Vietnamese lunar calendar (âm lịch), Can Chi, solar terms, holidays;
//! - [`quotes`]: a quote for each day (danh ngôn);
//! - [`event`]: events as Google Calendar's `Event` resource (iCalendar's VEVENT), their
//!   recurrences (RRULE, and lunar ones) and reminders;
//! - [`store`]: the calendars' JSON file shared by the apps (Calendar, Notes' reminders);
//! - [`reminders`]: which reminders are due, checked by every app's shell each minute;
//! - [`ics`]: iCalendar files, to and from Google Calendar and the others;
//! - [`sync`]: two-way sync with a server, written against a `Provider` trait (Google next).
//!
//! docs/calendar.md tells how it maps onto Google Calendar.

pub mod lunar;
pub mod quotes;
pub mod event;
pub mod store;
pub mod reminders;
pub mod ics;
pub mod sync;

pub use chrono;

use chrono::{Datelike, Duration, NaiveDate};

/// The first day of the month of `date`.
pub fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

/// The first day of the month `months` after (before, if negative) the month of `date`.
pub fn add_months(date: NaiveDate, months: i32) -> NaiveDate {
    let m = date.year() * 12 + date.month0() as i32 + months;
    NaiveDate::from_ymd_opt(m.div_euclid(12), m.rem_euclid(12) as u32 + 1, 1).unwrap_or(date)
}

/// The weeks (Monday first, as in Vietnam) that show the month of `date`: 4 to 6 rows of
/// seven days, the days of the months around included.
pub fn month_grid(date: NaiveDate) -> Vec<[NaiveDate; 7]> {
    let first = month_start(date);
    let next = add_months(first, 1);
    let mut day = first - Duration::days(first.weekday().num_days_from_monday() as i64);
    let mut weeks = Vec::new();
    while day < next {
        let mut week = [day; 7];
        for (i, d) in week.iter_mut().enumerate() {
            *d = day + Duration::days(i as i64);
        }
        weeks.push(week);
        day += Duration::days(7);
    }
    weeks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        // December 2026 starts on a Tuesday.
        let g = month_grid(d(2026, 12, 12));
        assert_eq!(g.len(), 5);
        assert_eq!(g[0][0], d(2026, 11, 30));
        assert_eq!(g[4][6], d(2027, 1, 3));
        // February 2027 starts on a Monday and has four weeks.
        assert_eq!(month_grid(d(2027, 2, 10)).len(), 4);
        assert_eq!(add_months(d(2026, 12, 12), 1), d(2027, 1, 1));
        assert_eq!(add_months(d(2026, 1, 31), -1), d(2025, 12, 1));
    }
}
