// Kindle platform glue for Titos: input device discovery, accelerometer
// translation and `powerd`/`volumd` event monitoring.
//
// References:
// - KOReader, `frontend/device/kindle/device.lua` (KindleOasis3, KindleGyroTransform).
// - FBInk, `fbink_input_scan` for the capability-based device discovery.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::mem::{self, MaybeUninit};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::slice;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use nix::{ioctl_read_buf, ioctl_write_int};
use crate::device::CURRENT_DEVICE;
use crate::input::{InputEvent, DeviceEvent, PowerSource, GYROSCOPE_ROTATIONS};
use crate::input::{EV_ABS, EV_MSC, MSC_RAW, ABS_PRESSURE, ABS_MT_POSITION_X};

// Small wrappers around the stock lipc command line tools.
// A static binary can't link liblipc, and these calls are rare (light changes,
// sensor polling every few seconds at most), so spawning a process is fine.
pub mod lipc {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};
    use anyhow::{Error, format_err};

    pub const POWERD: &str = "com.lab126.powerd";

    /// How long a `lipc-get-prop` / `lipc-set-prop` may take. They answer in a few
    /// milliseconds, but one sent while powerd is suspending or waking the device up can
    /// stay unanswered: called from the main loop (saving the light levels on
    /// `goingToScreenSaver`), it would freeze Titos on its sleep screen for good.
    pub const TIMEOUT: Duration = Duration::from_secs(3);

    // `lipc-get-prop` prints the bare value followed by a newline.
    pub fn parse_int(output: &str) -> Option<i64> {
        output.trim().parse::<i64>().ok()
    }

    /// Runs `program` with `args`, its output (stdout) if it exits successfully within
    /// `TIMEOUT`; killed otherwise.
    pub fn run(program: &str, args: &[&str]) -> Result<String, Error> {
        let mut child = Command::new(program).args(args)
                                             .stdin(Stdio::null())
                                             .stdout(Stdio::piped())
                                             .stderr(Stdio::null())
                                             .spawn()
                                             .map_err(|e| format_err!("can't run {}: {}", program, e))?;
        // Read on the side: a full pipe mustn't block the child (the values are short anyway).
        let mut stdout = child.stdout.take();
        let reader = thread::spawn(move || {
            let mut text = String::new();
            if let Some(out) = stdout.as_mut() {
                out.read_to_string(&mut text).ok();
            }
            text
        });
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => {
                    child.kill().ok();
                    child.wait().ok();
                    return Err(format_err!("{} {}: no answer in {} s", program, args.join(" "), TIMEOUT.as_secs()));
                },
                Err(e) => return Err(format_err!("{} {}: {}", program, args.join(" "), e)),
            }
        };
        let text = reader.join().unwrap_or_default();
        if status.success() {
            Ok(text)
        } else {
            Err(format_err!("{} {}: {}", program, args.join(" "), status))
        }
    }

    /// Whether wifid is connected to a network.
    pub fn wifi_connected() -> bool {
        get_string("com.lab126.wifid", "cmState").is_ok_and(|s| s == "CONNECTED")
    }

    pub fn get_string(publisher: &str, property: &str) -> Result<String, Error> {
        run("lipc-get-prop", &[publisher, property]).map(|t| t.trim().to_string())
    }

    pub fn get_int(publisher: &str, property: &str) -> Result<i64, Error> {
        let text = run("lipc-get-prop", &[publisher, property])?;
        parse_int(&text).ok_or_else(|| format_err!("unexpected value for {}.{}: {:?}", publisher, property, text.trim()))
    }

    pub fn set_int(publisher: &str, property: &str, value: i64) -> Result<(), Error> {
        let value = value.to_string();
        run("lipc-set-prop", &["-i", publisher, property, value.as_str()]).map(|_| ())
    }

    /// powerd's state: `active`, `screenSaver`, `readyToSuspend`, `suspended`…
    pub fn powerd_state() -> Option<String> {
        get_string(POWERD, "state").ok().filter(|s| !s.is_empty())
    }
}

// Bluetooth through Amazon's own stack (docs/bluetooth.md in the parent project): btfd
// (com.lab126.btfd) brings up btd, audiomgrd and the Broadcom BSA server with the radio.
// Custom mode stops btfd; turning Bluetooth on starts it again, and paired headphones
// reconnect by themselves. Turning it off stops btfd, and everything with it.
pub mod bluetooth {
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    const BTFD: &str = "com.lab126.btfd";
    const AUDIOMGRD: &str = "com.lab126.audiomgrd";

    fn get(publisher: &str, property: &str) -> Option<String> {
        let out = Command::new("lipc-get-prop").args([publisher, property])
                                                .stderr(Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn run(program: &str, args: &[&str]) -> bool {
        Command::new(program).args(args).stdout(Stdio::null()).stderr(Stdio::null())
                             .status().is_ok_and(|s| s.success())
    }

    /// Whether this device has Amazon's Bluetooth daemon (not the emulator).
    pub fn available() -> bool {
        Path::new("/etc/upstart/btfd.conf").exists()
    }

    // Read from /proc: no process to spawn when it isn't running.
    fn btfd_running() -> bool {
        let Ok(entries) = fs::read_dir("/proc") else { return false };
        entries.flatten().any(|e| {
            e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
                && fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "btfd")
        })
    }

    /// The radio is on (`BTstate` 1, or 2 with a device connected); `None` without Bluetooth.
    pub fn is_on() -> Option<bool> {
        if !available() {
            return None;
        }
        if !btfd_running() {
            return Some(false);
        }
        Some(get(BTFD, "BTstate").and_then(|s| s.parse::<i32>().ok()).is_some_and(|s| s > 0))
    }

    /// The name of the connected device, once the audio route is up.
    pub fn connected_device() -> Option<String> {
        if get(AUDIOMGRD, "audioOutputConnected").as_deref() != Some("1") {
            return None;
        }
        get(BTFD, "BTconnectedDevName").filter(|n| !n.is_empty())
    }

    /// Turns the radio on or off. Blocks for a few seconds: call it from a thread.
    /// Returns what's connected after turning it on.
    pub fn set(on: bool) -> Result<Option<String>, String> {
        if on {
            if !btfd_running() && !run("start", &["btfd"]) {
                return Err("Can't start Bluetooth (btfd).".to_string());
            }
            // btfd answers on lipc a moment after it started.
            let deadline = Instant::now() + Duration::from_secs(10);
            while get(BTFD, "BTstate").is_none() {
                if Instant::now() >= deadline {
                    return Err("Bluetooth (btfd) doesn't answer.".to_string());
                }
                thread::sleep(Duration::from_millis(500));
            }
            if !run("lipc-set-prop", &["-s", BTFD, "BTenable", "1:1"]) {
                return Err("Can't turn the Bluetooth radio on.".to_string());
            }
            // Paired headphones come back by themselves within a few seconds.
            let deadline = Instant::now() + Duration::from_secs(12);
            while Instant::now() < deadline {
                if let Some(name) = connected_device() {
                    return Ok(Some(name));
                }
                thread::sleep(Duration::from_secs(1));
            }
            Ok(None)
        } else {
            if btfd_running() {
                run("lipc-set-prop", &["-s", BTFD, "BTenable", "0:1"]);
                // Takes btd, audiomgrd and the BSA server down with it.
                run("stop", &["btfd"]);
            }
            Ok(None)
        }
    }
}

// Page turn buttons of the Kindle Oasis 2 and 3, PagePress sensors of the Voyage. In portrait the
// Oasis' top button (104, KEY_PAGEUP) turns forward; the Voyage's 104 is back
// (`Device::page_forward_key`).
pub const KEY_PAGE_FORWARD: u16 = 104;
pub const KEY_PAGE_BACKWARD: u16 = 109;

// Values sent by the bma2x2 accelerometer as EV_ABS:ABS_PRESSURE.
const ACCEL_PORTRAIT_UP: i32 = 15;
const ACCEL_PORTRAIT_DOWN: i32 = 16;
const ACCEL_LANDSCAPE_LEFT: i32 = 17;
const ACCEL_LANDSCAPE_RIGHT: i32 = 18;

const BTN_TOUCH: usize = 0x14a;
const BTN_TOOL_PEN: usize = 0x140;

ioctl_read_buf!(eviocgbit_key, b'E', 0x21, u8);
ioctl_read_buf!(eviocgbit_abs, b'E', 0x23, u8);
// EVIOCGRAB: while set, the events of the device only go to this file.
ioctl_write_int!(eviocgrab, b'E', 0x90);

/// Whether `file` is a touchscreen (it reports multi-touch positions).
pub fn is_touchscreen(file: &File) -> bool {
    let (_, abs_bits) = capabilities(file);
    test_bit(&abs_bits, ABS_MT_POSITION_X as usize)
}

/// Takes the device's events for `file` alone (EVIOCGRAB): in custom mode X and Amazon's
/// window manager still read the touchscreen, and act on the taps meant for Titos. The
/// grab ends when the file is closed (Titos or the app quits).
pub fn grab(file: &File) -> Result<(), nix::Error> {
    unsafe { eviocgrab(file.as_raw_fd(), 1) }.map(|_| ())
}

#[derive(Debug, Default)]
pub struct KindleInputs {
    pub touch: Option<String>,
    pub buttons: Vec<String>,
    pub accelerometer: Option<String>,
}

fn test_bit(bits: &[u8], n: usize) -> bool {
    bits.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}

fn capabilities(file: &File) -> (Vec<u8>, Vec<u8>) {
    let mut key_bits = vec![0u8; 0x300 / 8];
    let mut abs_bits = vec![0u8; 0x40 / 8];
    unsafe {
        eviocgbit_key(file.as_raw_fd(), &mut key_bits).ok();
        eviocgbit_abs(file.as_raw_fd(), &mut abs_bits).ok();
    }
    (key_bits, abs_bits)
}

// Classify every `/dev/input/event*` device by its capabilities.
pub fn scan_inputs() -> KindleInputs {
    let mut inputs = KindleInputs::default();
    let mut paths: Vec<_> = fs::read_dir("/dev/input").into_iter().flatten()
                               .filter_map(|e| e.ok().map(|e| e.path()))
                               .filter(|p| p.file_name().and_then(|n| n.to_str())
                                            .is_some_and(|n| n.starts_with("event")))
                               .collect();
    paths.sort();

    for path in paths {
        let Ok(file) = File::open(&path) else { continue };
        let (key_bits, abs_bits) = capabilities(&file);
        let path = path.to_string_lossy().into_owned();
        let is_touch = test_bit(&abs_bits, ABS_MT_POSITION_X as usize);
        let is_pen = test_bit(&key_bits, BTN_TOOL_PEN);
        if is_touch {
            inputs.touch.get_or_insert(path);
            continue;
        }
        // A single device may carry both the accelerometer and the buttons (KOA3; the
        // Paperwhite 12 has neither, the Voyage only its page press sensors).
        if CURRENT_DEVICE.has_gyroscope() && test_bit(&abs_bits, ABS_PRESSURE as usize) && !is_pen && !test_bit(&key_bits, BTN_TOUCH) {
            inputs.accelerometer.get_or_insert(path.clone());
        }
        // Not on the Paperwhite 12, whose virtual `kindle-input-pt` device claims every key.
        if CURRENT_DEVICE.has_page_turn_buttons() &&
           (test_bit(&key_bits, KEY_PAGE_FORWARD as usize) || test_bit(&key_bits, KEY_PAGE_BACKWARD as usize)) {
            inputs.buttons.push(path);
        }
    }

    // Fallback from KOReader's device table (KOA3): the i.MX7's I²C bus, the Zelda's only.
    if inputs.touch.is_none() && CURRENT_DEVICE.epdc() == crate::device::Epdc::Zelda {
        let fallback = "/dev/input/by-path/platform-30a30000.i2c-event";
        if Path::new(fallback).exists() {
            inputs.touch = Some(fallback.to_string());
        }
    }

    inputs
}

/// The Voyage's PagePress sensors ("WhisperTouch", deviced's force sensing keypad) are turned off
/// with the Amazon UI's framework: turned on again, as KOReader does when it starts without the
/// framework (`KindleVoyage:init`). In the background: three lipc calls, nothing waits for them.
pub fn enable_page_press() {
    if CURRENT_DEVICE.model != crate::device::Model::KindleVoyage {
        return;
    }
    thread::spawn(|| {
        for property in ["fsrkeypadEnable", "fsrkeypadPrevEnable", "fsrkeypadNextEnable"] {
            if let Err(e) = lipc::set_int("com.lab126.deviced", property, 1) {
                eprintln!("Can't turn the page press sensors on ({}): {:#}.", property, e);
            }
        }
    });
}

/// How hard the Voyage's PagePress sensors must be pressed: deviced's `fsrkeypadPressure`, 0
/// (light), 1 (medium) or 2 (firm), which it writes to the sensors' threshold
/// (`/sys/devices/platform/fsr_keypad.0/pressure`: 100, 175, 250). Titos' `reading.page-press`,
/// set again at each start. In the background, as `enable_page_press`.
pub fn set_page_press(level: u8) {
    if CURRENT_DEVICE.model != crate::device::Model::KindleVoyage {
        return;
    }
    let level = level.min(2);
    thread::spawn(move || {
        if let Err(e) = lipc::set_int("com.lab126.deviced", "fsrkeypadPressure", level as i64) {
            eprintln!("Can't set the page press force to {}: {:#}.", level, e);
        }
    });
}

fn device_name(path: &str) -> Option<String> {
    let node = path.rsplit('/').next()?;
    fs::read_to_string(format!("/sys/class/input/{}/device/name", node)).ok().map(|n| n.trim().to_string())
}

/// `scan_inputs`, remembered in `cache` (one `kind path name` line per device): opening
/// every input device takes ~0.5 s on the KOA3. The cache is used while the devices
/// still have the same names, and written again otherwise.
pub fn cached_inputs(cache: &str) -> KindleInputs {
    enable_page_press();
    let read = || -> Option<KindleInputs> {
        let text = fs::read_to_string(cache).ok()?;
        let mut inputs = KindleInputs::default();
        for line in text.lines() {
            let mut fields = line.splitn(3, ' ');
            let (kind, path, name) = (fields.next()?, fields.next()?, fields.next()?);
            if device_name(path).as_deref() != Some(name) {
                return None;
            }
            match kind {
                "touch" => inputs.touch = Some(path.to_string()),
                "button" => inputs.buttons.push(path.to_string()),
                "accelerometer" => inputs.accelerometer = Some(path.to_string()),
                _ => return None,
            }
        }
        inputs.touch.is_some().then_some(inputs)
    };
    if let Some(inputs) = read() {
        return inputs;
    }
    let inputs = scan_inputs();
    let mut text = String::new();
    let entries = inputs.touch.iter().map(|p| ("touch", p))
                        .chain(inputs.buttons.iter().map(|p| ("button", p)))
                        .chain(inputs.accelerometer.iter().map(|p| ("accelerometer", p)));
    for (kind, path) in entries {
        if let Some(name) = device_name(path) {
            text.push_str(&format!("{} {} {}\n", kind, path, name));
        }
    }
    fs::write(cache, text).map_err(|e| eprintln!("Can't write {}: {:#}.", cache, e)).ok();
    inputs
}

/// The framework normally resets powerd's screen saver timer on user activity: it's
/// stopped while Titos or Notes run, so they do it (`DeviceEvent::UserActivity`).
pub fn reset_screensaver_timer() {
    thread::spawn(|| {
        Command::new("lipc-set-prop")
                .args(["-i", "com.lab126.powerd", "touchScreenSaverTimeout", "1"])
                .status()
                .ok();
    });
}

/// Asks `powerd` to wake the device up in `seconds` (sent on `readyToSuspend`, for the next
/// suspend only). The desk clock uses it to redraw at each minute: see [`minute_wakeup`].
pub fn set_rtc_wakeup(seconds: u32) {
    lipc::set_int(lipc::POWERD, "rtcWakeup", seconds as i64)
         .map_err(|e| eprintln!("Can't set the RTC wakeup: {:#}.", e)).ok();
}

/// Seconds from now to a minute boundary the alarm can't miss: `until_minute` is the time to the
/// next one, `delay` what powerd said it waits before suspending (`readyToSuspend N`). An alarm
/// due before the suspend (or right after it) would never ring, and the device would sleep until
/// the power button: with less than the delay plus a margin left, the minute after.
pub fn minute_wakeup(until_minute: f64, delay: Option<u32>) -> u32 {
    const MARGIN: f64 = 10.0;
    // powerd's usual grace before suspending, when it doesn't say.
    let delay = delay.unwrap_or(5).min(50) as f64;
    let mut seconds = until_minute.max(0.0);
    while seconds < delay + MARGIN {
        seconds += 60.0;
    }
    seconds.ceil() as u32
}

// Index in `GYROSCOPE_ROTATIONS` == Titos rotation for the Kindle (see `Device::transformed_gyroscope_rotation`).
fn accelerometer_rotation(value: i32) -> Option<usize> {
    match value {
        ACCEL_PORTRAIT_UP => Some(0),
        // Rotation 1 puts the top of the screen on the right edge of the portrait device
        // (see `Device::should_mirror_axes`): the device turned counter clockwise, which the
        // bma2x2 reports as landscape right. Mapped the other way round, a book read in
        // landscape (Bilingual mode) came out upside down whichever way the device was held.
        ACCEL_LANDSCAPE_RIGHT => Some(1),
        ACCEL_PORTRAIT_DOWN => Some(2),
        ACCEL_LANDSCAPE_LEFT => Some(3),
        _ => None,
    }
}

/// The accelerometer flips between orientations when the device is held at an angle or
/// moved around: an orientation must hold this long before the screen turns.
const ROTATION_SETTLE: std::time::Duration = std::time::Duration::from_millis(1200);

// Read the accelerometer and forward its orientation changes as
// the Kobo style EV_MSC:MSC_RAW events understood by `parse_device_events`.
pub fn accelerometer_events(path: String, raw_sender: crate::input::RawSender) {
    // Debouncing: the last orientation is sent once it held for `ROTATION_SETTLE`.
    let (settle_tx, settle_rx) = mpsc::channel::<(usize, libc::timeval)>();
    thread::spawn(move || {
        while let Ok(mut pending) = settle_rx.recv() {
            loop {
                match settle_rx.recv_timeout(ROTATION_SETTLE) {
                    Ok(next) => pending = next,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            // Same orientation as the screen's: Titos ignores it. No SYN_REPORT after it: the
            // parser takes one for the user doing something (`DeviceEvent::UserActivity`), and
            // a Kindle carried in a bag would keep pushing its sleep back.
            let (index, time) = pending;
            raw_sender.send(InputEvent { time, kind: EV_MSC, code: MSC_RAW, value: GYROSCOPE_ROTATIONS[index] }).ok();
        }
    });
    thread::spawn(move || {
        let Ok(mut file) = File::open(&path)
                                .map_err(|e| eprintln!("Can't open accelerometer {}: {:#}.", path, e)) else { return };
        loop {
            let mut evt = MaybeUninit::<InputEvent>::uninit();
            let evt = unsafe {
                let buf = slice::from_raw_parts_mut(evt.as_mut_ptr() as *mut u8, mem::size_of::<InputEvent>());
                if file.read_exact(buf).is_err() {
                    break;
                }
                evt.assume_init()
            };
            if evt.kind != EV_ABS || evt.code != ABS_PRESSURE {
                continue;
            }
            if let Some(index) = accelerometer_rotation(evt.value) {
                if settle_tx.send((index, evt.time)).is_err() {
                    break;
                }
            }
        }
    });
}

/// One event of `lipc-wait-event`: its name, then its parameters (`readyToSuspend 5`).
fn powerd_event(line: &str) -> Option<DeviceEvent> {
    let mut words = line.split_whitespace();
    let name = words.next()?;
    match name {
        "goingToScreenSaver" => Some(DeviceEvent::ScreenSaverOn),
        "outOfScreenSaver" => Some(DeviceEvent::ScreenSaverOff),
        "readyToSuspend" => Some(DeviceEvent::ReadyToSuspend(words.next().and_then(|w| w.parse().ok()))),
        "wakeupFromSuspend" => Some(DeviceEvent::WakeupFromSuspend),
        "charging" => Some(DeviceEvent::Plug(PowerSource::Wall)),
        "notCharging" => Some(DeviceEvent::Unplug(PowerSource::Wall)),
        _ => None,
    }
}

// `wifid` connected to a network, or lost it.
fn wifid_event(line: &str) -> Option<DeviceEvent> {
    match line.split_whitespace().next()? {
        "cmConnected" => Some(DeviceEvent::NetUp),
        "cmDisconnected" => Some(DeviceEvent::NetDown),
        _ => None,
    }
}

// `volumd` exports `/mnt/us` to the PC (USB drive mode) or gets it back.
// Event names come from `/etc/lipc-daemon-events.conf` (FW 5.18.2).
fn volumd_event(line: &str) -> Option<DeviceEvent> {
    match line.split_whitespace().next()? {
        "userstoreUnAvailable" => Some(DeviceEvent::UserstoreUnavailable),
        "driveModeStateChanged" => Some(DeviceEvent::DriveModeChanged),
        _ => None,
    }
}

// Forward the events of one lipc publisher, as parsed by `parse` (from the whole line).
// The child process is killed when the receiver goes away; if Titos itself dies,
// `titos.sh` kills the orphans.
// The `lipc-wait-event` listeners: they outlive Titos unless killed (and ignore SIGTERM).
static LISTENERS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

// Set by `stop_system_events`: the listeners killed aren't started again.
static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Stops the `lipc-wait-event` listeners: called when Titos quits.
pub fn stop_system_events() {
    STOPPING.store(true, std::sync::atomic::Ordering::SeqCst);
    for pid in LISTENERS.lock().unwrap().drain(..) {
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

fn lipc_events(publisher: &'static str, events: &'static str,
               parse: fn(&str) -> Option<DeviceEvent>, tx: Sender<DeviceEvent>) {
    thread::spawn(move || {
        // `lipc-wait-event` ends when lipcd or the publisher restarts, and has been seen to
        // end over a long sleep (Oasis 2, FW 5.16.2): without listening again, Titos would
        // never hear `outOfScreenSaver` and stay on its sleep screen, the touches swallowed.
        let mut failures = 0u32;
        loop {
            let started = std::time::Instant::now();
            let child = Command::new("lipc-wait-event")
                                .args(["-m", publisher, events])
                                .stdin(Stdio::null())
                                .stdout(Stdio::piped())
                                .spawn();
            let mut child = match child {
                Ok(child) => child,
                Err(e) => {
                    eprintln!("Can't run lipc-wait-event {}: {:#}.", publisher, e);
                    return;
                },
            };
            LISTENERS.lock().unwrap().push(child.id());
            let mut gone = false;
            if let Some(stdout) = child.stdout.take() {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(evt) = parse(&line) {
                        if tx.send(evt).is_err() {
                            gone = true;
                            break;
                        }
                    }
                }
            }
            child.kill().ok();
            child.wait().ok();
            {
                let mut listeners = LISTENERS.lock().unwrap();
                let pid = child.id();
                listeners.retain(|p| *p != pid);
            }
            // Titos is quitting (`stop_system_events` killed it, or no one listens).
            if gone || STOPPING.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            // Quick deaths in a row: lipcd isn't there; wait longer between tries.
            failures = if started.elapsed() < std::time::Duration::from_secs(10) { failures + 1 } else { 0 };
            let delay = std::time::Duration::from_secs((1u64 << failures.min(5)).min(30));
            eprintln!("lipc-wait-event {} ended: listening again in {} s.", publisher, delay.as_secs());
            thread::sleep(delay);
        }
    });
}

// `powerd` still handles the power button and the actual suspend:
// we only follow its state changes. `wifid` tells us when the network comes and goes,
// `volumd` when `/mnt/us` goes away.
pub fn system_events() -> Receiver<DeviceEvent> {
    let (tx, rx) = mpsc::channel();
    lipc_events("com.lab126.powerd", "goingToScreenSaver,outOfScreenSaver,readyToSuspend,wakeupFromSuspend,charging,notCharging",
                powerd_event, tx.clone());
    lipc_events("com.lab126.wifid", "cmConnected,cmDisconnected", wifid_event, tx.clone());
    lipc_events("com.lab126.volumd", "userstoreUnAvailable,driveModeStateChanged", volumd_event, tx);
    rx
}

// Turn SIGTERM, SIGINT and SIGHUP into a `Terminate` event, so that the reading
// state is saved when Titos gets stopped (`mise run titos:deploy`, `kill`).
// Must be called before any other thread is spawned: the signals are blocked in
// this thread and the ones it spawns, and waited for by a dedicated thread.
// (`std::process::Command` resets the signal mask of the children.)
pub fn termination_events() -> Receiver<DeviceEvent> {
    use nix::sys::signal::{SigSet, Signal};
    let (tx, rx) = mpsc::channel();
    let mut set = SigSet::empty();
    set.add(Signal::SIGTERM);
    set.add(Signal::SIGINT);
    set.add(Signal::SIGHUP);
    if let Err(e) = set.thread_block() {
        eprintln!("Can't block the termination signals: {:#}.", e);
        return rx;
    }
    thread::spawn(move || {
        while let Ok(signal) = set.wait() {
            println!("Received {}.", signal);
            if tx.send(DeviceEvent::Terminate).is_err() {
                break;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerometer_mapping() {
        assert_eq!(accelerometer_rotation(ACCEL_PORTRAIT_UP), Some(0));
        assert_eq!(accelerometer_rotation(ACCEL_LANDSCAPE_RIGHT), Some(1));
        assert_eq!(accelerometer_rotation(ACCEL_PORTRAIT_DOWN), Some(2));
        assert_eq!(accelerometer_rotation(ACCEL_LANDSCAPE_LEFT), Some(3));
        assert_eq!(accelerometer_rotation(42), None);
    }

    #[test]
    fn minute_wakeups() {
        assert_eq!(minute_wakeup(45.2, Some(5)), 46);
        // Too close to the minute: the next one.
        assert_eq!(minute_wakeup(2.0, Some(5)), 62);
        assert_eq!(minute_wakeup(14.0, Some(5)), 74);
        assert_eq!(minute_wakeup(16.0, None), 16);
        // A long grace period.
        assert_eq!(minute_wakeup(30.0, Some(25)), 90);
    }

    #[test]
    fn powerd_mapping() {
        assert!(matches!(powerd_event("goingToScreenSaver"), Some(DeviceEvent::ScreenSaverOn)));
        assert!(matches!(powerd_event("charging"), Some(DeviceEvent::Plug(PowerSource::Wall))));
        assert!(matches!(powerd_event("readyToSuspend"), Some(DeviceEvent::ReadyToSuspend(None))));
        assert!(matches!(powerd_event("readyToSuspend 5"), Some(DeviceEvent::ReadyToSuspend(Some(5)))));
        assert!(matches!(powerd_event("cmConnected"), None));
        assert!(matches!(wifid_event("cmConnected 1"), Some(DeviceEvent::NetUp)));
        assert!(powerd_event("suspending").is_none());
        assert!(matches!(volumd_event("userstoreUnAvailable"), Some(DeviceEvent::UserstoreUnavailable)));
        assert!(matches!(volumd_event("driveModeStateChanged"), Some(DeviceEvent::DriveModeChanged)));
        assert!(volumd_event("userstoreAvailable").is_none());
    }

    #[test]
    fn lipc_int_values() {
        assert_eq!(lipc::parse_int("132\n"), Some(132));
        assert_eq!(lipc::parse_int(" 0 "), Some(0));
        assert_eq!(lipc::parse_int("Error: property not found\n"), None);
    }

    #[test]
    fn bits() {
        let bits = [0b0000_0010u8, 0];
        assert!(test_bit(&bits, 1));
        assert!(!test_bit(&bits, 9));
    }
}
