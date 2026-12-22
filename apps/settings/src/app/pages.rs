//! What every page shows: its rows, built from Titos' settings and what was read from the
//! device. The main page: the status card, then six groups whose subtitles say what they're
//! set to now. Below them, at most two levels (long lists, Wi-Fi, Explain's keys aside).

use std::path::Path;
use ui::device::CURRENT_DEVICE;

use ui::{adblock, ai};
use ui::extras::{self, ExtraKind, Pack, Status};
use crate::conf::BUTTON_HOLD_ACTIONS;
use crate::sys::{self, Network, LEVEL_MAX};
use crate::power;
use super::*;

/// A line in place of what isn't read yet.
fn checking() -> Row {
    Row::new(Kind::Text("Checking…".to_string()), None)
}

/// What a tap says on a control whose value isn't read yet.
const STILL_CHECKING: &str = "Still checking: a moment.";

/// The orientations: the rotation lock's value, the choice's label, what it does.
const ORIENTATIONS: [(Option<&str>, &str, &str); 4] = [
    (None, "Auto", "The screen turns with the Kindle"),
    (Some("portrait"), "Portrait", "Always upright"),
    (Some("landscape"), "Landscape", "Always sideways"),
    (Some("current"), "As now", "Stays as it is now"),
];

impl SettingsApp {
    pub(super) fn rows(&self) -> Vec<Row> {
        let d = &self.data;
        let c = &self.conf;
        let mut rows = match self.page() {
            Page::Main => self.main_rows(),
            Page::Reading => self.reading_rows(),
            Page::Light => self.light_rows(),
            Page::Resting => self.resting_rows(),
            Page::Connections => self.connections_rows(),
            Page::Kindle => self.kindle_rows(),

            // ---------------------------------------------------------------- Reading
            Page::ButtonHold(top) => {
                let current = c.button_hold(*top).to_string();
                BUTTON_HOLD_ACTIONS.iter()
                    .map(|&(key, label)| radio(label, current == key, Action::SetButtonHold(*top, key)))
                    .collect()
            },
            Page::Ai => self.ai_rows(),
            Page::AiProvider(f) => self.ai_provider_rows(f),
            Page::Browser => self.browser_rows(),

            // ---------------------------------------------------------------- Light and night
            Page::ScheduleTime(which) => {
                let which = *which;
                let current = c.warmth_schedule_time(which);
                // Every half hour, around where each time usually is.
                let first = [16 * 2, 17 * 2, 4 * 2][which.min(2) as usize];
                let count = [17, 19, 15][which.min(2) as usize];
                half_hours(first, count).into_iter()
                    .map(|time| radio(&time, time == current, Action::SetScheduleTime(which, time.clone())))
                    .collect()
            },
            Page::ScheduleTarget => {
                let target = percent_to_level(c.warmth_schedule_target());
                (1..=LEVEL_MAX / 2).map(|i| {
                    let level = 2 * i;
                    radio(&format!("{} of {}", level, LEVEL_MAX), level == target, Action::SetScheduleTarget(level))
                }).collect()
            },
            Page::NightTime(which) => {
                let which = *which;
                let current = c.night_time(which);
                let (first, count) = if which == 0 { (19 * 2, 13) } else { (5 * 2, 11) };
                half_hours(first, count).into_iter()
                    .map(|time| radio(&time, time == current, Action::SetNightTime(which, time.clone())))
                    .collect()
            },

            // ---------------------------------------------------------------- Resting
            Page::AutoSleep => {
                let known = d.known.contains(&Probe::SleepTimeout);
                let mut rows: Vec<Row> = if known { Vec::new() } else { vec![checking()] };
                rows.extend(SLEEP_CHOICES.iter().map(|&m| {
                    let action = if known { Action::SetSleep(m * 60) } else { Action::Unavailable(STILL_CHECKING) };
                    radio(&format!("After {} minutes", m), known && d.sleep_secs == m * 60, action)
                }));
                rows
            },
            Page::WifiIdle => {
                let mut rows = vec![Row::new(Kind::Text("Wi-Fi turns off by itself after this long without traffic. \
                    Never while an SSH session or Wi-Fi Transfer uses it, nor while SSH over Wi-Fi is on \
                    (but \"Wi-Fi off while asleep\" still turns it off for the night).".to_string()), None)];
                rows.extend(power::IDLE_CHOICES.iter().map(|&m| {
                    let label = if m == 0 { "Never".to_string() } else { format!("After {} minutes", m) };
                    radio(&label, d.power.idle_min == m, Action::SetWifiIdle(m))
                }));
                rows
            },
            Page::Wallpaper(deep) => self.wallpaper_rows(*deep),
            Page::HomePicture => self.home_picture_rows(),
            Page::HomePictures => {
                let mut rows = self.picture_rows(&c.home_picture(), true, Action::SetHomePicture);
                rows.extend(self.more_rows(ExtraKind::Pictures, "More pictures"));
                rows
            },
            Page::SystemFont => self.system_font_rows(),
            Page::IconPack => self.icon_pack_rows(),
            Page::Extras => self.extras_rows(),
            Page::Themes => self.theme_rows(),
            Page::Appearance => self.appearance_rows(),
            Page::Layouts => self.layout_rows(),
            Page::LayoutPreview(id) => self.layout_preview_rows(id),
            Page::Battery => self.battery_rows(),

            // ---------------------------------------------------------------- Home
            Page::Apps => {
                let mut rows = vec![section(format!("Installed apps ({})", installed_apps().len()))];
                for i in installed_apps() {
                    let (name, icon, _, _) = APPS[i];
                    let size = d.sizes.as_ref().map(|s| sys::human_size(s[i].0 + s[i].1));
                    rows.push(nav(icon, name, None, size, Action::Open(Page::App(i))));
                }
                rows
            },
            Page::App(i) => {
                let (_, _, program, data) = APPS[*i];
                let sizes = d.sizes.as_ref().map(|s| s[*i]);
                let mut rows = Vec::new();
                if !program.is_empty() {
                    rows.push(info("Installed in", program));
                    rows.push(info("App size", sizes.map_or("…".to_string(), |s| sys::human_size(s.0))));
                } else {
                    rows.push(info("Part of", "Titos Reader"));
                }
                if !data.is_empty() {
                    rows.push(info("Data in", data));
                    rows.push(info("Data size", sizes.map_or("…".to_string(), |s| sys::human_size(s.1))));
                }
                rows
            },

            // ---------------------------------------------------------------- Connections
            Page::Network => self.network_rows(),
            Page::NetworkInfo => {
                if !d.known.contains(&Probe::Connection) {
                    vec![checking()]
                } else if !d.wifi.connected() && d.connection.is_empty() {
                    vec![Row::new(Kind::Text("Not connected to a network.".to_string()), None)]
                } else {
                    d.connection.iter().map(|(l, v)| info(l, v.clone())).collect()
                }
            },
            Page::Saved => {
                let mut rows: Vec<Row> = d.profiles.iter().map(|p| {
                    let current = d.wifi.connected() && d.wifi.essid.as_deref() == Some(p.essid.as_str());
                    Row::new(Kind::Nav { icon: "wifi", title: p.essid.clone(), sub: current.then(|| "Connected".to_string()),
                                         value: Some("Forget".to_string()), chevron: false, big: false, dim: false },
                             Some(Action::Forget(p.netid, p.essid.clone())))
                }).collect();
                if rows.is_empty() && !d.known.contains(&Probe::Profiles) {
                    rows.push(checking());
                } else if rows.is_empty() {
                    rows.push(Row::new(Kind::Text("No saved networks.".to_string()), None));
                }
                rows
            },
            Page::Name(f) => {
                let mut rows = vec![
                    Row::new(Kind::Text("Shown on Home in the Wibu layout, beside the logo, in place of “Titos”. \
                                         The globe key types Vietnamese (Telex).".to_string()), None),
                    Row::new(Kind::Field { label: "Name".to_string(), text: f.text.clone(), focused: self.kbd.is_some(),
                                           secret: false, show: true }, Some(Action::NameFocus)),
                    Row::new(Kind::Button { title: "Save".to_string() }, Some(Action::NameSave)),
                ];
                if !c.home_name().is_empty() {
                    rows.push(Row::new(Kind::Nav { icon: "undo", title: "Use “Titos” again".to_string(), sub: None, value: None,
                                                   chevron: false, big: false, dim: false }, Some(Action::NameReset)));
                }
                rows
            },
            Page::Join(e) => {
                let mut rows = Vec::new();
                if e.ask_name {
                    rows.push(Row::new(Kind::Field { label: "Network name".to_string(), text: e.name.clone(),
                                                     focused: e.focus == 0, secret: false, show: true }, Some(Action::Focus(0))));
                } else {
                    rows.push(Row::new(Kind::Text(format!("Enter the password for “{}”.", e.name.text)), None));
                }
                if e.secured {
                    rows.push(Row::new(Kind::Field { label: "Password".to_string(), text: e.password.clone(),
                                                     focused: e.focus == 1, secret: true, show: e.show }, Some(Action::Focus(1))));
                    rows.push(Row::new(Kind::Radio { title: "Show password".to_string(), sub: None, on: e.show }, Some(Action::ShowPassword)));
                }
                if let Some(err) = &e.error {
                    rows.push(Row::new(Kind::Text(err.clone()), None));
                }
                let title = if d.joining { "Connecting…" } else { "Connect" };
                rows.push(Row::new(Kind::Button { title: title.to_string() }, Some(Action::Submit)));
                rows
            },
            Page::Bluetooth => self.bluetooth_rows(),
            Page::BtDevice(address) => self.bt_device_rows(address),
            Page::Ssh => vec![
                info("Status", self.read_or(Probe::Ssh, if d.ssh { "Running" } else { "Stopped" })),
                info("USB cable", self.read_or(Probe::Usb, usb_mode(d.usb_ssh))),
                info("Server", "Dropbear (Jobman)"),
                info("Port", "22"),
                info("Wi-Fi address", self.read_or(Probe::Ssh, d.ip.as_deref().unwrap_or("Not connected"))),
                Row::new(Kind::Text("SSH over the USB cable or the drive: Connections → USB cable, or Tools → SSH in Titos. \
                                     The server itself isn't stopped from here: it's what deploys and debugs Titos.".to_string()), None),
            ],

            // ---------------------------------------------------------------- This Kindle
            Page::Storage => {
                let cache = d.cache.map_or("…".to_string(), sys::human_size);
                vec![
                    Row::new(Kind::Storage, None),
                    nav("brush", "Clear cache", Some(format!("Thumbnails and old logs ({})", cache)), None, Action::ClearCache),
                ]
            },
            Page::DateTime => {
                let now = ui::chrono::Local::now();
                vec![
                    info("Date", now.format("%A, %B %-d, %Y").to_string()),
                    info("Time", clock(c.clock_24h(), &now)),
                    info("Time zone", self.zone_text()),
                    Row::new(Kind::Choice { icon: "clock", title: "Clock".to_string(), sub: None,
                                            options: vec!["24-hour".to_string(), "12-hour".to_string()],
                                            actions: vec![Action::SetClock24(true), Action::SetClock24(false)],
                                            chosen: (!c.clock_24h()) as usize }, None),
                    nav("refresh-cw", if d.syncing { "Syncing…" } else { "Sync time now" },
                        Some("From the internet (needs Wi-Fi)".to_string()), None, Action::SyncTime),
                ]
            },
            Page::TimeZone => sys::ZONES.iter().map(|&(name, tz)| {
                radio(&format!("{} · {}", sys::offset_label(sys::posix_offset(tz)), city(name)), d.zone == name, Action::SetZone(name))
            }).collect(),
            Page::About => {
                let mut rows = vec![
                    info("Model", CURRENT_DEVICE.marketing_name()),
                    info("Firmware", sys::firmware()),
                    info("Launcher", titos_version()),
                    info("System partition", if sys::rootfs_writable() {
                        "Writable: restart the Kindle".to_string()
                    } else {
                        "Read-only".to_string()
                    }),
                    info("Amazon updates", if sys::ota_blocked() {
                        "Blocked".to_string()
                    } else {
                        "Not blocked (Jobman: Disable OTA Updates)".to_string()
                    }),
                    info("Battery", self.read_or(Probe::Battery, &d.battery.level.map_or("?".to_string(), |l| format!("{}%", l)))),
                ];
                if let Some(s) = &d.storage {
                    rows.push(info("Storage", format!("{} free of {}", sys::human_size(s.free), sys::human_size(s.total))));
                }
                if let Some((total, avail)) = sys::memory() {
                    rows.push(info("Memory", format!("{} free of {}", sys::human_size(avail), sys::human_size(total))));
                }
                rows.push(info("Wi-Fi MAC", self.read_or(Probe::Mac, d.mac.as_deref().unwrap_or("?"))));
                if let Some(ip) = &d.ip {
                    rows.push(info("IP address", ip.clone()));
                }
                rows.push(info("Uptime", sys::uptime()));
                rows
            },
        };
        if let Some(last) = rows.last_mut() {
            last.last = true;
        }
        rows
    }

    /// `value`, once `probe` has answered.
    fn read_or(&self, probe: Probe, value: &str) -> String {
        if self.data.known.contains(&probe) { value.to_string() } else { "…".to_string() }
    }

    fn zone_text(&self) -> String {
        let d = &self.data;
        if d.known.contains(&Probe::Offset) { zone_label(&d.zone, d.offset) } else { city(&d.zone) }
    }

    // -------------------------------------------------------------------- Main

    fn main_rows(&self) -> Vec<Row> {
        let groups: [(&str, &str, String, Page); 6] = [
            ("layers", "Appearance", self.appearance_sub(), Page::Appearance),
            ("book-open", "Reading", self.reading_summary(), Page::Reading),
            ("sun", "Light and night", self.light_summary(), Page::Light),
            ("moon", "Resting", self.resting_summary(), Page::Resting),
            ("wifi", "Connections", self.connections_summary(), Page::Connections),
            ("smartphone", "This Kindle", self.kindle_summary(), Page::Kindle),
        ];
        let mut rows = vec![Row::new(Kind::Status, None)];
        rows.extend(groups.into_iter().map(|(icon, title, sub, page)| {
            Row::new(Kind::Nav { icon, title: title.to_string(), sub: Some(sub), value: None, chevron: true, big: true, dim: false },
                     Some(Action::Open(page)))
        }));
        rows
    }

    /// What the status card shows.
    pub(super) fn card(&self) -> status_card::Card {
        let d = &self.data;
        let loaded = d.overview_at.is_some();
        let b = &d.battery;
        let charging = matches!(b.status.as_str(), "Charging" | "Full");
        let rate = power::drain_per_hour(&d.sleeps, ui::chrono::Local::now().timestamp());
        let battery_note = if !loaded {
            "…".to_string()
        } else if charging || b.usb {
            battery_state(b)
        } else {
            b.level.and_then(|l| power::lasts_label(l, rate)).unwrap_or_else(|| battery_state(b))
        };
        let (storage, storage_note, used) = match d.usage {
            Some(u) if u.total > 0 => (format!("{} free", sys::human_size(u.free)),
                                       format!("{} of {} used", sys::human_size(u.used), sys::human_size(u.total)),
                                       Some(u.used as f32 / u.total as f32)),
            _ => ("Storage".to_string(), if loaded { "Can't measure it".to_string() } else { "Measuring…".to_string() }, None),
        };
        let wifi = if !loaded {
            "Wi-Fi…".to_string()
        } else if let Some(name) = d.wifi.essid.as_ref().filter(|_| d.wifi.connected()) {
            name.clone()
        } else if d.wifi.enabled {
            "Not connected".to_string()
        } else {
            "Wi-Fi off".to_string()
        };
        let bluetooth = if !loaded {
            "Bluetooth…".to_string()
        } else if let Some(name) = &d.bt.connected {
            name.clone()
        } else if d.bt.on {
            "No device".to_string()
        } else {
            "Bluetooth off".to_string()
        };
        status_card::Card {
            battery: b.level.map_or(if loaded { "?" } else { "…" }.to_string(), |l| format!("{}%", l)),
            battery_note, charging, storage, storage_note, used,
            wifi, wifi_on: d.wifi.connected(),
            bluetooth, bluetooth_on: d.bt.connected.is_some(),
        }
    }

    fn reading_summary(&self) -> String {
        let c = &self.conf;
        let buttons = if c.buttons_inverted() { "Swapped buttons" } else { "Standard buttons" };
        let screen = match c.rotation_lock().as_deref() {
            // No accelerometer (Paperwhite 12): nothing turns it.
            None if !CURRENT_DEVICE.has_gyroscope() => "rotation locked",
            None => "auto rotation",
            Some("portrait") => "portrait",
            Some("landscape") => "landscape",
            _ => "rotation locked",
        };
        if CURRENT_DEVICE.has_page_turn_buttons() {
            format!("{} · {} · Explain with {}", buttons, screen, self.data.ai.current().name)
        } else {
            format!("{} · Explain with {}", capitalized(screen), self.data.ai.current().name)
        }
    }

    fn light_summary(&self) -> String {
        let c = &self.conf;
        let mut parts = Vec::new();
        if c.warmth_schedule() && CURRENT_DEVICE.has_natural_light() {
            parts.push(format!("Warmer from {}", c.warmth_schedule_time(0)));
        }
        let night = match (c.night_dark(), c.night_wifi_off()) {
            (true, true) => Some("dark pages and Wi-Fi off"),
            (true, false) => Some("dark pages"),
            (false, true) => Some("Wi-Fi off"),
            (false, false) => None,
        };
        if let Some(n) = night {
            parts.push(format!("{} from {}", n, c.night_time(0)));
        }
        if self.data.light.auto {
            parts.push("auto brightness".to_string());
        }
        if parts.is_empty() {
            return "No schedule: the light stays as you set it".to_string();
        }
        sentence(&parts.join(" · "))
    }

    fn resting_summary(&self) -> String {
        let d = &self.data;
        let mut s = match d.sleep_secs {
            0 if d.overview_at.is_none() => "Auto sleep".to_string(),
            0 => "Never sleeps by itself".to_string(),
            secs => format!("Sleep after {} min", secs / 60),
        };
        s.push_str(&format!(" · {}", wallpaper_name(&self.conf.wallpaper(false))));
        if d.power.off_on_sleep {
            s.push_str(" · Wi-Fi off asleep");
        }
        s
    }

    fn connections_summary(&self) -> String {
        let d = &self.data;
        if d.overview_at.is_none() {
            return "Wi-Fi, Bluetooth, USB cable, SSH".to_string();
        }
        let wifi = if d.wifi.connected() {
            format!("Wi-Fi: {}", d.wifi.essid.clone().unwrap_or_else(|| "connected".to_string()))
        } else if d.wifi.enabled {
            "Wi-Fi on".to_string()
        } else {
            "Wi-Fi off".to_string()
        };
        let bt = match (&d.bt.connected, d.bt.on) {
            (Some(name), _) => format!("Bluetooth: {}", name),
            (None, true) => "Bluetooth on".to_string(),
            (None, false) => "Bluetooth off".to_string(),
        };
        format!("{} · {} · USB: {}", wifi, bt, if d.usb_ssh { "SSH" } else { "drive" })
    }

    fn kindle_summary(&self) -> String {
        let d = &self.data;
        let backup = d.backups.first().and_then(|(p, _)| std::fs::metadata(p).ok()?.modified().ok())
            .map(|t| ui::chrono::DateTime::<ui::chrono::Local>::from(t).format("last backup %b %-d").to_string())
            .unwrap_or_else(|| "no backup yet".to_string());
        let summary = match d.usage {
            Some(u) => format!("{} free · {} · update, restart", sys::human_size(u.free), backup),
            None => format!("Storage, date and time · {} · update, restart", backup),
        };
        // Left writable, the system partition can be damaged by a freeze: said first.
        if sys::rootfs_writable() {
            format!("System partition writable: restart · {}", summary)
        } else {
            summary
        }
    }

    // -------------------------------------------------------------------- Groups

    fn reading_rows(&self) -> Vec<Row> {
        let c = &self.conf;
        let inv = c.buttons_inverted();
        let lock = c.rotation_lock();
        // No accelerometer (Paperwhite 12): no Auto, and the screen stays as it is without a lock.
        let orientations: Vec<_> = ORIENTATIONS.iter().filter(|(l, _, _)| l.is_some() || CURRENT_DEVICE.has_gyroscope()).collect();
        let orientation = orientations.iter().position(|(l, _, _)| l.as_deref() == lock.as_deref())
            .unwrap_or(orientations.len() - 1);
        let closes = c.finished_closes();
        let kindle_taps = c.tap_zones_kindle();
        let adblock = if self.data.adblock.enabled { "Ads blocked" } else { "Ads not blocked" };
        let mut rows = vec![
            section("Turning pages"),
            choice("page-turn", "Buttons",
                   Some(if inv { "Upper button: next page · lower: previous" } else { "Upper button: previous page · lower: next" }),
                   &[("Standard", Action::SetButtons(false)), ("Swapped", Action::SetButtons(true))], inv as usize),
            nav("page-turn", &format!("Upper button held: {}", button_hold_label(c.button_hold(true))), None, None,
                Action::Open(Page::ButtonHold(true))),
            nav("page-turn", &format!("Lower button held: {}", button_hold_label(c.button_hold(false))), None, None,
                Action::Open(Page::ButtonHold(false))),
            choice("page-turn", "Taps on the page",
                   Some(if kindle_taps { "Left quarter: back · elsewhere: next · top or bottom edge: the bars" }
                        else { "Left fifth: back · right fifth: next · middle: the bars" }),
                   &[("Like a Kindle", Action::SetTapZones(true)), ("Three columns", Action::SetTapZones(false))],
                   (!kindle_taps) as usize),
            choice("rotate", "Screen", Some(orientations[orientation].2),
                   &orientations.iter().map(|&&(l, label, _)| (label, Action::SetOrientation(l))).collect::<Vec<_>>(), orientation),
            section("Books"),
            choice("book", "When a book ends",
                   Some(if closes { "Titos closes it and goes back home" } else { "Titos only says so: the book stays open" }),
                   &[("Close it", Action::SetFinished(true)), ("Just say so", Action::SetFinished(false))], (!closes) as usize),
            nav("sparkle", "Explain", Some(format!("Asks {} about words and passages", self.data.ai.current().name)), None,
                Action::Open(Page::Ai)),
            nav("globe", "Web pages", Some(format!("{} in pages opened in Full page", adblock)), None, Action::Open(Page::Browser)),
        ];
        // The Voyage's PagePress sensors: how hard to press them, after the held buttons.
        if CURRENT_DEVICE.model == ui::device::Model::KindleVoyage {
            let press = c.page_press();
            rows.insert(4, choice("page-turn", "Press force",
                                  Some(match press {
                                      0 => "PagePress turns the page at a light press",
                                      2 => "PagePress needs a firm press",
                                      _ => "PagePress needs a medium press (the Kindle's default)",
                                  }),
                                  &[("Light", Action::SetPagePress(0)), ("Medium", Action::SetPagePress(1)),
                                    ("Firm", Action::SetPagePress(2))], press as usize));
        }
        // The page buttons' rows: none on the Paperwhite 12.
        if !CURRENT_DEVICE.has_page_turn_buttons() {
            rows.drain(1..4);
        }
        rows
    }

    fn light_rows(&self) -> Vec<Row> {
        let c = &self.conf;
        // The Oasis 2 has no warmth: no evening.
        let has_warmth = CURRENT_DEVICE.has_natural_light();
        let hint = if has_warmth { "Brightness and warmth right now" } else { "Brightness right now" };
        let mut rows = vec![
            Row::new(Kind::Rhythm, None),
            Row::new(Kind::Hint { icon: "sliders", text: format!("{}: pull down the Quick Panel from the top of the screen.", hint) }, None),
        ];
        let warm = has_warmth && c.warmth_schedule();
        if has_warmth {
            rows.push(section("Evening"));
            rows.push(toggle("thermometer", "Warmer light in the evening", Some("Little by little; a change by hand pauses it"),
                             warm, Action::ToggleWarmthSchedule));
        }
        if warm {
            let target = percent_to_level(c.warmth_schedule_target());
            rows.extend([
                nav("clock", &format!("Warmer from {}", c.warmth_schedule_time(0)), None, None, Action::Open(Page::ScheduleTime(0))),
                nav("clock", &format!("Warmest at {}", c.warmth_schedule_time(1)), None, None, Action::Open(Page::ScheduleTime(1))),
                nav("thermometer", &format!("Warmth at night: {} of {}", target, LEVEL_MAX), None, None, Action::Open(Page::ScheduleTarget)),
            ]);
        }
        rows.push(section("Night"));
        rows.push(toggle("contrast", "Dark pages at night", Some("In the reader only: Titos' other screens stay light"),
                         c.night_dark(), Action::ToggleNightDark));
        rows.push(toggle("wifi-off", "Wi-Fi off at night", None, c.night_wifi_off(), Action::ToggleNightWifi));
        if c.night_dark() || c.night_wifi_off() {
            rows.push(nav("moon", &format!("Night from {}", c.night_time(0)), None, None, Action::Open(Page::NightTime(0))));
            rows.push(nav("sun", &format!("Morning at {}", c.night_time(1)), None, None, Action::Open(Page::NightTime(1))));
        }
        rows.push(section("Day"));
        // powerd's automatic brightness needs the light sensor (only the Signature Edition of the Paperwhite 12).
        if CURRENT_DEVICE.has_lightsensor() && !self.data.known.contains(&Probe::Light) {
            rows.push(Row::new(Kind::Text("Auto brightness: checking…".to_string()), None));
        } else if CURRENT_DEVICE.has_lightsensor() {
            rows.push(toggle("sun-auto", "Auto brightness", Some("The light follows the room's"), self.data.light.auto, Action::ToggleAutoBrightness));
        }
        if warm {
            rows.push(nav("sun", &format!("Back to normal at {}", c.warmth_schedule_time(2)), Some("The warmth goes back to 0".to_string()),
                          None, Action::Open(Page::ScheduleTime(2))));
        }
        rows
    }

    /// The strip's day, from the settings.
    pub(super) fn rhythm(&self) -> rhythm::Rhythm {
        let c = &self.conf;
        let h = |s: String, default: f32| rhythm::hours(&s).unwrap_or(default);
        let now = ui::chrono::Local::now();
        let now = ui::chrono::Timelike::hour(&now) as f32 + ui::chrono::Timelike::minute(&now) as f32 / 60.0;
        rhythm::Rhythm {
            warm: (c.warmth_schedule() && CURRENT_DEVICE.has_natural_light()).then(|| rhythm::Warm {
                start: h(c.warmth_schedule_time(0), 20.0),
                end: h(c.warmth_schedule_time(1), 23.0),
                morning: h(c.warmth_schedule_time(2), 7.0),
            }),
            night: (c.night_dark() || c.night_wifi_off()).then(|| rhythm::Night {
                start: h(c.night_time(0), 22.0),
                morning: h(c.night_time(1), 7.0),
                dark: c.night_dark(),
                wifi_off: c.night_wifi_off(),
            }),
            now,
            warmth_lane: CURRENT_DEVICE.has_natural_light(),
        }
    }

    fn resting_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let c = &self.conf;
        let sleep = if !d.known.contains(&Probe::SleepTimeout) { "Auto sleep".to_string() } else if d.sleep_secs == 0 { "Never sleeps by itself".to_string() } else { format!("Sleep after {}", minutes(d.sleep_secs)) };
        let b = &d.battery;
        let level = self.read_or(Probe::Battery, &b.level.map_or("?".to_string(), |l| format!("{}%", l)));
        let rate = power::drain_per_hour(&d.sleeps, ui::chrono::Local::now().timestamp());
        let lasts = b.level.and_then(|l| power::lasts_label(l, rate)).filter(|_| b.status == "Discharging");
        let battery_sub = match rate {
            Some(r) => format!("Asleep it loses {} · details and history", power::rate_label(r)),
            None => "Details, and what it loses asleep".to_string(),
        };
        vec![
            nav("moon", &sleep, Some("When nothing is touched".to_string()), None, Action::Open(Page::AutoSleep)),
            nav("image", &format!("Sleep screen: {}", wallpaper_name(&c.wallpaper(false))), picture_name(&c.wallpaper(false)), None,
                Action::Open(Page::Wallpaper(false))),
            nav("image", &format!("Deep sleep screen: {}", wallpaper_name(&c.wallpaper(true))),
                Some(picture_name(&c.wallpaper(true)).map_or("Shown while powered off".to_string(), |n| format!("Shown while powered off · {}", n))),
                None, Action::Open(Page::Wallpaper(true))),
            section("Wi-Fi"),
            toggle("wifi-off", "Wi-Fi off while asleep", Some("Saves battery overnight"), d.power.off_on_sleep, Action::ToggleWifiSleep),
            nav("wifi-off", &if d.power.idle_min == 0 { "Wi-Fi stays on when idle".to_string() } else {
                    format!("Wi-Fi off after {} idle", power::idle_label(d.power.idle_min)) },
                Some("No traffic for a while".to_string()), None, Action::Open(Page::WifiIdle)),
            section("Battery"),
            nav("battery", &format!("Battery {} · {}", level, lasts.unwrap_or_else(|| battery_state(b))), Some(battery_sub), None,
                Action::Open(Page::Battery)),
            nav("power", "Sleep now", None, None, Action::SleepNow),
        ]
    }

    fn battery_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let b = &d.battery;
        let now = ui::chrono::Local::now().timestamp();
        let rate = power::drain_per_hour(&d.sleeps, now);
        let mut rows = vec![info("Level", b.level.map_or("?".to_string(), |l| format!("{}%", l))),
                            info("Status", battery_state(b))];
        if let Some(lasts) = b.level.and_then(|l| power::lasts_label(l, rate)).filter(|_| b.status == "Discharging") {
            rows.push(info("Lasts (asleep)", lasts.trim_start_matches("Enough for ").to_string()));
        }
        if let Some(m) = b.minutes_left.filter(|_| b.status == "Discharging") {
            rows.push(info("Time left awake", format!("{} h {} min", m / 60, m % 60)));
        }
        rows.push(info("Health", if b.health.is_empty() { "?".to_string() } else { b.health.clone() }));
        // Against when new: the gauge's own figure, else full over design.
        let mah = b.capacity_mah.zip(b.design_mah);
        let pct = b.age_pct.or(mah.filter(|&(_, dc)| dc > 0).map(|(c, dc)| c * 100 / dc));
        match (pct, mah) {
            (Some(p), Some((c, dc))) => rows.push(info("Capacity vs new", format!("{}% · {} of {} mAh", p.min(100), c, dc))),
            (Some(p), None) => rows.push(info("Capacity vs new", format!("{}%", p.min(100)))),
            (None, Some((c, dc))) => rows.push(info("Capacity", format!("{} of {} mAh", c, dc))),
            (None, None) => {}
        }
        if let Some(cy) = b.cycles {
            rows.push(info("Charge cycles", cy.to_string()));
        }
        if let Some(t) = b.temp_c {
            rows.push(info("Temperature", format!("{:.0} °C", t)));
        }
        if let Some(v) = b.voltage_mv {
            rows.push(info("Voltage", format!("{:.2} V", v as f32 / 1000.0)));
        }
        rows.push(section("Asleep"));
        let recent = d.sleeps.iter().filter(|s| s.end > now - power::WINDOW_SECS).count();
        rows.push(info("Drain, last 7 days", rate.map_or("No data yet".to_string(), power::rate_label)));
        rows.push(info("Sleeps counted", recent.to_string()));
        if !d.sleeps.is_empty() {
            rows.push(section("Last sleeps"));
        }
        for s in d.sleeps.iter().rev().take(6) {
            let when = ui::chrono::TimeZone::timestamp_opt(&ui::chrono::Local, s.start, 0).single()
                .map_or("?".to_string(), |t| t.format("%b %-d, %H:%M").to_string());
            rows.push(info(&when, format!("{} · -{}% · {}", power::duration_label(s.end - s.start), s.drop(),
                                          power::rate_label(s.rate()))));
        }
        rows.push(Row::new(Kind::Text("The battery at every sleep and wake, as Titos records it. Sleeps on the charger \
                                      or shorter than 10 minutes are left out; longer ones weigh more. How long it lasts \
                                      counts the Kindle asleep: reading uses more.".to_string()), None));
        rows
    }

    fn wallpaper_rows(&self, deep: bool) -> Vec<Row> {
        let s = self.conf.wallpaper(deep);
        let logo = if deep { "“Powered off” in white on black" } else { "“Sleeping” on a plain screen" };
        let mut rows = vec![
            Row::new(Kind::Radio { title: "Titos logo".to_string(), sub: Some(logo.to_string()), on: s == "logo:" },
                     Some(Action::SetWallpaper(deep, "logo:".to_string()))),
            Row::new(Kind::Radio { title: "Book cover".to_string(), sub: Some("The cover of the book you're reading".to_string()), on: s == "cover:" },
                     Some(Action::SetWallpaper(deep, "cover:".to_string()))),
        ];
        // Asleep only: powered off, a passage picked at sleep time or a clock that
        // stops would make little sense.
        if !deep {
            for (value, title, sub) in SMART_SLEEP_SCREENS {
                rows.push(Row::new(Kind::Radio { title: title.to_string(), sub: Some(sub.to_string()), on: s == value },
                                   Some(Action::SetWallpaper(deep, value.to_string()))));
            }
        }
        rows.extend(self.picture_rows(&s, false, |value| Action::SetWallpaper(deep, value)));
        rows.extend(self.more_rows(ExtraKind::Pictures, "More pictures"));
        rows
    }

    /// Default, None, then Pictures: chosen once a picture is, which its page does.
    fn home_picture_rows(&self) -> Vec<Row> {
        let s = self.conf.home_picture();
        let picture = !s.ends_with(':');
        let count = self.data.pictures.len();
        let sub = match picture_name(&s) {
            Some(name) if picture => name,
            _ if count == 0 => format!("None yet in “{}”", home_pictures_folder()),
            _ => format!("{} in “{}”", plural(count, "picture"), home_pictures_folder()),
        };
        vec![
            Row::new(Kind::Radio { title: "Default".to_string(),
                                   sub: Some("Titos' drawing: a tree and someone reading under it".to_string()), on: s == "titos:" },
                     Some(Action::SetHomePicture("titos:".to_string()))),
            Row::new(Kind::Radio { title: "None".to_string(), sub: Some("A plain white screen".to_string()), on: s == "none:" },
                     Some(Action::SetHomePicture("none:".to_string()))),
            Row::new(Kind::Radio { title: "Pictures".to_string(), sub: Some(sub), on: picture },
                     Some(Action::Open(Page::HomePictures))),
            Row::new(Kind::Text("Your picture fills the screen behind every layout, cut to its shape and \
                                faded as much as text needs to stay readable. Changes when you leave Settings. Sleep screen pictures \
                                have a folder of their own, under Resting.".to_string()), None),
        ]
    }

    fn system_font_rows(&self) -> Vec<Row> {
        let chosen = self.conf.ui_font();
        // SF Pro and Segoe UI only once their files are in /mnt/us/fonts.
        let fonts = UiFont::ALL.iter().filter(|&&f| f == chosen || !f.from_user_fonts() || f.available());
        let mut rows: Vec<Row> = fonts.map(|&font| {
            let sub = if font == UiFont::default() { Some("Default".to_string()) } else { None };
            Row::new(Kind::Radio { title: font.name().to_string(), sub, on: font == chosen }, Some(Action::SetUiFont(font)))
        }).collect();
        rows.push(Row::new(Kind::Text("The font of Titos' screens, menus and every app. Books keep the font chosen \
                                      while reading. Changes when you leave Settings.".to_string()), None));
        rows
    }

    fn icon_pack_rows(&self) -> Vec<Row> {
        let chosen = self.conf.icons();
        let mut packs = self.data.icon_packs.clone();
        // Chosen by hand in titos.toml, or since taken away: still shown.
        if chosen != ui::titos_file::DEFAULT_ICON_PACK && !packs.contains(&chosen) {
            packs.insert(0, chosen.clone());
        }
        let mut rows = vec![Row::new(Kind::Radio { title: "Default".to_string(), sub: Some("Titos' icons".to_string()),
                                                   on: chosen == ui::titos_file::DEFAULT_ICON_PACK },
                                     Some(Action::SetIcons(ui::titos_file::DEFAULT_ICON_PACK.to_string())))];
        let dir = sys::icon_packs_dir();
        let folder = dir.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
        rows.push(section(format!("Icon packs in “{}” ({})", folder, self.data.icon_packs.len())));
        for pack in &packs {
            let icons = std::fs::read_dir(dir.join(pack)).into_iter().flatten().flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("ui-")).count();
            let count = if icons > 0 { plural(icons, "icon") } else { "Missing".to_string() };
            let on = chosen == *pack;
            // Downloaded: its name and version (updates are in Extras).
            let row = match self.data.installed.get(pack) {
                Some(i) => Row::new(Kind::Pack { title: i.name.clone(), sub: format!("{} · version {}", count, i.version), on: Some(on),
                                                 button: None, dim: false },
                                    Some(Action::SetIcons(pack.clone()))),
                None => Row::new(Kind::Radio { title: pack.clone(), sub: Some(count), on }, Some(Action::SetIcons(pack.clone()))),
            };
            rows.push(row);
        }
        rows.extend(self.more_rows(ExtraKind::Icons, "More icon packs"));
        rows.push(Row::new(Kind::Text(format!("An icon pack is a folder in “{}”: downloaded here, or copied over USB with \
            its SVG icons named as Titos' (ui-wifi.svg, ui-home.svg…). An icon it lacks is Titos'. Changes when you leave Settings.", folder)), None));
        rows
    }

    // ------------------------------------------------------------ Extras

    /// The catalog's packs of `kind`.
    fn offered(&self, kind: ExtraKind) -> impl Iterator<Item = &Pack> {
        self.data.catalog.iter().flat_map(move |c| c.of(kind))
    }

    fn catalog_pack(&self, id: &str) -> Option<&Pack> {
        self.data.catalog.as_ref().and_then(|c| c.get(id))
    }

    /// Download or Update, or that it's on its way.
    fn extra_button(&self, p: &Pack) -> (String, Action) {
        if self.data.installing.contains(&p.id) {
            return ("Downloading…".to_string(), Action::Unavailable("Downloading: it's ready in a moment."));
        }
        let label = match extras::status(&self.data.installed, p) {
            Status::Update => "Update",
            _ => "Download",
        };
        (label.to_string(), Action::ExtraInstall(p.id.clone()))
    }

    /// A pack of the catalog. `manage`: with Remove when it's installed and up to date.
    fn pack_row(&self, p: &Pack, manage: bool) -> Row {
        // Copied to the Kindle by hand: there already, nothing to download.
        if self.data.installed.get(&p.id).is_none() && self.data.by_hand.contains(&p.id) {
            let about = if p.description.is_empty() { String::new() } else { format!(" · {}", p.description) };
            return Row::new(Kind::Pack { title: p.name.clone(), sub: format!("On this Kindle{}", about), on: None, button: None, dim: false }, None);
        }
        let status = extras::status(&self.data.installed, p);
        let mut sub = Vec::new();
        match (status, self.data.installed.get(&p.id)) {
            (Status::Update, Some(i)) => sub.push(format!("Update {} → {}", i.version, p.version)),
            (Status::Installed, _) => sub.push(format!("Downloaded · version {}", p.version)),
            _ => {
                if !p.description.is_empty() {
                    sub.push(p.description.clone());
                } else if !p.author.is_empty() {
                    sub.push(format!("By {}", p.author));
                }
            },
        }
        if status != Status::Installed {
            sub.push(extras::size_label(p.size));
        }
        let button = match status {
            Status::Installed if manage => Some(("Remove".to_string(), Action::ExtraRemove(p.id.clone()))),
            Status::Installed => None,
            _ => Some(self.extra_button(p)),
        };
        let action = button.as_ref().map(|b| b.1.clone());
        Row::new(Kind::Pack { title: p.name.clone(), sub: sub.join(" · "), on: None, button, dim: false }, action)
    }

    /// Where the catalog stands, when there's something to say: looking, why it couldn't (and
    /// a way to try again), or that it was never read. Read, there's no row: it's read again
    /// by itself when it's old and Wi-Fi is on.
    fn catalog_row(&self) -> Option<Row> {
        let d = &self.data;
        if self.conf.extras_catalog().trim().is_empty() {
            return Some(Row::new(Kind::Hint { icon: "info", text: "Downloads are turned off ([extras] catalog in titos.toml).".to_string() }, None));
        }
        let (title, sub) = if d.catalog_loading {
            ("Looking for more…", "Asking the catalog online".to_string())
        } else if let Some(e) = &d.catalog_error {
            ("Try again", e.clone())
        } else if d.catalog.is_none() {
            ("See what's available", "Connects to Wi-Fi".to_string())
        } else {
            return None;
        };
        Some(Row::new(Kind::Nav { icon: "refresh", title: title.to_string(), sub: Some(sub), value: None, chevron: false, big: false,
                                  dim: d.catalog_loading },
                      (!d.catalog_loading).then_some(Action::ExtrasRefresh)))
    }

    /// The catalog's packs of `kind` not on the Kindle yet, under `title`, to download here;
    /// then where the catalog stands, if it says anything.
    fn more_rows(&self, kind: ExtraKind, title: &str) -> Vec<Row> {
        let offered: Vec<&Pack> = self.offered(kind).filter(|p| !self.here(&p.id)).collect();
        let mut rows = Vec::new();
        if !offered.is_empty() {
            rows.push(section(title));
            rows.extend(offered.into_iter().map(|p| self.pack_row(p, false)));
        }
        rows.extend(self.catalog_row());
        rows
    }

    /// Extras' row on Appearance: updates waiting, else what was downloaded.
    fn extras_sub(&self) -> String {
        let updates = self.updates().len();
        let count = self.data.installed.packs.len();
        if updates > 0 {
            format!("{} waiting", plural(updates, "update"))
        } else if count > 0 {
            format!("{} downloaded · update or remove them", plural(count, "pack"))
        } else {
            "Nothing downloaded yet".to_string()
        }
    }

    /// Titos' own look (the settings from before themes), the downloaded themes (chosen with
    /// their ring), then the catalog's others, to download. Updates are in Extras.
    fn theme_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let current = self.conf.theme();
        let mut rows = vec![Row::new(Kind::Radio { title: "Titos' own look".to_string(),
                                                   sub: Some("No theme: your own settings".to_string()), on: current.is_none() },
                                     Some(Action::NoTheme))];
        if !d.themes.is_empty() {
            rows.push(section(format!("Themes ({})", d.themes.len())));
        }
        for (id, theme) in &d.themes {
            let name = d.installed.get(id).map(|p| p.name.clone())
                .or_else(|| self.catalog_pack(id).map(|p| p.name.clone())).unwrap_or_else(|| id.clone());
            rows.push(Row::new(Kind::Pack { title: name, sub: theme_summary(theme, &d.installed), on: Some(current.as_ref() == Some(id)),
                                            button: None, dim: false },
                               Some(Action::ApplyTheme(id.clone()))));
        }
        rows.extend(self.more_rows(ExtraKind::Themes, "More themes"));
        rows.push(Row::new(Kind::Text("A theme sets the home layout, icons, system font and pictures in one go, and downloads \
            the packs it uses; the book font and dark pages stay the reader's. Titos' own look puts back your settings from \
            before. Changes when you leave Settings.".to_string()), None));
        rows
    }

    /// What was downloaded, by kind, to update or remove: Update all first when the catalog
    /// has news. Nothing to download here: that's on each thing's own page.
    fn extras_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let mut rows = Vec::new();
        let updates = self.updates().len();
        if updates > 0 {
            let busy = !d.installing.is_empty();
            rows.push(Row::new(Kind::Nav { icon: "download", title: if busy { "Updating…".to_string() } else { "Update all".to_string() },
                                           sub: Some(plural(updates, "update")), value: None, chevron: false, big: false, dim: busy },
                               (!busy).then_some(Action::ExtrasUpdateAll)));
        } else if let Some(c) = d.catalog.as_ref().filter(|_| !d.catalog_loading && d.catalog_error.is_none() && !d.installed.packs.is_empty()) {
            let when = ui::chrono::TimeZone::timestamp_opt(&ui::chrono::Local, c.fetched, 0).single()
                .map_or(String::new(), |t| t.format("%b %-d, %H:%M").to_string());
            rows.push(Row::new(Kind::Hint { icon: "check", text: format!("Everything is up to date (checked {}).", when) }, None));
        }
        rows.extend(self.catalog_row());
        for k in ExtraKind::ALL {
            let installed: Vec<_> = d.installed.packs.iter().filter(|p| p.kind == k).collect();
            if installed.is_empty() {
                continue;
            }
            rows.push(section(format!("{} ({})", k.title(), installed.len())));
            for i in installed {
                match self.catalog_pack(&i.id) {
                    Some(p) => rows.push(self.pack_row(p, true)),
                    // No longer in the catalog: it can still be removed.
                    None => rows.push(Row::new(Kind::Pack { title: i.name.clone(), sub: format!("Downloaded · version {}", i.version), on: None,
                                                            button: Some(("Remove".to_string(), Action::ExtraRemove(i.id.clone()))), dim: false },
                                               Some(Action::ExtraRemove(i.id.clone())))),
                }
            }
        }
        let text = if d.installed.packs.is_empty() {
            "Nothing downloaded yet. Themes, home layouts, icon packs and pictures are offered on their own pages in \
             Appearance; book fonts in the reader, under Aa → Typeface."
        } else {
            "Downloaded themes, layouts, icon packs, fonts and pictures. More of them are offered on their own pages in \
             Appearance; book fonts in the reader, under Aa → Typeface."
        };
        rows.push(Row::new(Kind::Text(text.to_string()), None));
        rows
    }

    /// The pictures of the sleep screen folder (false) or the home screen's (true),
    /// `chosen` marked, to pick one with `action`.
    fn picture_rows(&self, chosen: &str, home: bool, action: impl Fn(String) -> Action) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut pictures = self.data.pictures.clone();
        // Chosen by hand in titos.toml, outside the folder: still shown.
        let chosen_path = Path::new(chosen);
        if !chosen.ends_with(':') && !pictures.iter().any(|(p, _)| p == chosen_path) {
            pictures.insert(0, (chosen_path.to_path_buf(), std::fs::metadata(chosen_path).map_or(0, |m| m.len())));
        }
        let folder = format!("{}/{}", Path::new(sys::WALLPAPERS).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
                             sys::picture_subdir(home));
        rows.push(section(format!("Pictures in “{}” ({})", folder, pictures.len())));
        if pictures.is_empty() {
            rows.push(Row::new(Kind::Text(format!("Copy PNG, JPEG or SVG pictures to the “{}” folder over USB. \
                Pictures of {} × {} pixels fill the screen.", folder, CURRENT_DEVICE.dims.0, CURRENT_DEVICE.dims.1)), None));
        }
        for (path, size) in pictures {
            let value = path.to_string_lossy().into_owned();
            let title = path.file_stem().map_or(value.clone(), |n| n.to_string_lossy().into_owned());
            let sub = if size > 0 { sys::human_size(size) } else { "Missing".to_string() };
            rows.push(Row::new(Kind::Picture { title, sub, on: chosen == value, path }, Some(action(value))));
        }
        rows
    }

    /// The theme in use, and whether it was changed since.
    fn theme_label(&self) -> String {
        let Some(id) = self.conf.theme() else { return "None".to_string() };
        let name = self.data.installed.get(&id).map_or(id.clone(), |p| p.name.clone());
        let changed = self.data.themes.iter().find(|(i, _)| i == &id).is_some_and(|(_, t)| self.conf.differs_from_theme(&t.settings));
        if changed { format!("{} (changed)", name) } else { name }
    }

    /// Appearance's row on the main page: the theme, else the layout, the icons, the font.
    fn appearance_sub(&self) -> String {
        let c = &self.conf;
        if c.theme().is_some() {
            format!("Theme: {}", self.theme_label())
        } else {
            format!("{} layout · {} icons · {}", layout_name(&c.home_layout(), &self.data.installed),
                    icons_name(&c.icons()), c.ui_font().name())
        }
    }

    /// The theme first (it sets what's below it at once), then each thing on its own.
    fn appearance_rows(&self) -> Vec<Row> {
        let c = &self.conf;
        let layout = c.home_layout();
        let layout_sub = LAYOUTS.iter().find(|l| l.0 == layout).map(|l| l.2.to_string())
            .or_else(|| self.data.layouts.iter().find(|(i, _)| i == &layout).map(|(_, l)| l.description.clone()))
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "How Home is laid out".to_string());
        let changed = self.theme_label().ends_with("(changed)");
        let name = c.home_name();
        vec![
            nav("layers", &format!("Theme: {}", self.theme_label()),
                Some(if changed { "You changed some of it below".to_string() } else { "Sets everything below in one go".to_string() }),
                None, Action::Open(Page::Themes)),
            section("Each on its own"),
            nav("layout", &format!("Home layout: {}", layout_name(&layout, &self.data.installed)), Some(layout_sub), None,
                Action::Open(Page::Layouts)),
            nav("sparkle", &format!("Icons: {}", icons_name(&c.icons())), Some("Titos' icons or a pack of yours".to_string()), None,
                Action::Open(Page::IconPack)),
            nav("type", &format!("System font: {}", c.ui_font().name()), Some("Titos' screens and every app".to_string()), None,
                Action::Open(Page::SystemFont)),
            nav("image", &format!("Home picture: {}", home_picture_name(&c.home_picture())),
                Some(picture_name(&c.home_picture()).unwrap_or_else(|| "Behind the home screen, whatever the layout".to_string())), None,
                Action::Open(Page::HomePicture)),
            nav("moon", &format!("Sleep screen: {}", wallpaper_name(&c.wallpaper(false))), None, None,
                Action::Open(Page::Wallpaper(false))),
            nav("edit", &format!("Name on Home: {}", if name.is_empty() { "Titos" } else { &name }),
                Some("Beside the logo (Wibu layout)".to_string()), None,
                Action::Open(Page::Name(NameForm { text: TextField::new(&name), telex: false }))),
            section("Downloaded"),
            nav("download", "Extras", Some(self.extras_sub()), None, Action::Open(Page::Extras)),
            // No closing text: it took a second page of its own. The Theme and Home layout pages
            // say when changes show.
        ]
    }

    /// The layouts, sketched: Titos', the downloaded ones, then the catalog's others (sketched
    /// from the catalog, to download). A tap opens one large. Updates are in Extras.
    fn layout_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let current = self.conf.home_layout();
        let dir = self.extras_places().layouts();
        let mut rows = vec![section("Titos' layouts")];
        for &(id, name, about) in LAYOUTS {
            rows.push(Row::new(Kind::Layout { sketch: ui::home_layout::sketch(&dir, id), title: name.to_string(), sub: about.to_string(),
                                              on: Some(current == id), button: None },
                               Some(Action::Open(Page::LayoutPreview(id.to_string())))));
        }
        if !d.layouts.is_empty() {
            rows.push(section(format!("Downloaded ({})", d.layouts.len())));
        }
        for (id, layout) in &d.layouts {
            rows.push(Row::new(Kind::Layout { sketch: Some(layout.clone()), title: layout.name.clone(), sub: layout.description.clone(),
                                              on: Some(&current == id), button: None },
                               Some(Action::Open(Page::LayoutPreview(id.clone())))));
        }
        let offered: Vec<&Pack> = self.offered(ExtraKind::Layouts).filter(|p| !self.here(&p.id)).collect();
        if !offered.is_empty() {
            rows.push(section("More layouts"));
        }
        for p in offered {
            let sketch = p.sketch.as_deref().and_then(|t| ui::home_layout::parse(t).ok());
            let about = if p.description.is_empty() { format!("By {}", p.author) } else { p.description.clone() };
            rows.push(Row::new(Kind::Layout { sketch, title: p.name.clone(), sub: about, on: None, button: Some(self.extra_button(p)) },
                               Some(Action::Open(Page::LayoutPreview(p.id.clone())))));
        }
        rows.extend(self.catalog_row());
        rows.push(Row::new(Kind::Text("A layout places Home's cards; it holds no pictures: the home picture stays \
            behind it, whichever layout. Tap one to see it large. Changes when you leave Settings.".to_string()), None));
        rows
    }

    /// One layout, large, and the way to use it (downloading it first when it's the catalog's).
    fn layout_preview_rows(&self, id: &str) -> Vec<Row> {
        let d = &self.data;
        let dir = self.extras_places().layouts();
        let offered = self.catalog_pack(id).filter(|p| p.kind == ExtraKind::Layouts);
        let here = LAYOUTS.iter().any(|l| l.0 == id) || d.layouts.iter().any(|(i, _)| i == id);
        let sketch = if here {
            ui::home_layout::sketch(&dir, id)
        } else {
            offered.and_then(|p| p.sketch.as_deref()).and_then(|t| ui::home_layout::parse(t).ok())
        };
        let name = sketch.as_ref().map_or_else(|| layout_name(id, &d.installed), |l| l.name.clone());
        let about = LAYOUTS.iter().find(|l| l.0 == id).map(|l| l.2.to_string())
            .or_else(|| sketch.as_ref().map(|l| l.description.clone())).unwrap_or_default();
        let mut rows = vec![Row::new(Kind::Sketch(sketch), None)];
        let current = self.conf.home_layout() == id;
        let (title, action) = if current {
            (format!("{}: in use", name), None)
        } else if here {
            (format!("Use {}", name), Some(Action::UseLayout(id.to_string())))
        } else if d.installing.iter().any(|i| i == id) {
            ("Downloading…".to_string(), None)
        } else {
            (format!("Download and use · {}", offered.map_or(String::new(), |p| extras::size_label(p.size))),
             Some(Action::UseLayout(id.to_string())))
        };
        rows.push(Row::new(Kind::Button { title }, action));
        rows.push(Row::new(Kind::Text(if about.is_empty() { name } else { format!("{}: {}", name, about) }), None));
        rows
    }

    fn connections_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let wifi = if !d.known.contains(&Probe::Wifi) {
            "Checking…".to_string()
        } else if d.wifi.connected() {
            format!("Connected to {}", d.wifi.essid.clone().unwrap_or_default())
        } else if d.wifi.enabled {
            "On, not connected".to_string()
        } else {
            "Off".to_string()
        };
        let bt = if !d.known.contains(&Probe::Bt) {
            "Checking…".to_string()
        } else if !d.bt.available {
            "Not on this Kindle".to_string()
        } else if let Some(name) = &d.bt.connected {
            format!("Connected to {}", name)
        } else if d.bt.on {
            "On · headphones, speakers".to_string()
        } else {
            "Off · headphones, speakers".to_string()
        };
        let mut usb = if d.usb_ssh {
            "The computer reaches the Kindle over SSH (192.168.15.244, port 22) through the cable; it doesn't see the \
             books. Tools → SSH in Titos switches too, and Tools → USB Drive turns SSH off and hands the computer the books.".to_string()
        } else {
            "Plugged into a computer, the Kindle shows up as a drive with your books. Titos and Settings quit while it's \
             exported: press Eject on the screen, or eject it on the computer, to come back.".to_string()
        };
        if d.usb_drive {
            usb.push_str(" Drive mode is on now (exported to the computer).");
        }
        // Not read yet: neither is chosen, and a tap changes nothing ("SSH" when it's already on
        // would restart it under a running session).
        let usb_known = d.known.contains(&Probe::Usb);
        let switch = |on: bool| if d.usb_switching { Action::Unavailable("Switching the USB mode…") }
            else if !usb_known { Action::Unavailable(STILL_CHECKING) } else { Action::SetUsbSsh(on) };
        vec![
            nav("wifi", "Wi-Fi", Some(wifi), None, Action::Open(Page::Network)),
            nav("bluetooth", "Bluetooth", Some(bt), None, Action::Open(Page::Bluetooth)),
            section("USB cable"),
            choice("usb", "On a computer",
                   if d.usb_switching { Some("Switching…") } else { (!usb_known).then_some("Checking…") },
                   &[("USB drive", switch(false)), ("SSH", switch(true))], if usb_known { d.usb_ssh as usize } else { 2 }),
            Row::new(Kind::Text(usb), None),
            nav("terminal", &format!("SSH: {}", self.read_or(Probe::Ssh, if d.ssh { "running" } else { "stopped" })), Some("Remote access (advanced)".to_string()),
                None, Action::Open(Page::Ssh)),
        ]
    }

    fn kindle_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let c = &self.conf;
        let now = ui::chrono::Local::now();
        let storage = match (&d.storage, d.usage) {
            (Some(s), _) => format!("{} free of {}", sys::human_size(s.free), sys::human_size(s.total)),
            (None, Some(u)) => format!("{} free of {}", sys::human_size(u.free), sys::human_size(u.total)),
            _ => "Measuring…".to_string(),
        };
        vec![
            nav("database", "Storage", Some(storage), None, Action::Open(Page::Storage)),
            nav("layout-grid", "Applications", Some(format!("{} installed, their sizes", installed_apps().len())), None, Action::Open(Page::Apps)),
            nav("calendar", "Date and time", Some(format!("{} · {}", now.format("%b %-d, %Y"), clock(c.clock_24h(), &now))), None,
                Action::Open(Page::DateTime)),
            nav("globe", "Time zone", Some(self.zone_text()), None, Action::Open(Page::TimeZone)),
            nav("download", if d.backing_up { "Backing up…" } else { "Back up my data" },
                Some(d.backups.first().map_or("Notes, highlights, flashcards, settings, to the USB drive".to_string(), |(p, size)| {
                    format!("Last: {} ({})", p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), sys::human_size(*size))
                })), None, if d.backing_up { Action::Unavailable("Backing up…") } else { Action::Backup }),
            nav("refresh", "Software update", Some(format!("{}: look for a newer Titos", titos_version())), None,
                Action::TitosUpdate(UpdateRequest::Check)),
            if d.known.contains(&Probe::Autostart) {
                toggle("play", "Open at startup", Some(if d.autostart_switching { "Changing…" } else { "Titos opens when the Kindle starts" }), d.autostart,
                       if d.autostart_switching { Action::Unavailable("Wait a moment…") } else { Action::ToggleAutostart })
            } else {
                nav("play", "Open at startup", Some("Checking…".to_string()), None, Action::Unavailable(STILL_CHECKING))
            },
            nav("rotate-cw", "Restart Titos", Some("Reload launcher and apps".to_string()), None, Action::RestartTitos),
            nav("power", "Restart the Kindle", Some("About a minute".to_string()), None, Action::Reboot),
            nav("info", "About", Some(format!("Titos · {}", CURRENT_DEVICE.marketing_name())), None, Action::Open(Page::About)),
        ]
    }

    // -------------------------------------------------------------------- Connections

    fn network_rows(&self) -> Vec<Row> {
        let d = &self.data;
        // No switch before it's known which way it points.
        let mut rows = vec![if d.known.contains(&Probe::Wifi) { toggle("wifi", "Wi-Fi", None, d.wifi.enabled, Action::ToggleWifi) }
                            else { checking() }];
        if d.wifi.enabled {
            let current = d.connecting.clone().or_else(|| d.wifi.essid.clone());
            if let Some(essid) = current.clone() {
                let state = if d.connecting.is_some() || d.wifi.state == "CONNECTING" {
                    "Connecting…"
                } else if d.wifi.connected() {
                    "Connected"
                } else {
                    "Not connected"
                };
                rows.push(Row::new(Kind::Current { essid, state: state.to_string() }, Some(Action::Open(Page::NetworkInfo))));
            }
            let others: Vec<&Network> = d.networks.iter().filter(|n| Some(&n.essid) != current.as_ref()).collect();
            rows.push(section(if d.scanning && others.is_empty() { "Searching for networks…" } else { "Available networks" }));
            for n in others {
                let action = if n.known { Action::Connect(n.essid.clone()) } else { Action::Join(n.essid.clone(), n.secured) };
                rows.push(Row::new(Kind::Net { essid: n.essid.clone(), secured: n.secured, signal: n.signal, signal_max: n.signal_max },
                                   Some(action)));
            }
            rows.push(Row::new(Kind::Net { essid: "Other…".to_string(), secured: false, signal: 0, signal_max: 0 },
                               Some(Action::Open(Page::Join(Entry { ask_name: true, secured: true, ..Default::default() })))));
            rows.push(nav("rotate-cw", "Scan again", None, None, Action::Rescan));
        }
        rows.push(nav("link", "Saved networks", None, None, Action::Open(Page::Saved)));
        rows.push(nav("info", "Connection information", None, None, Action::Open(Page::NetworkInfo)));
        rows
    }

    /// The Bluetooth page: the switch, the paired devices, the ones around.
    fn bluetooth_rows(&self) -> Vec<Row> {
        let d = &self.data;
        if !d.known.contains(&Probe::Bt) {
            return vec![checking()];
        }
        if !d.bt.available {
            return vec![Row::new(Kind::Text("This Kindle has no Bluetooth service (btfd).".to_string()), None)];
        }
        let sub = match d.bt_switching {
            Some(true) => Some("Turning on…".to_string()),
            Some(false) => Some("Turning off…".to_string()),
            None => d.bt.connected.as_ref().map(|n| format!("Connected to {}", n)),
        };
        let action = if d.bt_switching.is_some() { Action::Unavailable("Wait a moment…") } else { Action::ToggleBluetooth };
        let on = d.bt_switching.unwrap_or(d.bt.on);
        let mut rows = vec![Row::new(Kind::Toggle { icon: "bluetooth", title: "Bluetooth".to_string(), sub, on }, Some(action))];
        if !d.bt.on || d.bt_switching.is_some() {
            if !d.bt_paired.is_empty() {
                rows.push(section("My devices"));
                for dev in &d.bt_paired {
                    rows.push(Row::new(Kind::Nav { icon: "headphones", title: dev.name.clone(), sub: None, value: None,
                                                   chevron: true, big: false, dim: true },
                                       Some(Action::Open(Page::BtDevice(dev.address.clone())))));
                }
            }
            rows.push(Row::new(Kind::Text("Turn Bluetooth on to listen through headphones or a speaker (Audiobooks). \
                                          Paired devices reconnect by themselves. The radio uses battery: turn it off \
                                          when you're done. The Bluetooth tile of the Quick Panel does the same.".to_string()), None));
            return rows;
        }
        rows.push(section("My devices"));
        if d.bt_paired.is_empty() {
            rows.push(Row::new(Kind::Text("No paired devices yet.".to_string()), None));
        }
        for dev in &d.bt_paired {
            let state = if d.bt_busy.as_ref() == Some(&dev.address) {
                "Working…"
            } else if dev.connected || d.bt.connected.as_ref() == Some(&dev.name) {
                "Connected"
            } else {
                "Not connected"
            };
            rows.push(Row::new(Kind::Nav { icon: "headphones", title: dev.name.clone(), sub: Some(state.to_string()), value: None,
                                           chevron: true, big: false, dim: false },
                               Some(Action::Open(Page::BtDevice(dev.address.clone())))));
        }
        rows.push(section(if d.bt_scanning { "Searching for devices…" } else { "Available devices" }));
        for dev in &d.bt_found {
            let busy = d.bt_busy.as_ref() == Some(&dev.address);
            let action = if d.bt_busy.is_some() { Action::Unavailable("Wait a moment…") } else { Action::BtPair(dev.address.clone(), dev.name.clone()) };
            rows.push(Row::new(Kind::Nav { icon: "bluetooth", title: dev.name.clone(), sub: busy.then(|| "Pairing…".to_string()),
                                           value: (!busy).then(|| "Pair".to_string()), chevron: false, big: false, dim: false },
                               Some(action)));
        }
        if !d.bt_scanning && d.bt_found.is_empty() {
            rows.push(Row::new(Kind::Text("No new devices found. Put your headphones in pairing mode, then search again.".to_string()), None));
        }
        rows.push(nav("rotate-cw", if d.bt_scanning { "Searching…" } else { "Search again" }, None, None,
                      if d.bt_scanning { Action::Unavailable("Searching…") } else { Action::BtScan }));
        rows
    }

    fn bt_device_rows(&self, address: &str) -> Vec<Row> {
        let d = &self.data;
        if !d.known.contains(&Probe::Paired) || !d.known.contains(&Probe::Bt) {
            return vec![checking()];
        }
        let Some(dev) = d.bt_paired.iter().find(|p| p.address == address) else {
            return vec![Row::new(Kind::Text("This device isn't paired any more.".to_string()), None)];
        };
        let connected = d.bt.on && (dev.connected || d.bt.connected.as_ref() == Some(&dev.name));
        let busy = d.bt_busy.as_deref() == Some(address);
        let status = if busy { "Working…" } else if !d.bt.on { "Bluetooth off" } else if connected { "Connected" } else { "Not connected" };
        let mut rows = vec![info("Name", dev.name.clone()), info("Address", dev.address.clone()), info("Status", status)];
        if !d.bt.on {
            rows.push(Row::new(Kind::Text("Turn Bluetooth on to connect or forget this device.".to_string()), None));
            return rows;
        }
        let wait = |a: Action| if d.bt_busy.is_some() { Action::Unavailable("Wait a moment…") } else { a };
        if connected {
            rows.push(nav("bluetooth", "Disconnect", None, None, wait(Action::BtDisconnect(dev.address.clone()))));
        } else {
            rows.push(nav("bluetooth", "Connect", None, None, wait(Action::BtConnect(dev.address.clone()))));
        }
        rows.push(nav("delete", "Forget this device", None, None, wait(Action::BtForget(dev.address.clone(), dev.name.clone()))));
        rows
    }

    // -------------------------------------------------------------------- Explain, web pages

    fn ai_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let current = d.ai.current().id;
        let mut rows = vec![Row::new(Kind::Text("Explain in the reader asks the provider in use. Each provider keeps its own key.".to_string()), None)];
        for p in ai::PROVIDERS {
            let conf = d.ai.get(p.id);
            let sub = if !conf.api_key.is_empty() {
                format!("Key {}", ai::mask(&conf.api_key))
            } else if d.ai.has_key(p.id) {
                "Key from the environment".to_string()
            } else if p.id == "custom" && !conf.api_url.is_empty() {
                adblock::host_of(&conf.api_url).to_string()
            } else {
                "No API key".to_string()
            };
            rows.push(Row::new(Kind::Nav { icon: if p.id == current { "circle-check" } else { "sparkle" }, title: p.name.to_string(),
                                           sub: Some(sub), value: (p.id == current).then(|| "In use".to_string()),
                                           chevron: true, big: false, dim: false },
                               Some(Action::OpenAi(p.id))));
        }
        rows
    }

    fn browser_rows(&self) -> Vec<Row> {
        let d = &self.data;
        let mut rows = vec![section("Ad blocking")];
        rows.push(toggle("eraser", "Block ads", Some("Leave ads out of pages opened in Full page"), d.adblock.enabled, Action::ToggleAdblock));
        let lists = d.adblock.lists.iter().map(|l| adblock::list_name(l)).collect::<Vec<_>>().join(", ");
        let state = if d.adblock_updating {
            "Downloading…".to_string()
        } else {
            match d.adblock_data {
                Some((when, rules)) => format!("{} rules, {}", group_digits(rules), date_label(when)),
                None => "Not downloaded yet".to_string(),
            }
        };
        rows.push(nav("refresh-cw", "Update filter lists", Some(state), None, Action::UpdateAdblock));
        rows.push(Row::new(Kind::Text(format!("Lists: {}.", lists)), None));
        rows
    }

    fn ai_provider_rows(&self, f: &AiForm) -> Vec<Row> {
        let Some(p) = ai::provider(f.id) else { return Vec::new() };
        let mut rows = Vec::new();
        let help = if p.id == "custom" {
            "A server with OpenAI's chat completions API: Ollama, LM Studio, a proxy…".to_string()
        } else {
            format!("Get a key at {}. Typing it is long: Wi-Fi Transfer can take it from your phone's browser.", p.keys_at)
        };
        rows.push(Row::new(Kind::Text(help), None));
        rows.push(Row::new(Kind::Field { label: if p.id == "custom" { "API key (if it asks for one)" } else { "API key" }.to_string(),
                                         text: f.key.clone(), focused: self.kbd.is_some() && f.focus == 0, secret: true, show: f.show },
                           Some(Action::AiFocus(0))));
        rows.push(Row::new(Kind::Radio { title: "Show key".to_string(), sub: None, on: f.show }, Some(Action::AiShowKey)));
        let model_label = if p.model.is_empty() { "Model".to_string() } else { format!("Model (default {})", p.model) };
        rows.push(Row::new(Kind::Field { label: model_label, text: f.model.clone(), focused: self.kbd.is_some() && f.focus == 1,
                                         secret: false, show: true }, Some(Action::AiFocus(1))));
        if p.id == "custom" {
            rows.push(Row::new(Kind::Field { label: "Address (…/v1/chat/completions)".to_string(), text: f.url.clone(),
                                             focused: self.kbd.is_some() && f.focus == 2, secret: false, show: true },
                               Some(Action::AiFocus(2))));
        }
        if let Some(status) = &f.status {
            rows.push(Row::new(Kind::Text(status.clone()), None));
        }
        let current = self.data.ai.current().id == p.id;
        rows.push(Row::new(Kind::Button { title: if current { "Save".to_string() } else { "Save and use".to_string() } }, Some(Action::AiSave)));
        rows.push(Row::new(Kind::Button { title: if f.testing { "Testing…".to_string() } else { "Test".to_string() } }, Some(Action::AiTest)));
        if !current && self.data.ai.has_key(p.id) {
            rows.push(nav("check", "Use this provider", None, None, Action::UseAi(p.id)));
        }
        if !self.data.ai.get(p.id).api_key.is_empty() {
            rows.push(Row::new(Kind::Nav { icon: "trash", title: "Remove the key".to_string(), sub: None, value: None,
                                           chevron: false, big: false, dim: false }, Some(Action::AiRemoveKey)));
        }
        rows
    }
}

/// `count` times, every half hour from `first` (in half hours): `["20:00", "20:30", …]`.
fn half_hours(first: u32, count: u32) -> Vec<String> {
    (0..count).map(|i| {
        let half = (first + i) % 48;
        format!("{:02}:{:02}", half / 2, half % 2 * 30)
    }).collect()
}

/// The first letter in capitals.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(half_hours(47, 3), ["23:30", "00:00", "00:30"]);
        assert_eq!(sentence("dark from 22:00"), "Dark from 22:00");
        assert_eq!(sentence(""), "");
    }
}
