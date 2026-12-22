//! The calendars and their events, in one JSON file shared by the apps: Calendar edits them,
//! Notes adds the reminders of its notes, every app's shell shows the reminders that are due
//! ([`crate::reminders`]). On the Kindle `/var/local/calendar/data/calendar.json` (ext3, still
//! there in USB drive mode); `$TITOS_CALENDAR` to put it elsewhere (the emulators).
//!
//! ```json
//! {"version": 1,
//!  "calendars": [{"id": "local", "summary": "Titos", "provider": "local"},
//!                {"id": "notes", "summary": "Notes", "provider": "local"}],
//!  "events": [{"id": "…", "iCalUID": "…@titos", "calendarId": "local", "summary": "…", …}]}
//! ```
//!
//! Written in one piece (a temporary file renamed): a reader never sees half of it. Only one
//! app runs at a time (`titos.sh` starts the next when one quits), so there are no two writers.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use anyhow::{Context, Error};
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use crate::event::{Event, Occurrence, Status};

pub const KINDLE_PATH: &str = "/var/local/calendar/data/calendar.json";
pub const PATH_ENV: &str = "TITOS_CALENDAR";
pub const VERSION: u32 = 1;
/// The calendar of the events made on the Kindle.
pub const LOCAL: &str = "local";
/// The calendar of the notes' reminders.
pub const NOTES: &str = "notes";

/// `$TITOS_CALENDAR`; on the Kindle (Titos or Calendar installed) [`KINDLE_PATH`]; else
/// `calendar-data/calendar.json` here.
pub fn default_path() -> PathBuf {
    if let Some(path) = std::env::var_os(PATH_ENV).filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    if Path::new("/var/local/titos").is_dir() || Path::new("/var/local/calendar").is_dir() {
        return PathBuf::from(KINDLE_PATH);
    }
    PathBuf::from("calendar-data/calendar.json")
}

/// A calendar: Titos' own, or one of a server's (Google's), followed by sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarInfo {
    pub id: String,
    pub summary: String,
    /// `local`, or the provider that syncs it (`google`).
    #[serde(default = "local_provider")]
    pub provider: String,
    /// The server's id of the calendar (`primary`, an address).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
    /// Google's `nextSyncToken`: the next sync asks only for what changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

fn local_provider() -> String {
    LOCAL.to_string()
}

impl CalendarInfo {
    pub fn local(id: &str, summary: &str) -> CalendarInfo {
        CalendarInfo { id: id.into(), summary: summary.into(), provider: local_provider(),
                       remote_id: None, sync_token: None, time_zone: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreFile {
    pub version: u32,
    #[serde(default)]
    pub calendars: Vec<CalendarInfo>,
    #[serde(default)]
    pub events: Vec<Event>,
}

impl Default for StoreFile {
    fn default() -> StoreFile {
        StoreFile {
            version: VERSION,
            calendars: vec![CalendarInfo::local(LOCAL, "Titos"), CalendarInfo::local(NOTES, "Notes")],
            events: Vec::new(),
        }
    }
}

pub struct Store {
    pub path: PathBuf,
    pub file: StoreFile,
    /// Why the file at `path` couldn't be read: `save` then refuses to replace it.
    unreadable: Option<String>,
}

impl Store {
    /// The store at `path`, empty if there's no file yet.
    pub fn open(path: &Path) -> Result<Store, Error> {
        let file = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("can't parse {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoreFile::default(),
            Err(e) => return Err(Error::new(e).context(format!("can't read {}", path.display()))),
        };
        Ok(Store { path: path.to_path_buf(), file, unreadable: None })
    }

    /// An empty store that saves to `path`.
    pub fn empty(path: &Path) -> Store {
        Store { path: path.to_path_buf(), file: StoreFile::default(), unreadable: None }
    }

    /// The store at `path`, or, when the file is there but can't be read (an I/O error, bad
    /// JSON), an empty store that won't save over it: the events stay in the file for another
    /// try or for rescue.
    pub fn open_or_keep(path: &Path) -> Store {
        Store::open(path).unwrap_or_else(|e| {
            let why = format!("{:#}", e);
            eprintln!("Can't read the calendar: {}.", why);
            Store { path: path.to_path_buf(), file: StoreFile::default(), unreadable: Some(why) }
        })
    }

    /// Why the calendar's file couldn't be read, if it couldn't.
    pub fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    pub fn save(&self) -> Result<(), Error> {
        if let Some(why) = &self.unreadable {
            return Err(Error::msg(format!("the calendar couldn't be read ({}): not saving over it", why)));
        }
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
        }
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp = self.path.with_file_name(format!(".{}.tmp", name));
        {
            let mut f = fs::File::create(&tmp).with_context(|| format!("can't create {}", tmp.display()))?;
            f.write_all(&serde_json::to_vec_pretty(&self.file)?)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, &self.path).with_context(|| format!("can't write {}", self.path.display()))?;
        Ok(())
    }

    pub fn calendar(&self, id: &str) -> Option<&CalendarInfo> {
        self.file.calendars.iter().find(|c| c.id == id)
    }

    pub fn get(&self, id: &str) -> Option<&Event> {
        self.file.events.iter().find(|e| e.id == id && e.status != Status::Cancelled)
    }

    /// The events not deleted.
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.file.events.iter().filter(|e| e.status != Status::Cancelled)
    }

    /// Adds `event` or replaces the one with its id: marked changed (`updated`, `sequence`,
    /// `dirty`) for the next sync.
    pub fn upsert(&mut self, mut event: Event) {
        event.updated = Utc::now();
        event.dirty = true;
        if self.calendar(&event.calendar_id).is_none() {
            let summary = if event.calendar_id == NOTES { "Notes" } else { event.calendar_id.as_str() };
            self.file.calendars.push(CalendarInfo::local(&event.calendar_id, summary));
        }
        match self.file.events.iter_mut().find(|e| e.id == event.id) {
            Some(old) => {
                event.sequence = old.sequence + 1;
                event.remote = event.remote.take().or(old.remote.take());
                *old = event;
            },
            None => self.file.events.push(event),
        }
    }

    /// Deletes an event: gone at once if no server has it, else kept as cancelled until the
    /// next sync tells the server.
    pub fn delete(&mut self, id: &str) {
        let Some(i) = self.file.events.iter().position(|e| e.id == id) else { return };
        if self.file.events[i].remote.is_some() {
            let e = &mut self.file.events[i];
            e.status = Status::Cancelled;
            e.updated = Utc::now();
            e.dirty = true;
        } else {
            self.file.events.remove(i);
        }
    }

    /// Takes back an `upsert` or a `delete` that couldn't be saved: the event `id` is `old`
    /// again, or not there. Not a change: `updated`, `sequence` and `dirty` stay `old`'s, a
    /// sync has nothing new to send.
    pub fn restore(&mut self, id: &str, old: Option<Event>) {
        let at = self.file.events.iter().position(|e| e.id == id);
        match (at, old) {
            (Some(i), Some(old)) => self.file.events[i] = old,
            (Some(i), None) => { self.file.events.remove(i); },
            (None, Some(old)) => self.file.events.push(old),
            (None, None) => (),
        }
    }

    /// The reminder of a note (`notes:<file name>`), if it has one.
    pub fn by_source(&self, url: &str) -> Option<&Event> {
        self.events().find(|e| e.source.as_ref().is_some_and(|s| s.url == url))
    }

    /// Every occurrence overlapping the days `from` to `to` (exclusive), all-day ones first
    /// on a day, then by time.
    pub fn occurrences(&self, from: NaiveDate, to: NaiveDate) -> Vec<(&Event, Occurrence)> {
        let mut out: Vec<(&Event, Occurrence)> = self.events()
            .flat_map(|e| e.occurrences(from, to).into_iter().map(move |o| (e, o)))
            .collect();
        out.sort_by(|a, b| (a.1.start.date(), !a.1.all_day, a.1.start, &a.0.summary)
                           .cmp(&(b.1.start.date(), !b.1.all_day, b.1.start, &b.0.summary)));
        out
    }

    /// The occurrences on one day (an all-day event of several days on each of them).
    pub fn on_day(&self, day: NaiveDate) -> Vec<(&Event, Occurrence)> {
        self.occurrences(day, day.succ_opt().unwrap_or(day))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventTime, Remote};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn unreadable_file_is_not_saved_over() {
        let dir = std::env::temp_dir().join(format!("titos-calendar-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("calendar.json");
        fs::write(&path, b"{ not json").unwrap();
        let mut store = Store::open_or_keep(&path);
        assert!(store.unreadable().is_some());
        store.upsert(Event::new(LOCAL, "A", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 13))));
        assert!(store.save().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
        // No file yet: a new calendar, saved.
        let fresh = dir.join("new.json");
        let store = Store::open_or_keep(&fresh);
        assert!(store.unreadable().is_none());
        store.save().unwrap();
        assert!(fresh.exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_open_delete() {
        let dir = std::env::temp_dir().join(format!("titos-calendar-store-{}", std::process::id()));
        let path = dir.join("sub/calendar.json");
        let mut store = Store::open(&path).unwrap();
        assert!(store.calendar(LOCAL).is_some() && store.calendar(NOTES).is_some());
        let e = Event::new(LOCAL, "A", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 13)));
        let id = e.id.clone();
        store.upsert(e.clone());
        let mut synced = Event::new(LOCAL, "B", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 13)));
        synced.remote = Some(Remote { provider: "google".into(), id: "x".into(), etag: "1".into(), synced: Utc::now() });
        let synced_id = synced.id.clone();
        store.upsert(synced);
        store.save().unwrap();

        let mut back = Store::open(&path).unwrap();
        assert_eq!(back.on_day(d(2026, 12, 12)).len(), 2);
        let mut changed = back.get(&id).unwrap().clone();
        changed.summary = "A2".into();
        back.upsert(changed);
        assert_eq!(back.get(&id).unwrap().sequence, 1);
        back.delete(&id);
        back.delete(&synced_id);
        // The synced one stays, cancelled, until the server knows.
        assert_eq!(back.file.events.len(), 1);
        assert!(back.get(&synced_id).is_none());
        assert!(back.on_day(d(2026, 12, 12)).is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn restore_is_not_a_change() {
        let mut store = Store::empty(Path::new("calendar.json"));
        let mut e = Event::new(LOCAL, "A", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 13)));
        // As a sync left it.
        e.remote = Some(Remote { provider: "google".into(), id: "x".into(), etag: "1".into(), synced: Utc::now() });
        e.sequence = 3;
        store.file.events.push(e.clone());
        let mut changed = e.clone();
        changed.summary = "B".into();
        store.upsert(changed);
        store.restore(&e.id, Some(e.clone()));
        assert_eq!(store.file.events, [e.clone()]);
        store.delete(&e.id);
        store.restore(&e.id, Some(e.clone()));
        assert_eq!(store.file.events, [e.clone()]);
        // One that wasn't there goes, without a trace.
        store.restore(&e.id, None);
        assert!(store.file.events.is_empty());
        store.restore(&e.id, Some(e.clone()));
        assert_eq!(store.file.events, [e]);
    }
}
