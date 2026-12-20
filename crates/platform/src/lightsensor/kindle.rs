// Kindle Oasis 3 ambient light sensor (Titos).
//
// The KOA3 has two Maxim MAX44009 chips (I²C 2-004a and 2-004b). `powerd`
// combines and calibrates them (calibration data in idme: alscal1, alscal2)
// and publishes the result, in lux, as `com.lab126.powerd alsLux`. KOReader
// reads the same property. When lipc fails, fall back to the raw value of the
// brightest chip in sysfs.

use std::fs;
use anyhow::{Error, format_err};
use crate::kindle::lipc;
use super::LightSensor;

// KOA3's two MAX44009, then the Paperwhite 12 Signature's OPT3001 (IIO, "42.640000").
const RAW_LUX_PATHS: [&str; 3] = ["/sys/devices/virtual/max44009_ctrl/dev_max44009_ctrl/max44009_lux",
                                  "/sys/devices/virtual/max44009_ctrl/dev_max44009_ctrl1/max44009_lux",
                                  "/sys/bus/i2c/devices/0-0044/iio:device1/in_illuminance_input"];

pub struct KindleLightSensor;

impl KindleLightSensor {
    pub fn new() -> KindleLightSensor {
        KindleLightSensor
    }
}

// The sysfs attribute's exact format isn't documented: take its first number.
fn parse_raw_lux(text: &str) -> Option<u32> {
    let digits: String = text.chars()
                             .skip_while(|c| !c.is_ascii_digit())
                             .take_while(|c| c.is_ascii_digit())
                             .collect();
    digits.parse().ok()
}

fn clamp_lux(lux: i64) -> u16 {
    lux.clamp(0, u16::MAX as i64) as u16
}

fn raw_lux() -> Option<u32> {
    RAW_LUX_PATHS.iter()
                 .filter_map(|p| fs::read_to_string(p).ok().as_deref().and_then(parse_raw_lux))
                 .max()
}

impl LightSensor for KindleLightSensor {
    fn level(&mut self) -> Result<u16, Error> {
        match lipc::get_int(lipc::POWERD, "alsLux") {
            Ok(lux) => Ok(clamp_lux(lux)),
            Err(e) => raw_lux().map(|lux| clamp_lux(lux as i64))
                               .ok_or_else(|| format_err!("can't read the light sensor: {:#}", e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values() {
        assert_eq!(parse_raw_lux("16\n"), Some(16));
        assert_eq!(parse_raw_lux("lux=23"), Some(23));
        assert_eq!(parse_raw_lux("n/a"), None);
    }

    #[test]
    fn clamping() {
        assert_eq!(clamp_lux(-3), 0);
        assert_eq!(clamp_lux(132), 132);
        // The MAX44009 goes up to 188,000 lux.
        assert_eq!(clamp_lux(188_000), u16::MAX);
    }
}
