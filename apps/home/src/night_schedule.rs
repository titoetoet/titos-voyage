//! The night: from `start` to `morning`, Titos can turn dark mode on (`dark`: dark pages in the
//! reader, the only place Titos is ever dark) and Wi-Fi off
//! (`wifi-off`), and puts back what it changed in the morning. Saved as `[night]`.
//!
//! Contract shared by the Settings app (`TitosConf::night_*`) and Titos' runtime; the runtime
//! (the minute tick and the wake-up tick, like `warmth_schedule`) lives in this module too.
//!
//! Like the warmth schedule, it has no timer of its own: it acts on the ticks Titos gets while
//! awake (and once when Titos starts), so a night begun or ended while asleep is caught up on
//! wake-up. It changes things the way Titos' own switches do (`ToggleInverted`, `SetWifi`).
//!
//! Each of the two is handled once a night: at the first tick of the night, dark mode goes on
//! (if it was off) and Wi-Fi off (if it was on), and the night remembers what *it* changed
//! (`applied-dark`, `applied-wifi`). A change by hand afterwards (dark mode off, Wi-Fi on to
//! download a book…) wins until the next night: what the user changed is no longer the
//! night's. In the morning only what the night changed, and still is as it left it, is put
//! back: dark mode on before the night stays on, Wi-Fi off before the night stays off.
//!
//! Wi-Fi is judged by Titos' `wifi` setting, not by the radio: `scripts/power-watch.sh` turns
//! the radio off while asleep or idle without touching the setting, so that isn't a change by
//! hand, and `ui::net::ensure_online` keeps waking the radio for a request once the night has
//! given the setting back.

use chrono::{Duration, Local, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use crate::context::Context;
use crate::view::{Event, EntryId, Hub};
use crate::warmth_schedule::parse_time;

const DAY: u32 = 24 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct NightSchedule {
    /// Dark mode through the night.
    pub dark: bool,
    /// Wi-Fi off through the night.
    pub wifi_off: bool,
    /// "HH:MM": the night begins.
    pub start: String,
    /// "HH:MM": the night ends.
    pub morning: String,
    /// The night (its start) whose dark mode was handled: once a night.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark_night: Option<NaiveDateTime>,
    /// The night (its start) whose Wi-Fi was handled: once a night.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wifi_night: Option<NaiveDateTime>,
    /// The night turned dark mode on, and nobody turned it off since: off in the morning.
    #[serde(skip_serializing_if = "is_false")]
    pub applied_dark: bool,
    /// The night turned Wi-Fi off, and nobody turned it on since: on in the morning.
    #[serde(skip_serializing_if = "is_false")]
    pub applied_wifi: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for NightSchedule {
    fn default() -> Self {
        NightSchedule {
            dark: false,
            wifi_off: false,
            start: "22:00".to_string(),
            morning: "07:00".to_string(),
            dark_night: None,
            wifi_night: None,
            applied_dark: false,
            applied_wifi: false,
        }
    }
}

/// What to change now: `Some(on)` for dark mode and Wi-Fi.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    pub dark: Option<bool>,
    pub wifi: Option<bool>,
}

fn minutes(t: NaiveTime) -> u32 {
    t.hour() * 60 + t.minute()
}

/// From `a` to `b` going forward, in minutes, across midnight if needed.
fn span(a: u32, b: u32) -> u32 {
    (b + DAY - a % DAY) % DAY
}

/// The start of the night `now` is in, or `None` in the day. The night may cross midnight;
/// `start` = `morning` is no night at all.
pub fn night_of(now: NaiveDateTime, start: NaiveTime, morning: NaiveTime) -> Option<NaiveDateTime> {
    let (s, m) = (minutes(start), minutes(morning));
    let since_start = span(s, minutes(now.time()));
    if since_start >= span(s, m) {
        return None;
    }
    let today = now.date().and_time(start);
    Some(if minutes(now.time()) >= s { today } else { today - Duration::days(1) })
}

/// One of the two, at a tick. `at_night`: it is as the night wants it (dark mode on, Wi-Fi off)
/// at this moment. Returns `Some(true)` to put it as the night wants, `Some(false)` to put it
/// back as in the day.
fn follow(enabled: bool, night: Option<NaiveDateTime>, handled: &mut Option<NaiveDateTime>,
          applied: &mut bool, at_night: bool) -> Option<bool> {
    if !enabled {
        // Off: forgotten, left as it is.
        *handled = None;
        *applied = false;
        return None;
    }
    match night {
        Some(n) if *handled == Some(n) => {
            // Handled already: a change by hand wins until the next night.
            if *applied && !at_night {
                *applied = false;
            }
            None
        },
        Some(n) => {
            *handled = Some(n);
            if at_night {
                // Already so: the user's (or still the night's, from a night not put back
                // since, if nobody changed it).
                *applied = *applied && at_night;
                None
            } else {
                *applied = true;
                Some(true)
            }
        },
        None => {
            *handled = None;
            (std::mem::take(applied) && at_night).then_some(false)
        },
    }
}

impl NightSchedule {
    fn times(&self) -> Option<(NaiveTime, NaiveTime)> {
        Some((parse_time(&self.start)?, parse_time(&self.morning)?))
    }

    /// One step at `now`, given whether dark mode is on and Titos' Wi-Fi setting: what to
    /// change. Updates the state.
    pub fn step(&mut self, now: NaiveDateTime, dark_on: bool, wifi_on: bool) -> Changes {
        let Some((start, morning)) = self.times() else {
            return Changes::default();
        };
        let night = night_of(now, start, morning);
        let dark = follow(self.dark, night, &mut self.dark_night, &mut self.applied_dark, dark_on);
        let wifi_off = follow(self.wifi_off, night, &mut self.wifi_night, &mut self.applied_wifi, !wifi_on);
        Changes { dark, wifi: wifi_off.map(|off| !off) }
    }
}

/// On a tick, while awake (not on the sleep screen), and once when Titos starts: dark mode and
/// Wi-Fi as the night wants them, changed with Titos' own events.
pub fn update(context: &mut Context, hub: &Hub) {
    // What the last tick asked for, with events not handled yet: two ticks can follow each
    // other (a wake-up sends its own), and the second took the setting still unchanged for
    // a change by hand, so the morning put nothing back.
    static ASKED: std::sync::Mutex<(Option<bool>, Option<bool>)> = std::sync::Mutex::new((None, None));
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    // The setting, not the screen: the screen is inverted only in the reader.
    if asked.0 == Some(context.settings.inverted) {
        asked.0 = None;
    }
    if asked.1 == Some(context.settings.wifi) {
        asked.1 = None;
    }
    let dark_on = asked.0.unwrap_or(context.settings.inverted);
    let wifi_on = asked.1.unwrap_or(context.settings.wifi);
    let now = Local::now().naive_local();
    let changes = context.settings.night.step(now, dark_on, wifi_on);
    if let Some(dark) = changes.dark.filter(|&d| d != dark_on) {
        println!("Night: dark mode {}.", if dark { "on" } else { "off" });
        hub.send(Event::Select(EntryId::ToggleInverted)).ok();
        asked.0 = Some(dark);
    }
    if let Some(wifi) = changes.wifi.filter(|&w| w != wifi_on) {
        println!("Night: Wi-Fi {}.", if wifi { "on" } else { "off" });
        hub.send(Event::SetWifi(wifi)).ok();
        asked.1 = Some(wifi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn dt(d: u32, h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn both() -> NightSchedule {
        NightSchedule { dark: true, wifi_off: true, ..Default::default() }
    }

    const NONE: Changes = Changes { dark: None, wifi: None };

    fn ch(dark: Option<bool>, wifi: Option<bool>) -> Changes {
        Changes { dark, wifi }
    }

    #[test]
    fn window_across_midnight() {
        let (s, m) = (t(22, 0), t(7, 0));
        assert_eq!(night_of(dt(8, 21, 59), s, m), None);
        assert_eq!(night_of(dt(8, 22, 0), s, m), Some(dt(8, 22, 0)));
        assert_eq!(night_of(dt(8, 23, 59), s, m), Some(dt(8, 22, 0)));
        assert_eq!(night_of(dt(9, 0, 0), s, m), Some(dt(8, 22, 0)));
        assert_eq!(night_of(dt(9, 6, 59), s, m), Some(dt(8, 22, 0)));
        assert_eq!(night_of(dt(9, 7, 0), s, m), None);
        assert_eq!(night_of(dt(9, 12, 0), s, m), None);
    }

    #[test]
    fn window_within_a_day() {
        // 01:00 → 05:00, and 00:00 → 23:59.
        assert_eq!(night_of(dt(9, 0, 59), t(1, 0), t(5, 0)), None);
        assert_eq!(night_of(dt(9, 3, 0), t(1, 0), t(5, 0)), Some(dt(9, 1, 0)));
        assert_eq!(night_of(dt(9, 5, 0), t(1, 0), t(5, 0)), None);
        assert_eq!(night_of(dt(9, 12, 0), t(0, 0), t(23, 59)), Some(dt(9, 0, 0)));
        assert_eq!(night_of(dt(9, 23, 59), t(0, 0), t(23, 59)), None);
        // Start = morning: no night.
        assert_eq!(night_of(dt(9, 22, 0), t(22, 0), t(22, 0)), None);
    }

    #[test]
    fn a_night_and_its_morning() {
        let mut s = both();
        assert_eq!(s.step(dt(8, 21, 0), false, true), NONE);
        assert_eq!(s.step(dt(8, 22, 0), false, true), ch(Some(true), Some(false)));
        assert!(s.applied_dark && s.applied_wifi);
        assert_eq!(s.step(dt(8, 22, 1), true, false), NONE);
        assert_eq!(s.step(dt(9, 3, 0), true, false), NONE);
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(Some(false), Some(true)));
        assert!(!s.applied_dark && !s.applied_wifi);
        assert_eq!(s.step(dt(9, 7, 1), false, true), NONE);
        // The next night again.
        assert_eq!(s.step(dt(9, 22, 0), false, true), ch(Some(true), Some(false)));
    }

    #[test]
    fn started_inside_the_night() {
        // Titos starts at 02:00, nothing saved: the night now.
        let mut s = both();
        assert_eq!(s.step(dt(9, 2, 0), false, true), ch(Some(true), Some(false)));
        assert_eq!(s.dark_night, Some(dt(8, 22, 0)));
        // Restarted later the same night (an app was open), the state read back: nothing again.
        let mut s: NightSchedule = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(s.step(dt(9, 3, 0), true, false), NONE);
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(Some(false), Some(true)));
    }

    #[test]
    fn woken_after_the_morning() {
        let mut s = both();
        assert_eq!(s.step(dt(8, 23, 0), false, true), ch(Some(true), Some(false)));
        // Asleep from 23:05 to 10:30: put back at wake-up.
        assert_eq!(s.step(dt(9, 10, 30), true, false), ch(Some(false), Some(true)));
        // Asleep the whole next day too, woken in the following night: still the night's,
        // nothing to change, and put back the morning after.
        let mut s = both();
        s.step(dt(8, 23, 0), false, true);
        assert_eq!(s.step(dt(9, 23, 0), true, false), NONE);
        assert!(s.applied_dark && s.applied_wifi);
        assert_eq!(s.step(dt(10, 8, 0), true, false), ch(Some(false), Some(true)));
    }

    #[test]
    fn a_change_by_hand_wins_until_the_next_night() {
        let mut s = both();
        s.step(dt(8, 22, 0), false, true);
        // Dark mode off and Wi-Fi on by hand (a book to download).
        assert_eq!(s.step(dt(8, 23, 0), false, true), NONE);
        assert!(!s.applied_dark && !s.applied_wifi);
        assert_eq!(s.step(dt(9, 1, 0), false, true), NONE);
        // Morning: nothing to put back.
        assert_eq!(s.step(dt(9, 7, 0), false, true), NONE);
        // The next night, the night again.
        assert_eq!(s.step(dt(9, 22, 0), false, true), ch(Some(true), Some(false)));
    }

    #[test]
    fn wifi_off_by_hand_stays_off_in_the_morning() {
        let mut s = both();
        s.step(dt(8, 22, 0), false, true);
        // On by hand, then off by hand again.
        s.step(dt(8, 23, 0), true, true);
        s.step(dt(8, 23, 30), true, false);
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(Some(false), None));
    }

    #[test]
    fn wifi_already_off_before_the_night() {
        let mut s = both();
        assert_eq!(s.step(dt(8, 22, 0), false, false), ch(Some(true), None));
        assert!(!s.applied_wifi);
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(Some(false), None));
    }

    #[test]
    fn dark_already_on_before_the_night() {
        let mut s = both();
        assert_eq!(s.step(dt(8, 22, 0), true, true), ch(None, Some(false)));
        assert!(!s.applied_dark);
        // Stays on in the morning.
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(None, Some(true)));
    }

    #[test]
    fn only_what_is_chosen() {
        let mut s = NightSchedule { dark: true, ..Default::default() };
        assert_eq!(s.step(dt(8, 22, 0), false, true), ch(Some(true), None));
        assert_eq!(s.step(dt(9, 7, 0), true, true), ch(Some(false), None));
        let mut s = NightSchedule::default();
        assert_eq!(s.step(dt(8, 22, 0), false, true), NONE);
    }

    #[test]
    fn chosen_during_the_night() {
        // Dark mode chosen at 23:00 in the Settings app: dark now, light in the morning.
        let mut s = NightSchedule { wifi_off: true, ..Default::default() };
        s.step(dt(8, 22, 0), false, true);
        s.dark = true;
        assert_eq!(s.step(dt(8, 23, 0), false, false), ch(Some(true), None));
        // Turned off again during the night: forgotten, left as it is.
        s.dark = false;
        assert_eq!(s.step(dt(8, 23, 30), true, false), NONE);
        assert_eq!(s.step(dt(9, 7, 0), true, false), ch(None, Some(true)));
    }

    #[test]
    fn saved_and_read_back() {
        // Nothing of the runtime in the file in the day.
        let text = toml::to_string(&both()).unwrap();
        assert!(!text.contains("applied") && !text.contains("-night"), "{}", text);
        let mut s = both();
        s.step(dt(8, 22, 0), false, true);
        let text = toml::to_string(&s).unwrap();
        assert!(text.contains("applied-dark = true") && text.contains("wifi-night"), "{}", text);
        let back: NightSchedule = toml::from_str(&text).unwrap();
        assert_eq!(back, s);
        // What the Settings app writes.
        let back: NightSchedule = toml::from_str("dark = true\nwifi-off = true\nstart = \"23:30\"\n").unwrap();
        assert!(back.dark && back.wifi_off && back.start == "23:30" && back.morning == "07:00");
    }
}
