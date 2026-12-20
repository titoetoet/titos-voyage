// Kindle battery (Titos). Paths from KOReader's Kindle Oasis 3, PaperWhite 6 and Voyage entries:
// the Oasis 3 has a MAX77796 PMIC, the Paperwhite 12 a ROHM BD71827, the Voyage a MAX77696 whose
// driver ("wario") shows the level in /sys/devices/system/wario_battery and whether it charges
// (0 or 1, no "Full") in wario_charger. The power_supply class of the MAX77696 is tried first, in
// case the firmware has it.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use anyhow::{Error, Context, format_err};
use super::{Battery, Status};

// (capacity, charging status), the first whose files exist. A status file is either the
// power_supply class' words (Charging, Discharging…) or the wario driver's 0/1.
const PATHS: [(&str, &str); 4] = [
    ("/sys/class/power_supply/max77796-battery/capacity", "/sys/class/power_supply/max77796-charger/status"),
    ("/sys/class/power_supply/bd71827_bat/capacity", "/sys/class/power_supply/bd71827_bat/status"),
    ("/sys/class/power_supply/max77696-battery/capacity", "/sys/class/power_supply/max77696-battery/status"),
    ("/sys/devices/system/wario_battery/wario_battery0/battery_capacity", "/sys/devices/system/wario_charger/wario_charger0/charging"),
];

pub struct KindleBattery {
    capacity: File,
    status: File,
}

impl KindleBattery {
    pub fn new() -> Result<KindleBattery, Error> {
        let exists = |p: &str| std::path::Path::new(p).exists();
        let (capacity_path, status_path) = PATHS.iter().copied()
                                               .find(|(c, s)| exists(c) && exists(s))
                                               .unwrap_or(PATHS[0]);
        let capacity = File::open(capacity_path)
                            .with_context(|| format!("can't open {}", capacity_path))?;
        let status = File::open(status_path)
                          .with_context(|| format!("can't open {}", status_path))?;
        Ok(KindleBattery { capacity, status })
    }
}

// The level in a capacity file: "85", or "85%" (the wario driver's, as far as is known: its first
// number, whatever follows it).
fn parse_capacity(value: &str) -> Option<f32> {
    let digits: String = value.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<f32>().ok().map(|level| level.clamp(0.0, 100.0))
}

fn parse_status(value: &str) -> Status {
    match value.trim() {
        "Discharging" | "0" => Status::Discharging,
        "Charging" | "1" => Status::Charging,
        "Not charging" | "Full" => Status::Charged,
        _ => Status::Unknown,
    }
}

fn read_value(file: &mut File) -> Result<String, Error> {
    let mut buf = String::new();
    file.seek(SeekFrom::Start(0))?;
    file.read_to_string(&mut buf)?;
    Ok(buf.trim_end().to_string())
}

impl Battery for KindleBattery {
    fn capacity(&mut self) -> Result<Vec<f32>, Error> {
        let value = read_value(&mut self.capacity)?;
        // The fuel gauge reports more than 100 (e.g. 111) when full and still charging.
        // Something else than a number: unknown, not empty (Titos turns the Kindle off below a few %).
        let level = parse_capacity(&value).ok_or_else(|| format_err!("unexpected battery capacity: {:?}", value))?;
        Ok(vec![level])
    }

    fn status(&mut self) -> Result<Vec<Status>, Error> {
        Ok(vec![parse_status(&read_value(&mut self.status)?)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(parse_capacity("85\n"), Some(85.0));
        assert_eq!(parse_capacity("85%"), Some(85.0));
        assert_eq!(parse_capacity("111"), Some(100.0));
        assert_eq!(parse_capacity(""), None);
        assert_eq!(parse_capacity("n/a"), None);
        assert_eq!(parse_status("1\n"), Status::Charging);
        assert_eq!(parse_status("0"), Status::Discharging);
        assert_eq!(parse_status("Full"), Status::Charged);
        assert_eq!(parse_status("?"), Status::Unknown);
    }
}
