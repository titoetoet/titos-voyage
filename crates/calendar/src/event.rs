//! An event, shaped as Google Calendar's `Event` resource (API v3), which is iCalendar's
//! VEVENT (RFC 5545) in JSON: the same field names, so that a sync only has to copy them.
//!
//! | Field                | Google Calendar           | iCalendar         |
//! |----------------------|---------------------------|-------------------|
//! | `id`                 | `id` (base32hex, ≥ 5)     | –                 |
//! | `iCalUID`            | `iCalUID`                 | `UID`             |
//! | `summary`            | `summary`                 | `SUMMARY`         |
//! | `description`        | `description`             | `DESCRIPTION`     |
//! | `location`           | `location`                | `LOCATION`        |
//! | `start`, `end`       | `{date}` / `{dateTime, timeZone}`, end exclusive | `DTSTART`, `DTEND` |
//! | `recurrence`         | `["RRULE:…", "EXDATE:…"]` | `RRULE`, `EXDATE` |
//! | `reminders`          | `{useDefault, overrides: [{method, minutes}]}` | `VALARM` |
//! | `status`             | `confirmed`/`tentative`/`cancelled` | `STATUS` |
//! | `source`             | `{title, url}`            | –                 |
//! | `extendedProperties` | `{private, shared}`       | `X-` properties   |
//! | `created`, `updated`, `sequence` | same          | `CREATED`, `LAST-MODIFIED`, `SEQUENCE` |
//!
//! Titos' own, never sent: `calendarId` (which [`crate::store::CalendarInfo`]), `remote`
//! (the copy on a server: its id and etag) and `dirty` (changed since the last sync).
//!
//! Lunar recurrence, which neither Google nor iCalendar has, is the private extended
//! property `titos.lunar` = `yearly` or `monthly` (on the lunar day and month of `start`):
//! a server sees a single event, Titos repeats it.
//!
//! A reminder made in Notes is an event of the `notes` calendar whose `source.url` is
//! `notes:<file name>` (the note it reminds of), with one popup reminder at its start.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use chrono::{DateTime, Datelike, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime,
             TimeZone, Utc, Weekday};
use serde::{Deserialize, Serialize};
use crate::lunar::LunarDate;

/// The private extended property for a lunar recurrence.
pub const LUNAR_KEY: &str = "titos.lunar";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Confirmed,
    Tentative,
    /// Deleted: kept until the server knows (a tombstone).
    Cancelled,
}

/// A start or an end: a day for an all-day event (`end` the day after the last one), else an
/// instant with its offset, and the IANA zone it was made in when known.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTime {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_time: Option<DateTime<FixedOffset>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

impl EventTime {
    pub fn day(date: NaiveDate) -> EventTime {
        EventTime { date: Some(date), ..Default::default() }
    }

    /// A wall-clock time here (the Kindle's time zone).
    pub fn local(at: NaiveDateTime) -> EventTime {
        let dt = Local.from_local_datetime(&at).earliest()
                      .unwrap_or_else(|| Local.from_utc_datetime(&at));
        EventTime { date_time: Some(dt.fixed_offset()), ..Default::default() }
    }

    pub fn is_all_day(&self) -> bool {
        self.date_time.is_none() && self.date.is_some()
    }

    /// The wall-clock time here: midnight for a day.
    pub fn naive(&self) -> NaiveDateTime {
        match (self.date_time, self.date) {
            (Some(dt), _) => dt.with_timezone(&Local).naive_local(),
            (None, Some(d)) => d.and_time(NaiveTime::MIN),
            (None, None) => NaiveDateTime::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderOverride {
    /// `popup` (shown on the screen) or `email` (only a server sends those).
    pub method: String,
    /// Before the start; Google takes 0 to 40320 (four weeks).
    pub minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminders {
    /// The calendar's default reminders (a server's), not the overrides.
    #[serde(default)]
    pub use_default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<ReminderOverride>,
}

impl Reminders {
    pub fn popup(minutes: i64) -> Reminders {
        Reminders { use_default: false, overrides: vec![ReminderOverride { method: "popup".into(), minutes }] }
    }

    /// The minutes of the reminders shown on the screen.
    pub fn popup_minutes(&self) -> impl Iterator<Item = i64> + '_ {
        self.overrides.iter().filter(|o| o.method == "popup").map(|o| o.minutes)
    }
}

/// Where an event comes from: the note of a reminder (`notes:<file name>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ExtendedProperties {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub private: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shared: BTreeMap<String, String>,
}

impl ExtendedProperties {
    pub fn is_empty(&self) -> bool {
        self.private.is_empty() && self.shared.is_empty()
    }
}

/// The copy of an event on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
    /// `google`.
    pub provider: String,
    /// The server's id of the event.
    pub id: String,
    /// What the server answered last; sent back as `If-Match` so that a change made
    /// elsewhere isn't overwritten.
    pub etag: String,
    pub synced: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    #[serde(rename = "iCalUID")]
    pub ical_uid: String,
    pub calendar_id: String,
    #[serde(default)]
    pub status: Status,
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub location: String,
    pub start: EventTime,
    pub end: EventTime,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recurrence: Vec<String>,
    #[serde(default)]
    pub reminders: Reminders,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default, skip_serializing_if = "ExtendedProperties::is_empty")]
    pub extended_properties: ExtendedProperties,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    #[serde(default)]
    pub sequence: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<Remote>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
}

/// How an event repeats, as the apps offer it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    /// On the same lunar day every lunar month (mùng một, rằm).
    LunarMonthly,
    /// On the same lunar day and month every lunar year (giỗ, birthdays in âm lịch).
    LunarYearly,
}

impl Repeat {
    pub const ALL: [Repeat; 7] = [Repeat::Never, Repeat::Daily, Repeat::Weekly, Repeat::Monthly,
                                  Repeat::Yearly, Repeat::LunarMonthly, Repeat::LunarYearly];

    pub fn label(self) -> &'static str {
        match self {
            Repeat::Never => "Never",
            Repeat::Daily => "Every day",
            Repeat::Weekly => "Every week",
            Repeat::Monthly => "Every month",
            Repeat::Yearly => "Every year",
            Repeat::LunarMonthly => "Every lunar month",
            Repeat::LunarYearly => "Every lunar year",
        }
    }
}

/// A new id: lowercase hex (Google's ids are base32hex, `[0-9a-v]`, 5 to 1024 characters,
/// so it can be the server's id too), from the time, the process and a counter.
pub fn new_id() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = Utc::now().timestamp_nanos_opt().unwrap_or_default() as u64;
    let mut random = [0u8; 4];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        f.read_exact(&mut random).ok();
    }
    format!("{:016x}{:04x}{:08x}", nanos, COUNTER.fetch_add(1, Ordering::Relaxed) & 0xffff,
            u32::from_le_bytes(random) ^ std::process::id())
}

/// One time an event happens, in wall-clock time here (`end` exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
}

impl Event {
    /// A new event of `calendar_id`, from `start` to `end` (exclusive days for an all-day one).
    pub fn new(calendar_id: &str, summary: &str, start: EventTime, end: EventTime) -> Event {
        let id = new_id();
        let now = Utc::now();
        Event {
            ical_uid: format!("{}@titos", id),
            id,
            calendar_id: calendar_id.to_string(),
            status: Status::Confirmed,
            summary: summary.to_string(),
            description: String::new(),
            location: String::new(),
            start,
            end,
            recurrence: Vec::new(),
            reminders: Reminders::default(),
            source: None,
            extended_properties: ExtendedProperties::default(),
            created: now,
            updated: now,
            sequence: 0,
            remote: None,
            dirty: true,
        }
    }

    pub fn is_all_day(&self) -> bool {
        self.start.is_all_day()
    }

    pub fn duration(&self) -> Duration {
        (self.end.naive() - self.start.naive()).max(Duration::zero())
    }

    pub fn repeat(&self) -> Repeat {
        match self.extended_properties.private.get(LUNAR_KEY).map(String::as_str) {
            Some("yearly") => return Repeat::LunarYearly,
            Some("monthly") => return Repeat::LunarMonthly,
            _ => (),
        }
        match Rule::of(self).map(|r| (r.freq, r.interval, r.by_day.is_empty())) {
            Some((Freq::Daily, 1, true)) => Repeat::Daily,
            Some((Freq::Weekly, 1, true)) => Repeat::Weekly,
            Some((Freq::Monthly, 1, true)) => Repeat::Monthly,
            Some((Freq::Yearly, 1, true)) => Repeat::Yearly,
            // Something the apps don't make (every 2 weeks…): left as it is unless changed.
            Some(_) => Repeat::Weekly,
            None => Repeat::Never,
        }
    }

    /// Sets how it repeats (an RRULE, or the lunar property). EXDATEs go with the rule.
    pub fn set_repeat(&mut self, repeat: Repeat) {
        if repeat == self.repeat() {
            return;
        }
        self.recurrence.clear();
        self.extended_properties.private.remove(LUNAR_KEY);
        let rule = match repeat {
            Repeat::Never => None,
            Repeat::Daily => Some("RRULE:FREQ=DAILY"),
            Repeat::Weekly => Some("RRULE:FREQ=WEEKLY"),
            Repeat::Monthly => Some("RRULE:FREQ=MONTHLY"),
            Repeat::Yearly => Some("RRULE:FREQ=YEARLY"),
            Repeat::LunarMonthly => {
                self.extended_properties.private.insert(LUNAR_KEY.into(), "monthly".into());
                None
            },
            Repeat::LunarYearly => {
                self.extended_properties.private.insert(LUNAR_KEY.into(), "yearly".into());
                None
            },
        };
        self.recurrence.extend(rule.map(String::from));
    }

    /// The note a reminder is about: `notes:<file name>`.
    pub fn note_file(&self) -> Option<&str> {
        self.source.as_ref().and_then(|s| s.url.strip_prefix("notes:"))
    }

    /// The times it happens that overlap the days `from` to `to` (exclusive), in order.
    pub fn occurrences(&self, from: NaiveDate, to: NaiveDate) -> Vec<Occurrence> {
        if self.status == Status::Cancelled || from >= to {
            return Vec::new();
        }
        let first = self.start.naive();
        let duration = self.duration();
        let all_day = self.is_all_day();
        let range_start = from.and_time(NaiveTime::MIN);
        let range_end = to.and_time(NaiveTime::MIN);
        let make = |start: NaiveDateTime| Occurrence { start, end: start + duration, all_day };
        // Overlaps the range; an instant (no duration) is in it if it starts in it.
        let in_range = |o: &Occurrence| o.start < range_end && (o.end > range_start || o.start >= range_start);
        let excluded = exdates(&self.recurrence);
        let keep = |o: &Occurrence| in_range(o) && !excluded.contains(&o.start.date());

        let lunar = self.extended_properties.private.get(LUNAR_KEY).map(String::as_str);
        if let Some(kind @ ("yearly" | "monthly")) = lunar {
            let base = LunarDate::from_solar(first.date());
            let mut out = Vec::new();
            // Day by day from a bit before (a long event may start before the range).
            let back = duration.num_days().clamp(0, 366) as u64;
            let mut day = from.checked_sub_days(chrono::Days::new(back)).unwrap_or(from).max(first.date());
            while day < to {
                let l = LunarDate::from_solar(day);
                let wanted = base.day.min(if base.day == 30 && l.day == 29 { l.month_length() } else { 30 });
                let hit = l.day == wanted && (kind == "monthly" || (l.month == base.month && !l.leap));
                if hit {
                    let o = make(day.and_time(first.time()));
                    if keep(&o) {
                        out.push(o);
                    }
                }
                day = match day.succ_opt() { Some(d) => d, None => break };
            }
            return out;
        }

        let Some(rule) = Rule::of(self) else {
            let o = make(first);
            return if keep(&o) { vec![o] } else { Vec::new() };
        };
        let mut out = Vec::new();
        for (n, start) in rule.starts(first).enumerate() {
            if start >= range_end || rule.until.is_some_and(|u| start > u) {
                break;
            }
            if rule.count.is_some_and(|c| n as u64 >= c as u64) {
                break;
            }
            let o = make(start);
            if keep(&o) {
                out.push(o);
            }
        }
        out
    }
}

/// The days of the `EXDATE` lines.
fn exdates(recurrence: &[String]) -> Vec<NaiveDate> {
    recurrence.iter()
        .filter_map(|line| line.strip_prefix("EXDATE"))
        .filter_map(|rest| rest.split_once(':').map(|(_, v)| v))
        .flat_map(|values| values.split(','))
        // As DTSTART is read: 20261213T180000Z is the 14th at UTC+7.
        .filter_map(|v| parse_ical_time(v.trim()).map(|t| t.date())
            .or_else(|| NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d").ok()))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// The part of an RRULE that Titos follows: FREQ, INTERVAL, COUNT, UNTIL and, weekly, BYDAY.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: u32,
    pub count: Option<u32>,
    pub until: Option<NaiveDateTime>,
    pub by_day: Vec<Weekday>,
}

impl Rule {
    pub fn of(event: &Event) -> Option<Rule> {
        event.recurrence.iter().find_map(|line| line.strip_prefix("RRULE:")).and_then(Rule::parse)
    }

    pub fn parse(rule: &str) -> Option<Rule> {
        let mut freq = None;
        let mut r = Rule { freq: Freq::Daily, interval: 1, count: None, until: None, by_day: Vec::new() };
        for part in rule.split(';') {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => freq = Some(match value {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                }),
                "INTERVAL" => r.interval = value.parse().ok().filter(|&i| i > 0)?,
                "COUNT" => r.count = value.parse().ok(),
                "UNTIL" => r.until = parse_ical_time(value),
                "BYDAY" => r.by_day = value.split(',').filter_map(|d| match d.get(d.len().saturating_sub(2)..)? {
                    "MO" => Some(Weekday::Mon), "TU" => Some(Weekday::Tue), "WE" => Some(Weekday::Wed),
                    "TH" => Some(Weekday::Thu), "FR" => Some(Weekday::Fri), "SA" => Some(Weekday::Sat),
                    "SU" => Some(Weekday::Sun), _ => None,
                }).collect(),
                _ => (),
            }
        }
        r.freq = freq?;
        Some(r)
    }

    /// The starts from `first` on, endless (the caller stops).
    fn starts(&self, first: NaiveDateTime) -> Box<dyn Iterator<Item = NaiveDateTime> + '_> {
        let interval = self.interval as i64;
        let time = first.time();
        let date = first.date();
        match self.freq {
            Freq::Daily => Box::new((0..).map_while(move |k| date.checked_add_days(chrono::Days::new((k * interval) as u64)))
                                       .map(move |d| d.and_time(time))),
            Freq::Weekly if self.by_day.is_empty() =>
                Box::new((0..).map_while(move |k| date.checked_add_days(chrono::Days::new((k * 7 * interval) as u64)))
                              .map(move |d| d.and_time(time))),
            Freq::Weekly => {
                let monday = date - Duration::days(date.weekday().num_days_from_monday() as i64);
                let mut days: Vec<i64> = self.by_day.iter().map(|d| d.num_days_from_monday() as i64).collect();
                days.sort_unstable();
                days.dedup();
                Box::new((0..).flat_map(move |k| {
                    let week = monday + Duration::weeks(k * interval);
                    days.clone().into_iter().map(move |d| week + Duration::days(d))
                }).filter(move |d| *d >= date).take_while(|d| d.year() < 10000).map(move |d| d.and_time(time)))
            },
            Freq::Monthly => Box::new((0..).take_while(|k| *k < 120_000).filter_map(move |k| {
                let months = date.year() as i64 * 12 + date.month0() as i64 + k * interval;
                NaiveDate::from_ymd_opt(months.div_euclid(12) as i32, months.rem_euclid(12) as u32 + 1, date.day())
            }).map(move |d| d.and_time(time))),
            Freq::Yearly => Box::new((0..).take_while(|k| *k < 10_000).filter_map(move |k| {
                NaiveDate::from_ymd_opt(date.year() + (k * interval) as i32, date.month(), date.day())
            }).map(move |d| d.and_time(time))),
        }
    }
}

/// `20261212`, `20261212T090000` (wall-clock) or `20261212T020000Z` (UTC, made local).
pub fn parse_ical_time(value: &str) -> Option<NaiveDateTime> {
    if let Some(utc) = value.strip_suffix('Z') {
        let t = NaiveDateTime::parse_from_str(utc, "%Y%m%dT%H%M%S").ok()?;
        return Some(Utc.from_utc_datetime(&t).with_timezone(&Local).naive_local());
    }
    NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S").ok()
        .or_else(|| NaiveDate::parse_from_str(value, "%Y%m%d").ok().map(|d| d.and_time(NaiveTime::MIN)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn at(y: i32, m: u32, day: u32, h: u32, min: u32) -> NaiveDateTime {
        d(y, m, day).and_hms_opt(h, min, 0).unwrap()
    }

    fn timed(start: NaiveDateTime, minutes: i64) -> Event {
        Event::new("local", "Test", EventTime::local(start), EventTime::local(start + Duration::minutes(minutes)))
    }

    #[test]
    fn single_and_all_day() {
        let e = timed(at(2026, 12, 12, 9, 0), 60);
        assert_eq!(e.occurrences(d(2026, 12, 12), d(2026, 12, 13)).len(), 1);
        assert!(e.occurrences(d(2026, 12, 13), d(2026, 12, 14)).is_empty());
        let a = Event::new("local", "Trip", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 15)));
        assert!(a.is_all_day());
        assert_eq!(a.occurrences(d(2026, 12, 14), d(2026, 12, 15)).len(), 1);
        assert!(a.occurrences(d(2026, 12, 15), d(2026, 12, 16)).is_empty());
    }

    #[test]
    fn rules() {
        let mut e = timed(at(2026, 1, 31, 7, 30), 30);
        e.set_repeat(Repeat::Monthly);
        // No 31st in February, April…
        let starts: Vec<_> = e.occurrences(d(2026, 1, 1), d(2026, 6, 1)).iter().map(|o| o.start.date()).collect();
        assert_eq!(starts, vec![d(2026, 1, 31), d(2026, 3, 31), d(2026, 5, 31)]);
        e.recurrence = vec!["RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=3".into()];
        // 2026-01-31 is a Saturday: Mon 2, Wed 4, Mon 9.
        let starts: Vec<_> = e.occurrences(d(2026, 1, 1), d(2026, 3, 1)).iter().map(|o| o.start.date()).collect();
        assert_eq!(starts, vec![d(2026, 2, 2), d(2026, 2, 4), d(2026, 2, 9)]);
        e.recurrence = vec!["RRULE:FREQ=DAILY;UNTIL=20260202T235959".into(), "EXDATE:20260201T073000".into()];
        let starts: Vec<_> = e.occurrences(d(2026, 1, 1), d(2026, 3, 1)).iter().map(|o| o.start.date()).collect();
        assert_eq!(starts, vec![d(2026, 1, 31), d(2026, 2, 2)]);
        assert_eq!(e.repeat(), Repeat::Daily);
    }

    #[test]
    fn lunar_repeats() {
        // Rằm tháng Giêng 2026 (2026-03-03): next year's is 2027-02-20.
        let mut e = Event::new("local", "Rằm", EventTime::day(d(2026, 3, 3)), EventTime::day(d(2026, 3, 4)));
        e.set_repeat(Repeat::LunarYearly);
        assert_eq!(e.repeat(), Repeat::LunarYearly);
        let o = e.occurrences(d(2027, 1, 1), d(2028, 1, 1));
        assert_eq!(o.len(), 1);
        assert_eq!(LunarDate::from_solar(o[0].start.date()), LunarDate { day: 15, month: 1, year: 2027, leap: false });
        e.set_repeat(Repeat::LunarMonthly);
        // About twelve full moons a year.
        let n = e.occurrences(d(2027, 1, 1), d(2028, 1, 1)).len();
        assert!((12..=13).contains(&n));
        assert!(e.recurrence.is_empty());
    }

    #[test]
    fn json_is_googles_shape() {
        let mut e = Event::new("local", "Họp", EventTime::day(d(2026, 12, 12)), EventTime::day(d(2026, 12, 13)));
        e.reminders = Reminders::popup(15);
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["start"]["date"], "2026-12-12");
        assert_eq!(json["reminders"]["overrides"][0]["minutes"], 15);
        assert!(json["iCalUID"].as_str().unwrap().ends_with("@titos"));
        assert!(e.id.chars().all(|c| c.is_ascii_hexdigit()) && e.id.len() >= 5);
        let back: Event = serde_json::from_value(json).unwrap();
        assert_eq!(back, e);
    }
}
