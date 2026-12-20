# Calendar, reminders and Google

Calendar (`apps/calendar`) shows the month with the Vietnamese lunar calendar, a quote a day
and the events; Notes sets reminders on notes; every app shows the reminders that are due.
The data and the logic are in `crates/calendar` (package `titos-calendar`, crate `calendar`),
which draws nothing and knows nothing about the Kindle, so a Google sync is one more module.

## 1. Pieces

| Where | What |
|---|---|
| `crates/calendar/src/lunar.rs` | Solar ↔ lunar (Hồ Ngọc Đức's algorithm, UTC+7), leap months, Can Chi, the 24 solar terms, holidays and days off. |
| `crates/calendar/src/quotes.rs` | The quote of a day (proverbs, old thinkers); `quotes.txt` next to the data replaces the list. |
| `crates/calendar/src/event.rs` | `Event`: Google Calendar's `Event` resource, field for field; RRULE and lunar recurrences. |
| `crates/calendar/src/store.rs` | The shared JSON file and its calendars. |
| `crates/calendar/src/reminders.rs` | Which reminders are due since the last check, by any app. |
| `crates/calendar/src/ics.rs` | iCalendar import and export (Google's Settings → Import & export). |
| `crates/calendar/src/sync.rs` | Two-way sync against a `Provider` trait; tested with a server in memory. |
| `crates/ui/src/picker.rs` | The date and time picker (Calendar's events, Notes' reminders). |
| `crates/ui/src/reminders.rs` | At each minute tick the app shell (and Titos) shows the due reminders, until tapped. |

## 2. The file

`/var/local/calendar/data/calendar.json` on the Kindle (ext3: there in USB drive mode, kept by
deploys and by Settings → Backup); `$TITOS_CALENDAR` elsewhere (the emulators share
`apps/calendar/emulator-data/calendar.json`). One app runs at a time, so one writer; written to a
temporary file and renamed.

```json
{"version": 1,
 "calendars": [{"id": "local", "summary": "Titos", "provider": "local"},
               {"id": "notes", "summary": "Notes", "provider": "local"}],
 "events": [{
   "id": "18f062e417e781170000fcd668ba", "iCalUID": "18f062e417e781170000fcd668ba@titos",
   "calendarId": "local", "status": "confirmed", "summary": "Tiệc Giáng sinh",
   "start": {"dateTime": "2026-12-24T19:00:00+07:00"}, "end": {"dateTime": "2026-12-24T21:00:00+07:00"},
   "recurrence": ["RRULE:FREQ=YEARLY"],
   "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": 15}]},
   "created": "…", "updated": "…", "sequence": 0, "dirty": true}]}
```

A note's reminder is an event of the `notes` calendar with `"source": {"title": "<note title>",
"url": "notes:<file name>"}` and one popup reminder at its start. A lunar recurrence is
`"extendedProperties": {"private": {"titos.lunar": "yearly"}}` (or `monthly`), on the lunar day
and month of `start`.

## 3. Mapping onto Google Calendar API v3

Everything except Titos' three fields goes to Google as it is:

| Titos | Google | Notes |
|---|---|---|
| `id` | `id` | lowercase hex, a valid client-chosen id (base32hex, 5–1024): inserts can send it, so a retry after a lost answer doesn't make a duplicate. |
| `iCalUID`, `summary`, `description`, `location`, `status`, `sequence` | same | |
| `start` / `end` | same | `date` for all day (end exclusive), else `dateTime` with its offset; `timeZone` is optional. |
| `recurrence` | same | Titos follows FREQ, INTERVAL, COUNT, UNTIL, BYDAY (weekly) and EXDATE; it keeps the other parts as they came. |
| `reminders` | same | `popup` reminders are shown on the Kindle; `email` ones only by Google. |
| `source` | same | the note of a reminder. |
| `extendedProperties.private["titos.lunar"]` | same | Google keeps it but doesn't repeat the event: on Google it is one event. To see it repeat there, Titos would have to write the next years' occurrences as single events (a choice for the sync, not made yet). |
| `calendarId` | – | which calendar of the file; a Google calendar gets its own entry (`provider: "google"`, `remoteId`, `syncToken`). |
| `remote` | – | `{provider, id, etag, synced}`: the server's copy. |
| `dirty` | – | changed here since the last sync. |

Deleting an event that a server has keeps it as `status: cancelled` (a tombstone) until the next
sync deletes it there too.

### Sync (`sync::sync`)

1. **Pull** `GET calendars/{id}/events?syncToken=…&showDeleted=true` (every page; the first time,
   without a token, the full list). `410 Gone` → `SyncError::TokenExpired`: list everything
   again. Each event replaces the local one, unless the local one is `dirty` and `updated` later:
   then ours wins and is pushed. Deleted on Google: deleted here.
2. **Push** each `dirty` event: `POST` (new), `PUT` with `If-Match: <etag>` (changed; `412` →
   `SyncError::Conflict`, left for the next sync, which pulls Google's copy first), `DELETE`
   (tombstones, then gone here).
3. Keep `nextSyncToken` in the calendar's entry.

A Google provider implements the four calls of `sync::Provider`; the rest is written and tested.

### Notes' reminders on Google

Two choices, both possible with this model:
- the `notes` calendar synced to a Google calendar "Titos Notes" (events, as they are now);
- or Google Tasks (`tasks/v1`: `title`, `notes`, `due`, `status`): a second provider mapping
  `summary` → `title`, the note's link → `notes`, `start` → `due`. Tasks has no time of day in
  `due` (dates only), which is why events are the default.

### Authorization

The Kindle has no browser for OAuth: **OAuth 2.0 for TV and limited-input devices**. Calendar
shows a code and `google.com/device`; one types it on a phone; Calendar polls the token endpoint
and keeps the refresh token in `/var/local/calendar/google.json` (never in `calendar.json`,
never on `/mnt/us`, which the PC sees). Scope: `https://www.googleapis.com/auth/calendar.events`
(and `…/calendar.readonly` to list the calendars). Requests go as the apps' others do: through the
system's `curl` (`ui::ai`, TLS out of the apps), after `ui::net::ensure_online` (Wi-Fi back on).

## 4. Reminders on the Kindle

- Every app on the ui crate and Titos check at each minute tick (`ui::reminders::due_messages`):
  the due reminders since the last check, whoever made it (`reminders.last` next to the file),
  so a reminder is shown once, by whichever app runs. The notification stays until tapped.
- Asleep or off, the Kindle doesn't tick: a reminder missed is shown on waking, marked
  "(missed)", up to 12 hours late. Waking the Kindle for a reminder (an RTC alarm through
  powerd) isn't done: see `docs/device` before trying, the watchdog must never be armed.

## 5. iCalendar

⋮ → Import reads every `.ics` in `/mnt/us/calendar` (Google: Settings → Import & export →
Export, unzip, copy over USB); events already there (same `iCalUID`) are updated, not doubled.
⋮ → Export writes `/mnt/us/calendar/titos-calendar.ics`, which Google imports. Lunar recurrences
travel as `X-TITOS-LUNAR`, a note's link as `X-TITOS-SOURCE` (other calendars ignore them).
