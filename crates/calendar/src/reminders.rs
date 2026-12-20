//! The reminders that are due: what every app's shell (and Titos) checks at each minute tick,
//! to show them on the screen.
//!
//! A reminder `minutes` before an occurrence is due at `start − minutes`. [`Checker::check`]
//! returns those due since the previous check, which `reminders.last` next to the calendar's
//! file keeps: the apps take turns (one quits, the next starts), so a reminder is shown once,
//! by whichever runs. While the Kindle is off or asleep (suspended: no ticks), a reminder is
//! missed; at the next check it's shown late, unless it's older than [`LATE_LIMIT`].

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use chrono::{Duration, NaiveDateTime};
use crate::store::Store;

/// Older than that, a missed reminder isn't shown any more.
pub const LATE_LIMIT: Duration = Duration::hours(12);
const STATE_FILE: &str = "reminders.last";
const TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub event_id: String,
    pub summary: String,
    pub start: NaiveDateTime,
    pub all_day: bool,
    pub minutes: i64,
    /// The time it was due at.
    pub at: NaiveDateTime,
    /// The note it reminds of (`notes:<file name>`).
    pub note_file: Option<String>,
}

impl Due {
    /// What the notification says: "Reminder · 09:00 Meeting", "Reminder · Today: Tết".
    pub fn message(&self, now: NaiveDateTime) -> String {
        let when = if self.all_day {
            match (self.start.date() - now.date()).num_days() {
                0 => "Today".to_string(),
                1 => "Tomorrow".to_string(),
                n if n > 1 => self.start.format("%a %-d %b").to_string(),
                _ => "Today".to_string(),
            }
        } else if self.start.date() == now.date() {
            self.start.format("%H:%M").to_string()
        } else {
            self.start.format("%a %-d %b, %H:%M").to_string()
        };
        // A day's reminder is at midnight: seen on waking, it isn't late.
        let late = if !self.all_day && now - self.at > Duration::minutes(5) { " (missed)" } else { "" };
        format!("Reminder · {}: {}{}", when, self.summary, late)
    }
}

/// The reminders of `store` due after `since`, up to `now` included, oldest first.
pub fn due(store: &Store, since: NaiveDateTime, now: NaiveDateTime) -> Vec<Due> {
    let mut out = Vec::new();
    for event in store.events() {
        for minutes in event.reminders.popup_minutes() {
            let before = Duration::minutes(minutes);
            let (from, to) = ((since + before).date(), (now + before).date().succ_opt().unwrap_or((now + before).date()));
            for o in event.occurrences(from, to) {
                let at = o.start - before;
                if at > since && at <= now {
                    out.push(Due { event_id: event.id.clone(), summary: event.summary.clone(), start: o.start,
                                   all_day: o.all_day, minutes, at, note_file: event.note_file().map(String::from) });
                }
            }
        }
    }
    out.sort_by_key(|d| d.at);
    out
}

/// Checks the calendar's file at each tick, reading it again only when it changed.
pub struct Checker {
    path: PathBuf,
    state: PathBuf,
    cached: Option<(SystemTime, Store)>,
}

impl Checker {
    pub fn new(path: &Path) -> Checker {
        let state = path.with_file_name(STATE_FILE);
        Checker { path: path.to_path_buf(), state, cached: None }
    }

    /// For the calendar at [`crate::store::default_path`].
    pub fn shared() -> Checker {
        Checker::new(&crate::store::default_path())
    }

    fn last_check(&self) -> Option<NaiveDateTime> {
        let text = fs::read_to_string(&self.state).ok()?;
        NaiveDateTime::parse_from_str(text.trim(), TIME_FORMAT).ok()
    }

    /// The reminders due since the last check (by any app), up to `now`. Nothing without a
    /// calendar file (and nothing written then).
    pub fn check(&mut self, now: NaiveDateTime) -> Vec<Due> {
        let Ok(modified) = fs::metadata(&self.path).and_then(|m| m.modified()) else {
            return Vec::new();
        };
        if self.cached.as_ref().is_none_or(|(t, _)| *t != modified) {
            match Store::open(&self.path) {
                Ok(store) => self.cached = Some((modified, store)),
                Err(e) => {
                    eprintln!("Can't read the calendar: {:#}.", e);
                    return Vec::new();
                },
            }
        }
        let mut since = self.last_check().unwrap_or(now - Duration::minutes(1));
        // The clock went back (set by hand, or by the network after a start at 1970).
        if since > now {
            since = now - Duration::minutes(1);
        }
        // A day's reminder (due at midnight, or the evening before) isn't late while the day
        // lasts: looked for further back than `LATE_LIMIT`, which is for the timed ones.
        since = since.max(now - Duration::hours(48));
        fs::write(&self.state, now.format(TIME_FORMAT).to_string()).ok();
        let Some((_, store)) = self.cached.as_ref() else { return Vec::new() };
        let mut found = due(store, since, now);
        found.retain(|d| d.at > now - LATE_LIMIT || (d.all_day && d.start.date() >= now.date()));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use crate::event::{Event, EventTime, Reminders, Repeat};
    use crate::store::LOCAL;

    fn at(y: i32, m: u32, day: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, day).unwrap().and_hms_opt(h, min, 0).unwrap()
    }

    #[test]
    fn due_once() {
        let dir = std::env::temp_dir().join(format!("titos-calendar-reminders-{}", std::process::id()));
        let path = dir.join("calendar.json");
        let mut store = Store::empty(&path);
        let start = at(2026, 12, 12, 9, 0);
        let mut e = Event::new(LOCAL, "Họp", EventTime::local(start), EventTime::local(start + Duration::hours(1)));
        e.reminders = Reminders::popup(15);
        e.set_repeat(Repeat::Daily);
        store.upsert(e);
        store.save().unwrap();

        let mut checker = Checker::new(&path);
        assert!(checker.check(at(2026, 12, 12, 8, 40)).is_empty());
        let due = checker.check(at(2026, 12, 12, 8, 45));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].start, start);
        assert_eq!(due[0].message(at(2026, 12, 12, 8, 45)), "Reminder · 09:00: Họp");
        // Shown once, whichever app checks next.
        assert!(Checker::new(&path).check(at(2026, 12, 12, 8, 46)).is_empty());
        // Asleep all night: the next day's is shown on waking, late.
        let due = checker.check(at(2026, 12, 13, 10, 0));
        assert_eq!(due.len(), 1);
        assert!(due[0].message(at(2026, 12, 13, 10, 0)).ends_with("(missed)"));
        fs::remove_dir_all(&dir).ok();
    }
}
