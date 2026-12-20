//! Wi-Fi for a request that needs the network.
//!
//! On the Kindle, Wi-Fi is turned off behind the apps' back: `scripts/power-watch.sh` turns it
//! off after a few idle minutes and when the Kindle goes to sleep, to save the battery. A
//! request made then (Explain, a translation, a feed, an article) failed at once ("Could not
//! resolve host"). `ensure_online` turns Wi-Fi on again and waits for the connection first,
//! unless Wi-Fi was turned off on purpose (Titos' `wifi` setting).

use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How long a request waits for Wi-Fi to connect again.
pub const WAIT: Duration = Duration::from_secs(20);

/// Connected at this moment: not asked again for a little while (prefetches ask per article).
/// By the wall clock: `Instant` stops while the Kindle is suspended, and a check made right
/// before a sleep still counted as fresh after it, with Wi-Fi off.
static CONNECTED_AT: Mutex<Option<SystemTime>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(5);
/// A wait that timed out: the requests right after it (a prefetch's next articles) don't wait
/// again for this long.
static FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);
const RETRY: Duration = Duration::from_secs(60);

/// wifid is connected to a network.
fn connected() -> bool {
    Command::new("lipc-get-prop").args(["com.lab126.wifid", "cmState"]).output().ok()
        .is_some_and(|out| out.stdout.trim_ascii() == b"CONNECTED")
}

/// Makes sure Wi-Fi is connected, turning it on and waiting up to `max` if it was turned off
/// to save the battery. Returns whether it's connected (the request may still try when not:
/// its own error then says what's wrong). Blocks: call it from the request's thread.
pub fn ensure_online(max: Duration) -> bool {
    if cfg!(feature = "emulator") {
        return true;
    }
    let mut at = CONNECTED_AT.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_some_and(|t| t.elapsed().is_ok_and(|d| d < FRESH)) {
        return true;
    }
    if connected() {
        *at = Some(SystemTime::now());
        return true;
    }
    *at = None;
    // Turned off on purpose (Quick Panel, Settings): left off.
    if crate::widgets::titos_setting(&["connections", "wifi"]).and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    if FAILED_AT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < RETRY) {
        return false;
    }
    // Asleep (power-watch turned Wi-Fi off for the sleep, or powerd isn't active): a download
    // still going (the feeds' articles, started at the wake-up before) doesn't turn it on
    // again, for the whole night.
    if std::path::Path::new("/tmp/power-watch-wifi-slept").exists() ||
       crate::kindle::lipc::powerd_state().is_some_and(|s| s != "active") {
        return false;
    }
    eprintln!("Wi-Fi is off: turning it on for a request.");
    Command::new("lipc-set-prop").args(["com.lab126.cmd", "wirelessEnable", "1"]).status().ok();
    let start = Instant::now();
    while start.elapsed() < max {
        thread::sleep(Duration::from_millis(500));
        if connected() {
            eprintln!("Wi-Fi connected again in {} ms.", start.elapsed().as_millis());
            // A moment for DNS and the routes once wifid says connected.
            thread::sleep(Duration::from_millis(500));
            *at = Some(SystemTime::now());
            return true;
        }
    }
    eprintln!("Wi-Fi didn't connect in {} s.", max.as_secs());
    *FAILED_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    false
}
