//! The reminders that are due: what every app's shell (and Titos) checks at each minute tick,
//! to show them on the screen.
//!
//! A reminder `minutes` before an occurrence is due at `start − minutes`. [`Checker::check`]
//! returns those due since the previous check, which `reminders.last` next to the calendar's
//! file keeps: the apps take turns (one quits, the next starts), so a reminder is shown once,
//! by whichever runs. While the Kindle is off or asleep (suspended: no ticks), a reminder is
//! missed; at the next check it's shown late, unless it's older than [`LATE_LIMIT`].
//!
//! `reminders.last` isn't written at every check (once a minute, by every app, on the
//! Kindle's flash): the time of the last check stays in memory, and goes to the file, in one
//! piece, when a reminder was due (it's shown: the next app must not show it again) and
//! every [`PERSIST_EVERY`] otherwise. An app that starts looks back to what the file says, a
//! few minutes too far at most: nothing was due there, or the file would say so; and an event
//! written since with a reminder time already past is left out (it was written after that
//! time: no missed reminder). Nothing is read or written while no event has a reminder.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use chrono::{Duration, NaiveDateTime};
use crate::store::Store;

/// Older than that, a missed reminder isn't shown any more.
pub const LATE_LIMIT: Duration = Duration::hours(12);
/// How old `reminders.last` may get while nothing is due: how far back an app that starts
/// looks, at most, for what an event added since may have missed.
pub const PERSIST_EVERY: Duration = Duration::minutes(10);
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

// Whether the event of `d` was last written after the time `d` was due at.
fn written_after(store: &Store, d: &Due) -> bool {
    store.events().find(|e| e.id == d.event_id)
         .is_some_and(|e| e.updated.with_timezone(&chrono::Local).naive_local() > d.at)
}

/// Checks the calendar's file at each tick, reading it again only when it changed.
pub struct Checker {
    path: PathBuf,
    state: PathBuf,
    // The calendar as last read, and whether any of its events has a reminder to show.
    cached: Option<(SystemTime, Store, bool)>,
    // The last check, by this app.
    last: Option<NaiveDateTime>,
    // What this app last wrote to (or found in) the state file.
    persisted: Option<NaiveDateTime>,
}

impl Checker {
    pub fn new(path: &Path) -> Checker {
        let state = path.with_file_name(STATE_FILE);
        Checker { path: path.to_path_buf(), state, cached: None, last: None, persisted: None }
    }

    /// For the calendar at [`crate::store::default_path`].
    pub fn shared() -> Checker {
        Checker::new(&crate::store::default_path())
    }

    // The last check an app wrote down.
    fn saved_check(&self) -> Option<NaiveDateTime> {
        let text = fs::read_to_string(&self.state).ok()?;
        NaiveDateTime::parse_from_str(text.trim(), TIME_FORMAT).ok()
    }

    // In one piece (a temporary file renamed, as the calendar's): another app reading it
    // never finds half a date, which would make it show the last day's reminders again.
    fn persist(&mut self, now: NaiveDateTime) {
        let tmp = self.state.with_file_name(format!(".{}.tmp", STATE_FILE));
        let written = fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(now.format(TIME_FORMAT).to_string().as_bytes())?;
            f.sync_all()
        }).and_then(|_| fs::rename(&tmp, &self.state));
        match written {
            Ok(()) => self.persisted = Some(now),
            Err(e) => {
                eprintln!("Can't write {}: {}.", self.state.display(), e);
                fs::remove_file(&tmp).ok();
            },
        }
    }

    /// The reminders due since the last check (by any app), up to `now`. Nothing without a
    /// calendar file (and nothing written then).
    pub fn check(&mut self, now: NaiveDateTime) -> Vec<Due> {
        let Ok(modified) = fs::metadata(&self.path).and_then(|m| m.modified()) else {
            return Vec::new();
        };
        if self.cached.as_ref().is_none_or(|(t, _, _)| *t != modified) {
            match Store::open(&self.path) {
                Ok(store) => {
                    let reminds = store.events().any(|e| e.reminders.popup_minutes().next().is_some());
                    self.cached = Some((modified, store, reminds));
                },
                Err(e) => {
                    eprintln!("Can't read the calendar: {:#}.", e);
                    return Vec::new();
                },
            }
        }
        let Some((_, store, reminds)) = self.cached.as_ref() else { return Vec::new() };
        // Nothing to remind of: nothing to look for, read or write. A reminder added later
        // is looked for from this check on.
        if !reminds {
            self.last = Some(now);
            return Vec::new();
        }
        // Since the latest check: this app's, or another's (one that runs beside it, as
        // Audiobooks in the background, or ran in between).
        let saved = self.saved_check();
        let mut since = match (self.last, saved) {
            (Some(mine), Some(theirs)) => mine.max(theirs),
            (mine, theirs) => mine.or(theirs).unwrap_or(now - Duration::minutes(1)),
        };
        // The clock went back (set by hand, or by the network after a start at 1970).
        let clock_went_back = since > now;
        if clock_went_back {
            since = now - Duration::minutes(1);
        }
        // A day's reminder (due at midnight, or the evening before) isn't late while the day
        // lasts: looked for further back than `LATE_LIMIT`, which is for the timed ones.
        since = since.max(now - Duration::hours(48));
        let mut found = due(store, since, now);
        // What this app didn't check itself, it takes from the file, which may be up to
        // `PERSIST_EVERY` behind the app before: a reminder already past when its event was
        // written (added or edited since, with a time gone by) is no missed one, that app
        // would not have shown it either.
        let mine = self.last;
        found.retain(|d| mine.is_some_and(|t| d.at > t) || !written_after(store, d));
        self.last = Some(now);
        // Written when it matters: something is shown (never twice), the file is missing,
        // ahead of the clock or getting old.
        let stale = saved.is_none_or(|t| t > now || now - t >= PERSIST_EVERY);
        if !found.is_empty() || clock_went_back || stale {
            self.persist(now);
        }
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
        store.file.events[0].updated = chrono::DateTime::<chrono::Utc>::UNIX_EPOCH;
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

    fn calendar(name: &str, reminder: Option<i64>) -> (PathBuf, PathBuf, NaiveDateTime) {
        let dir = std::env::temp_dir().join(format!("titos-calendar-reminders-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&dir).ok();
        let path = dir.join("calendar.json");
        let mut store = Store::empty(&path);
        let start = at(2026, 12, 12, 9, 0);
        let mut e = Event::new(LOCAL, "Họp", EventTime::local(start), EventTime::local(start + Duration::hours(1)));
        if let Some(minutes) = reminder {
            e.reminders = Reminders::popup(minutes);
        }
        store.upsert(e);
        written_at(&mut store, at(2026, 12, 1, 12, 0));
        store.save().unwrap();
        (dir, path, start)
    }

    // The events of `store` as if written at `time` (local), not when the test runs.
    fn written_at(store: &mut Store, time: NaiveDateTime) {
        use chrono::TimeZone;
        let time = chrono::Local.from_local_datetime(&time).earliest().unwrap().with_timezone(&chrono::Utc);
        for e in store.file.events.iter_mut() {
            e.updated = time;
        }
    }

    // The state file is minutes behind the app that quit. An event that app wrote with a
    // reminder time already past isn't a missed reminder for the app that starts; one that
    // was due while nothing ran still is.
    #[test]
    fn written_past_its_time_is_not_missed() {
        let (dir, path, start) = calendar("written-late", Some(15));
        let mut first = Checker::new(&path);
        for m in 0..=8 {
            assert!(first.check(at(2026, 12, 12, 8, m)).is_empty());
        }
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:00:00"));
        // At 8:08:30, an event at 8:10 with a reminder 5 minutes before: due at 8:05.
        let mut store = Store::open(&path).unwrap();
        let soon = at(2026, 12, 12, 8, 10);
        let mut e = Event::new(LOCAL, "Soon", EventTime::local(soon), EventTime::local(start));
        e.reminders = Reminders::popup(5);
        store.upsert(e);
        written_at(&mut store, at(2026, 12, 12, 8, 8) + Duration::seconds(30));
        std::thread::sleep(std::time::Duration::from_millis(20));
        store.save().unwrap();
        // The app that wrote it doesn't show it, nor does the next one, which looks back
        // to 8:00; that one shows the 9:00 event's own reminder when it comes.
        assert!(first.check(at(2026, 12, 12, 8, 9)).is_empty());
        let mut next = Checker::new(&path);
        assert!(next.check(at(2026, 12, 12, 8, 9)).is_empty());
        let mut shown = Vec::new();
        for m in 10..=50 {
            shown.extend(next.check(at(2026, 12, 12, 8, m)));
        }
        assert_eq!(shown.iter().map(|d| d.summary.as_str()).collect::<Vec<_>>(), ["Họp"]);
        fs::remove_dir_all(&dir).ok();

        // Written before its time, due while no app ran: shown by the one that starts.
        let (dir, path, _) = calendar("written-early", Some(15));
        assert!(Checker::new(&path).check(at(2026, 12, 12, 8, 40)).is_empty());
        let due = Checker::new(&path).check(at(2026, 12, 12, 8, 55));
        assert_eq!(due.len(), 1);
        assert!(due[0].message(at(2026, 12, 12, 8, 55)).ends_with("(missed)"));
        fs::remove_dir_all(&dir).ok();
    }

    fn saved(path: &Path) -> Option<String> {
        fs::read_to_string(path.with_file_name(STATE_FILE)).ok()
    }

    // The state file isn't written at each check: when something was due, and now and then.
    #[test]
    fn state_written_when_it_matters() {
        let (dir, path, _) = calendar("writes", Some(15));
        let mut checker = Checker::new(&path);
        // The first check: there's no file yet.
        assert!(checker.check(at(2026, 12, 12, 8, 0)).is_empty());
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:00:00"));
        // The minutes after it: in memory.
        for m in 1..PERSIST_EVERY.num_minutes() as u32 {
            assert!(checker.check(at(2026, 12, 12, 8, m)).is_empty());
            assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:00:00"), "at 8:{:02}", m);
        }
        assert!(checker.check(at(2026, 12, 12, 8, 10)).is_empty());
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:10:00"));
        // Due: written at once, and nothing left of the temporary file.
        for m in 11..45 {
            assert!(checker.check(at(2026, 12, 12, 8, m)).is_empty());
        }
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:40:00"));
        assert_eq!(checker.check(at(2026, 12, 12, 8, 45)).len(), 1);
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:45:00"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).ok();
    }

    // An app quits (or is killed) between two writes of the state file and another starts:
    // a reminder is shown once, by one of them, whenever the restart falls.
    #[test]
    fn once_across_restarts() {
        for restart in 0..12u32 {
            let (dir, path, start) = calendar(&format!("restart-{}", restart), Some(15));
            let mut shown = Vec::new();
            let mut checker = Checker::new(&path);
            for m in 36..=50u32 {
                // The app that checked the minute before is gone.
                if m == 38 + restart {
                    checker = Checker::new(&path);
                }
                shown.extend(checker.check(at(2026, 12, 12, 8, m)));
            }
            assert_eq!(shown.len(), 1, "restart at 8:{}", 38 + restart);
            assert_eq!((shown[0].start, shown[0].at), (start, at(2026, 12, 12, 8, 45)));
            fs::remove_dir_all(&dir).ok();
        }
        // Nothing ran at the minute it was due (the next app was starting): the one that
        // starts shows it, though the file is minutes old.
        let (dir, path, _) = calendar("restart-late", Some(15));
        let mut first = Checker::new(&path);
        for m in 36..=44 {
            assert!(first.check(at(2026, 12, 12, 8, m)).is_empty());
        }
        assert_eq!(Checker::new(&path).check(at(2026, 12, 12, 8, 47)).len(), 1);
        assert!(Checker::new(&path).check(at(2026, 12, 12, 8, 48)).is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    // Two apps at once (Audiobooks playing behind another): shown by the first that checks.
    #[test]
    fn once_between_two_apps() {
        let (dir, path, _) = calendar("two-apps", Some(15));
        let (mut front, mut behind) = (Checker::new(&path), Checker::new(&path));
        let mut shown = 0;
        for m in 30..=50 {
            shown += front.check(at(2026, 12, 12, 8, m)).len();
            shown += behind.check(at(2026, 12, 12, 8, m)).len();
        }
        assert_eq!(shown, 1);
        fs::remove_dir_all(&dir).ok();
    }

    // No event with a reminder: no state file at all. One gets a reminder: looked for from
    // then on, not in the past.
    #[test]
    fn nothing_written_without_reminders() {
        let (dir, path, start) = calendar("none", None);
        let mut checker = Checker::new(&path);
        for m in 0..30 {
            assert!(checker.check(at(2026, 12, 12, 8, m)).is_empty());
        }
        assert_eq!(saved(&path), None);
        let mut store = Store::open(&path).unwrap();
        let mut e = Event::new(LOCAL, "Later", EventTime::local(start), EventTime::local(start + Duration::hours(1)));
        e.reminders = Reminders::popup(10);
        // An earlier one too, whose time is past: not brought back.
        let mut past = Event::new(LOCAL, "Past", EventTime::local(at(2026, 12, 12, 8, 20)), EventTime::local(start));
        past.reminders = Reminders::popup(10);
        store.upsert(e);
        store.upsert(past);
        // The file's time must change for the checker to read it again.
        std::thread::sleep(std::time::Duration::from_millis(20));
        store.save().unwrap();
        assert!(checker.check(at(2026, 12, 12, 8, 30)).is_empty());
        let mut shown = Vec::new();
        for m in 31..=55 {
            shown.extend(checker.check(at(2026, 12, 12, 8, m)));
        }
        assert_eq!(shown.iter().map(|d| d.summary.as_str()).collect::<Vec<_>>(), ["Later"]);
        fs::remove_dir_all(&dir).ok();
    }

    // The clock set back: the file, ahead of it, is written again.
    #[test]
    fn clock_set_back() {
        let (dir, path, _) = calendar("clock", Some(15));
        let mut checker = Checker::new(&path);
        assert!(checker.check(at(2026, 12, 14, 8, 0)).is_empty());
        assert!(Checker::new(&path).check(at(2026, 12, 12, 8, 30)).is_empty());
        assert_eq!(saved(&path).as_deref(), Some("2026-12-12T08:30:00"));
        assert_eq!(Checker::new(&path).check(at(2026, 12, 12, 8, 45)).len(), 1);
        fs::remove_dir_all(&dir).ok();
    }
}
