use std::mem::{self, MaybeUninit};
use std::ptr;
use std::slice;
use std::thread;
use std::io::{self, Read};
use std::time::Duration;
use std::fs::File;
use std::sync::mpsc::{self, Sender, Receiver};
use std::sync::atomic::{AtomicBool, Ordering};
use std::os::unix::io::AsRawFd;
use std::fmt;
use fxhash::FxHashMap;
use serde::{Serialize, Deserialize};
use crate::framebuffer::Display;
use crate::device::CURRENT_DEVICE;
use crate::geom::{Point, LinearDir};
use anyhow::{Error, Context};

#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ButtonScheme {
    Natural,
    Inverted,
}

impl fmt::Display for ButtonScheme {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

// Event types
pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const EV_MSC: u16 = 0x04;

// Event codes
pub const ABS_MT_SLOT: u16 = 0x2f;
pub const ABS_MT_TRACKING_ID: u16 = 0x39;
pub const ABS_MT_POSITION_X: u16 = 0x35;
pub const ABS_MT_POSITION_Y: u16 = 0x36;
pub const ABS_MT_PRESSURE: u16 = 0x3a;
pub const ABS_MT_TOUCH_MAJOR: u16 = 0x30;
pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_PRESSURE: u16 = 0x18;
pub const MSC_RAW: u16 = 0x03;
pub const SYN_REPORT: u16 = 0x00;

// Event values
pub const MSC_RAW_GSENSOR_PORTRAIT_DOWN: i32 = 0x17;
pub const MSC_RAW_GSENSOR_PORTRAIT_UP: i32 = 0x18;
pub const MSC_RAW_GSENSOR_LANDSCAPE_RIGHT: i32 = 0x19;
pub const MSC_RAW_GSENSOR_LANDSCAPE_LEFT: i32 = 0x1a;
// pub const MSC_RAW_GSENSOR_BACK: i32 = 0x1b;
// pub const MSC_RAW_GSENSOR_FRONT: i32 = 0x1c;

// The indices of this clockwise ordering of the sensor values match the Forma's rotation values.
pub const GYROSCOPE_ROTATIONS: [i32; 4] = [MSC_RAW_GSENSOR_LANDSCAPE_LEFT, MSC_RAW_GSENSOR_PORTRAIT_UP,
                                           MSC_RAW_GSENSOR_LANDSCAPE_RIGHT, MSC_RAW_GSENSOR_PORTRAIT_DOWN];

pub const VAL_RELEASE: i32 = 0;
pub const VAL_PRESS: i32 = 1;
pub const VAL_REPEAT: i32 = 2;

// Key codes
pub const KEY_POWER: u16 = 116;
pub const KEY_HOME: u16 = 102;
pub const KEY_LIGHT: u16 = 90;
pub const KEY_BACKWARD: u16 = 193;
pub const KEY_FORWARD: u16 = 194;
pub const PEN_ERASE: u16 = 331;
pub const PEN_HIGHLIGHT: u16 = 332;
// Synthetic touch button
pub const BTN_TOUCH: u16 = 330;
pub const BTN_TOOL_FINGER: u16 = 325;
// The following key codes are fake, and are used to support
// software toggles within this design
pub const KEY_ROTATE_DISPLAY: u16 = 0xffff;
pub const KEY_BUTTON_SCHEME: u16 = 0xfffe;

pub const SINGLE_TOUCH_CODES: TouchCodes = TouchCodes {
    pressure: ABS_PRESSURE,
    x: ABS_X,
    y: ABS_Y,
};

pub const MULTI_TOUCH_CODES_A: TouchCodes = TouchCodes {
    pressure: ABS_MT_TOUCH_MAJOR,
    x: ABS_MT_POSITION_X,
    y: ABS_MT_POSITION_Y,
};

pub const MULTI_TOUCH_CODES_B: TouchCodes = TouchCodes {
    pressure: ABS_MT_PRESSURE,
    .. MULTI_TOUCH_CODES_A
};

#[repr(C)]
pub struct InputEvent {
    pub time: libc::timeval,
    pub kind: u16, // type
    pub code: u16,
    pub value: i32,
}

// Handle different touch protocols
#[derive(Debug)]
pub struct TouchCodes {
    pressure: u16,
    x: u16,
    y: u16,
}

// Part of the device's description, in the graphics crate.
pub use graphics::device::TouchProto;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum FingerStatus {
    Down,
    Motion,
    Up,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum ButtonStatus {
    Pressed,
    Released,
    Repeated,
}

impl ButtonStatus {
    pub fn try_from_raw(value: i32) -> Option<ButtonStatus> {
        match value {
            VAL_RELEASE => Some(ButtonStatus::Released),
            VAL_PRESS => Some(ButtonStatus::Pressed),
            VAL_REPEAT => Some(ButtonStatus::Repeated),
            _ => None,
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub enum ButtonCode {
    Power,
    Home,
    Light,
    Backward,
    Forward,
    Erase,
    Highlight,
    Raw(u16),
}

impl ButtonCode {
    fn from_raw(code: u16, rotation: i8, button_scheme: ButtonScheme) -> ButtonCode {
        match code {
            KEY_POWER => ButtonCode::Power,
            KEY_HOME => ButtonCode::Home,
            KEY_LIGHT => ButtonCode::Light,
            KEY_BACKWARD => resolve_button_direction(LinearDir::Backward, rotation, button_scheme),
            KEY_FORWARD => resolve_button_direction(LinearDir::Forward, rotation, button_scheme),
            // 104 and 109: forward and back on the Oasis, the other way round on the Voyage.
            crate::kindle::KEY_PAGE_FORWARD | crate::kindle::KEY_PAGE_BACKWARD => {
                let dir = if code == CURRENT_DEVICE.page_forward_key() { LinearDir::Forward } else { LinearDir::Backward };
                resolve_button_direction(dir, rotation, button_scheme)
            },
            PEN_ERASE => ButtonCode::Erase,
            PEN_HIGHLIGHT => ButtonCode::Highlight,
            _ => ButtonCode::Raw(code)
        }
    }
}

fn resolve_button_direction(mut direction: LinearDir, rotation: i8, button_scheme: ButtonScheme) -> ButtonCode {
    if (CURRENT_DEVICE.should_invert_buttons(rotation)) ^ (button_scheme == ButtonScheme::Inverted) {
        direction = direction.opposite();
    }

    if direction == LinearDir::Forward {
        return ButtonCode::Forward;
    }

    ButtonCode::Backward
}

pub fn display_rotate_event(n: i8) -> InputEvent {
    let mut tp = libc::timeval { tv_sec: 0, tv_usec: 0 };
    unsafe { libc::gettimeofday(&mut tp, ptr::null_mut()); }
    InputEvent {
        time: tp,
        kind: EV_KEY,
        code: KEY_ROTATE_DISPLAY,
        value: n as i32,
    }
}

pub fn button_scheme_event(v: i32) -> InputEvent {
    let mut tp = libc::timeval { tv_sec: 0, tv_usec: 0 };
    unsafe { libc::gettimeofday(&mut tp, ptr::null_mut()); }
    InputEvent {
        time: tp,
        kind: EV_KEY,
        code: KEY_BUTTON_SCHEME,
        value: v,
    }
}

#[derive(Debug, Copy, Clone)]
pub enum DeviceEvent {
    Finger {
        id: i32,
        time: f64,
        status: FingerStatus,
        position: Point,
    },
    Button {
        time: f64,
        code: ButtonCode,
        status: ButtonStatus,
    },
    Plug(PowerSource),
    Unplug(PowerSource),
    RotateScreen(i8),
    // Titos: the contact `id` turned out to be a palm (see `is_palm`): its `Up` follows at
    // once, so that nothing stays pressed, but it isn't a tap or a swipe. The gesture
    // recognizer takes it (it never reaches the views).
    FingerCancelled { id: i32 },
    NetUp,
    NetDown,
    UserActivity,
    // Kindle: `powerd` is about to show its screen saver and suspend, or just woke up.
    ScreenSaverOn,
    ScreenSaverOff,
    // Kindle: `powerd` will suspend in a few seconds (`readyToSuspend`): the last moment to
    // ask it for a wakeup (`kindle::set_rtc_wakeup`). And it woke up from suspend without
    // leaving the sleep screen (`wakeupFromSuspend`: that alarm, or the charger).
    // With the seconds left before the suspend, when powerd sends them.
    ReadyToSuspend(Option<u32>),
    WakeupFromSuspend,
    // Kindle: `volumd` is about to export `/mnt/us` to the PC (USB drive mode).
    UserstoreUnavailable,
    // Kindle: `volumd`'s drive mode changed state. `blanket` draws Amazon's "USB Drive Mode"
    // screen over ours when it does, even when the drive mode gets called off (it can be).
    DriveModeChanged,
    // SIGTERM, SIGINT or SIGHUP: save everything and quit.
    Terminate,
    /// A touch lifted that the touch lock ignored (`set_touch_locked`).
    TouchIgnored,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum PowerSource {
    Host,
    Wall,
}

pub fn seconds(time: libc::timeval) -> f64 {
    time.tv_sec as f64 + time.tv_usec as f64 / 1e6
}

/// What an input device handed over in one read: whole reports (evdev makes a report
/// readable at its `SYN_REPORT`), a handful of events for a finger moving. Sent as one
/// message: an event each woke the parser's thread for every coordinate.
pub type RawBatch = Vec<InputEvent>;

/// The sending end of `raw_events`: the input devices' reader, and whoever adds an event of
/// their own (the accelerometer, `display_rotate_event`, `button_scheme_event`).
#[derive(Clone)]
pub struct RawSender(Sender<RawBatch>);

impl RawSender {
    pub fn send(&self, evt: InputEvent) -> Result<(), mpsc::SendError<RawBatch>> {
        self.0.send(vec![evt])
    }

    pub fn send_batch(&self, batch: RawBatch) -> Result<(), mpsc::SendError<RawBatch>> {
        self.0.send(batch)
    }
}

/// The receiving end of `raw_events`, for `device_events`.
pub struct RawReceiver(Receiver<RawBatch>);

pub fn raw_channel() -> (RawSender, RawReceiver) {
    let (tx, rx) = mpsc::channel();
    (RawSender(tx), RawReceiver(rx))
}

pub fn raw_events(paths: Vec<String>) -> (RawSender, RawReceiver) {
    let (tx, rx) = raw_channel();
    let tx2 = tx.clone();
    thread::spawn(move || parse_raw_events(&paths, &tx));
    (tx2, rx)
}

static PAUSED: AtomicBool = AtomicBool::new(false);

/// Drops what the input devices send, from every `raw_events` thread of the process, until
/// called again with `false`: an app playing in the background (Audiobooks) leaves the
/// touches to the app in front, without waking its own gesture and main threads for each.
pub fn pause_input(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
}

static TOUCH_LOCKED: AtomicBool = AtomicBool::new(false);

/// The touch lock (as on the Kindle Oasis and in KOReader): while it's on, the touchscreen
/// is ignored and only the buttons work. `device_events` drops the fingers (`TouchGate`);
/// the app's main loop drops the touch gestures and unlocks (both page buttons held, or
/// after sleeping).
pub fn set_touch_locked(locked: bool) {
    TOUCH_LOCKED.store(locked, Ordering::SeqCst);
}

pub fn touch_locked() -> bool {
    TOUCH_LOCKED.load(Ordering::SeqCst)
}

/// What comes from the touchscreen (the fingers), as opposed to the buttons and the system.
pub fn is_touch(evt: &DeviceEvent) -> bool {
    matches!(evt, DeviceEvent::Finger { .. } | DeviceEvent::FingerCancelled { .. })
}

/// Drops the fingers while the touch lock is on. A contact keeps the state it landed in
/// until it lifts: one that landed while locked stays silent after an unlock (no tap out of
/// half a touch), one that was down before the lock still lifts.
#[derive(Default)]
pub struct TouchGate {
    muted: FxHashMap<i32, ()>,
}

impl TouchGate {
    /// What goes on in place of `evt`, with the lock `locked`: itself, nothing, or
    /// `TouchIgnored` for the lift of a touch the lock ignored.
    pub fn filter(&mut self, evt: DeviceEvent, locked: bool) -> Option<DeviceEvent> {
        if self.pass(&evt, locked) {
            Some(evt)
        } else if locked && matches!(evt, DeviceEvent::Finger { status: FingerStatus::Up, .. }) {
            Some(DeviceEvent::TouchIgnored)
        } else {
            None
        }
    }

    /// Whether `evt` goes on, with the lock `locked`.
    pub fn pass(&mut self, evt: &DeviceEvent, locked: bool) -> bool {
        match *evt {
            DeviceEvent::Finger { id, status, .. } => {
                if status == FingerStatus::Down {
                    if locked {
                        self.muted.insert(id, ());
                    } else {
                        self.muted.remove(&id);
                    }
                }
                let muted = self.muted.contains_key(&id);
                if status == FingerStatus::Up {
                    self.muted.remove(&id);
                }
                !muted
            },
            DeviceEvent::FingerCancelled { id } => !self.muted.contains_key(&id),
            _ => true,
        }
    }
}

/// Set (to anything) to leave the touchscreen to every reader, X included (debugging).
pub const NO_GRAB_ENV: &str = "TITOS_NO_GRAB";

// Only the touchscreen is grabbed: the power button belongs to `powerd`, and the page
// turn buttons may share their device with the accelerometer, read on its own file
// (`kindle::accelerometer_events`), which a grab would starve. Best effort.
fn grab_touchscreen(file: &File, path: &str) {
    if std::env::var_os(NO_GRAB_ENV).is_some() || !crate::kindle::is_touchscreen(file) {
        return;
    }
    match crate::kindle::grab(file) {
        Ok(()) => println!("Touchscreen {} grabbed.", path),
        Err(e) => eprintln!("Can't grab the touchscreen {}: {}.", path, e),
    }
}

// The name the kernel gives the input device at `path` (`/dev/input/eventN`).
fn input_name(path: &str) -> Option<String> {
    let node = path.rsplit('/').next()?;
    std::fs::read_to_string(format!("/sys/class/input/{}/device/name", node)).ok().map(|n| n.trim().to_string())
}

// The input device named `name`: at `path` still, or at another `eventN` (a driver that
// registers its device again after a suspend may get a new number).
fn find_input(path: &str, name: Option<&str>) -> Option<(File, String)> {
    let matches = |p: &str| name.is_none() || input_name(p).as_deref() == name;
    if matches(path) {
        if let Ok(file) = File::open(path) {
            return Some((file, path.to_string()));
        }
    }
    let name = name?;
    let mut paths: Vec<String> = std::fs::read_dir("/dev/input").into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str().filter(|n| n.starts_with("event")).map(|n| format!("/dev/input/{}", n)))
        .collect();
    paths.sort();
    paths.into_iter().filter(|p| input_name(p).as_deref() == Some(name))
         .find_map(|p| File::open(&p).ok().map(|f| (f, p)))
}

/// How often a device that failed is looked for again.
const REOPEN_INTERVAL: i32 = 2000;

pub fn parse_raw_events(paths: &[String], tx: &RawSender) -> Result<(), Error> {
    let mut files = Vec::new();
    let mut pfds = Vec::new();
    let mut paths: Vec<String> = paths.to_vec();
    let names: Vec<Option<String>> = paths.iter().map(|p| input_name(p)).collect();

    for path in paths.iter() {
        let file = File::open(path)
                        .with_context(|| format!("can't open input file {}", path))?;
        grab_touchscreen(&file, path);
        let fd = file.as_raw_fd();
        files.push(file);
        pfds.push(libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
    }

    loop {
        // A device gone (`fd` -1): poll with a timeout, to look for it again.
        let failed = pfds.iter().any(|p| p.fd < 0);
        let timeout = if failed { REOPEN_INTERVAL } else { -1 };
        let ret = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout) };
        // A signal (EINTR) or a transient failure mustn't end this thread: with it gone,
        // the touchscreen and the buttons would stop working until Titos is restarted.
        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                eprintln!("Can't poll the input devices: {}.", err);
                thread::sleep(Duration::from_millis(100));
            }
            continue;
        }
        // The devices that failed, opened again if they're back (the Oasis 2's touchscreen
        // after a long sleep): otherwise the screen would stay dead until Titos restarts.
        if failed {
            for i in 0..pfds.len() {
                if pfds[i].fd >= 0 {
                    continue;
                }
                if let Some((file, path)) = find_input(&paths[i], names[i].as_deref()) {
                    println!("Input device {} is back (at {}).", paths[i], path);
                    grab_touchscreen(&file, &path);
                    pfds[i].fd = file.as_raw_fd();
                    pfds[i].revents = 0;
                    files[i] = file;
                    paths[i] = path;
                }
            }
            if ret == 0 {
                continue;
            }
        }
        for i in 0..pfds.len() {
            let pfd = &mut pfds[i];
            if pfd.fd < 0 {
                continue;
            }
            // The device is gone or broken: stop polling it, or `poll` would return at once
            // forever and spin this thread. It's looked for again every `REOPEN_INTERVAL`.
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 &&
               pfd.revents & libc::POLLIN == 0 {
                eprintln!("Input device {} failed: looking for it again.", paths[i]);
                pfd.fd = -1;
                continue;
            }
            if pfd.revents & libc::POLLIN != 0 {
                let mut file = &files[i];
                // All the events waiting, in one read (evdev hands whole events only): a finger
                // moving sends a handful at each report.
                const BATCH: usize = 64;
                let size = mem::size_of::<InputEvent>();
                let mut events = MaybeUninit::<[InputEvent; BATCH]>::uninit();
                let bytes = unsafe { slice::from_raw_parts_mut(events.as_mut_ptr() as *mut u8, BATCH * size) };
                let n = loop {
                    match file.read(bytes) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        other => break other,
                    }
                };
                let n = match n {
                    Ok(n) => n,
                    // ENODEV: the device went away (its driver unregistered it).
                    Err(e) if e.raw_os_error() == Some(libc::ENODEV) => {
                        eprintln!("Input device {} is gone: looking for it again.", paths[i]);
                        pfd.fd = -1;
                        continue;
                    },
                    Err(e) => {
                        eprintln!("Can't read input device {}: {}.", paths[i], e);
                        continue;
                    },
                };
                // Paused (`pause_input`): read, so that nothing piles up, and dropped.
                if PAUSED.load(Ordering::Relaxed) {
                    continue;
                }
                let ptr = events.as_ptr() as *const InputEvent;
                let batch: RawBatch = (0..n / size).map(|i| unsafe { ptr.add(i).read() }).collect();
                if !batch.is_empty() {
                    tx.send_batch(batch).ok();
                }
            }
        }
    }
}

/// The fingers, buttons and turns in what `rx` (`raw_events`) reads, on one thread: the
/// parser, then the touch lock behind it (its state, the fingers down, stays right).
pub fn device_events(rx: RawReceiver, display: Display, button_scheme: ButtonScheme) -> Receiver<DeviceEvent> {
    let (ty, ry) = mpsc::channel();
    thread::spawn(move || {
        let mut gate = TouchGate::default();
        let mut batch = Vec::new().into_iter();
        // Nobody listens any more: the thread ends.
        let closed = std::cell::Cell::new(false);
        let next = || loop {
            if closed.get() {
                return None;
            }
            match batch.next() {
                Some(evt) => return Some(evt),
                None => batch = rx.0.recv().ok()?.into_iter(),
            }
        };
        let emit = |evt: DeviceEvent| {
            if let Some(evt) = gate.filter(evt, touch_locked()) {
                if ty.send(evt).is_err() {
                    closed.set(true);
                }
            }
        };
        parse_device_events_with(next, emit, display, button_scheme);
    });
    ry
}

#[derive(Default)]
struct TouchState {
    position: Point,
    pressure: i32,
    // ABS_MT_TOUCH_MAJOR, 0 if the device doesn't report it (protocol B).
    touch_major: i32,
    // Taken for a palm (protocol B): ignored until it's lifted.
    palm: bool,
    // The position as the panel reports it (ABS_MT_POSITION_X/Y, whatever the rotation): where
    // it landed is checked against the device's cold spots (`Device::touch_cold_spot`).
    raw: Point,
    // A finger already (its Down sent), or not yet.
    landed: bool,
}

// Palm rejection (protocol B). A finger on the KOA3 presses 105 to 140 (ABS_MT_PRESSURE,
// recorded on the device); a palm or the side of the hand presses much harder, over a
// much larger area. The thresholds are well above a finger, to never lose one: they
// still need calibrating on the device (`TITOS_TRACE`-style logging of the raw values
// with a palm on the screen).
/// A contact pressing at least this hard is a palm.
pub const PALM_PRESSURE: i32 = 240;
/// A contact at least this wide (ABS_MT_TOUCH_MAJOR, in the units of the position axes:
/// about 25 mm on the KOA3's 300 dpi panel) is a palm, if the device reports the width.
pub const PALM_TOUCH_MAJOR: i32 = 300;

fn is_palm(state: &TouchState) -> bool {
    state.pressure >= PALM_PRESSURE || state.touch_major >= PALM_TOUCH_MAJOR
}

pub fn parse_device_events(rx: &Receiver<InputEvent>, ty: &Sender<DeviceEvent>, display: Display, button_scheme: ButtonScheme) {
    parse_device_events_with(|| rx.recv().ok(), |evt| { ty.send(evt).ok(); }, display, button_scheme);
}

// The parser, between two closures: `next` gives the raw events until there are no more,
// `emit` takes what they mean.
fn parse_device_events_with(mut next: impl FnMut() -> Option<InputEvent>, mut emit: impl FnMut(DeviceEvent),
                            display: Display, button_scheme: ButtonScheme) {
    let mut id = 0;
    let mut last_activity = -60;
    let Display { mut dims, mut rotation } = display;
    // For the gestures: a thumb resting on the edge of the screen is no hold.
    crate::gesture::set_screen_dims(dims);
    let mut fingers: FxHashMap<i32, Point> = FxHashMap::default();
    let mut packets: FxHashMap<i32, TouchState> = FxHashMap::default();
    let proto = CURRENT_DEVICE.proto;

    let mut tc = match proto {
        TouchProto::Single => SINGLE_TOUCH_CODES,
        TouchProto::MultiA => MULTI_TOUCH_CODES_A,
        TouchProto::MultiB => MULTI_TOUCH_CODES_B,
        TouchProto::MultiC => MULTI_TOUCH_CODES_B,
    };

    if proto == TouchProto::Single {
        packets.insert(id, TouchState::default());
    }

    let (mut mirror_x, mut mirror_y) = CURRENT_DEVICE.should_mirror_axes(rotation);
    if CURRENT_DEVICE.should_swap_axes(rotation) {
        mem::swap(&mut tc.x, &mut tc.y);
    }

    let mut button_scheme = button_scheme;
    // Titos: protocol B state, by slot: the tracking id (-1 once lifted) and the contact.
    let mut slot = 0;
    let mut slots: FxHashMap<i32, (i32, TouchState)> = FxHashMap::default();
    // The last position of each slot: the kernel doesn't send a coordinate that didn't change,
    // even for a new contact (a second tap on the same column only sends Y).
    let mut slot_positions: FxHashMap<i32, Point> = FxHashMap::default();
    // The same for the panel's own coordinates (`TouchState::raw`).
    let mut slot_raw: FxHashMap<i32, Point> = FxHashMap::default();

    // Something from a finger or a button since the last report. The accelerometer may share
    // its device with the page buttons (KOA3): its reports alone (the device moved, in a bag)
    // aren't the user's activity, and must not push the sleep back.
    let mut frame_input = false;

    while let Some(evt) = next() {
        if evt.kind == EV_KEY && !matches!(evt.code, KEY_ROTATE_DISPLAY | KEY_BUTTON_SCHEME) ||
           evt.kind == EV_ABS && evt.code != ABS_PRESSURE {
            frame_input = true;
        }
        // Titos: real multi-touch protocol B (the KOA3 touchscreen). The kernel only sends
        // what changed: the tracking id comes once when the finger lands and -1 when it
        // lifts, the frames in between only carry the position or the pressure. The old
        // parser (made for Kobo drivers that repeat the id in every frame) read such a
        // frame as the finger lifting, so holds, drags and swipes all became taps.
        if proto == TouchProto::MultiB && evt.kind == EV_ABS {
            match evt.code {
                ABS_MT_SLOT => slot = evt.value,
                ABS_MT_TRACKING_ID => {
                    if evt.value >= 0 {
                        let mut state = TouchState::default();
                        if let Some(&position) = slot_positions.get(&slot) {
                            state.position = position;
                        }
                        if let Some(&raw) = slot_raw.get(&slot) {
                            state.raw = raw;
                        }
                        slots.insert(slot, (evt.value, state));
                    } else if let Some(contact) = slots.get_mut(&slot) {
                        contact.0 = -1;
                    }
                },
                code => if let Some((_, state)) = slots.get_mut(&slot) {
                    if code == ABS_MT_POSITION_X {
                        state.raw.x = evt.value;
                    } else if code == ABS_MT_POSITION_Y {
                        state.raw.y = evt.value;
                    }
                    slot_raw.insert(slot, state.raw);
                    if code == tc.x {
                        state.position.x = if mirror_x { dims.0 as i32 - 1 - evt.value } else { evt.value };
                    } else if code == tc.y {
                        state.position.y = if mirror_y { dims.1 as i32 - 1 - evt.value } else { evt.value };
                    } else if code == tc.pressure {
                        state.pressure = evt.value;
                    } else if code == ABS_MT_TOUCH_MAJOR {
                        state.touch_major = evt.value;
                    }
                    slot_positions.insert(slot, state.position);
                },
            }
            continue;
        }
        if proto == TouchProto::MultiB && evt.kind == EV_SYN && evt.code == SYN_REPORT {
            if frame_input && (evt.time.tv_sec - last_activity).abs() >= 60 {
                last_activity = evt.time.tv_sec;
                emit(DeviceEvent::UserActivity);
            }
            frame_input = false;
            let time = seconds(evt.time);
            for (&slot, (tracking_id, state)) in slots.iter_mut() {
                let position = state.position;
                // A palm: never a finger, or no longer one (cancelled, then lifted).
                // Landing on a cold spot (the Voyage's PagePress sensors, which the touch panel feels
                // too): ignored until it's lifted, as KOReader does, or a squeeze on the frame
                // would turn the page twice (the key and a tap at the screen's edge).
                if *tracking_id >= 0 && !state.landed && !state.palm && CURRENT_DEVICE.touch_cold_spot(state.raw.x, state.raw.y) {
                    state.palm = true;
                }
                if *tracking_id >= 0 && !state.palm {
                    state.landed = true;
                }
                if *tracking_id >= 0 && !state.palm && is_palm(state) {
                    state.palm = true;
                    if let Some(last) = fingers.remove(&slot) {
                        emit(DeviceEvent::FingerCancelled { id: slot });
                        emit(DeviceEvent::Finger { id: slot, time, status: FingerStatus::Up, position: last });
                    }
                }
                if state.palm {
                    continue;
                }
                match fingers.get(&slot).copied() {
                    _ if *tracking_id < 0 => {
                        if let Some(last) = fingers.remove(&slot) {
                            emit(DeviceEvent::Finger { id: slot, time, status: FingerStatus::Up, position: last });
                        }
                    },
                    Some(last) => if last != position {
                        emit(DeviceEvent::Finger { id: slot, time, status: FingerStatus::Motion, position });
                        fingers.insert(slot, position);
                    },
                    None => {
                        emit(DeviceEvent::Finger { id: slot, time, status: FingerStatus::Down, position });
                        fingers.insert(slot, position);
                    },
                }
            }
            slots.retain(|_, (tracking_id, _)| *tracking_id >= 0);
            continue;
        }
        if evt.kind == EV_ABS {
            if evt.code == ABS_MT_TRACKING_ID {
                if evt.value >= 0 {
                    id = evt.value;
                    packets.insert(id, TouchState::default());
                }
            } else if evt.code == tc.x {
                if let Some(state) = packets.get_mut(&id) {
                    state.position.x = if mirror_x {
                        dims.0 as i32 - 1 - evt.value
                    } else {
                        evt.value
                    };
                }
            } else if evt.code == tc.y {
                if let Some(state) = packets.get_mut(&id) {
                    state.position.y = if mirror_y {
                        dims.1 as i32 - 1 - evt.value
                    } else {
                        evt.value
                    };
                }
            } else if evt.code == tc.pressure {
                if let Some(state) = packets.get_mut(&id) {
                    state.pressure = evt.value;
                }
            }
        } else if evt.kind == EV_SYN && evt.code == SYN_REPORT {
            // The absolute value accounts for the wrapping around that might occur,
            // since `tv_sec` can't grow forever.
            if frame_input && (evt.time.tv_sec - last_activity).abs() >= 60 {
                last_activity = evt.time.tv_sec;
                emit(DeviceEvent::UserActivity);
            }
            frame_input = false;

            if proto == TouchProto::MultiB {
                fingers.retain(|other_id, other_position| {
                    packets.contains_key(&other_id) || {
                        emit(DeviceEvent::Finger {
                            id: *other_id,
                            time: seconds(evt.time),
                            status: FingerStatus::Up,
                            position: *other_position,
                        });
                        false
                    }
                });
            }

            for (&id, state) in &packets {
                if let Some(&pos) = fingers.get(&id) {
                    if state.pressure > 0 {
                        if state.position != pos {
                            emit(DeviceEvent::Finger {
                                id,
                                time: seconds(evt.time),
                                status: FingerStatus::Motion,
                                position: state.position,
                            });
                            fingers.insert(id, state.position);
                        }
                    } else {
                        emit(DeviceEvent::Finger {
                            id,
                            time: seconds(evt.time),
                            status: FingerStatus::Up,
                            position: state.position,
                        });
                        fingers.remove(&id);
                    }
                } else if state.pressure > 0 {
                    emit(DeviceEvent::Finger {
                        id,
                        time: seconds(evt.time),
                        status: FingerStatus::Down,
                        position: state.position,
                    });
                    fingers.insert(id, state.position);
                }
            }

            if proto != TouchProto::Single {
                packets.clear();
            }
        } else if evt.kind == EV_KEY {
            if evt.code == KEY_BUTTON_SCHEME {
                if evt.value == VAL_PRESS {
                    button_scheme = ButtonScheme::Inverted;
                } else {
                    button_scheme = ButtonScheme::Natural;
                }
            } else if evt.code == KEY_ROTATE_DISPLAY {
                let next_rotation = evt.value as i8;
                if next_rotation != rotation {
                    // Which axis is X follows the device's table for each rotation, not the
                    // parity of the change (the two disagree on some devices).
                    if CURRENT_DEVICE.should_swap_axes(rotation) != CURRENT_DEVICE.should_swap_axes(next_rotation) {
                        mem::swap(&mut tc.x, &mut tc.y);
                    }
                    if (rotation - next_rotation).abs() % 2 == 1 {
                        mem::swap(&mut dims.0, &mut dims.1);
                    }
                    crate::gesture::set_screen_dims(dims);
                    rotation = next_rotation;
                    let should_mirror = CURRENT_DEVICE.should_mirror_axes(rotation);
                    mirror_x = should_mirror.0;
                    mirror_y = should_mirror.1;
                    // Positions kept from before are in the old frame: a contact landing
                    // after the turn, on an unchanged coordinate (sent only once), would mix
                    // the two. Contacts down across the turn are lifted, cancelled first (as a
                    // palm is): a finger resting while the screen turns taps nothing.
                    slot_positions.clear();
                    for (&id, last) in fingers.iter() {
                        emit(DeviceEvent::FingerCancelled { id });
                        emit(DeviceEvent::Finger { id, time: seconds(evt.time), status: FingerStatus::Up, position: *last });
                    }
                    fingers.clear();
                    slots.clear();
                    packets.clear();
                    if proto == TouchProto::Single {
                        packets.insert(id, TouchState::default());
                    }
                }
            // Titos: the touchscreen's tool keys (BTN_TOOL_FINGER…) say a finger is down,
            // they aren't buttons. Reported as `Raw` buttons, they closed the views
            // that close on a button press, like the Explain popup.
            } else if evt.code != BTN_TOUCH && !matches!(evt.code, BTN_TOOL_FINGER | 0x148 | 0x14d..=0x14f) {
                if let Some(button_status) = ButtonStatus::try_from_raw(evt.value) {
                    emit(DeviceEvent::Button {
                        time: seconds(evt.time),
                        code: ButtonCode::from_raw(evt.code, rotation, button_scheme),
                        status: button_status,
                    });
                }
            }
        } else if evt.kind == EV_MSC && evt.code == MSC_RAW {
            if evt.value >= MSC_RAW_GSENSOR_PORTRAIT_DOWN && evt.value <= MSC_RAW_GSENSOR_LANDSCAPE_LEFT {
                // The index is a canonical rotation (0: upright portrait); the screen turns to
                // the framebuffer's own (`rotate` 3 for upright on the Voyage).
                let next_rotation = GYROSCOPE_ROTATIONS.iter().position(|&v| v == evt.value)
                                                       .map(|i| CURRENT_DEVICE.from_canonical(i as i8));
                if let Some(next_rotation) = next_rotation {
                    emit(DeviceEvent::RotateScreen(next_rotation));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use super::*;

    fn abs(code: u16, value: i32) -> InputEvent {
        InputEvent { time: libc::timeval { tv_sec: 1, tv_usec: 0 }, kind: EV_ABS, code, value }
    }

    fn syn() -> InputEvent {
        InputEvent { time: libc::timeval { tv_sec: 1, tv_usec: 0 }, kind: EV_SYN, code: SYN_REPORT, value: 0 }
    }

    // A finger held on the KOA3, then moved a little and lifted (recorded on the device):
    // the tracking id only comes in the first and the last frames.
    #[test]
    fn protocol_b_hold_and_drag() {
        let (tx, rx) = channel();
        let (ty, ry) = channel();
        for evt in [abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 0), abs(ABS_MT_POSITION_X, 725),
                    abs(ABS_MT_POSITION_Y, 406), abs(ABS_MT_PRESSURE, 105), syn(),
                    abs(ABS_MT_PRESSURE, 111), syn(),
                    abs(ABS_MT_POSITION_Y, 405), abs(ABS_MT_PRESSURE, 118), syn(),
                    abs(ABS_MT_PRESSURE, 140), syn(),
                    abs(ABS_MT_POSITION_X, 900), syn(),
                    abs(ABS_MT_TRACKING_ID, -1), syn(),
                    syn()] {
            tx.send(evt).unwrap();
        }
        drop(tx);
        let display = Display { dims: (1264, 1680), rotation: 0 };
        parse_device_events(&rx, &ty, display, ButtonScheme::Natural);
        drop(ty);
        let fingers: Vec<_> = ry.iter().filter_map(|e| match e {
            DeviceEvent::Finger { status, position, .. } => Some((status, position)),
            _ => None,
        }).collect();
        assert_eq!(fingers, vec![
            (FingerStatus::Down, pt!(725, 406)),
            (FingerStatus::Motion, pt!(725, 405)),
            (FingerStatus::Motion, pt!(900, 405)),
            (FingerStatus::Up, pt!(900, 405)),
        ]);
    }

    // Two taps on the same column: the second contact only sends Y (the kernel keeps X).
    #[test]
    fn protocol_b_same_column() {
        let (tx, rx) = channel();
        let (ty, ry) = channel();
        for evt in [abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 0), abs(ABS_MT_POSITION_X, 300),
                    abs(ABS_MT_POSITION_Y, 400), syn(), abs(ABS_MT_TRACKING_ID, -1), syn(),
                    abs(ABS_MT_TRACKING_ID, 1), abs(ABS_MT_POSITION_Y, 900), syn(),
                    abs(ABS_MT_TRACKING_ID, -1), syn()] {
            tx.send(evt).unwrap();
        }
        drop(tx);
        let display = Display { dims: (1264, 1680), rotation: 0 };
        parse_device_events(&rx, &ty, display, ButtonScheme::Natural);
        drop(ty);
        let downs: Vec<_> = ry.iter().filter_map(|e| match e {
            DeviceEvent::Finger { status: FingerStatus::Down, position, .. } => Some(position),
            _ => None,
        }).collect();
        assert_eq!(downs, vec![pt!(300, 400), pt!(300, 900)]);
    }

    fn finger_events(events: Vec<InputEvent>) -> Vec<String> {
        let (tx, rx) = channel();
        let (ty, ry) = channel();
        for evt in events {
            tx.send(evt).unwrap();
        }
        drop(tx);
        let display = Display { dims: (1264, 1680), rotation: 0 };
        parse_device_events(&rx, &ty, display, ButtonScheme::Natural);
        drop(ty);
        ry.iter().filter_map(|e| match e {
            DeviceEvent::Finger { id, status, position, .. } => Some(format!("{} {:?} {},{}", id, status, position.x, position.y)),
            DeviceEvent::FingerCancelled { id } => Some(format!("{} Cancelled", id)),
            _ => None,
        }).collect()
    }

    fn finger(id: i32, status: FingerStatus) -> DeviceEvent {
        DeviceEvent::Finger { id, time: 0.0, status, position: pt!(10, 10) }
    }

    // Locked: nothing from the fingers, the buttons still. A touch that landed locked stays
    // silent after the unlock; one down before the lock still lifts.
    #[test]
    fn touch_gate() {
        let mut gate = TouchGate::default();
        let button = DeviceEvent::Button { time: 0.0, code: ButtonCode::Forward, status: ButtonStatus::Pressed };
        // Down before the lock.
        assert!(gate.pass(&finger(0, FingerStatus::Down), false));
        assert!(!gate.pass(&finger(1, FingerStatus::Down), true));
        assert!(gate.pass(&button, true));
        assert!(!gate.pass(&finger(1, FingerStatus::Motion), true));
        assert!(!gate.pass(&DeviceEvent::FingerCancelled { id: 1 }, false));
        // Unlocked while finger 1 is down: its end stays silent.
        assert!(!gate.pass(&finger(1, FingerStatus::Up), false));
        assert!(gate.pass(&finger(0, FingerStatus::Up), true));
        // The next touch, unlocked, goes through.
        assert!(gate.pass(&finger(1, FingerStatus::Down), false));
        assert!(gate.pass(&finger(1, FingerStatus::Up), false));
        assert!(is_touch(&finger(0, FingerStatus::Up)) && !is_touch(&button));
    }

    // The lift of a touch the lock ignored is told (`TouchIgnored`), the rest of it isn't.
    #[test]
    fn touch_gate_filter() {
        let mut gate = TouchGate::default();
        assert!(gate.filter(finger(0, FingerStatus::Down), true).is_none());
        assert!(gate.filter(finger(0, FingerStatus::Motion), true).is_none());
        assert!(matches!(gate.filter(finger(0, FingerStatus::Up), true), Some(DeviceEvent::TouchIgnored)));
        assert!(matches!(gate.filter(finger(0, FingerStatus::Down), false),
                         Some(DeviceEvent::Finger { status: FingerStatus::Down, .. })));
        // Unlocked meanwhile: a touch that landed locked ends silently.
        assert!(gate.filter(finger(1, FingerStatus::Down), true).is_none());
        assert!(gate.filter(finger(1, FingerStatus::Up), false).is_none());
    }

    // `device_events`: reports that come several in one read, one in two reads or an event
    // alone (`RawSender::send`) give the same fingers as one event at a time.
    #[test]
    fn batched_reads() {
        let (tx, rx) = raw_channel();
        let events = device_events(rx, Display { dims: (1264, 1680), rotation: 0 }, ButtonScheme::Natural);
        tx.send_batch(vec![abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 0), abs(ABS_MT_POSITION_X, 725),
                           abs(ABS_MT_POSITION_Y, 406), abs(ABS_MT_PRESSURE, 105), syn(),
                           abs(ABS_MT_POSITION_Y, 500), syn(),
                           abs(ABS_MT_POSITION_X, 900)]).unwrap();
        tx.send_batch(vec![syn()]).unwrap();
        tx.send(abs(ABS_MT_TRACKING_ID, -1)).unwrap();
        tx.send(syn()).unwrap();
        drop(tx);
        let fingers: Vec<_> = events.iter().filter_map(|e| match e {
            DeviceEvent::Finger { status, position, .. } => Some((status, position)),
            _ => None,
        }).collect();
        assert_eq!(fingers, vec![
            (FingerStatus::Down, pt!(725, 406)),
            (FingerStatus::Motion, pt!(725, 500)),
            (FingerStatus::Motion, pt!(900, 500)),
            (FingerStatus::Up, pt!(900, 500)),
        ]);
    }

    // A palm from its first frame: nothing at all, and the finger beside it still counts.
    #[test]
    fn palm_never_lands() {
        let events = finger_events(vec![
            abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 5), abs(ABS_MT_POSITION_X, 200),
            abs(ABS_MT_POSITION_Y, 1500), abs(ABS_MT_PRESSURE, 255), syn(),
            abs(ABS_MT_POSITION_X, 220), abs(ABS_MT_PRESSURE, 140), syn(),
            abs(ABS_MT_SLOT, 1), abs(ABS_MT_TRACKING_ID, 6), abs(ABS_MT_POSITION_X, 700),
            abs(ABS_MT_POSITION_Y, 400), abs(ABS_MT_PRESSURE, 120), syn(),
            abs(ABS_MT_TRACKING_ID, -1), syn(),
            abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, -1), syn(),
        ]);
        assert_eq!(events, vec!["1 Down 700,400", "1 Up 700,400"]);
    }

    // A wide contact (ABS_MT_TOUCH_MAJOR), at a normal pressure.
    #[test]
    fn wide_contact_is_a_palm() {
        let events = finger_events(vec![
            abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 1), abs(ABS_MT_POSITION_X, 200),
            abs(ABS_MT_POSITION_Y, 1500), abs(ABS_MT_PRESSURE, 130), abs(ABS_MT_TOUCH_MAJOR, 450), syn(),
            abs(ABS_MT_TRACKING_ID, -1), syn(),
            // A finger: narrow.
            abs(ABS_MT_TRACKING_ID, 2), abs(ABS_MT_TOUCH_MAJOR, 90), syn(),
            abs(ABS_MT_TRACKING_ID, -1), syn(),
        ]);
        assert_eq!(events, vec!["0 Down 200,1500", "0 Up 200,1500"]);
    }

    // A finger that becomes a palm (the hand rolls onto the screen): cancelled and lifted
    // at once, nothing more until it really lifts, then a new touch works.
    // The screen turned under a resting finger: cancelled and lifted where it was (no tap for
    // the gestures, `gesture::tests::cancelled_finger_makes_no_gesture`), its real lift later
    // nothing more.
    #[test]
    fn a_turn_cancels_resting_fingers() {
        let rotate = InputEvent { time: libc::timeval { tv_sec: 1, tv_usec: 0 }, kind: EV_KEY, code: KEY_ROTATE_DISPLAY, value: 1 };
        let events = finger_events(vec![
            abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 3), abs(ABS_MT_POSITION_X, 300),
            abs(ABS_MT_POSITION_Y, 400), abs(ABS_MT_PRESSURE, 110), syn(),
            rotate,
            abs(ABS_MT_TRACKING_ID, -1), syn(),
        ]);
        assert_eq!(events, vec!["0 Down 300,400", "0 Cancelled", "0 Up 300,400"]);
    }

    #[test]
    fn finger_turning_into_a_palm() {
        let events = finger_events(vec![
            abs(ABS_MT_SLOT, 0), abs(ABS_MT_TRACKING_ID, 3), abs(ABS_MT_POSITION_X, 300),
            abs(ABS_MT_POSITION_Y, 1400), abs(ABS_MT_PRESSURE, 110), syn(),
            abs(ABS_MT_POSITION_X, 320), abs(ABS_MT_PRESSURE, 135), syn(),
            abs(ABS_MT_POSITION_X, 340), abs(ABS_MT_PRESSURE, 250), syn(),
            // Lighter again: still the palm.
            abs(ABS_MT_POSITION_X, 360), abs(ABS_MT_PRESSURE, 120), syn(),
            abs(ABS_MT_TRACKING_ID, -1), syn(),
            abs(ABS_MT_TRACKING_ID, 4), abs(ABS_MT_POSITION_X, 600), abs(ABS_MT_PRESSURE, 115), syn(),
            abs(ABS_MT_TRACKING_ID, -1), syn(),
        ]);
        assert_eq!(events, vec!["0 Down 300,1400", "0 Motion 320,1400", "0 Cancelled", "0 Up 320,1400",
                                "0 Down 600,1400", "0 Up 600,1400"]);
    }
}
