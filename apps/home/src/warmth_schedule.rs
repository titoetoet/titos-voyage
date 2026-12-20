//! The warmth schedule (like Kobo's ComfortLight PRO or the Kindle's own): from `start` to
//! `end` the frontlight's warmth rises step by step to `target`, stays there through the
//! night, and goes back to 0 at `morning`.
//!
//! It runs on the ticks Titos already gets while awake: the minute tick, and the one sent
//! on wake-up (`ScreenSaverOff`). No timer of its own wakes the device: asleep, the
//! warmth just catches up when the device wakes.
//!
//! A warmth set by hand (Titos' sliders, the quick panel, the Settings app, the Amazon UI…)
//! is noticed as a level that isn't the one the schedule last applied: the schedule then
//! pauses until its next boundary (the next `start` or `morning`), i.e. the next morning
//! for a change made in the evening.

use chrono::{Duration, Local, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use crate::context::Context;
use crate::frontlight::{level_to_percent, percent_to_level};

const DAY: u32 = 24 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct WarmthSchedule {
    pub enabled: bool,
    /// "HH:MM": the warmth starts rising.
    pub start: String,
    /// "HH:MM": the warmth reaches `target`.
    pub end: String,
    /// "HH:MM": back to 0.
    pub morning: String,
    /// In percent, like `light.warmth`.
    pub target: f32,
    /// The level (0 to `LEVEL_MAX`) the schedule last set: another one is a change by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<u32>,
    /// Paused by a change by hand: the start of the period it was paused in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<NaiveDateTime>,
}

impl Default for WarmthSchedule {
    fn default() -> Self {
        WarmthSchedule {
            enabled: false,
            start: "20:00".to_string(),
            end: "23:00".to_string(),
            morning: "07:00".to_string(),
            target: 50.0,
            applied: None,
            paused: None,
        }
    }
}

/// "HH:MM" (or "HH:MM:SS") → a time of day.
pub fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .or_else(|_| NaiveTime::parse_from_str(s.trim(), "%H:%M:%S")).ok()
}

fn minutes(t: NaiveTime) -> u32 {
    t.hour() * 60 + t.minute()
}

/// From `a` to `b` going forward, in minutes, across midnight if needed.
fn span(a: u32, b: u32) -> u32 {
    (b + DAY - a % DAY) % DAY
}

/// The warmth (in percent) the schedule wants at minute `t` of the day.
/// Every time is a minute of the day (0 to 1439); the cycle is start → end → morning.
pub fn warmth_at(t: u32, start: u32, end: u32, morning: u32, target: f32) -> f32 {
    let since_start = span(start, t % DAY);
    let ramp = span(start, end);
    let night = span(start, morning);
    if since_start >= night {
        // Day time: from morning to start.
        0.0
    } else if since_start < ramp {
        target * since_start as f32 / ramp as f32
    } else {
        target
    }
}

/// The start of the period `now` is in: the latest `start` or `morning` at or before `now`.
pub fn period_start(now: NaiveDateTime, start: NaiveTime, morning: NaiveTime) -> NaiveDateTime {
    let today = now.date();
    let yesterday = today - Duration::days(1);
    [today.and_time(start), today.and_time(morning),
     yesterday.and_time(start), yesterday.and_time(morning)]
        .into_iter().filter(|b| *b <= now).max()
        .unwrap_or(now)
}

impl WarmthSchedule {
    fn times(&self) -> Option<(NaiveTime, NaiveTime, NaiveTime)> {
        Some((parse_time(&self.start)?, parse_time(&self.end)?, parse_time(&self.morning)?))
    }

    /// The level wanted at `now`, and the period `now` is in.
    pub fn wanted(&self, now: NaiveDateTime) -> Option<(u32, NaiveDateTime)> {
        let (start, end, morning) = self.times()?;
        let percent = warmth_at(minutes(now.time()), minutes(start), minutes(end), minutes(morning), self.target);
        Some((percent_to_level(percent), period_start(now, start, morning)))
    }

    /// One step, given the current level: the level to set, if any. Updates the state.
    pub fn step(&mut self, now: NaiveDateTime, current: u32) -> Option<u32> {
        if !self.enabled {
            self.applied = None;
            self.paused = None;
            return None;
        }
        let (want, period) = self.wanted(now)?;
        match self.paused {
            Some(p) if p == period => return None,
            // A new period: the schedule takes over again, whatever the level.
            Some(_) => self.paused = None,
            None => if self.applied.is_some_and(|a| a != current) {
                self.paused = Some(period);
                return None;
            },
        }
        self.applied = Some(want);
        (want != current).then_some(want)
    }
}

/// On a tick, while awake: brings the warmth where the schedule wants it.
pub fn update(context: &mut Context) {
    if !context.settings.warmth_schedule.enabled {
        let schedule = &mut context.settings.warmth_schedule;
        schedule.applied = None;
        schedule.paused = None;
        return;
    }
    // The light is off: nothing to warm; the level is checked again once it's back on.
    if !context.settings.frontlight {
        return;
    }
    let current = percent_to_level(context.frontlight.levels().warmth);
    let now = Local::now().naive_local();
    let schedule = &mut context.settings.warmth_schedule;
    let was_paused = schedule.paused.is_some();
    if let Some(level) = schedule.step(now, current) {
        context.frontlight.set_warmth(level_to_percent(level));
    }
    if schedule.paused.is_some() && !was_paused {
        println!("Warmth schedule: changed by hand ({}), paused until its next start or morning.", current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const fn hm(h: u32, m: u32) -> u32 { h * 60 + m }

    fn at(t: u32) -> f32 {
        warmth_at(t, hm(20, 0), hm(23, 0), hm(7, 0), 60.0)
    }

    #[test]
    fn curve_evening() {
        assert_eq!(at(hm(12, 0)), 0.0);
        assert_eq!(at(hm(19, 59)), 0.0);
        assert_eq!(at(hm(20, 0)), 0.0);
        assert!((at(hm(21, 30)) - 30.0).abs() < 1e-4);
        assert!((at(hm(22, 0)) - 40.0).abs() < 1e-4);
        assert_eq!(at(hm(23, 0)), 60.0);
        assert_eq!(at(hm(23, 59)), 60.0);
        // Past midnight: held until the morning.
        assert_eq!(at(hm(0, 0)), 60.0);
        assert_eq!(at(hm(6, 59)), 60.0);
        assert_eq!(at(hm(7, 0)), 0.0);
    }

    #[test]
    fn ramp_across_midnight() {
        // 23:00 → 01:00, morning at 08:00.
        let f = |t| warmth_at(t, hm(23, 0), hm(1, 0), hm(8, 0), 100.0);
        assert_eq!(f(hm(22, 59)), 0.0);
        assert_eq!(f(hm(23, 0)), 0.0);
        assert!((f(hm(0, 0)) - 50.0).abs() < 1e-4);
        assert!((f(hm(0, 30)) - 75.0).abs() < 1e-4);
        assert_eq!(f(hm(1, 0)), 100.0);
        assert_eq!(f(hm(7, 59)), 100.0);
        assert_eq!(f(hm(8, 0)), 0.0);
        assert_eq!(f(hm(15, 0)), 0.0);
    }

    #[test]
    fn morning_inside_ramp() {
        // A morning before the end: the ramp stops there.
        let f = |t| warmth_at(t, hm(20, 0), hm(23, 0), hm(21, 0), 90.0);
        assert!((f(hm(20, 30)) - 15.0).abs() < 1e-4);
        assert_eq!(f(hm(21, 0)), 0.0);
        assert_eq!(f(hm(22, 0)), 0.0);
    }

    #[test]
    fn instant_ramp() {
        // Start = end: the target at once.
        let f = |t| warmth_at(t, hm(20, 0), hm(20, 0), hm(7, 0), 50.0);
        assert_eq!(f(hm(20, 0)), 50.0);
        assert_eq!(f(hm(3, 0)), 50.0);
        assert_eq!(f(hm(7, 0)), 0.0);
    }

    fn dt(d: u32, h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn periods() {
        let s = NaiveTime::from_hms_opt(20, 0, 0).unwrap();
        let m = NaiveTime::from_hms_opt(7, 0, 0).unwrap();
        assert_eq!(period_start(dt(8, 21, 0), s, m), dt(8, 20, 0));
        assert_eq!(period_start(dt(9, 2, 0), s, m), dt(8, 20, 0));
        assert_eq!(period_start(dt(9, 7, 0), s, m), dt(9, 7, 0));
        assert_eq!(period_start(dt(9, 19, 59), s, m), dt(9, 7, 0));
        assert_eq!(period_start(dt(9, 6, 0), s, m), dt(8, 20, 0));
    }

    fn schedule() -> WarmthSchedule {
        WarmthSchedule { enabled: true, target: 100.0, ..Default::default() }
    }

    #[test]
    fn steps_up_and_back() {
        let mut s = schedule();
        // Day: brought to 0.
        assert_eq!(s.step(dt(8, 12, 0), 5), Some(0));
        assert_eq!(s.step(dt(8, 19, 0), 0), None);
        // 21:30: half way, 12 of 24.
        assert_eq!(s.step(dt(8, 21, 30), 0), Some(12));
        assert_eq!(s.step(dt(8, 23, 30), 12), Some(24));
        assert_eq!(s.step(dt(9, 3, 0), 24), None);
        assert_eq!(s.step(dt(9, 7, 0), 24), Some(0));
    }

    #[test]
    fn change_by_hand_pauses_until_morning() {
        let mut s = schedule();
        assert_eq!(s.step(dt(8, 21, 0), 0), Some(8));
        // Set to 3 by hand: paused for the evening and the night.
        assert_eq!(s.step(dt(8, 21, 30), 3), None);
        assert_eq!(s.paused, Some(dt(8, 20, 0)));
        assert_eq!(s.step(dt(8, 23, 30), 3), None);
        assert_eq!(s.step(dt(9, 6, 59), 5), None);
        // Morning: the schedule again.
        assert_eq!(s.step(dt(9, 7, 0), 5), Some(0));
        assert_eq!(s.paused, None);
        assert_eq!(s.step(dt(9, 20, 30), 0), Some(4));
    }

    #[test]
    fn change_by_hand_in_the_day_pauses_until_evening() {
        let mut s = schedule();
        assert_eq!(s.step(dt(8, 10, 0), 0), None);
        assert_eq!(s.step(dt(8, 11, 0), 6), None);
        assert_eq!(s.step(dt(8, 19, 59), 6), None);
        assert_eq!(s.step(dt(8, 20, 0), 6), Some(0));
        assert_eq!(s.step(dt(8, 20, 30), 0), Some(4));
    }

    #[test]
    fn saved_and_read_back() {
        let mut s = schedule();
        s.applied = Some(7);
        s.paused = Some(dt(8, 20, 0));
        let text = toml::to_string(&s).unwrap();
        let back: WarmthSchedule = toml::from_str(&text).unwrap();
        assert_eq!(back.paused, Some(dt(8, 20, 0)));
        assert_eq!(back.applied, Some(7));
        assert_eq!(back.start, "20:00");
        // What the Settings app writes.
        let back: WarmthSchedule = toml::from_str("enabled = true\ntarget = 75.0\nend = \"23:30\"\n").unwrap();
        assert!(back.enabled && back.target == 75.0 && back.end == "23:30" && back.morning == "07:00");
    }

    #[test]
    fn off_forgets_its_state() {
        let mut s = schedule();
        s.step(dt(8, 21, 0), 0);
        s.enabled = false;
        assert_eq!(s.step(dt(8, 21, 30), 3), None);
        assert_eq!(s.applied, None);
        s.enabled = true;
        // Turned on again: no pause for the level set while it was off.
        assert_eq!(s.step(dt(8, 21, 30), 3), Some(12));
    }
}
