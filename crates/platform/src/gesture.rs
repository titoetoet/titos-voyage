use std::fmt;
use std::sync::mpsc::{self, Sender, Receiver, RecvTimeoutError};
use fxhash::FxHashMap;
use std::f64;
use std::time::{Duration, Instant};
use std::thread;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use crate::unit::mm_to_px;
use crate::input::{DeviceEvent, FingerStatus, ButtonCode, ButtonStatus};
use crate::device::CURRENT_DEVICE;
use crate::geom::{Point, Vec2, Dir, DiagDir, Axis, nearest_segment_point, elbow};

pub const TAP_JITTER_MM: f32 = 6.0;
/// How far the bend of a stroke must stray from its chord, as a fraction of the chord
/// (1/`ARROW_BEND`), for an arrow or a corner rather than a swipe.
const ARROW_BEND: f32 = 3.0;
pub const HOLD_JITTER_MM: f32 = 1.5;
pub const HOLD_DELAY_SHORT: Duration = Duration::from_millis(666);
pub const HOLD_DELAY_LONG: Duration = Duration::from_millis(1333);
/// The short hold while a `QuickHolds` lives (the reader: a word is selected by a hold).
pub const HOLD_DELAY_QUICK: Duration = Duration::from_millis(400);

/// A contact landing this close to the edge of the screen and staying there is a thumb
/// resting on the bezel, not a hold: no `HoldFinger*` for it (and no tap when it lifts).
pub const EDGE_REST_MM: f32 = 2.0;

static QUICK_HOLDS: AtomicUsize = AtomicUsize::new(0);

// The screen as the touches see it (turned with it), 0 while not known: `input::device_events`
// says. The emulators don't: no edge there.
static SCREEN_WIDTH: AtomicU32 = AtomicU32::new(0);
static SCREEN_HEIGHT: AtomicU32 = AtomicU32::new(0);

/// The size of the screen in the frame of the touch positions, for `EDGE_REST_MM`.
pub fn set_screen_dims(dims: (u32, u32)) {
    SCREEN_WIDTH.store(dims.0, Ordering::Relaxed);
    SCREEN_HEIGHT.store(dims.1, Ordering::Relaxed);
}

fn at_edge(pt: Point, dims: (u32, u32), margin: f32) -> bool {
    let (w, h) = (dims.0 as i32, dims.1 as i32);
    if w == 0 || h == 0 {
        return false;
    }
    let m = margin as i32;
    pt.x < m || pt.y < m || pt.x >= w - m || pt.y >= h - m
}

/// While one lives, a finger held `HOLD_DELAY_QUICK` is a short hold, not `HOLD_DELAY_SHORT`:
/// the reader keeps one, for a word to be selected at once. The long hold doesn't move.
#[derive(Debug)]
pub struct QuickHolds(());

impl QuickHolds {
    pub fn new() -> QuickHolds {
        QUICK_HOLDS.fetch_add(1, Ordering::Relaxed);
        QuickHolds(())
    }
}

impl Drop for QuickHolds {
    fn drop(&mut self) {
        QUICK_HOLDS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn hold_delay_short() -> Duration {
    if QUICK_HOLDS.load(Ordering::Relaxed) > 0 { HOLD_DELAY_QUICK } else { HOLD_DELAY_SHORT }
}
/// A page-turn (or any) button held this long is a hold (`HoldButtonShort`), not a press:
/// the reader runs the hold's action instead of turning the page when it's let go. Presses
/// are acted on when the button comes up, so a quick press isn't delayed by this.
pub const BUTTON_HOLD_DELAY: Duration = Duration::from_millis(600);

#[derive(Debug, Copy, Clone)]
pub enum GestureEvent {
    Tap(Point),
    MultiTap([Point; 2]),
    Swipe {
        dir: Dir,
        start: Point,
        end: Point,
    },
    SlantedSwipe {
        dir: DiagDir,
        start: Point,
        end: Point,
    },
    MultiSwipe {
        dir: Dir,
        starts: [Point; 2],
        ends: [Point; 2],
    },
    Arrow {
        dir: Dir,
        start: Point,
        end: Point,
    },
    MultiArrow {
        dir: Dir,
        starts: [Point; 2],
        ends: [Point; 2],
    },
    Corner {
        dir: DiagDir,
        start: Point,
        end: Point,
    },
    MultiCorner {
        dir: DiagDir,
        starts: [Point; 2],
        ends: [Point; 2],
    },
    Pinch {
        axis: Axis,
        center: Point,
        factor: f32,
    },
    Spread {
        axis: Axis,
        center: Point,
        factor: f32,
    },
    Rotate {
        center: Point,
        quarter_turns: i8,
        angle: f32,
    },
    Cross(Point),
    Diamond(Point),
    HoldFingerShort(Point, i32),
    HoldFingerLong(Point, i32),
    HoldButtonShort(ButtonCode),
    HoldButtonLong(ButtonCode),
}

impl fmt::Display for GestureEvent {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            GestureEvent::Tap(pt) => write!(f, "Tap {}", pt),
            GestureEvent::MultiTap(pts) => write!(f, "Multitap {} {}", pts[0], pts[1]),
            GestureEvent::Swipe { dir, .. } => write!(f, "Swipe {}", dir),
            GestureEvent::SlantedSwipe { dir, .. } => write!(f, "SlantedSwipe {}", dir),
            GestureEvent::MultiSwipe { dir, .. } => write!(f, "Multiswipe {}", dir),
            GestureEvent::Arrow { dir, .. } => write!(f, "Arrow {}", dir),
            GestureEvent::MultiArrow { dir, .. } => write!(f, "Multiarrow {}", dir),
            GestureEvent::Corner { dir, .. } => write!(f, "Corner {}", dir),
            GestureEvent::MultiCorner { dir, .. } => write!(f, "Multicorner {}", dir),
            GestureEvent::Pinch { axis, center, factor, .. } => write!(f, "Pinch {} {} {:.2}", axis, center, factor),
            GestureEvent::Spread { axis, center, factor, .. } => write!(f, "Spread {} {} {:.2}", axis, center, factor),
            GestureEvent::Rotate { center, quarter_turns, .. } => write!(f, "Rotate {} {}", center, *quarter_turns as i32 * 90),
            GestureEvent::Cross(pt) => write!(f, "Cross {}", pt),
            GestureEvent::Diamond(pt) => write!(f, "Diamond {}", pt),
            GestureEvent::HoldFingerShort(pt, id) => write!(f, "Short-held finger {} {}", id, pt),
            GestureEvent::HoldFingerLong(pt, id) => write!(f, "Long-held finger {} {}", id, pt),
            GestureEvent::HoldButtonShort(code) => write!(f, "Short-held button {:?}", code),
            GestureEvent::HoldButtonLong(code) => write!(f, "Long-held button {:?}", code),
        }
    }
}

#[derive(Debug)]
pub struct TouchState {
    time: f64,
    // A hold was sent for it: no stroke when it lifts.
    held: bool,
    // A thumb resting on the edge of the screen (`EDGE_REST_MM`): no hold, no stroke.
    resting: bool,
    positions: Vec<Point>,
}

impl TouchState {
    // Out of the way: the other fingers' strokes don't wait for it to lift.
    fn parked(&self) -> bool {
        self.held || self.resting
    }
}

/// Gestures from the touch screen and buttons. `E` is the caller's event type: it gets every raw
/// `DeviceEvent` and every recognized `GestureEvent` (Titos' `view::Event` implements both `From`).
pub fn gesture_events<E>(rx: Receiver<DeviceEvent>) -> Receiver<E>
where E: From<DeviceEvent> + From<GestureEvent> + Send + 'static {
    let (ty, ry) = mpsc::channel();
    thread::spawn(move || parse_gesture_events(&rx, &ty));
    ry
}

/// As `gesture_events`, straight into `ty` (an app's hub): no thread in between to pass
/// every event on.
pub fn gesture_events_into<E>(rx: Receiver<DeviceEvent>, ty: Sender<E>)
where E: From<DeviceEvent> + From<GestureEvent> + Send + 'static {
    thread::spawn(move || parse_gesture_events(&rx, &ty));
}

// Fingers and time. S is the short hold delay (666 ms, 400 in the reader), L the long one
// (1333 ms), both counted from the contact's landing; "still" is within `HOLD_JITTER_MM` of
// where it landed. Strokes of lifted fingers wait in `segments` and are read together (one:
// tap, swipe…; two: MultiTap, Pinch, Rotate…; more: nothing) when every contact left on the
// screen is parked, that is held or resting. With no contact parked, that's when the screen
// is empty.
//
// A contact away from the edge, still at S:
//   nothing else on the screen but edge rests, no stroke waiting
//                      → HoldFingerShort; it is held: no stroke when it lifts. Still at L,
//                        same conditions → HoldFingerLong.
//   anything else (another finger down, held or not, or a stroke waiting for this one)
//                      → nothing, at S or later, however long it stays: its stroke is read
//                        with the others' when it lifts. The pivot of a rotation and two
//                        fingers tapping are this, whichever of S and L their lifts cross;
//                        so is a second finger put down beside one that holds or drags a
//                        selection (no hold for it, a tap when it lifts).
// A contact within `EDGE_REST_MM` of the edge, still (a thumb on the bezel; a quick tap
// there is a tap like any other):
//   at S, every other contact parked, no stroke waiting
//                      → it rests: no hold, no stroke when it lifts.
//   at S otherwise     → looked at again at L (it may be a finger of a two-finger gesture).
//   at L               → it rests; the strokes that waited for it are read if all that's
//                        left is parked.
// Beside a held or resting contact, the other fingers' strokes are read when those fingers
// are up: a tap beside a resting thumb is a tap at once, not when the thumb lifts. What is
// as before: a contact away from the edge that another finger joined before S never parks,
// and strokes wait for its lift.
//
// A hold that may come: checked when its time comes, against what happened since.
#[derive(Debug, Clone, Copy)]
enum Pending {
    // A finger down at `position` (at `time`): short hold first, then long. For a contact
    // on the edge that wasn't left alone at the short one, the long one makes it rest.
    Finger { id: i32, time: f64, position: Point, long: bool },
    Button { code: ButtonCode, time: f64, long: bool },
}

/// Recognizes the gestures in `rx`, on this thread: holds are timers of the loop (it waits
/// for the next event or the next hold, whichever comes first), not a thread per touch.
pub fn parse_gesture_events<E>(rx: &Receiver<DeviceEvent>, ty: &Sender<E>)
where E: From<DeviceEvent> + From<GestureEvent> + Send + 'static {
    let mut contacts: FxHashMap<i32, TouchState> = FxHashMap::default();
    let mut buttons: FxHashMap<ButtonCode, f64> = FxHashMap::default();
    let mut segments: Vec<Vec<Point>> = Vec::new();
    let mut pending: Vec<(Instant, Pending)> = Vec::new();
    // Palms (`DeviceEvent::FingerCancelled`): their coming `Up` ends no gesture.
    let mut cancelled: Vec<i32> = Vec::new();
    let tap_jitter = mm_to_px(TAP_JITTER_MM, CURRENT_DEVICE.dpi);
    let hold_jitter = mm_to_px(HOLD_JITTER_MM, CURRENT_DEVICE.dpi);
    let edge_rest = mm_to_px(EDGE_REST_MM, CURRENT_DEVICE.dpi);

    loop {
        let evt = match pending.iter().map(|(at, _)| *at).min() {
            None => match rx.recv() {
                Ok(evt) => evt,
                Err(_) => break,
            },
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(evt) => evt,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    let due: Vec<Pending> = pending.iter().filter(|(at, _)| *at <= now).map(|(_, p)| *p).collect();
                    pending.retain(|(at, _)| *at > now);
                    for p in due {
                        match p {
                            Pending::Finger { id, time, position, long } => {
                                // See the table above `Pending`.
                                // Nothing beside it but thumbs resting on the edge.
                                let alone = contacts.iter().all(|(i, c)| *i == id || c.resting);
                                let others_parked = contacts.iter().all(|(i, c)| *i == id || c.parked());
                                let Some(ts) = contacts.get_mut(&id) else { continue };
                                let tp = &ts.positions;
                                let still = (ts.time - time).abs() < f64::EPSILON
                                            && (tp[tp.len()-1] - position).length() < hold_jitter
                                            && (tp[tp.len()/2] - position).length() < hold_jitter;
                                if !still || ts.resting {
                                    continue;
                                }
                                if ts.held {
                                    if long && alone && segments.is_empty() {
                                        ty.send(E::from(GestureEvent::HoldFingerLong(position, id))).ok();
                                    }
                                    continue;
                                }
                                let dims = (SCREEN_WIDTH.load(Ordering::Relaxed), SCREEN_HEIGHT.load(Ordering::Relaxed));
                                if at_edge(position, dims, edge_rest) {
                                    if long || (others_parked && segments.is_empty()) {
                                        ts.resting = true;
                                        if !segments.is_empty() && contacts.values().all(|c| c.parked()) {
                                            flush_segments(&mut segments, tap_jitter, ty);
                                        }
                                    } else {
                                        pending.push((now + HOLD_DELAY_LONG.saturating_sub(hold_delay_short()),
                                                      Pending::Finger { id, time, position, long: true }));
                                    }
                                    continue;
                                }
                                if !long && alone && segments.is_empty() {
                                    ts.held = true;
                                    ty.send(E::from(GestureEvent::HoldFingerShort(position, id))).ok();
                                    pending.push((now + HOLD_DELAY_LONG.saturating_sub(hold_delay_short()),
                                                  Pending::Finger { id, time, position, long: true }));
                                }
                            },
                            Pending::Button { code, time, long } => {
                                if buttons.get(&code).is_some_and(|t| (t - time).abs() < f64::EPSILON) {
                                    if long {
                                        ty.send(E::from(GestureEvent::HoldButtonLong(code))).ok();
                                    } else {
                                        ty.send(E::from(GestureEvent::HoldButtonShort(code))).ok();
                                        pending.push((now + (HOLD_DELAY_LONG - BUTTON_HOLD_DELAY),
                                                      Pending::Button { code, time, long: true }));
                                    }
                                }
                            },
                        }
                    }
                    continue;
                },
            },
        };
        if let DeviceEvent::FingerCancelled { id } = evt {
            contacts.remove(&id);
            pending.retain(|(_, p)| !matches!(p, Pending::Finger { id: i, .. } if *i == id));
            cancelled.push(id);
            continue;
        }
        ty.send(E::from(evt)).ok();
        match evt {
            DeviceEvent::Finger { status: FingerStatus::Down, position, id, time } => {
                contacts.insert(id, TouchState { time, held: false, resting: false, positions: vec![position] });
                pending.push((Instant::now() + hold_delay_short(), Pending::Finger { id, time, position, long: false }));
            },
            DeviceEvent::Finger { status: FingerStatus::Motion, position, id, .. } => {
                if let Some(ref mut ts) = contacts.get_mut(&id) {
                    ts.positions.push(position);
                }
            },
            DeviceEvent::Finger { status: FingerStatus::Up, position, id, .. } => {
                // Its holds won't come: no wake-up for them.
                pending.retain(|(_, p)| !matches!(p, Pending::Finger { id: i, .. } if *i == id));
                let ct = &mut contacts;
                let sg = &mut segments;
                if let Some(i) = cancelled.iter().position(|&c| c == id) {
                    cancelled.swap_remove(i);
                } else if let Some(mut ts) = ct.remove(&id) {
                    if !ts.parked() {
                        ts.positions.push(position);
                        sg.push(ts.positions);
                    }
                }
                // Parked contacts (a finger that holds, a thumb resting on the edge) don't keep
                // the others' strokes waiting: they're read once every other finger is up.
                if !sg.is_empty() && ct.values().all(|c| c.parked()) {
                    flush_segments(sg, tap_jitter, ty);
                }
            },
            DeviceEvent::Button { status: ButtonStatus::Pressed, code, time } => {
                buttons.insert(code, time);
                // A press while it's already down (a missed release) starts over.
                pending.retain(|(_, p)| !matches!(p, Pending::Button { code: c, .. } if *c == code));
                pending.push((Instant::now() + BUTTON_HOLD_DELAY, Pending::Button { code, time, long: false }));
            },
            DeviceEvent::Button { status: ButtonStatus::Released, code, .. } => {
                buttons.remove(&code);
                pending.retain(|(_, p)| !matches!(p, Pending::Button { code: c, .. } if *c == code));
            },
            _ => (),
        }
    }
}

// What the lifted fingers' strokes (`sg`, emptied) make together: one gesture, a two-finger
// one, or nothing (three and more).
fn flush_segments<E>(sg: &mut Vec<Vec<Point>>, tap_jitter: f32, ty: &Sender<E>)
where E: From<GestureEvent> {
    let len = sg.len();
    if len == 1 {
        ty.send(E::from(interpret_segment(&sg.pop().unwrap(), tap_jitter))).ok();
    } else if len == 2 {
        let ge1 = interpret_segment(&sg.pop().unwrap(), tap_jitter);
        let ge2 = interpret_segment(&sg.pop().unwrap(), tap_jitter);
        match (ge1, ge2) {
            (GestureEvent::Tap(c1), GestureEvent::Tap(c2)) => {
                ty.send(E::from(GestureEvent::MultiTap([c1, c2]))).ok();
            },
            (GestureEvent::Swipe { dir: d1, start: s1, end: e1, .. },
             GestureEvent::Swipe { dir: d2, start: s2, end: e2, .. }) if d1 == d2 => {
                ty.send(E::from(GestureEvent::MultiSwipe {
                    dir: d1,
                    starts: [s1, s2],
                    ends: [e1, e2],
                })).ok();
            },
            (GestureEvent::Swipe { dir: d1, start: s1, end: e1, .. },
             GestureEvent::Swipe { dir: d2, start: s2, end: e2, .. }) if d1 == d2.opposite() => {
                let center = (s1 + s2) / 2;
                let ds = (s2 - s1).length();
                let de = (e2 - e1).length();
                let factor = de / ds;
                if factor < 1.0 {
                    ty.send(E::from(GestureEvent::Pinch {
                        axis: d1.axis(),
                        center,
                        factor,
                    })).ok();
                } else {
                    ty.send(E::from(GestureEvent::Spread {
                        axis: d1.axis(),
                        center,
                        factor,
                    })).ok();
                }
            },
            (GestureEvent::SlantedSwipe { dir: d1, start: s1, end: e1, .. },
             GestureEvent::SlantedSwipe { dir: d2, start: s2, end: e2, .. }) if d1 == d2.opposite() => {
                let center = (s1 + s2) / 2;
                let ds = (s2 - s1).length();
                let de = (e2 - e1).length();
                let factor = de / ds;
                if factor < 1.0 {
                    ty.send(E::from(GestureEvent::Pinch {
                        axis: Axis::Diagonal,
                        center,
                        factor,
                    })).ok();
                } else {
                    ty.send(E::from(GestureEvent::Spread {
                        axis: Axis::Diagonal,
                        center,
                        factor,
                    })).ok();
                }
            },
            (GestureEvent::Arrow { dir: Dir::East, start: s1, end: e1 }, GestureEvent::Arrow { dir: Dir::West, start: s2, end: e2 }) |
            (GestureEvent::Arrow { dir: Dir::West, start: s2, end: e2 }, GestureEvent::Arrow { dir: Dir::East, start: s1, end: e1 }) if s1.x < s2.x => {
                ty.send(E::from(GestureEvent::Cross((s1+e1+s2+e2)/4))).ok();
            },
            (GestureEvent::Arrow { dir: Dir::West, start: s1, end: e1 }, GestureEvent::Arrow { dir: Dir::East, start: s2, end: e2 }) |
            (GestureEvent::Arrow { dir: Dir::East, start: s2, end: e2 }, GestureEvent::Arrow { dir: Dir::West, start: s1, end: e1 }) if s1.x < s2.x => {
                ty.send(E::from(GestureEvent::Diamond((s1+e1+s2+e2)/4))).ok();
            },
            (GestureEvent::Arrow { dir: d1, start: s1, end: e1 }, GestureEvent::Arrow { dir: d2, start: s2, end: e2 }) if d1 == d2 => {
                ty.send(E::from(GestureEvent::MultiArrow {
                    dir: d1,
                    starts: [s1, s2],
                    ends: [e1, e2],
                })).ok();
            },
            (GestureEvent::Corner { dir: d1, start: s1, end: e1 }, GestureEvent::Corner { dir: d2, start: s2, end: e2 }) if d1 == d2 => {
                ty.send(E::from(GestureEvent::MultiCorner {
                    dir: d1,
                    starts: [s1, s2],
                    ends: [e1, e2],
                })).ok();
            },
            (GestureEvent::Tap(c), GestureEvent::Swipe { start: s, end: e, .. }) |
            (GestureEvent::Swipe { start: s, end: e, .. }, GestureEvent::Tap(c)) |
            (GestureEvent::Tap(c), GestureEvent::Arrow { start: s, end: e, .. }) |
            (GestureEvent::Arrow { start: s, end: e, .. }, GestureEvent::Tap(c)) |
            (GestureEvent::Tap(c), GestureEvent::Corner { start: s, end: e, .. }) |
            (GestureEvent::Corner { start: s, end: e, .. }, GestureEvent::Tap(c)) => {
                // Angle are positive in the counter clockwise direction.
                let angle = ((e - c).angle() - (s - c).angle()).to_degrees();
                let quarter_turns = (angle / 90.0).round() as i8;
                ty.send(E::from(GestureEvent::Rotate {
                    angle,
                    quarter_turns,
                    center: c,
                })).ok();
            },
            _ => (),
        }
    } else {
        sg.clear();
    }
}

fn interpret_segment(sp: &[Point], tap_jitter: f32) -> GestureEvent {
    let a = sp[0];
    let b = sp[sp.len()-1];
    let ab = b - a;
    let d = ab.length();
    if d < tap_jitter {
        GestureEvent::Tap(a)
    } else {
        let p = sp[elbow(sp)];
        let (n, p) = {
            let p: Vec2 = p.into();
            let (n, _) = nearest_segment_point(p, a.into(), b.into());
            (n, p)
        };
        let np = p - n;
        let ds = np.length();
        // An arrow (or a corner) bends sharply: a "<" drawn on purpose strays from its chord
        // by about half of it. A swipe made with a thumb curves too, a fifth of its chord or
        // more when long: it must stay a swipe (in the reader, a curved page turn opened the
        // search bar or jumped a chapter).
        if ds > d / ARROW_BEND {
            let g = (np.x as f32 / np.y as f32).abs();
            if g < 0.5 || g > 2.0 {
                GestureEvent::Arrow {
                    dir: np.dir(),
                    start: a,
                    end: b,
                }
            } else {
                GestureEvent::Corner {
                    dir: np.diag_dir(),
                    start: a,
                    end: b,
                }
            }
        } else {
            let g = (ab.x as f32 / ab.y as f32).abs();
            if g < 0.5 || g > 2.0 {
                GestureEvent::Swipe {
                    start: a,
                    end: b,
                    dir: ab.dir(),
                }
            } else {
                GestureEvent::SlantedSwipe {
                    start: a,
                    end: b,
                    dir: ab.diag_dir(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[derive(Debug)]
    enum E { Device, Gesture(GestureEvent) }
    impl From<DeviceEvent> for E { fn from(_: DeviceEvent) -> E { E::Device } }
    impl From<GestureEvent> for E { fn from(g: GestureEvent) -> E { E::Gesture(g) } }

    fn finger(status: FingerStatus, time: f64) -> DeviceEvent {
        DeviceEvent::Finger { id: 0, time, status, position: pt!(400, 600) }
    }

    fn gestures(script: &[(DeviceEvent, u64)]) -> Vec<String> {
        let (tx, rx) = mpsc::channel();
        let (ty, ry) = mpsc::channel::<E>();
        let parser = thread::spawn(move || parse_gesture_events(&rx, &ty));
        for &(evt, wait) in script {
            tx.send(evt).unwrap();
            thread::sleep(Duration::from_millis(wait));
        }
        drop(tx);
        parser.join().unwrap();
        ry.iter().filter_map(|e| match e {
            E::Gesture(g) => Some(format!("{:?}", g).split(['(', ' ']).next().unwrap().to_string()),
            E::Device => None,
        }).collect()
    }

    // Points along a stroke from `a` to `b` whose middle strays `bend` (a fraction of the
    // chord) to its side, as a thumb's arc does.
    fn arc(a: Point, b: Point, bend: f32, n: usize) -> Vec<Point> {
        let (dx, dy) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
        let len = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / len, dx / len);
        (0..=n).map(|i| {
            let t = i as f32 / n as f32;
            let off = 4.0 * t * (1.0 - t) * bend * len;
            pt!((a.x as f32 + dx * t + nx * off).round() as i32, (a.y as f32 + dy * t + ny * off).round() as i32)
        }).collect()
    }

    #[test]
    fn curved_swipes_stay_swipes() {
        let jitter = 50.0;
        // A thumb's arc, a fifth and a quarter of the chord off: still a swipe to the left.
        for bend in [0.2, 0.25] {
            let g = interpret_segment(&arc(pt!(900, 800), pt!(300, 800), bend, 20), jitter);
            assert!(matches!(g, GestureEvent::Swipe { dir: Dir::West, .. }), "{:?} at {}", g, bend);
        }
        // A "<" drawn on purpose stays an arrow.
        let mut v: Vec<Point> = (0..=10).map(|i| pt!(600 - 30 * i, 400 + 30 * i)).collect();
        v.extend((1..=10).map(|i| pt!(300 + 30 * i, 700 + 30 * i)));
        assert!(matches!(interpret_segment(&v, jitter), GestureEvent::Arrow { dir: Dir::West, .. }));
    }

    #[test]
    fn tap_and_holds() {
        assert_eq!(gestures(&[(finger(FingerStatus::Down, 1.0), 50), (finger(FingerStatus::Up, 1.05), 0)]),
                   vec!["Tap"]);
        assert_eq!(gestures(&[(finger(FingerStatus::Down, 2.0), 900), (finger(FingerStatus::Up, 2.9), 0)]),
                   vec!["HoldFingerShort"]);
        assert_eq!(gestures(&[(finger(FingerStatus::Down, 3.0), 1500), (finger(FingerStatus::Up, 4.5), 0)]),
                   vec!["HoldFingerShort", "HoldFingerLong"]);
    }

    fn button(status: ButtonStatus, time: f64) -> DeviceEvent {
        DeviceEvent::Button { time, code: ButtonCode::Forward, status }
    }

    // A quick press is no hold; held past `BUTTON_HOLD_DELAY` it is one (once), and past
    // `HOLD_DELAY_LONG` a long one too.
    #[test]
    fn button_press_durations() {
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 1.0), 150), (button(ButtonStatus::Released, 1.15), 0)]),
                   Vec::<String>::new());
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 1.0), 450), (button(ButtonStatus::Released, 1.45), 400)]),
                   Vec::<String>::new());
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 2.0), 800), (button(ButtonStatus::Released, 2.8), 0)]),
                   vec!["HoldButtonShort"]);
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 3.0), 1500), (button(ButtonStatus::Released, 4.5), 0)]),
                   vec!["HoldButtonShort", "HoldButtonLong"]);
    }

    // Two quick presses in a row, the second one ending after the first one's hold time:
    // neither is a hold (the first one's timer goes with its release).
    #[test]
    fn button_quick_presses_make_no_hold() {
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 1.0), 100),
                              (button(ButtonStatus::Released, 1.1), 100),
                              (button(ButtonStatus::Pressed, 1.2), 400),
                              (button(ButtonStatus::Released, 1.6), 300)]),
                   Vec::<String>::new());
        // Autorepeat while held changes nothing.
        assert_eq!(gestures(&[(button(ButtonStatus::Pressed, 2.0), 300),
                              (button(ButtonStatus::Repeated, 2.3), 400),
                              (button(ButtonStatus::Released, 2.7), 0)]),
                   vec!["HoldButtonShort"]);
    }

    // A contact found to be a palm (`parse_device_events`): its Up is no tap, and the
    // hold it would have become doesn't come.
    #[test]
    fn cancelled_finger_makes_no_gesture() {
        assert_eq!(gestures(&[(finger(FingerStatus::Down, 1.0), 50),
                              (DeviceEvent::FingerCancelled { id: 0 }, 0),
                              (finger(FingerStatus::Up, 1.05), 900)]),
                   Vec::<String>::new());
        // The next touch is a tap again.
        assert_eq!(gestures(&[(finger(FingerStatus::Down, 1.0), 10),
                              (DeviceEvent::FingerCancelled { id: 0 }, 0),
                              (finger(FingerStatus::Up, 1.01), 10),
                              (finger(FingerStatus::Down, 2.0), 50),
                              (finger(FingerStatus::Up, 2.05), 0)]),
                   vec!["Tap"]);
    }
    fn touch(id: i32, status: FingerStatus, x: i32, y: i32) -> DeviceEvent {
        DeviceEvent::Finger { id, time: 10.0 + id as f64, status, position: pt!(x, y) }
    }

    // A stroke of finger `id` from `a` to `b`, `wait` ms between its events.
    fn stroke(id: i32, a: Point, b: Point, wait: u64) -> Vec<(DeviceEvent, u64)> {
        let mut v = vec![(touch(id, FingerStatus::Down, a.x, a.y), wait)];
        for i in 1..=4 {
            v.push((touch(id, FingerStatus::Motion, a.x + (b.x - a.x) * i / 4, a.y + (b.y - a.y) * i / 4), wait));
        }
        v.push((touch(id, FingerStatus::Up, b.x, b.y), wait));
        v
    }

    fn tap(id: i32, x: i32, y: i32) -> Vec<(DeviceEvent, u64)> {
        vec![(touch(id, FingerStatus::Down, x, y), 40), (touch(id, FingerStatus::Up, x, y), 40)]
    }

    // (The points of these tests are away from the edges of the screen, upright or turned,
    // but for the thumbs put on the edge on purpose: the input tests running beside them
    // set its size. And they hold whichever short delay is in force, 666 ms or the reader's
    // 400: `quick_holds_cross_the_same_way` shortens it while it runs.)
    const EDGE: (i32, i32) = (4, 1200);

    fn two_fingers(a: Vec<(DeviceEvent, u64)>, b: Vec<(DeviceEvent, u64)>) -> Vec<(DeviceEvent, u64)> {
        a.into_iter().zip(b).flat_map(|(x, y)| [(x.0, 0), y]).collect()
    }

    // A finger that holds away from the edge (it never lifts in these scripts: whatever
    // comes out didn't wait for it). Each tap beside it is a tap, at once: they used to be
    // queued until it lifted, then one came late, two made a MultiTap, three nothing.
    #[test]
    fn held_contact_does_not_block_taps() {
        let mut script = vec![(touch(0, FingerStatus::Down, 300, 1100), 800)];
        for i in 0..3 {
            script.extend(tap(1, 600 + 50 * i, 700));
        }
        assert_eq!(gestures(&script), vec!["HoldFingerShort", "Tap", "Tap", "Tap"]);

        let mut script = vec![(touch(0, FingerStatus::Down, 300, 1100), 800)];
        script.extend(stroke(1, pt!(900, 700), pt!(300, 700), 20));
        assert_eq!(gestures(&script), vec!["HoldFingerShort", "Swipe"]);
    }

    // The bug this is for: a thumb resting on the edge. No hold for it, taps elsewhere are
    // taps at once (it never lifts here), a hold beside it is a hold, and nothing comes
    // when it lifts.
    #[test]
    fn thumb_on_the_edge_blocks_nothing() {
        set_screen_dims((1264, 1680));
        let mut script = vec![(touch(0, FingerStatus::Down, EDGE.0, EDGE.1), 800)];
        for i in 0..3 {
            script.extend(tap(1, 600 + 50 * i, 700));
        }
        script.extend(stroke(1, pt!(900, 700), pt!(300, 700), 20));
        assert_eq!(gestures(&script), vec!["Tap", "Tap", "Tap", "Swipe"]);

        let script = vec![(touch(0, FingerStatus::Down, EDGE.0, EDGE.1), 800),
                          (touch(1, FingerStatus::Down, 600, 700), 1500),
                          (touch(1, FingerStatus::Up, 600, 700), 20),
                          (touch(0, FingerStatus::Up, EDGE.0, EDGE.1), 20)];
        assert_eq!(gestures(&script), vec!["HoldFingerShort", "HoldFingerLong"]);

        // The tap came right after the thumb, before it could be told from a finger of a
        // two-finger tap: it is read when the thumb has stayed for a long hold, then the
        // next ones at once.
        let mut script = vec![(touch(0, FingerStatus::Down, EDGE.0, EDGE.1), 150)];
        script.extend(tap(1, 600, 700));
        script.push((touch(0, FingerStatus::Motion, EDGE.0 + 1, EDGE.1), 1400));
        script.extend(tap(1, 650, 700));
        assert_eq!(gestures(&script), vec!["Tap", "Tap"]);

        // A quick tap on the edge is still a tap.
        assert_eq!(gestures(&tap(0, EDGE.0, EDGE.1)), vec!["Tap"]);
    }

    // Two-finger gestures whose fingers stay down across the hold delays are what they were:
    // no finger of theirs is taken for a resting one.
    fn deadline_cases() {
        // The pivot of a rotation, down first and lifted last, `sweep` ms between the events
        // of the finger turning around it (5 steps), then `after` ms before the pivot lifts.
        let rotate = |before: u64, sweep: u64, after: u64| {
            let mut v = vec![(touch(1, FingerStatus::Down, 600, 800), before)];
            v.extend(stroke(2, pt!(900, 800), pt!(900, 400), sweep));
            v.push((touch(1, FingerStatus::Motion, 601, 800), after));
            v.push((touch(1, FingerStatus::Up, 600, 800), 20));
            v
        };
        // Pivot up at about 300 ms (before both), 560 (past the reader's 400), 760 (past
        // 666), 1500 (past the long one); a slow sweep still going at each of them; and a
        // pivot kept 1.5 s after a quick sweep.
        for (before, sweep, after) in [(50, 40, 0), (150, 80, 0), (150, 80, 200), (150, 80, 950), (300, 250, 100), (50, 40, 1500)] {
            assert_eq!(gestures(&rotate(before, sweep, after)), vec!["Rotate"], "rotate {} {} {}", before, sweep, after);
        }

        // Two fingers tapping: the first lifts after `first` ms, the second `second` later.
        let two_taps = |first: u64, second: u64| vec![(touch(1, FingerStatus::Down, 400, 700), 0), (touch(2, FingerStatus::Down, 700, 700), first),
                                                      (touch(1, FingerStatus::Up, 400, 700), second), (touch(2, FingerStatus::Up, 700, 700), 20)];
        // Both before the delays; one each side of 400, of 666, of 1333; both after each.
        for (first, second) in [(100, 20), (300, 200), (300, 500), (550, 250), (800, 30), (1000, 500), (1500, 30), (300, 1300)] {
            assert_eq!(gestures(&two_taps(first, second)), vec!["MultiTap"], "two taps {} {}", first, second);
        }

        // Slow pinch and swipe: longer than a hold, and than a long one.
        let slow_pinch = two_fingers(stroke(1, pt!(300, 800), pt!(550, 800), 150), stroke(2, pt!(900, 800), pt!(650, 800), 150));
        assert_eq!(gestures(&slow_pinch), vec!["Pinch"]);
        let slow_swipe = two_fingers(stroke(1, pt!(900, 600), pt!(300, 600), 280), stroke(2, pt!(900, 900), pt!(300, 900), 280));
        assert_eq!(gestures(&slow_swipe), vec!["MultiSwipe"]);
    }

    #[test]
    fn two_finger_gestures_cross_the_hold_delays() {
        deadline_cases();
    }

    // The same with the reader's short delay (400 ms).
    #[test]
    fn quick_holds_cross_the_same_way() {
        let _quick = QuickHolds::new();
        deadline_cases();
    }

    // A finger away from the edge that another one joined before its hold never parks: a
    // tap beside it waits for it, as it always did (it may be half of a two-finger tap),
    // however long it stays.
    #[test]
    fn contact_joined_before_its_hold_is_waited_for() {
        let mut script = vec![(touch(0, FingerStatus::Down, 300, 1100), 200)];
        script.extend(tap(1, 600, 700));
        script.push((touch(0, FingerStatus::Motion, 301, 1100), 1500));
        assert_eq!(gestures(&script), Vec::<String>::new());
        script.push((touch(0, FingerStatus::Up, 300, 1100), 20));
        assert_eq!(gestures(&script), vec!["MultiTap"]);
    }

    // A finger holds (and drags: a selection in the reader), a second one comes to rest
    // beside it: no hold for the second, which would start the selection again; a tap when
    // it lifts, at once. No long hold for the first while the second is down.
    #[test]
    fn no_hold_beside_a_held_contact() {
        for drag in [false, true] {
            let mut script = vec![(touch(0, FingerStatus::Down, 300, 1100), 800)];
            if drag {
                script.push((touch(0, FingerStatus::Motion, 400, 1100), 40));
                script.push((touch(0, FingerStatus::Motion, 500, 1100), 40));
            }
            script.push((touch(1, FingerStatus::Down, 700, 600), 1500));
            assert_eq!(gestures(&script), vec!["HoldFingerShort"], "drag: {}", drag);
            script.push((touch(1, FingerStatus::Up, 700, 600), 20));
            assert_eq!(gestures(&script), vec!["HoldFingerShort", "Tap"], "drag: {}", drag);
            script.push((touch(0, FingerStatus::Up, 500, 1100), 20));
            assert_eq!(gestures(&script), vec!["HoldFingerShort", "Tap"], "drag: {}", drag);
        }
    }

    // Real two-finger gestures stay what they were, alone, beside a finger that holds and
    // beside a thumb on the edge.
    #[test]
    fn two_finger_gestures_survive() {
        set_screen_dims((1264, 1680));
        let pinch = || two_fingers(stroke(1, pt!(300, 800), pt!(550, 800), 20), stroke(2, pt!(900, 800), pt!(650, 800), 20));
        let spread = || two_fingers(stroke(1, pt!(550, 800), pt!(300, 800), 20), stroke(2, pt!(650, 800), pt!(900, 800), 20));
        let swipe = || two_fingers(stroke(1, pt!(900, 600), pt!(300, 600), 20), stroke(2, pt!(900, 900), pt!(300, 900), 20));
        // Two fingers tapping, kept down longer than a hold.
        let two_taps = || vec![(touch(1, FingerStatus::Down, 400, 700), 0), (touch(2, FingerStatus::Down, 700, 700), 800),
                               (touch(1, FingerStatus::Up, 400, 700), 0), (touch(2, FingerStatus::Up, 700, 700), 20)];
        // The pivot of a rotation and the finger turning around it, the pivot up after a hold's time.
        let rotate = || {
            let mut v = vec![(touch(1, FingerStatus::Down, 600, 800), 150)];
            v.extend(stroke(2, pt!(900, 800), pt!(900, 400), 80));
            v.push((touch(1, FingerStatus::Motion, 601, 800), 200));
            v.push((touch(1, FingerStatus::Up, 600, 800), 20));
            v
        };
        let cases: [(&str, Box<dyn Fn() -> Vec<(DeviceEvent, u64)>>); 6] = [
            ("Pinch", Box::new(pinch)), ("Spread", Box::new(spread)), ("MultiSwipe", Box::new(swipe)),
            ("MultiTap", Box::new(two_taps)), ("Rotate", Box::new(rotate)), ("Tap", Box::new(|| tap(1, 500, 500))),
        ];
        for (name, script) in &cases {
            assert_eq!(gestures(&script()), vec![name.to_string()], "{} alone", name);
            let mut with_hold = vec![(touch(0, FingerStatus::Down, 300, 1100), 800)];
            with_hold.extend(script());
            assert_eq!(gestures(&with_hold), vec!["HoldFingerShort".to_string(), name.to_string()], "{} beside a held finger", name);
            let mut with_thumb = vec![(touch(0, FingerStatus::Down, EDGE.0, EDGE.1), 800)];
            with_thumb.extend(script());
            assert_eq!(gestures(&with_thumb), vec![name.to_string()], "{} beside a thumb on the edge", name);
        }
    }

    #[test]
    fn edge_of_the_screen() {
        let dims = (1264, 1680);
        assert!(at_edge(pt!(10, 800), dims, 24.0));
        assert!(at_edge(pt!(1250, 800), dims, 24.0));
        assert!(at_edge(pt!(600, 5), dims, 24.0));
        assert!(at_edge(pt!(600, 1670), dims, 24.0));
        assert!(!at_edge(pt!(30, 800), dims, 24.0));
        assert!(!at_edge(pt!(600, 1264), dims, 24.0));
        // Not known (the emulators): no edge.
        assert!(!at_edge(pt!(0, 0), (0, 0), 24.0));
    }
}
