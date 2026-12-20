//! iCalendar files (RFC 5545, `.ics`): what Google Calendar exports (Settings → Import &
//! export) and imports, as do the other calendars. [`export`] writes events; [`import`]
//! reads the VEVENTs of a file (with their VALARMs as popup reminders).
//!
//! A time with a TZID is taken as wall-clock time here (the Kindle is in one zone); UTC
//! times (`…Z`) are made local.

use chrono::{Duration, NaiveDate, NaiveDateTime, Utc};
use crate::event::{parse_ical_time, Event, EventTime, ReminderOverride, Source, Status, LUNAR_KEY};

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(other) => out.push(other),
                None => (),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A content line, folded at 75 octets (on character boundaries) as RFC 5545 wants.
fn push_line(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out.push_str("\r\n");
}

fn time_value(t: &EventTime) -> (String, String) {
    match (t.date_time, t.date) {
        (Some(dt), _) => (String::new(), dt.with_timezone(&Utc).format("%Y%m%dT%H%M%SZ").to_string()),
        (None, Some(d)) => (";VALUE=DATE".into(), d.format("%Y%m%d").to_string()),
        _ => (String::new(), String::new()),
    }
}

/// The events (not deleted) as an iCalendar file.
pub fn export<'a>(events: impl IntoIterator<Item = &'a Event>) -> String {
    let mut out = String::new();
    for line in ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Titos//Calendar//EN", "CALSCALE:GREGORIAN"] {
        push_line(&mut out, line);
    }
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    for e in events.into_iter().filter(|e| e.status != Status::Cancelled) {
        push_line(&mut out, "BEGIN:VEVENT");
        push_line(&mut out, &format!("UID:{}", e.ical_uid));
        push_line(&mut out, &format!("DTSTAMP:{}", stamp));
        let (p, v) = time_value(&e.start);
        push_line(&mut out, &format!("DTSTART{}:{}", p, v));
        let (p, v) = time_value(&e.end);
        push_line(&mut out, &format!("DTEND{}:{}", p, v));
        push_line(&mut out, &format!("SUMMARY:{}", escape(&e.summary)));
        if !e.description.is_empty() {
            push_line(&mut out, &format!("DESCRIPTION:{}", escape(&e.description)));
        }
        if !e.location.is_empty() {
            push_line(&mut out, &format!("LOCATION:{}", escape(&e.location)));
        }
        for rule in &e.recurrence {
            push_line(&mut out, rule);
        }
        if let Some(kind) = e.extended_properties.private.get(LUNAR_KEY) {
            push_line(&mut out, &format!("X-TITOS-LUNAR:{}", kind));
        }
        if let Some(source) = &e.source {
            push_line(&mut out, &format!("X-TITOS-SOURCE:{}", escape(&source.url)));
        }
        push_line(&mut out, &format!("CREATED:{}", e.created.format("%Y%m%dT%H%M%SZ")));
        push_line(&mut out, &format!("LAST-MODIFIED:{}", e.updated.format("%Y%m%dT%H%M%SZ")));
        push_line(&mut out, &format!("SEQUENCE:{}", e.sequence));
        for minutes in e.reminders.popup_minutes() {
            push_line(&mut out, "BEGIN:VALARM");
            push_line(&mut out, "ACTION:DISPLAY");
            push_line(&mut out, &format!("DESCRIPTION:{}", escape(&e.summary)));
            push_line(&mut out, &format!("TRIGGER:-PT{}M", minutes));
            push_line(&mut out, "END:VALARM");
        }
        push_line(&mut out, "END:VEVENT");
    }
    push_line(&mut out, "END:VCALENDAR");
    out
}

/// Unfolded content lines: name (upper case), parameters, value.
fn lines(text: &str) -> Vec<(String, String, String)> {
    let mut unfolded: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t')) {
            if let Some(last) = unfolded.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !raw.is_empty() {
            unfolded.push(raw.to_string());
        }
    }
    unfolded.into_iter().filter_map(|line| {
        let colon = line.find(':')?;
        let (head, value) = (&line[..colon], &line[colon + 1..]);
        let (name, params) = head.split_once(';').unwrap_or((head, ""));
        Some((name.to_ascii_uppercase(), params.to_string(), value.to_string()))
    }).collect()
}

/// `-PT15M`, `-P1D`, `-PT1H30M`, `PT0S`: minutes before.
fn trigger_minutes(value: &str) -> Option<i64> {
    let (sign, rest) = match value.strip_prefix('-') {
        Some(r) => (1, r),
        None => (-1, value.strip_prefix('+').unwrap_or(value)),
    };
    let rest = rest.strip_prefix('P')?;
    let mut minutes = 0i64;
    let mut number = String::new();
    for c in rest.chars() {
        match c {
            '0'..='9' => number.push(c),
            'T' => (),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                minutes += match unit {
                    'W' => n * 7 * 24 * 60,
                    'D' => n * 24 * 60,
                    'H' => n * 60,
                    'M' => n,
                    'S' => n / 60,
                    _ => return None,
                };
            },
        }
    }
    Some(sign * minutes)
}

fn event_time(params: &str, value: &str) -> Option<EventTime> {
    if params.to_ascii_uppercase().contains("VALUE=DATE") && !value.contains('T') {
        return NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d").ok().map(EventTime::day);
    }
    parse_ical_time(value).map(EventTime::local)
}

/// The events of an iCalendar file, in `calendar_id`, marked changed. Ones without a start
/// are left out. A change to one time of a repeating event (`RECURRENCE-ID`) is an event of its
/// own (its UID with `#` and that time), and that time is taken out of the series (`EXDATE`),
/// in whatever order they come: it never replaces the whole series. Cancelled, just the time
/// goes.
pub fn import(text: &str, calendar_id: &str) -> Vec<Event> {
    // Each event, with the time it changes in a series (`RECURRENCE-ID`'s params and value).
    let mut out: Vec<(Event, Option<(String, String)>)> = Vec::new();
    let mut recurrence_id: Option<(String, String)> = None;
    let mut current: Option<(Event, bool)> = None;
    let mut in_alarm = false;
    let mut alarm_display = true;
    let mut alarm_minutes: Option<i64> = None;
    let mut duration: Option<i64> = None;
    for (name, params, value) in lines(text) {
        match (name.as_str(), value.to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => {
                let blank = EventTime::default();
                current = Some((Event::new(calendar_id, "", blank.clone(), blank), false));
                duration = None;
                recurrence_id = None;
                continue;
            },
            ("END", "VEVENT") => {
                if let Some((mut e, has_end)) = current.take() {
                    if e.start == EventTime::default() {
                        continue;
                    }
                    if !has_end {
                        e.end = match (&e.start, duration) {
                            // DURATION:P3D: three days.
                            (s, Some(min)) if s.is_all_day() && min >= 1440 => {
                                let d = s.date.unwrap_or_default();
                                EventTime::day(d.checked_add_signed(Duration::days(min / 1440)).unwrap_or(d))
                            },
                            (s, _) if s.is_all_day() => EventTime::day(s.date.and_then(|d| d.succ_opt()).unwrap_or_default()),
                            (s, Some(min)) => EventTime::local(s.naive() + Duration::minutes(min)),
                            (s, None) => s.clone(),
                        };
                    }
                    out.push((e, recurrence_id.take()));
                }
                continue;
            },
            ("BEGIN", "VALARM") => {
                in_alarm = true;
                alarm_display = true;
                alarm_minutes = None;
                continue;
            },
            ("END", "VALARM") => {
                in_alarm = false;
                if let (Some((e, _)), Some(m), true) = (current.as_mut(), alarm_minutes, alarm_display) {
                    if m >= 0 {
                        e.reminders.overrides.push(ReminderOverride { method: "popup".into(), minutes: m });
                    }
                }
                continue;
            },
            _ => (),
        }
        let Some((e, has_end)) = current.as_mut() else { continue };
        if in_alarm {
            match name.as_str() {
                "TRIGGER" if !params.to_ascii_uppercase().contains("VALUE=DATE-TIME") => alarm_minutes = trigger_minutes(&value),
                "ACTION" => alarm_display = !value.eq_ignore_ascii_case("EMAIL"),
                _ => (),
            }
            continue;
        }
        match name.as_str() {
            "UID" => e.ical_uid = value,
            "RECURRENCE-ID" => recurrence_id = Some((params, value)),
            "SUMMARY" => e.summary = unescape(&value),
            "DESCRIPTION" => e.description = unescape(&value),
            "LOCATION" => e.location = unescape(&value),
            "DTSTART" => if let Some(t) = event_time(&params, &value) { e.start = t },
            "DTEND" => if let Some(t) = event_time(&params, &value) {
                e.end = t;
                *has_end = true;
            },
            "DURATION" => duration = trigger_minutes(&format!("-{}", value.trim_start_matches('+'))),
            "RRULE" | "EXDATE" | "RDATE" => {
                let p = if params.is_empty() { String::new() } else { format!(";{}", params) };
                e.recurrence.push(format!("{}{}:{}", name, p, value));
            },
            "STATUS" if value.eq_ignore_ascii_case("CANCELLED") => e.status = Status::Cancelled,
            "STATUS" if value.eq_ignore_ascii_case("TENTATIVE") => e.status = Status::Tentative,
            "X-TITOS-LUNAR" => { e.extended_properties.private.insert(LUNAR_KEY.into(), value.to_ascii_lowercase()); },
            "X-TITOS-SOURCE" => e.source = Some(Source { title: String::new(), url: unescape(&value) }),
            _ => (),
        }
    }
    // Each change out of its series (a time skipped), then its own event, or gone if cancelled.
    let mut events = Vec::with_capacity(out.len());
    let mut changes = Vec::new();
    for (e, rid) in out {
        match rid {
            None => events.push(e),
            Some(rid) => changes.push((e, rid)),
        }
    }
    for (mut e, (params, value)) in changes {
        let series = events.iter_mut().find(|m| !m.ical_uid.is_empty() && m.ical_uid == e.ical_uid);
        if let Some(series) = series {
            let p = if params.is_empty() { String::new() } else { format!(";{}", params) };
            series.recurrence.push(format!("EXDATE{}:{}", p, value));
            if series.status == Status::Cancelled {
                continue;
            }
        }
        // One time: no rule of its own. Its UID apart from the series', so it's never the one
        // an import matches the series with.
        e.recurrence.retain(|r| !r.starts_with("RRULE") && !r.starts_with("RDATE"));
        e.ical_uid = format!("{}#{}", e.ical_uid, value);
        events.push(e);
    }
    events.retain(|e| e.status != Status::Cancelled);
    events
}

/// An all-day event's day, or a timed one's start, for messages.
pub fn describe_start(e: &Event) -> String {
    let start: NaiveDateTime = e.start.naive();
    if e.is_all_day() {
        start.format("%Y-%m-%d").to_string()
    } else {
        start.format("%Y-%m-%d %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Reminders, Repeat};

    #[test]
    fn round_trip() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let start = d.and_hms_opt(9, 0, 0).unwrap();
        let mut e = Event::new("local", "Họp nhóm, phòng 2; tầng 3", EventTime::local(start),
                               EventTime::local(start + Duration::minutes(90)));
        e.description = "Một dòng rất dài ".repeat(10) + "\nDòng hai";
        e.reminders = Reminders::popup(30);
        e.set_repeat(Repeat::Weekly);
        let mut lunar = Event::new("local", "Giỗ ông", EventTime::day(d), EventTime::day(d.succ_opt().unwrap()));
        lunar.set_repeat(Repeat::LunarYearly);
        let text = export([&e, &lunar]);
        assert!(text.lines().all(|l| l.len() <= 76));
        let back = import(&text, "local");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].summary, e.summary);
        assert_eq!(back[0].description, e.description);
        assert_eq!(back[0].start.naive(), start);
        assert_eq!(back[0].duration(), Duration::minutes(90));
        assert_eq!(back[0].reminders, e.reminders);
        assert_eq!(back[0].repeat(), Repeat::Weekly);
        assert_eq!(back[0].ical_uid, e.ical_uid);
        assert!(back[1].is_all_day());
        assert_eq!(back[1].repeat(), Repeat::LunarYearly);
    }

    #[test]
    fn googles_export() {
        let text = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nBEGIN:VEVENT\r\n\
DTSTART;TZID=Asia/Ho_Chi_Minh:20261224T190000\r\nDTEND;TZID=Asia/Ho_Chi_Minh:20261224T210000\r\n\
UID:abc@google.com\r\nSUMMARY:Tiệc Giáng\r\n  sinh\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-P1D\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20270101\r\nSUMMARY:Năm mới\r\nUID:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let events = import(text, "local");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].summary, "Tiệc Giáng sinh");
        assert_eq!(events[0].start.naive().format("%H:%M").to_string(), "19:00");
        assert_eq!(events[0].reminders.popup_minutes().collect::<Vec<_>>(), vec![1440]);
        assert!(events[1].is_all_day());
        assert_eq!(events[1].end.date, NaiveDate::from_ymd_opt(2027, 1, 2));
    }

    /// A weekly meeting, one time moved and one cancelled: the series stays, those two times
    /// out of it, the moved one an event of its own. In either order.
    #[test]
    fn a_changed_time_doesnt_replace_its_series() {
        let series = "BEGIN:VEVENT\r\nUID:m@x\r\nSUMMARY:Họp tuần\r\nDTSTART:20261201T090000\r\n\
DTEND:20261201T100000\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n";
        let moved = "BEGIN:VEVENT\r\nUID:m@x\r\nRECURRENCE-ID:20261208T090000\r\nSUMMARY:Họp tuần (dời)\r\n\
DTSTART:20261209T140000\r\nDTEND:20261209T150000\r\nEND:VEVENT\r\n";
        let cancelled = "BEGIN:VEVENT\r\nUID:m@x\r\nRECURRENCE-ID:20261215T090000\r\nSTATUS:CANCELLED\r\n\
DTSTART:20261215T090000\r\nEND:VEVENT\r\n";
        for text in [format!("{series}{moved}{cancelled}"), format!("{cancelled}{moved}{series}")] {
            let events = import(&format!("BEGIN:VCALENDAR\r\n{text}END:VCALENDAR\r\n"), "local");
            assert_eq!(events.len(), 2, "{events:?}");
            let s = events.iter().find(|e| e.ical_uid == "m@x").unwrap();
            assert_eq!(s.summary, "Họp tuần");
            assert_eq!(s.repeat(), Repeat::Weekly);
            assert!(s.recurrence.contains(&"EXDATE:20261208T090000".to_string()));
            assert!(s.recurrence.contains(&"EXDATE:20261215T090000".to_string()));
            let m = events.iter().find(|e| e.ical_uid == "m@x#20261208T090000").unwrap();
            assert_eq!(m.summary, "Họp tuần (dời)");
            assert!(m.recurrence.is_empty());
        }
    }

    #[test]
    fn an_all_day_event_lasts_its_duration() {
        let text = "BEGIN:VEVENT\r\nUID:t\r\nDTSTART;VALUE=DATE:20261220\r\nDURATION:P3D\r\nSUMMARY:Đi xa\r\nEND:VEVENT\r\n";
        let events = import(text, "local");
        assert_eq!(events[0].end.date, NaiveDate::from_ymd_opt(2026, 12, 23));
    }
}
