// Titos runs on four Kindles, all 300 dpi with white LEDs:
// - Oasis 2 (9th generation, KOA2) and Oasis 3 (10th generation, KOA3): i.MX7D boards with the
//   same 1264×1680 "Zelda" EPDC, touch panel, page turn buttons and accelerometer; only the
//   KOA3 has amber LEDs. The KOA2 stays on FW 5.16.2.1.1, soft-float (its own build target).
// - Paperwhite 12 (2024, "PW6": codename Sangria, MediaTek MT8113 "Bellatrix4"): 1272×1696,
//   MediaTek EPDC (hwtcon, see `kindle_fb`), white + amber LEDs, no page turn buttons, and its
//   LIS2DU12 accelerometer is an IIO device (not read yet). Its Signature Edition (same serial
//   codes) adds an OPT3001 light sensor, found at run time (`opt3001_present`).
// - Voyage (2014, 7th generation, "KV": codename Icewine, i.MX6 SoloLite "Wario"): 1072×1448,
//   the older i.MX EPDC (`mxcfb_update_data`, 72 bytes, its own waveform numbers), white LEDs
//   only (lipc's level 0 isn't off), a light sensor, the PagePress sensors on both sides of the
//   screen (104 back, 109 forward, as KOReader's `KindleVoyage`), no accelerometer. Its last
//   firmware, 5.13.6, is soft-float: the Oasis 2's build (a Cortex-A9 baseline, .cargo/config.toml).
//
// The model comes from `$TITOS_MODEL` (`koa2`, `koa3`, `pw12` or `kv`, for the emulator), else
// from the serial number in /proc/usid. A Kindle whose serial is none of these four isn't guessed
// at: Titos doesn't start on it (`Device::detect`), rather than send one EPDC's ioctls to another.
// Without /proc/usid (the emulator, a PC) it's the Oasis 3.

use std::fmt;
use lazy_static::lazy_static;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Model {
    KindleOasis2,
    KindleOasis3,
    KindlePaperwhite12,
    KindleVoyage,
}

/// The EPDC's driver, so which update ioctl (`kindle_fb`).
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Epdc {
    /// i.MX7 "Zelda" (Oasis 2, Oasis 3): `mxcfb_update_data_zelda`, 88 bytes.
    Zelda,
    /// MediaTek hwtcon (Paperwhite 12): `mxcfb_update_data_mtk`, 96 bytes.
    Mtk,
    /// i.MX6 "Wario" (Voyage): the original `mxcfb_update_data`, 72 bytes.
    Wario,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Orientation {
    Portrait,
    Landscape,
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            Model::KindleOasis2 => write!(f, "Kindle Oasis 2"),
            Model::KindleOasis3 => write!(f, "Kindle Oasis 3"),
            Model::KindlePaperwhite12 => write!(f, "Kindle Paperwhite 12"),
            Model::KindleVoyage => write!(f, "Kindle Voyage"),
        }
    }
}

#[derive(Debug)]
pub struct Device {
    pub model: Model,
    pub proto: TouchProto,
    pub dims: (u32, u32),
    pub dpi: u16,
    // An ambient light sensor read through powerd's `alsLux`.
    pub lightsensor: bool,
}

/// The Paperwhite 12 Signature Edition's light sensor, an IIO device named `opt3001`.
pub fn opt3001_present() -> bool {
    std::fs::read_dir("/sys/bus/iio/devices").into_iter().flatten().flatten()
        .any(|e| std::fs::read_to_string(e.path().join("name")).is_ok_and(|n| n.trim() == "opt3001"))
}

// Device codes, from KOReader's `frontend/device/kindle/device.lua` (koa2_set, koa3_set, pw6_set,
// kv_set; FBInk's `identify_kindle` agrees). Two kinds of serial numbers (/proc/usid):
// - starting with B or 9 (Kindles up to 2015): the code is characters 3 and 4, in hex (`B013…`);
// - the others (G…): characters 4 to 6, base 32 (`G0011L…`).
// The kind must be told apart first: characters 4 to 6 of a Voyage's serial (`B0133H5…`) can be a
// Paperwhite 12's code (3H5), and it then got the MediaTek ioctls and the Paperwhite's upstart job
// on its root file system.
// The same lists are in the shell scripts (system/scripts/kindle-model.sh, system/install/
// installer.sh): `tools/test-installer.sh` checks they agree with these.
pub const KOA2_CODES: [&str; 15] = ["0LM", "0LN", "0LP", "0LQ", "0P1", "0P2", "0P6", "0P7", "0P8", "0S1", "0S2", "0S3", "0S4", "0S7", "0SA"];
pub const KOA3_CODES: [&str; 6] = ["11L", "0WQ", "0WP", "0WN", "0WM", "0WL"];
pub const PW12_CODES: [&str; 10] = ["33W", "33X", "346", "349", "3H3", "3H5", "3H8", "3HA", "3J5", "3JS"];
pub const KV_CODES: [&str; 6] = ["13", "54", "2A", "4F", "52", "53"];

/// The model of a serial number, `None` when it's none of Titos' Kindles.
pub fn model_from_serial(serial: &str) -> Option<Model> {
    let serial = serial.trim();
    if serial.starts_with('B') || serial.starts_with('9') {
        let code = serial.get(2..4)?.to_ascii_uppercase();
        return KV_CODES.contains(&code.as_str()).then_some(Model::KindleVoyage);
    }
    let code = serial.get(3..6)?;
    if KOA2_CODES.contains(&code) {
        Some(Model::KindleOasis2)
    } else if KOA3_CODES.contains(&code) {
        Some(Model::KindleOasis3)
    } else if PW12_CODES.contains(&code) {
        Some(Model::KindlePaperwhite12)
    } else {
        None
    }
}

fn model_from_name(name: &str) -> Option<Model> {
    match name.trim().to_ascii_lowercase().as_str() {
        "koa2" | "oasis2" | "kindleoasis2" => Some(Model::KindleOasis2),
        "koa3" | "oasis3" | "kindleoasis3" => Some(Model::KindleOasis3),
        "pw12" | "pw6" | "paperwhite12" | "kindlepaperwhite12" => Some(Model::KindlePaperwhite12),
        "kv" | "voyage" | "kindlevoyage" => Some(Model::KindleVoyage),
        _ => None,
    }
}

/// Exit status of a Titos binary started on a Kindle it doesn't know (system/titos.sh).
pub const EXIT_UNKNOWN_KINDLE: i32 = 3;

impl Device {
    pub fn new(model: Model) -> Device {
        match model {
            Model::KindleOasis2 => Device::kindle_oasis_2(),
            Model::KindleOasis3 => Device::kindle_oasis_3(),
            Model::KindlePaperwhite12 => Device::kindle_paperwhite_12(),
            Model::KindleVoyage => Device::kindle_voyage(),
        }
    }

    /// The device Titos runs on (see the top of this file). On a Kindle that isn't one of Titos'
    /// (a serial number it doesn't know, or none it can read), the process ends here, before
    /// anything opens the framebuffer: every model has its own EPDC ioctls, and a guess would send
    /// the wrong ones (TITOS_MODEL overrides, for a Kindle whose code is missing from the lists).
    pub fn detect() -> Device {
        if let Some(model) = std::env::var("TITOS_MODEL").ok().and_then(|n| model_from_name(&n)) {
            return Device::new(model);
        }
        match std::fs::read_to_string("/proc/usid") {
            Ok(serial) => match model_from_serial(&serial) {
                Some(model) => Device::new(model),
                None => {
                    eprintln!("Titos doesn't run on this Kindle (serial {}…): it runs on the Oasis 2, Oasis 3, \
                               Paperwhite 12 and Voyage. Set TITOS_MODEL (koa2, koa3, pw12, kv) if it is one of them.",
                              serial.trim().get(..6).unwrap_or(serial.trim()));
                    std::process::exit(EXIT_UNKNOWN_KINDLE);
                },
            },
            // /proc/usid exists on every Kindle: here, it's another computer (the emulator).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Device::new(Model::KindleOasis3),
            Err(e) => {
                eprintln!("Can't read /proc/usid ({}): this Kindle's model is unknown, Titos doesn't start.", e);
                std::process::exit(EXIT_UNKNOWN_KINDLE);
            },
        }
    }

    pub fn kindle_oasis_2() -> Device {
        Device {
            model: Model::KindleOasis2,
            proto: TouchProto::MultiB,
            dims: (1264, 1680),
            dpi: 300,
            lightsensor: true,
        }
    }

    pub fn kindle_oasis_3() -> Device {
        Device {
            model: Model::KindleOasis3,
            proto: TouchProto::MultiB,
            dims: (1264, 1680),
            dpi: 300,
            lightsensor: true,
        }
    }

    pub fn kindle_paperwhite_12() -> Device {
        Device {
            model: Model::KindlePaperwhite12,
            proto: TouchProto::MultiB,
            dims: (1272, 1696),
            dpi: 300,
            lightsensor: opt3001_present(),
        }
    }

    pub fn kindle_voyage() -> Device {
        Device {
            model: Model::KindleVoyage,
            proto: TouchProto::MultiB,
            dims: (1072, 1448),
            dpi: 300,
            lightsensor: true,
        }
    }

    /// The name shown in Settings (Amazon's).
    pub fn marketing_name(&self) -> &'static str {
        match self.model {
            Model::KindleOasis2 => "Kindle Oasis (9th Gen)",
            Model::KindleOasis3 => "Kindle Oasis (10th Gen)",
            Model::KindlePaperwhite12 => "Kindle Paperwhite (12th Gen)",
            Model::KindleVoyage => "Kindle Voyage (7th Gen)",
        }
    }

    pub fn epdc(&self) -> Epdc {
        match self.model {
            Model::KindleOasis2 | Model::KindleOasis3 => Epdc::Zelda,
            Model::KindlePaperwhite12 => Epdc::Mtk,
            Model::KindleVoyage => Epdc::Wario,
        }
    }

    /// The EPDC dithers pictures itself (Zelda, MediaTek: KOReader's `canHWDither`). The Voyage's
    /// doesn't, and Titos has no software dithering on the fast drawing paths: no dithering there,
    /// and no switch for it (reader's More sheet, the bottom right corner's swipe).
    pub fn has_hw_dithering(&self) -> bool {
        self.epdc() != Epdc::Wario
    }

    /// A MediaTek EPDC (hwtcon) rather than an i.MX one.
    pub fn is_mtk(&self) -> bool {
        self.epdc() == Epdc::Mtk
    }

    pub fn color_samples(&self) -> usize {
        1
    }

    // White and amber LEDs on the KOA3 and the Paperwhite 12; white only on the KOA2 and the Voyage.
    pub fn has_natural_light(&self) -> bool {
        matches!(self.model, Model::KindleOasis3 | Model::KindlePaperwhite12)
    }

    // powerd's lowest level (0) turns the LEDs off, except on the Voyage (KOReader's
    // `canTurnFrontlightOff = no`): there it stays dimly lit, and off is the sysfs brightness 0.
    pub fn can_turn_frontlight_off(&self) -> bool {
        self.model != Model::KindleVoyage
    }

    // Read through powerd's `alsLux` (see `KindleLightSensor`): two MAX44009 on the KOA3, one
    // on the KOA2, an OPT3001 on the Paperwhite 12 Signature Edition (the plain one has none), and
    // the Voyage's (KOReader's `hasLightSensor`).
    pub fn has_lightsensor(&self) -> bool {
        self.lightsensor
    }

    // The Oasis' bma2x2 accelerometer (an input device); the Paperwhite's is IIO, not read; the
    // Voyage has none.
    pub fn has_gyroscope(&self) -> bool {
        matches!(self.model, Model::KindleOasis2 | Model::KindleOasis3)
    }

    // The Oasis' buttons, the Voyage's PagePress sensors.
    pub fn has_page_turn_buttons(&self) -> bool {
        self.model != Model::KindlePaperwhite12
    }

    // Where the touch panel feels a finger on the frame rather than on the screen, in the panel's
    // own coordinates (whatever the rotation): the Voyage's PagePress sensors, a dot and a line on
    // each side, which the touch panel feels too. A contact landing there isn't a touch (KOReader's
    // `cold_spots` for the Voyage: x, y, radius).
    pub fn touch_cold_spot(&self, x: i32, y: i32) -> bool {
        const VOYAGE: [(i32, i32, i32); 4] = [(1080 + 50, 485, 80), (1080 + 70, 910, 120), (-50, 485, 80), (-70, 910, 120)];
        self.model == Model::KindleVoyage &&
            VOYAGE.iter().any(|&(sx, sy, r)| (sx - x) * (sx - x) + (sy - y) * (sy - y) < r * r)
    }

    // The key code that turns forward in portrait: the Oasis' top button (104, KEY_PAGEUP); the
    // Voyage's PagePress lines (109), its dots above them send 104 (KOReader's maps).
    pub fn page_forward_key(&self) -> u16 {
        if self.model == Model::KindleVoyage { 109 } else { 104 }
    }

    // The kernel doesn't remap the page turn buttons when the device is rotated (same as KOReader):
    // the Oasis' (forward on top) are swapped upside down and counter clockwise, the Voyage's
    // (back on top: Input's default rotation_map) upside down and clockwise.
    // `rotation` is the framebuffer's (device dependent, as `rotate` in sysfs says it); the tables
    // below are in canonical rotations (0: upright portrait).
    pub fn should_invert_buttons(&self, rotation: i8) -> bool {
        let rotation = self.to_canonical(rotation);
        if self.model == Model::KindleVoyage {
            rotation == 1 || rotation == 2
        } else {
            rotation == 2 || rotation == 3
        }
    }

    pub fn orientation(&self, rotation: i8) -> Orientation {
        if self.should_swap_axes(rotation) {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        }
    }

    // The touch panel reports coordinates in the upright portrait framebuffer space: rotation 0 on
    // the Oasis and the Paperwhite 12, `rotate` 3 on the Voyage (`startup_rotation`).
    pub fn should_mirror_axes(&self, rotation: i8) -> (bool, bool) {
        let rotation = self.to_canonical(rotation);
        let (mxy, dir) = self.mirroring_scheme();
        let mx = (4 + (mxy + dir)) % 4;
        let my = (4 + (mxy - dir)) % 4;
        let mirror_x = mxy == rotation || mx == rotation;
        let mirror_y = mxy == rotation || my == rotation;
        (mirror_x, mirror_y)
    }

    // Returns the center and direction of the mirroring pattern.
    pub fn mirroring_scheme(&self) -> (i8, i8) {
        (2, 1)
    }

    pub fn should_swap_axes(&self, rotation: i8) -> bool {
        self.to_canonical(rotation) % 2 == 1
    }

    // The framebuffer's `rotate` when the Kindle is held upright, in portrait. The Oasis and the
    // Paperwhite 12: 0 (FB_ROTATE_UR). The Voyage: 3, its panel being landscape (checked on a
    // Voyage, FW 5.13.6, 2026-12-21: `rotate` 3, 1072×1448, and the touch panel's coordinates are
    // that portrait's, 0–1071 × 0–1447; read as rotation 3 of an Oasis they came out swapped and
    // mirrored, x < 0 for most taps).
    pub fn startup_rotation(&self) -> i8 {
        if self.model == Model::KindleVoyage { 3 } else { 0 }
    }

    // Return a device independent rotation value given
    // the device dependent written rotation value *n*.
    pub fn to_canonical(&self, n: i8) -> i8 {
        (4 + n - self.startup_rotation()) % 4
    }

    // Return a device dependent written rotation value given
    // the device independent rotation value *n*.
    pub fn from_canonical(&self, n: i8) -> i8 {
        (self.startup_rotation() + n) % 4
    }
}

lazy_static! {
    pub static ref CURRENT_DEVICE: Device = Device::detect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations() {
        let koa3 = Device::kindle_oasis_3();
        for n in 0..4 {
            assert_eq!(koa3.from_canonical(koa3.to_canonical(n)), n);
        }
        assert_eq!(koa3.orientation(0), Orientation::Portrait);
        assert_eq!(koa3.orientation(1), Orientation::Landscape);
        assert!(!koa3.should_swap_axes(0));
        assert_eq!(koa3.should_mirror_axes(0), (false, false));
        assert_eq!(koa3.should_mirror_axes(1), (false, true));
        assert_eq!(koa3.should_mirror_axes(2), (true, true));
        assert_eq!(koa3.should_mirror_axes(3), (true, false));
        // Same portrait framebuffer and touch space on the KOA2 and the Paperwhite (checked on both).
        for other in [Device::kindle_oasis_2(), Device::kindle_paperwhite_12()] {
            for n in 0..4 {
                assert_eq!(other.should_mirror_axes(n), koa3.should_mirror_axes(n));
            }
        }
        // The Voyage: upright is `rotate` 3, everything else follows from there.
        let kv = Device::kindle_voyage();
        for n in 0..4 {
            assert_eq!(kv.from_canonical(kv.to_canonical(n)), n);
            let k = kv.from_canonical(koa3.to_canonical(n));
            assert_eq!(kv.should_mirror_axes(k), koa3.should_mirror_axes(n));
            assert_eq!(kv.should_swap_axes(k), koa3.should_swap_axes(n));
        }
        assert_eq!(kv.to_canonical(3), 0);
        assert_eq!(kv.orientation(3), Orientation::Portrait);
        assert!(!kv.should_swap_axes(3));
        assert_eq!(kv.should_mirror_axes(3), (false, false));
    }

    #[test]
    fn models() {
        assert_eq!(model_from_serial("G000P8XXXXXXXXXX
"), Some(Model::KindleOasis2));
        assert_eq!(model_from_serial("G000SAXXXXXXXXXX"), Some(Model::KindleOasis2));
        assert_eq!(model_from_serial("G0011LXXXXXXXXXX
"), Some(Model::KindleOasis3));
        assert_eq!(model_from_serial("G0033WXXXXXXXXXX"), Some(Model::KindlePaperwhite12));
        assert_eq!(model_from_serial("G003JSXXXXXXXXXX"), Some(Model::KindlePaperwhite12));
        assert_eq!(model_from_serial("G001VDXXXXXXXXXX"), None);
        assert_eq!(model_from_serial("G0"), None);
        assert_eq!(model_from_name("KOA2"), Some(Model::KindleOasis2));
        assert_eq!(model_from_name("PW12"), Some(Model::KindlePaperwhite12));
        let koa2 = Device::kindle_oasis_2();
        assert!(!koa2.has_natural_light() && !koa2.is_mtk());
        assert!(koa2.has_page_turn_buttons() && koa2.has_gyroscope());
        let koa3 = Device::kindle_oasis_3();
        assert!(koa3.has_natural_light() && koa3.has_page_turn_buttons() && !koa3.is_mtk());
        let pw12 = Device::kindle_paperwhite_12();
        assert!(pw12.is_mtk() && pw12.has_natural_light());
        assert!(!pw12.has_page_turn_buttons() && !pw12.has_gyroscope());
        assert_eq!(pw12.dims, (1272, 1696));
        let kv = Device::kindle_voyage();
        assert_eq!(kv.epdc(), Epdc::Wario);
        assert!(!kv.is_mtk() && !kv.has_natural_light() && !kv.has_gyroscope() && !kv.can_turn_frontlight_off());
        assert!(kv.has_page_turn_buttons() && kv.has_lightsensor());
        assert!(!kv.has_hw_dithering() && koa3.has_hw_dithering() && Device::kindle_paperwhite_12().has_hw_dithering());
        assert_eq!((kv.page_forward_key(), koa3.page_forward_key()), (109, 104));
        // By the framebuffer's rotation: upright (3) and its opposite (1) as KOReader's portrait and
        // inverted portrait.
        assert_eq!((0..4).map(|r| kv.should_invert_buttons(kv.from_canonical(r))).collect::<Vec<_>>(), [false, true, true, false]);
        assert_eq!((0..4).map(|r| koa3.should_invert_buttons(r)).collect::<Vec<_>>(), [false, false, true, true]);
        assert_eq!(kv.dims, (1072, 1448));
        assert_eq!(model_from_name("KV"), Some(Model::KindleVoyage));
        // The PagePress sensors' spots on the Voyage only.
        assert!(kv.touch_cold_spot(1072, 485) && kv.touch_cold_spot(1100, 910) && kv.touch_cold_spot(0, 910));
        assert!(!kv.touch_cold_spot(536, 724) && !kv.touch_cold_spot(1000, 485) && !kv.touch_cold_spot(1071, 100));
        assert!(!koa3.touch_cold_spot(1072, 485) && !Device::kindle_paperwhite_12().touch_cold_spot(0, 910));
    }

    #[test]
    fn serial_kinds() {
        // Voyage: B or 9, then the code in characters 3 and 4.
        for code in KV_CODES {
            assert_eq!(model_from_serial(&format!("B0{}1234567890AB", code)), Some(Model::KindleVoyage));
            assert_eq!(model_from_serial(&format!("90{}1234567890AB", code)), Some(Model::KindleVoyage));
        }
        assert_eq!(model_from_serial("B04f1234567890AB"), Some(Model::KindleVoyage));
        // A Voyage whose characters 4 to 6 are a Paperwhite 12's (or an Oasis') code stays a Voyage.
        for tail in PW12_CODES.iter().chain(KOA3_CODES.iter()).chain(KOA2_CODES.iter()) {
            for code in ["13", "53", "54"] {
                let serial = format!("B0{}{}XXXXXXXX", &code[..1], tail);
                let model = model_from_serial(&serial);
                assert!(model.is_none() || model == Some(Model::KindleVoyage), "{} -> {:?}", serial, model);
            }
            let serial = format!("B01{}XXXXXXXX", tail);
            assert_ne!(model_from_serial(&serial), Some(Model::KindlePaperwhite12), "{}", serial);
        }
        assert_eq!(model_from_serial("B0133H5XXXXXXXXX"), Some(Model::KindleVoyage));
        assert_eq!(model_from_serial("B0533WXXXXXXXXXX"), Some(Model::KindleVoyage));
        // Other old Kindles (PW2 D4, PW1 24, Touch 0F): not Titos'.
        assert_eq!(model_from_serial("B0D4XXXXXXXXXXXX"), None);
        assert_eq!(model_from_serial("B024XXXXXXXXXXXX"), None);
        assert_eq!(model_from_serial("90F3H5XXXXXXXXXX"), None);
        // New-style serials never read as a Voyage.
        assert_eq!(model_from_serial("G013XXXXXXXXXXXX"), None);
        assert_eq!(model_from_serial("B0"), None);
        assert_eq!(model_from_serial(""), None);
        // Other new-style Kindles (PW5 1VD, ColorSoft 3H2, Scribe 27J): not Titos'.
        for s in ["G001VDXXXXXXXXXX", "G003H2XXXXXXXXXX", "G0027JXXXXXXXXXX"] {
            assert_eq!(model_from_serial(s), None);
        }
    }
}

/// How the touch screen reports fingers (Linux input protocol).
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum TouchProto {
    Single,
    MultiA,
    MultiB, // Pressure won't indicate a finger release.
    MultiC,
}
