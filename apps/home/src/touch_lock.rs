//! The touch lock, as on the Kindle Oasis and in KOReader: while it's on, the touchscreen is
//! ignored and only the page buttons work (turning the pages). On from the Quick Panel or the
//! reader's More menu (`Event::SetTouchLock`, `Event::ToggleTouchLock`); off by holding both
//! page buttons for a second (`UNLOCK_HOLD`), or by putting the device to sleep and waking it.
//!
//! The lock itself is `input::set_touch_locked`: `input::device_events` drops the fingers
//! (and says when a touch was ignored, `DeviceEvent::TouchIgnored`); the main loop drops the
//! touch gestures too (`swallows`), for what doesn't come from the touchscreen (the emulator's
//! scripts) and for the gestures already on their way.

use std::time::{Duration, Instant};
use crate::gesture::GestureEvent;
use crate::geom::Rectangle;
use crate::input::{self, ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use crate::view::{View, ViewId};
use crate::view::common::overlapping_rectangle;
use crate::view::menu::Menu;
use crate::view::Event;

/// How long both page buttons are held to unlock.
pub const UNLOCK_HOLD: Duration = Duration::from_secs(1);
/// The reminder that touch is locked, at most this often.
const HINT_INTERVAL: Duration = Duration::from_secs(5);

pub const LOCKED_MSG: &str = "Touch locked. Hold both page buttons to unlock.";
pub const UNLOCKED_MSG: &str = "Touch unlocked.";

pub fn locked() -> bool {
    input::touch_locked()
}

/// Sets the lock. Returns the message to show if it changed.
pub fn set(locked: bool) -> Option<&'static str> {
    if locked == input::touch_locked() {
        return None;
    }
    input::set_touch_locked(locked);
    println!("Touch {}.", if locked { "locked" } else { "unlocked" });
    Some(if locked { LOCKED_MSG } else { UNLOCKED_MSG })
}

/// The lock's own events: what to set it to.
/// Without page buttons (Paperwhite 12) only sleep could unlock it: it's never turned on there.
pub fn requested(evt: &Event) -> Option<bool> {
    let on = match evt {
        Event::ToggleTouchLock => !locked(),
        Event::SetTouchLock(on) => *on,
        Event::Select(crate::view::EntryId::LockTouch) => true,
        _ => return None,
    };
    Some(on && crate::device::CURRENT_DEVICE.has_page_turn_buttons())
}

/// Whether the main loop drops `evt` with the lock `locked`: the fingers and every gesture
/// made with them (the buttons' holds stay). A finger's `Up` still goes through: `TouchGate`
/// lets it pass only for a finger that was down before the lock, whose views wait for it.
pub fn swallows(evt: &Event, locked: bool) -> bool {
    locked && match evt {
        Event::Device(DeviceEvent::Finger { status: FingerStatus::Up, .. }) => false,
        Event::Device(de) => input::is_touch(de),
        Event::Gesture(ge) => !matches!(ge, GestureEvent::HoldButtonShort(..) | GestureEvent::HoldButtonLong(..)),
        _ => false,
    }
}

/// The views a finger dismisses (menus, popups): closed when the lock comes on, since they
/// couldn't be closed any more.
pub fn is_transient(view: &dyn View) -> bool {
    view.is::<Menu>() || matches!(view.view_id(), Some(ViewId::Explain | ViewId::Footnote | ViewId::PictureZoom |
                                                       ViewId::Frontlight | ViewId::AboutDialog))
}

/// Closes the root's transient children (`is_transient`). Returns the area to redraw.
pub fn close_transient(view: &mut dyn View) -> Option<Rectangle> {
    let mut area: Option<Rectangle> = None;
    let mut index = view.children().len();
    while index > 0 {
        index -= 1;
        if is_transient(view.child(index)) {
            let rect = overlapping_rectangle(view.child(index));
            view.children_mut().remove(index);
            match area.as_mut() {
                Some(a) => a.absorb(&rect),
                None => area = Some(rect),
            }
        }
    }
    area
}

/// What the main loop does about a page button.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Hold {
    /// Both are down (and the lock is on): unlock in `UNLOCK_HOLD`, unless `Cancel` comes.
    Start,
    Cancel,
    Nothing,
}

/// A button down for longer than this, with nothing from it since, lost its release: it no
/// longer makes a chord with the other one.
const STALE_PRESS: Duration = Duration::from_secs(10);
/// A chord ends by itself after this long (a release that never came).
const CHORD_TIMEOUT: Duration = Duration::from_secs(10);

/// Follows the page buttons, for the unlock (both held), and the reminders.
///
/// Both page buttons pressed together make a chord: until both are up again, their presses,
/// releases and holds (`GestureEvent::HoldButton…`) are no page turns, chapter jumps or hold
/// actions (`swallows`), so that unlocking leaves the reader where it was. A button whose hold
/// reached the views before the chord began still gets its release through: it ends that hold
/// (the reader's `held_buttons`), without a page turn.
#[derive(Debug, Default)]
pub struct Unlocker {
    // Backward, forward: down since (or last repeated at).
    down: [Option<Instant>; 2],
    // The views got this button's hold.
    held: [bool; 2],
    // Since when both are down together.
    chord: Option<Instant>,
    last_hint: Option<Instant>,
}

fn page_button(code: ButtonCode) -> Option<usize> {
    match code {
        ButtonCode::Backward => Some(0),
        ButtonCode::Forward => Some(1),
        _ => None,
    }
}

impl Unlocker {
    fn reset(&mut self) {
        self.down = [None; 2];
        self.held = [false; 2];
        self.chord = None;
    }

    /// A page button pressed or released, at `now` (call it before `swallows`).
    pub fn button(&mut self, code: ButtonCode, status: ButtonStatus, locked: bool, now: Instant) -> Hold {
        let Some(index) = page_button(code) else { return Hold::Nothing };
        if self.chord.is_some_and(|t| now.duration_since(t) >= CHORD_TIMEOUT) {
            self.reset();
        }
        match status {
            ButtonStatus::Pressed => {
                // Pressed again without a release (one was lost): it starts over.
                if self.down[index].is_some() {
                    self.down[index] = Some(now);
                    self.held[index] = false;
                    return Hold::Nothing;
                }
                self.down[index] = Some(now);
                let other = 1 - index;
                if self.down[other].is_some_and(|t| now.duration_since(t) >= STALE_PRESS) {
                    self.down[other] = None;
                    self.held[other] = false;
                }
                if self.down[other].is_none() {
                    return Hold::Nothing;
                }
                self.chord = Some(now);
                if locked { Hold::Start } else { Hold::Nothing }
            },
            ButtonStatus::Released => {
                let was_both = self.down[0].is_some() && self.down[1].is_some();
                self.down[index] = None;
                if was_both { Hold::Cancel } else { Hold::Nothing }
            },
            ButtonStatus::Repeated => {
                if self.down[index].is_some() {
                    self.down[index] = Some(now);
                }
                Hold::Nothing
            },
        }
    }

    /// Whether the views miss `evt`: what the page buttons do as part of a chord. Ends the
    /// chord when its last button is released.
    pub fn swallows(&mut self, evt: &Event) -> bool {
        match evt {
            Event::Device(DeviceEvent::Button { code, status, .. }) => {
                let Some(index) = page_button(*code) else { return false };
                if self.chord.is_none() {
                    if *status == ButtonStatus::Released {
                        self.held[index] = false;
                    }
                    return false;
                }
                if *status != ButtonStatus::Released {
                    return true;
                }
                let deliver = self.held[index];
                self.held[index] = false;
                if self.down[0].is_none() && self.down[1].is_none() {
                    self.chord = None;
                }
                !deliver
            },
            Event::Gesture(GestureEvent::HoldButtonShort(code) | GestureEvent::HoldButtonLong(code)) => {
                let Some(index) = page_button(*code) else { return false };
                if self.chord.is_some() {
                    return true;
                }
                self.held[index] = true;
                false
            },
            _ => false,
        }
    }

    /// A touch was ignored: the reminder to show, if it wasn't shown just now.
    pub fn hint(&mut self, now: Instant) -> Option<&'static str> {
        if self.last_hint.is_some_and(|t| now.duration_since(t) < HINT_INTERVAL) {
            return None;
        }
        self.last_hint = Some(now);
        Some(LOCKED_MSG)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Point;
    use ButtonCode::{Backward, Forward};
    use ButtonStatus::*;

    fn button(code: ButtonCode, status: ButtonStatus) -> Event {
        Event::Device(DeviceEvent::Button { time: 0.0, code, status })
    }

    fn hold(code: ButtonCode) -> Event {
        Event::Gesture(GestureEvent::HoldButtonShort(code))
    }

    /// Drives an `Unlocker` as the main loop does: `button`, then `swallows`.
    struct Rig {
        u: Unlocker,
        t0: Instant,
        locked: bool,
    }

    impl Rig {
        fn new(locked: bool) -> Rig {
            Rig { u: Unlocker::default(), t0: Instant::now(), locked }
        }

        /// The event at `ms` after the start: (what the unlock does, whether the views miss it).
        fn feed(&mut self, ms: u64, evt: Event) -> (Hold, bool) {
            let now = self.t0 + Duration::from_millis(ms);
            let hold = match evt {
                Event::Device(DeviceEvent::Button { code, status, .. }) => self.u.button(code, status, self.locked, now),
                _ => Hold::Nothing,
            };
            (hold, self.u.swallows(&evt))
        }
    }

    #[test]
    fn both_buttons_unlock() {
        let mut r = Rig::new(true);
        // One button: a page, no unlock.
        assert_eq!(r.feed(0, button(Forward, Pressed)), (Hold::Nothing, false));
        assert_eq!(r.feed(100, button(Forward, Released)), (Hold::Nothing, false));
        // Both, in any order: the hold starts; letting one go calls it off.
        assert_eq!(r.feed(200, button(Backward, Pressed)), (Hold::Nothing, false));
        assert_eq!(r.feed(250, button(Forward, Pressed)), (Hold::Start, true));
        assert_eq!(r.feed(300, button(Forward, Repeated)), (Hold::Nothing, true));
        assert_eq!(r.feed(400, button(Backward, Released)), (Hold::Cancel, true));
        assert_eq!(r.feed(500, button(Forward, Released)), (Hold::Nothing, true));
        // Unlocked: nothing to unlock.
        let mut r = Rig::new(false);
        r.feed(0, button(Forward, Pressed));
        assert_eq!(r.feed(50, button(Backward, Pressed)).0, Hold::Nothing);
        // Other buttons don't count.
        assert_eq!(r.feed(60, button(ButtonCode::Light, Pressed)), (Hold::Nothing, false));
    }

    // Both buttons: their holds and releases go nowhere, until both are up; then a press
    // turns a page again.
    #[test]
    fn chord_is_no_page_turn() {
        let mut r = Rig::new(true);
        assert!(!r.feed(0, button(Forward, Pressed)).1);
        assert!(r.feed(50, button(Backward, Pressed)).1);
        assert!(r.feed(600, hold(Forward)).1);
        assert!(r.feed(650, hold(Backward)).1);
        assert!(r.feed(1300, button(Forward, Released)).1);
        assert!(r.feed(1350, button(Backward, Released)).1);
        // Over.
        assert!(!r.feed(2000, button(Forward, Pressed)).1);
        assert!(!r.feed(2600, hold(Forward)).1);
        assert!(!r.feed(2700, button(Forward, Released)).1);
    }

    // The first button held past its hold delay before the second comes: its hold reached
    // the views (they wait for its release, to skip that page turn), so its release still
    // goes through; the second button's doesn't. The next press turns a page as usual.
    #[test]
    fn hold_before_the_chord_gets_its_release() {
        let mut r = Rig::new(true);
        assert!(!r.feed(0, button(Forward, Pressed)).1);
        assert!(!r.feed(600, hold(Forward)).1);
        assert_eq!(r.feed(900, button(Backward, Pressed)), (Hold::Start, true));
        assert!(r.feed(1500, hold(Backward)).1);
        assert!(!r.feed(2000, button(Forward, Released)).1, "the held button's release ends its hold");
        assert!(r.feed(2100, button(Backward, Released)).1);
        assert!(!r.feed(3000, button(Forward, Pressed)).1);
        assert!(!r.feed(3100, button(Forward, Released)).1);
        // A held button's release outside a chord clears it: the next chord swallows it.
        let mut r = Rig::new(false);
        r.feed(0, button(Backward, Pressed));
        r.feed(600, hold(Backward));
        assert!(!r.feed(700, button(Backward, Released)).1);
        r.feed(1000, button(Backward, Pressed));
        assert!(r.feed(1050, button(Forward, Pressed)).1);
        assert!(r.feed(1200, button(Backward, Released)).1);
    }

    // A release that never came: the other button isn't taken in a chord for ever.
    #[test]
    fn lost_release_doesnt_jam() {
        let mut r = Rig::new(true);
        r.feed(0, button(Backward, Pressed));
        // Backward's release is lost. Much later, Forward alone turns pages.
        assert_eq!(r.feed(20_000, button(Forward, Pressed)), (Hold::Nothing, false));
        assert!(!r.feed(20_100, button(Forward, Released)).1);
        // Backward pressed again (the release was lost): it starts over, no chord with itself.
        let mut r = Rig::new(true);
        r.feed(0, button(Backward, Pressed));
        assert_eq!(r.feed(5_000, button(Backward, Pressed)), (Hold::Nothing, false));
        assert!(!r.feed(5_100, button(Backward, Released)).1);
        assert!(!r.feed(5_200, button(Forward, Pressed)).1);
        assert!(!r.feed(5_300, button(Forward, Released)).1);
        // A chord whose releases were lost ends by itself.
        let mut r = Rig::new(true);
        r.feed(0, button(Backward, Pressed));
        assert_eq!(r.feed(50, button(Forward, Pressed)).0, Hold::Start);
        assert_eq!(r.feed(15_000, button(Forward, Pressed)), (Hold::Nothing, false));
        assert!(!r.feed(15_100, button(Forward, Released)).1);
    }

    #[test]
    fn swallows_touches_only() {
        let p = Point::new(10, 10);
        let tap = Event::Gesture(GestureEvent::Tap(p));
        let finger = |status| Event::Device(DeviceEvent::Finger { id: 0, time: 0.0, status, position: p });
        let hold = Event::Gesture(GestureEvent::HoldButtonLong(ButtonCode::Forward));
        assert!(swallows(&tap, true) && swallows(&finger(FingerStatus::Down), true));
        assert!(swallows(&finger(FingerStatus::Motion), true));
        // An Up only comes for a finger down before the lock (`TouchGate`): it ends there.
        assert!(!swallows(&finger(FingerStatus::Up), true));
        assert!(!swallows(&button(Forward, Pressed), true) && !swallows(&hold, true) && !swallows(&Event::Back, true));
        assert!(!swallows(&tap, false) && !swallows(&finger(FingerStatus::Down), false));
    }

    #[test]
    fn hints_now_and_then() {
        let mut u = Unlocker::default();
        let t = Instant::now();
        assert!(u.hint(t).is_some());
        assert!(u.hint(t + Duration::from_secs(1)).is_none());
        assert!(u.hint(t + HINT_INTERVAL + Duration::from_secs(1)).is_some());
    }
}
