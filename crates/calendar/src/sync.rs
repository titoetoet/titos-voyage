//! Two-way sync of a calendar with a server, written against [`Provider`] so that Google
//! Calendar (or CalDAV) is one more implementation of it; nothing here knows about HTTP.
//!
//! A Google provider maps the calls one to one onto Calendar API v3:
//!
//! | [`Provider`]     | Google Calendar API v3                                         |
//! |------------------|----------------------------------------------------------------|
//! | `list_changes`   | `GET calendars/{id}/events?syncToken=…&showDeleted=true` (all pages; without a token: the full list, `singleEvents=false`); `410 Gone` → [`SyncError::TokenExpired`] |
//! | `insert`         | `POST calendars/{id}/events` (body: the [`Event`] JSON minus Titos' fields; `id` may be sent as is) |
//! | `update`         | `PUT calendars/{id}/events/{eventId}` with `If-Match: <etag>`; `412` → [`SyncError::Conflict`] |
//! | `delete`         | `DELETE calendars/{id}/events/{eventId}` with `If-Match`        |
//!
//! Authorization is OAuth 2.0 for TV and limited-input devices (the Kindle shows a code to
//! type at google.com/device), scope `https://www.googleapis.com/auth/calendar.events`; the
//! refresh token is kept outside the calendar's file (see docs/calendar.md).
//!
//! [`sync`] does, for one calendar:
//! 1. pull: the server's changes since the last sync token; each replaces the local copy,
//!    unless the local one changed too (`dirty`) and later (`updated`): then the local one
//!    wins and is pushed. Deleted on the server: deleted here (unless changed here).
//! 2. push: every local change: new events inserted, changed ones updated (a conflict
//!    leaves the event for the next sync, which pulls the server's copy first), deleted
//!    ones (tombstones) deleted on the server, then for good here.
//! 3. the new sync token is kept; the store is saved by the caller.

use anyhow::Error;
use chrono::Utc;
use crate::event::{Event, Remote, Status};
use crate::store::{CalendarInfo, Store};

#[derive(Debug)]
pub enum SyncError {
    /// The sync token is too old: list everything again.
    TokenExpired,
    /// The event changed on the server since its etag.
    Conflict,
    /// Network, authorization, the server…
    Other(Error),
}

impl From<Error> for SyncError {
    fn from(e: Error) -> SyncError {
        SyncError::Other(e)
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::TokenExpired => write!(f, "the sync token expired"),
            SyncError::Conflict => write!(f, "changed on the server"),
            SyncError::Other(e) => write!(f, "{:#}", e),
        }
    }
}

/// What changed on the server.
#[derive(Debug, Clone, Default)]
pub struct RemoteChanges {
    /// With `remote` set (id, etag); `status: cancelled` for the deleted ones.
    pub events: Vec<Event>,
    pub next_sync_token: Option<String>,
}

/// A calendar server.
pub trait Provider {
    /// `google`: the `provider` of the calendars and events it syncs.
    fn name(&self) -> &str;
    /// Changes since `calendar.sync_token` (everything without one).
    fn list_changes(&mut self, calendar: &CalendarInfo) -> Result<RemoteChanges, SyncError>;
    /// Adds an event; returns it as the server keeps it (with `remote`).
    fn insert(&mut self, calendar: &CalendarInfo, event: &Event) -> Result<Event, SyncError>;
    /// Replaces an event (its `remote.etag` must still be the server's).
    fn update(&mut self, calendar: &CalendarInfo, event: &Event) -> Result<Event, SyncError>;
    fn delete(&mut self, calendar: &CalendarInfo, event: &Event) -> Result<(), SyncError>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub pulled: usize,
    pub pushed: usize,
    pub deleted: usize,
    /// Left for the next sync.
    pub conflicts: usize,
}

fn same(a: &Event, b: &Event) -> bool {
    match (&a.remote, &b.remote) {
        (Some(ra), Some(rb)) if ra.id == rb.id => true,
        _ => a.ical_uid == b.ical_uid,
    }
}

/// Syncs the calendar `calendar_id` of `store` with `provider` (see the module's doc).
pub fn sync(store: &mut Store, calendar_id: &str, provider: &mut dyn Provider) -> Result<SyncReport, SyncError> {
    let mut report = SyncReport::default();
    let Some(mut calendar) = store.calendar(calendar_id).cloned() else {
        return Err(SyncError::Other(Error::msg(format!("no calendar {}", calendar_id))));
    };

    // 1. Pull.
    let changes = match provider.list_changes(&calendar) {
        Err(SyncError::TokenExpired) => {
            calendar.sync_token = None;
            provider.list_changes(&calendar)?
        },
        other => other?,
    };
    for mut remote in changes.events {
        remote.calendar_id = calendar_id.to_string();
        remote.dirty = false;
        let local = store.file.events.iter().position(|e| e.calendar_id == calendar_id && same(e, &remote));
        match local {
            Some(i) if store.file.events[i].dirty && store.file.events[i].updated >= remote.updated => {
                // Changed here later: ours wins, with the server's etag to overwrite its copy.
                let ours = &mut store.file.events[i];
                ours.remote = remote.remote.clone();
            },
            Some(i) if remote.status == Status::Cancelled => {
                store.file.events.remove(i);
                report.pulled += 1;
            },
            Some(i) => {
                remote.id = store.file.events[i].id.clone();
                store.file.events[i] = remote;
                report.pulled += 1;
            },
            None if remote.status == Status::Cancelled => (),
            None => {
                store.file.events.push(remote);
                report.pulled += 1;
            },
        }
    }

    // 2. Push.
    let dirty: Vec<String> = store.file.events.iter()
        .filter(|e| e.calendar_id == calendar_id && e.dirty)
        .map(|e| e.id.clone())
        .collect();
    for id in dirty {
        let Some(i) = store.file.events.iter().position(|e| e.id == id) else { continue };
        let event = store.file.events[i].clone();
        let result = match (&event.remote, event.status) {
            (Some(_), Status::Cancelled) => provider.delete(&calendar, &event).map(|_| None),
            (None, Status::Cancelled) => Ok(None),
            (None, _) => provider.insert(&calendar, &event).map(Some),
            (Some(_), _) => provider.update(&calendar, &event).map(Some),
        };
        match result {
            Ok(None) => {
                store.file.events.retain(|e| e.id != id);
                report.deleted += 1;
            },
            Ok(Some(saved)) => {
                let e = &mut store.file.events[i];
                e.remote = saved.remote.or_else(|| e.remote.clone()).map(|r| Remote { synced: Utc::now(), ..r });
                e.dirty = false;
                report.pushed += 1;
            },
            Err(SyncError::Conflict) => report.conflicts += 1,
            Err(e) => return Err(e),
        }
    }

    // 3. The token.
    if let Some(c) = store.file.calendars.iter_mut().find(|c| c.id == calendar_id) {
        c.sync_token = changes.next_sync_token.or(calendar.sync_token);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use chrono::{Duration, NaiveDate};
    use crate::event::EventTime;

    /// A server in memory: events by id, a version counter as etag and sync token.
    #[derive(Default)]
    struct Memory {
        events: BTreeMap<String, Event>,
        version: u64,
        changed_at: BTreeMap<String, u64>,
    }

    impl Memory {
        fn touch(&mut self, mut e: Event) -> Event {
            self.version += 1;
            let id = e.remote.as_ref().map(|r| r.id.clone()).unwrap_or_else(|| format!("g{}", self.version));
            e.remote = Some(Remote { provider: "memory".into(), id: id.clone(), etag: self.version.to_string(), synced: Utc::now() });
            e.dirty = false;
            self.changed_at.insert(id.clone(), self.version);
            self.events.insert(id, e.clone());
            e
        }

        /// A change made on the server (from a phone).
        fn edit_elsewhere(&mut self, id: &str, summary: &str) {
            let mut e = self.events[id].clone();
            e.summary = summary.into();
            e.updated = Utc::now() + Duration::seconds(5);
            self.touch(e);
        }
    }

    impl Provider for Memory {
        fn name(&self) -> &str {
            "memory"
        }

        fn list_changes(&mut self, calendar: &CalendarInfo) -> Result<RemoteChanges, SyncError> {
            let since: u64 = calendar.sync_token.as_deref().and_then(|t| t.parse().ok()).unwrap_or(0);
            let events = self.events.iter()
                .filter(|(id, _)| self.changed_at[*id] > since)
                .map(|(_, e)| e.clone())
                .collect();
            Ok(RemoteChanges { events, next_sync_token: Some(self.version.to_string()) })
        }

        fn insert(&mut self, _: &CalendarInfo, event: &Event) -> Result<Event, SyncError> {
            let mut e = event.clone();
            e.remote = None;
            Ok(self.touch(e))
        }

        fn update(&mut self, _: &CalendarInfo, event: &Event) -> Result<Event, SyncError> {
            let r = event.remote.as_ref().unwrap();
            if self.events[&r.id].remote.as_ref().unwrap().etag != r.etag {
                return Err(SyncError::Conflict);
            }
            Ok(self.touch(event.clone()))
        }

        fn delete(&mut self, _: &CalendarInfo, event: &Event) -> Result<(), SyncError> {
            let mut e = event.clone();
            e.status = Status::Cancelled;
            self.touch(e);
            Ok(())
        }
    }

    fn day_event(store: &mut Store, summary: &str) -> String {
        let d = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let e = Event::new("local", summary, EventTime::day(d), EventTime::day(d.succ_opt().unwrap()));
        let id = e.id.clone();
        store.upsert(e);
        id
    }

    #[test]
    fn both_ways() {
        let mut server = Memory::default();
        let mut store = Store::empty(std::path::Path::new("/nonexistent/calendar.json"));
        let a = day_event(&mut store, "A");
        let b = day_event(&mut store, "B");

        // First sync: both go up.
        let r = sync(&mut store, "local", &mut server).unwrap();
        assert_eq!((r.pushed, r.pulled), (2, 0));
        assert!(store.file.events.iter().all(|e| !e.dirty && e.remote.is_some()));
        assert_eq!(server.events.len(), 2);

        // Changed on the phone: comes down. Deleted here: goes up, then gone here.
        let ga = store.get(&a).unwrap().remote.clone().unwrap().id;
        server.edit_elsewhere(&ga, "A from phone");
        store.delete(&b);
        let r = sync(&mut store, "local", &mut server).unwrap();
        assert_eq!((r.pulled, r.deleted), (1, 1));
        assert_eq!(store.get(&a).unwrap().summary, "A from phone");
        assert_eq!(store.file.events.len(), 1);

        // Nothing changed: nothing moves.
        let r = sync(&mut store, "local", &mut server).unwrap();
        assert_eq!(r, SyncReport::default());

        // Changed on both sides, here later: ours goes up over the server's.
        server.edit_elsewhere(&ga, "phone");
        let mut ours = store.get(&a).unwrap().clone();
        ours.summary = "kindle".into();
        store.upsert(ours);
        store.file.events[0].updated = Utc::now() + Duration::seconds(60);
        let r = sync(&mut store, "local", &mut server).unwrap();
        assert_eq!(r.pushed, 1);
        assert_eq!(server.events[&ga].summary, "kindle");
    }
}
