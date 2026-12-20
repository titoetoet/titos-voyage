//! What `scripts/power-watch.sh` (started by titos.sh) reads and writes: `power.conf`, its
//! settings (Wi-Fi off after idle minutes, Wi-Fi off asleep), and `battery.log`, a line at
//! every sleep and wake (`<epoch> sleep|wake <battery %> <charging 0|1> <date>`), from which
//! Settings (Resting → Battery, the main page's card) works out how much battery a night
//! asleep costs, and so how long the battery lasts.

use std::fs;
use std::path::{Path, PathBuf};
use crate::conf::write_atomic;
use crate::sys;

/// Where power-watch.sh keeps its files, on the Kindle.
const DIR: &str = "/var/local/titos";
pub const CONF_FILE: &str = "power.conf";
pub const LOG_FILE: &str = "battery.log";

/// The choices for the idle minutes (0: never).
pub const IDLE_CHOICES: &[u32] = &[0, 5, 15, 30, 60];
/// power-watch.sh's defaults.
pub const IDLE_DEFAULT: u32 = 15;

/// Shorter sleeps are left out: a percent or two is lost in rounding.
pub const MIN_SLEEP_SECS: i64 = 10 * 60;
/// The drain is averaged over this much time back.
pub const WINDOW_SECS: i64 = 7 * 86_400;

pub fn path(name: &str) -> PathBuf {
    sys::device_path(Path::new(DIR).join(name))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PowerConf {
    /// Wi-Fi off after this many idle minutes, 0: never.
    pub idle_min: u32,
    pub off_on_sleep: bool,
    /// The other lines (IDLE_BYTES…), kept as they are.
    other: Vec<String>,
}

impl Default for PowerConf {
    fn default() -> PowerConf {
        PowerConf { idle_min: IDLE_DEFAULT, off_on_sleep: true, other: Vec::new() }
    }
}

impl PowerConf {
    pub fn parse(text: &str) -> PowerConf {
        let mut conf = PowerConf::default();
        for line in text.lines() {
            let number = |v: &str| v.trim().split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<u32>().ok());
            match line.split_once('=') {
                Some(("WIFI_IDLE_MIN", v)) => conf.idle_min = number(v).unwrap_or(IDLE_DEFAULT),
                Some(("WIFI_OFF_ON_SLEEP", v)) => conf.off_on_sleep = number(v).unwrap_or(1) == 1,
                _ if line.trim().is_empty() => (),
                _ => conf.other.push(line.to_string()),
            }
        }
        conf
    }

    pub fn to_text(&self) -> String {
        let mut text = format!("WIFI_IDLE_MIN={}\nWIFI_OFF_ON_SLEEP={}\n", self.idle_min, self.off_on_sleep as u8);
        for line in &self.other {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    pub fn load() -> PowerConf {
        PowerConf::parse(&fs::read_to_string(path(CONF_FILE)).unwrap_or_default())
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path(CONF_FILE);
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir).ok();
        }
        write_atomic(&p, self.to_text().as_bytes()).map_err(|e| format!("Can't save {}: {}.", p.display(), e))
    }
}

/// A sleep: from its start to the wake, in seconds since the epoch, and the battery then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sleep {
    pub start: i64,
    pub end: i64,
    pub from: u32,
    pub to: u32,
}

impl Sleep {
    pub fn hours(&self) -> f64 {
        (self.end - self.start) as f64 / 3600.0
    }

    pub fn drop(&self) -> u32 {
        self.from.saturating_sub(self.to)
    }

    /// Percent per hour.
    pub fn rate(&self) -> f64 {
        self.drop() as f64 / self.hours().max(1e-9)
    }
}

/// The sleeps in battery.log, oldest first: a `sleep` line, then the next `wake` line.
/// Left out: sleeps on the charger (at either end), shorter than [`MIN_SLEEP_SECS`], or
/// where the battery went up (charged without the charger seen).
pub fn parse_log(text: &str) -> Vec<Sleep> {
    let mut sleeps = Vec::new();
    // The open sleep: when, battery, on the charger.
    let mut open: Option<(i64, u32, bool)> = None;
    for line in text.lines() {
        let mut f = line.split_whitespace();
        let (Some(t), Some(event), Some(level), Some(charging)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        let (Ok(t), Ok(level)) = (t.parse::<i64>(), level.parse::<u32>()) else { continue };
        let charging = charging == "1";
        match event {
            // A second sleep without a wake (Titos restarted…): the newest counts.
            "sleep" => open = Some((t, level, charging)),
            "wake" => {
                if let Some((start, from, was_charging)) = open.take() {
                    if !was_charging && !charging && t - start >= MIN_SLEEP_SECS && level <= from {
                        sleeps.push(Sleep { start, end: t, from, to: level });
                    }
                }
            },
            _ => (),
        }
    }
    sleeps
}

/// The drain while asleep, in percent per hour, over the sleeps that ended in the last
/// [`WINDOW_SECS`] before `now`: the percents lost over the hours slept (so a long night
/// weighs more than a nap). `None` without such a sleep.
pub fn drain_per_hour(sleeps: &[Sleep], now: i64) -> Option<f64> {
    let recent: Vec<&Sleep> = sleeps.iter().filter(|s| s.end > now - WINDOW_SECS && s.end <= now).collect();
    let hours: f64 = recent.iter().map(|s| s.hours()).sum();
    if recent.is_empty() || hours <= 0.0 {
        return None;
    }
    let lost: u32 = recent.iter().map(|s| s.drop()).sum();
    Some(lost as f64 / hours)
}

pub fn load_sleeps() -> Vec<Sleep> {
    parse_log(&fs::read_to_string(path(LOG_FILE)).unwrap_or_default())
}

/// `1.2 %/h`, with one decimal below 10.
pub fn rate_label(rate: f64) -> String {
    if rate < 10.0 { format!("{:.1}%/h", rate) } else { format!("{:.0}%/h", rate) }
}

/// `7 h 05 min` / `45 min`.
pub fn duration_label(secs: i64) -> String {
    let m = secs.max(0) / 60;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{} min", m) }
}

/// How long `level` percent lasts at `rate` percent per hour (the drain asleep, where a
/// Kindle spends most of its time): `Enough for about 9 days`. `None` without a rate.
pub fn lasts_label(level: u32, rate: Option<f64>) -> Option<String> {
    let rate = rate?;
    if level == 0 {
        return None;
    }
    let hours = level as f64 / rate.max(1e-9);
    let days = (hours / 24.0).round() as u32;
    // Past two months, the battery's own leak matters more than the rate: "weeks".
    Some(if hours >= 60.0 * 24.0 {
        "Enough for weeks".to_string()
    } else if days >= 2 {
        format!("Enough for about {} days", days)
    } else if hours >= 20.0 {
        "Enough for about a day".to_string()
    } else {
        format!("Enough for about {} hours", hours.round().max(1.0) as u32)
    })
}

pub fn idle_label(min: u32) -> String {
    if min == 0 { "Never".to_string() } else { format!("{} min", min) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conf() {
        let c = PowerConf::parse("");
        assert_eq!((c.idle_min, c.off_on_sleep), (IDLE_DEFAULT, true));
        let c = PowerConf::parse("WIFI_IDLE_MIN=30\nWIFI_OFF_ON_SLEEP=0\nIDLE_BYTES=4096\n# note\n");
        assert_eq!((c.idle_min, c.off_on_sleep), (30, false));
        let mut c2 = c.clone();
        c2.idle_min = 0;
        c2.off_on_sleep = true;
        assert_eq!(c2.to_text(), "WIFI_IDLE_MIN=0\nWIFI_OFF_ON_SLEEP=1\nIDLE_BYTES=4096\n# note\n");
        assert_eq!(PowerConf::parse(&c2.to_text()), c2);
        // What the script reads: digits only, the last one wins there; garbage → defaults here.
        let c = PowerConf::parse("WIFI_IDLE_MIN=abc\nWIFI_OFF_ON_SLEEP=\n");
        assert_eq!((c.idle_min, c.off_on_sleep), (IDLE_DEFAULT, true));
    }

    const H: i64 = 3600;

    fn line(t: i64, event: &str, level: u32, charging: u8) -> String {
        format!("{} {} {} {} 2026-12-06 10:00\n", t, event, level, charging)
    }

    #[test]
    fn sleeps() {
        let mut log = String::new();
        // A night: 8 h, 90 → 86.
        log += &line(0, "sleep", 90, 0);
        log += &line(8 * H, "wake", 86, 0);
        // Too short.
        log += &line(9 * H, "sleep", 86, 0);
        log += &line(9 * H + 300, "wake", 86, 0);
        // On the charger, at the start or at the end.
        log += &line(10 * H, "sleep", 86, 1);
        log += &line(12 * H, "wake", 90, 1);
        log += &line(13 * H, "sleep", 90, 0);
        log += &line(14 * H, "wake", 95, 1);
        // Battery up without the charger seen.
        log += &line(15 * H, "sleep", 50, 0);
        log += &line(16 * H, "wake", 60, 0);
        // Two sleeps in a row (Titos restarted): the second one counts. A stray wake.
        log += &line(20 * H, "sleep", 80, 0);
        log += &line(21 * H, "sleep", 79, 0);
        log += &line(23 * H, "wake", 78, 0);
        log += &line(24 * H, "wake", 70, 0);
        log += "garbage\n\n1 sleep x 0\n";
        let s = parse_log(&log);
        assert_eq!(s, vec![Sleep { start: 0, end: 8 * H, from: 90, to: 86 },
                           Sleep { start: 21 * H, end: 23 * H, from: 79, to: 78 }]);
        assert_eq!(s[0].drop(), 4);
        assert!((s[0].rate() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn drain() {
        let now = 30 * 86_400;
        assert_eq!(drain_per_hour(&[], now), None);
        let s = [
            // Older than the window: left out.
            Sleep { start: now - 8 * 86_400 - 8 * H, end: now - 8 * 86_400, from: 100, to: 50 },
            // 8 h, 4 %, then 2 h, 2 %: 6 % over 10 h, not the mean of 0.5 and 1.
            Sleep { start: now - 2 * 86_400, end: now - 2 * 86_400 + 8 * H, from: 90, to: 86 },
            Sleep { start: now - 4 * H, end: now - 2 * H, from: 86, to: 84 },
        ];
        assert!((drain_per_hour(&s, now).unwrap() - 0.6).abs() < 1e-9);
        assert_eq!(rate_label(0.6), "0.6%/h");
        assert_eq!(rate_label(12.3), "12%/h");
        assert_eq!(duration_label(7 * H + 5 * 60), "7 h 05 min");
        assert_eq!(duration_label(45 * 60), "45 min");
        assert_eq!(idle_label(0), "Never");
    }

    #[test]
    fn lasts() {
        assert_eq!(lasts_label(80, None), None);
        assert_eq!(lasts_label(0, Some(0.5)), None);
        // 78 % at 0.4 %/h: 195 h, 8 days.
        assert_eq!(lasts_label(78, Some(0.4)).unwrap(), "Enough for about 8 days");
        assert_eq!(lasts_label(30, Some(1.2)).unwrap(), "Enough for about a day");
        assert_eq!(lasts_label(10, Some(1.0)).unwrap(), "Enough for about 10 hours");
        assert_eq!(lasts_label(90, Some(0.0)).unwrap(), "Enough for weeks");
        assert_eq!(lasts_label(100, Some(0.06)).unwrap(), "Enough for weeks");
    }
}
