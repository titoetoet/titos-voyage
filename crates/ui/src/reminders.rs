//! The calendar's reminders on the screen, in every app and in Titos: at each minute tick the
//! shell asks for the ones due ([`calendar::reminders::Checker`], on the calendar's shared
//! file) and shows each as a notification that stays until tapped.

use std::sync::Mutex;
use calendar::reminders::Checker;

static CHECKER: Mutex<Option<Checker>> = Mutex::new(None);

/// What to show for the reminders due since the last check (by this app or the one before).
pub fn due_messages() -> Vec<String> {
    let now = chrono::Local::now().naive_local();
    let Ok(mut guard) = CHECKER.lock() else { return Vec::new() };
    let checker = guard.get_or_insert_with(Checker::shared);
    checker.check(now).iter().map(|d| d.message(now)).collect()
}
