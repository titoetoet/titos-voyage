use std::fs;
use std::env;
use std::thread;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use home::anyhow::{Error, Context as ResultExt};
use home::chrono::{Local, Timelike};
use home::framebuffer::{Framebuffer, KindleFramebuffer, UpdateMode};
use home::view::{View, Event, EntryId, EntryKind, ViewId, RenderData, RenderQueue, UpdateData};
use home::view::{handle_event, process_render_queue, wait_for_all, next_event};
use home::view::common::{locate, locate_by_id, transfer_notifications, overlapping_rectangle};
use home::view::common::toggle_input_history_menu;
use home::view::frontlight::FrontlightWindow;
use home::view::menu::{Menu, MenuKind};
use home::document::sys_info_as_html;
use home::input::{DeviceEvent, ButtonCode, ButtonStatus, VAL_RELEASE, VAL_PRESS};
use home::input::{raw_events, device_events, display_rotate_event, button_scheme_event};
use home::gesture::{GestureEvent, gesture_events};

use home::settings::{ButtonScheme, RotationLock, IntermKind, load_settings, save_settings};
use home::frontlight::{Frontlight, KindleFrontlight};
use home::lightsensor::{LightSensor, KindleLightSensor};
use home::battery::{Battery, KindleBattery};
use home::kindle;
use home::touch_lock::{self, Hold, Unlocker};
use home::geom::{Rectangle, DiagDir, Region};
use home::view::home::{Home, Action as HomeAction};
use home::view::home::feeds::FeedsAction;
use home::view::reader::{self, Reader};
use home::view::search::SearchView;
use home::view::dialog::Dialog;
use home::view::intermission::Intermission;
use home::view::notification::Notification;
use home::device::{CURRENT_DEVICE, Orientation};
use home::library::Library;
use home::font::Fonts;
use home::context::Context;

pub const APP_NAME: &str = "Titos";
const FB_DEVICE: &str = "/dev/fb0";
// `kindle::cached_inputs`: the input devices found at the previous start.
const INPUTS_CACHE: &str = "inputs.cache";
const BATTERY_REFRESH_INTERVAL: Duration = Duration::from_secs(299);

struct Task {
    id: TaskId,
    _chan: Receiver<()>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum TaskId {
    CheckBattery,
    Repaint,
    /// Both page buttons held: the touch lock goes off.
    TouchUnlock,
}

/// How long after `volumd`'s last drive mode change Titos paints the whole screen again:
/// `blanket` draws Amazon's "USB Drive Mode" screen about a second after it.
const DRIVE_MODE_REPAINT_DELAY: Duration = Duration::from_secs(2);

struct HistoryItem {
    view: Box<dyn View>,
    rotation: i8,
    monochrome: bool,
    dithered: bool,
}

fn build_context(fb: Box<dyn Framebuffer>) -> Result<Context, Error> {
    let mut settings = load_settings()?;

    // An empty list (a file edited by hand) mustn't keep Titos from starting: the Kindle's
    // documents, as without a file.
    if settings.libraries.is_empty() {
        eprintln!("No libraries in the settings: the default one.");
        settings.libraries = home::settings::Settings::default().libraries;
    }

    if settings.selected_library >= settings.libraries.len() {
        settings.selected_library = 0;
    }

    let library_settings = &settings.libraries[settings.selected_library];
    let library = Library::new(&library_settings.path, library_settings.mode)?;

    let fonts = Fonts::load_with(graphics::font::UiFont::from_key(&settings.ui_font)).context("can't load fonts")?;

    let battery = Box::new(KindleBattery::new().context("can't create battery")?) as Box<dyn Battery>;
    let lightsensor = Box::new(KindleLightSensor::new()) as Box<dyn LightSensor>;

    let levels = settings.frontlight_levels;
    let frontlight = Box::new(KindleFrontlight::new(levels.intensity, levels.warmth)
                                .context("can't create frontlight")?) as Box<dyn Frontlight>;

    Ok(Context::new(fb, library, settings,
                    fonts, battery, frontlight, lightsensor))
}

fn schedule_task(id: TaskId, event: Event, delay: Duration, hub: &Sender<Event>, tasks: &mut Vec<Task>) {
    let (ty, ry) = mpsc::channel();
    let hub2 = hub.clone();
    tasks.retain(|task| task.id != id);
    tasks.push(Task { id, _chan: ry });
    thread::spawn(move || {
        thread::sleep(delay);
        if ty.send(()).is_ok() {
            hub2.send(event).ok();
        }
    });
}

/// Titos quits for an app and starts again once the app quits: Home, shown or under a book,
/// writes down where it is for that start (`Home::save_resume_state`).
fn remember_home(view: &dyn View, history: &[HistoryItem]) {
    let home = view.downcast_ref::<Home>()
                   .or_else(|| history.first().and_then(|item| item.view.downcast_ref::<Home>()));
    if let Some(home) = home {
        home.save_resume_state();
    }
}

// Send `Back` to every open view: the reader saves its state when it gets it.
fn close_views(view: &mut dyn View, history: &mut Vec<HistoryItem>, context: &mut Context) {
    let (tx, _rx) = mpsc::channel();
    view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), context);
    while let Some(mut item) = history.pop() {
        item.view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), context);
    }
}

fn power_off(view: &mut dyn View, history: &mut Vec<HistoryItem>, updating: &mut Vec<UpdateData>, context: &mut Context) {
    close_views(view, history, context);
    let interm = Intermission::new(context.fb.rect(), IntermKind::PowerOff, context);
    wait_for_all(updating, context);
    interm.render(context.fb.as_mut(), *interm.rect(), &mut context.fonts);
    context.fb.update(interm.rect(), UpdateMode::Full).ok();
}

// Set when Wi-Fi is turned on from Titos: the next connection is announced. Reconnections
// on their own (after sleep…) aren't.
static ANNOUNCE_NET_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_wifi(enable: bool, context: &mut Context) {
    if context.settings.wifi == enable {
        // On already, as a setting: the radio may be off all the same (power-watch, idle).
        if enable {
            Command::new("scripts/wifi-enable.sh").status().ok();
        }
        return;
    }
    context.settings.wifi = enable;
    if context.settings.wifi {
        ANNOUNCE_NET_UP.store(true, std::sync::atomic::Ordering::Relaxed);
        Command::new("scripts/wifi-enable.sh")
                .status()
                .ok();
    } else {
        Command::new("scripts/wifi-disable.sh")
                .status()
                .ok();
        context.online = false;
    }
    // `ui::net::ensure_online` (feeds) reads `connections.wifi` from the file: keep it in step,
    // or Wi-Fi turned off (by hand or by the night) could be turned on again behind our back.
    save_settings(&context.settings).map_err(|e| eprintln!("Can't save settings: {:#}.", e)).ok();
}

/// Tools → SSH USB: the USB cable carries SSH (USB networking), or only charges.
/// `scripts/usb-ssh.sh` replugs the gadget, which takes a few seconds: it runs on its own thread.
fn toggle_usb_ssh(tx: &Sender<Event>) {
    let on = Command::new("scripts/usb-ssh.sh").arg("status").output().ok()
        .is_some_and(|out| out.stdout.starts_with(b"1"));
    let tx = tx.clone();
    thread::spawn(move || {
        let ok = Command::new("scripts/usb-ssh.sh").arg(if on { "off" } else { "on" })
            .status().is_ok_and(|status| status.success());
        let msg = match (ok, on) {
            (false, _) => "Couldn't switch the USB mode.",
            (true, true) => "USB: charging only. SSH over USB is off.",
            (true, false) => "USB: SSH on (192.168.15.244, port 22).",
        };
        tx.send(Event::Notify(msg.to_string())).ok();
        // The status bar's SSH icons follow the switch now, not at the next minute.
        home::view::ui::forget_ssh_modes();
        tx.send(Event::ClockTick).ok();
    });
}

/// Tools → USB Drive: the books to the computer again (`scripts/usb-ssh.sh drive`), from SSH over
/// USB or after an eject on the Kindle. volumd then takes `/mnt/us`: Titos saves and quits on its
/// `userstoreUnAvailable`, and `titos.sh` shows the drive mode screen.
fn usb_drive(tx: &Sender<Event>) {
    let tx = tx.clone();
    thread::spawn(move || {
        let ok = Command::new("scripts/usb-ssh.sh").arg("drive")
            .status().is_ok_and(|status| status.success());
        let msg = if ok { "USB: drive mode." } else { "Couldn't start the USB drive mode." };
        tx.send(Event::Notify(msg.to_string())).ok();
        home::view::ui::forget_ssh_modes();
        tx.send(Event::ClockTick).ok();
    });
}

/// The IPv4 address of wlan0, once Wi-Fi is connected (BusyBox `ifconfig`: `inet addr:…`).
fn wlan_address() -> Option<String> {
    let out = Command::new("ifconfig").arg("wlan0").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let addr = text.split("inet addr:").nth(1)?.split_whitespace().next()?;
    Some(addr.to_string())
}

/// Tools → SSH Wi-Fi: opens SSH on wlan0 (key-only) or closes it, with `scripts/usb-ssh.sh wifi`.
/// Turning it on turns Wi-Fi on too; turning it off leaves Wi-Fi as it is. Restarting dropbear
/// (key-only or not) ends the SSH sessions open at that moment.
fn toggle_wifi_ssh(tx: &Sender<Event>, context: &mut Context) {
    let on = Command::new("scripts/usb-ssh.sh").args(["wifi", "status"]).output().ok()
        .is_some_and(|out| out.stdout.starts_with(b"1"));
    if !on {
        set_wifi(true, context);
    }
    let tx = tx.clone();
    thread::spawn(move || {
        let ok = Command::new("scripts/usb-ssh.sh").args(["wifi", if on { "off" } else { "on" }])
            .status().is_ok_and(|status| status.success());
        let msg = match (ok, on) {
            (false, _) => "Couldn't switch SSH over Wi-Fi.".to_string(),
            (true, true) => "SSH over Wi-Fi is off.".to_string(),
            (true, false) => {
                // wifid may still be connecting: wait a little for the address.
                let mut addr = wlan_address();
                for _ in 0..15 {
                    if addr.is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_secs(1));
                    addr = wlan_address();
                }
                match addr {
                    Some(addr) => format!("SSH over Wi-Fi on ({}, port 22, keys only).", addr),
                    None => "SSH over Wi-Fi on (keys only), once Wi-Fi connects.".to_string(),
                }
            },
        };
        tx.send(Event::Notify(msg)).ok();
        // The status bar's SSH icons follow the switch now, not at the next minute.
        home::view::ui::forget_ssh_modes();
        tx.send(Event::ClockTick).ok();
    });
}

/// Asks powerd, on its own thread, whether the Kindle is awake although the sleep screen is
/// still up: then `outOfScreenSaver` was missed (its listener died over a long sleep), and
/// Titos wakes up as if it had come (`Event::Device(ScreenSaverOff)`). At most once every
/// `WAKE_CHECK_INTERVAL`, after `delay`.
fn check_awake(tx: &Sender<Event>, last: &mut Option<Instant>, delay: Duration) {
    const WAKE_CHECK_INTERVAL: Duration = Duration::from_secs(2);
    if last.is_some_and(|t| t.elapsed() < WAKE_CHECK_INTERVAL) {
        return;
    }
    *last = Some(Instant::now());
    let tx = tx.clone();
    thread::spawn(move || {
        thread::sleep(delay);
        let state = kindle::lipc::powerd_state();
        if state.as_deref() == Some("active") {
            println!("[{}] powerd is active, the sleep screen still up: waking up.", Local::now().format("%H:%M:%S"));
            tx.send(Event::Device(DeviceEvent::ScreenSaverOff)).ok();
        }
    });
}

#[derive(PartialEq)]
enum ExitStatus {
    Quit,
    Reboot,
    PowerOff,
    // `/mnt/us` is going away: `titos.sh` waits for it and starts Titos again.
    UserstoreUnavailable,
    // `titos.sh` runs `apps/<name>.sh` with these arguments (the hand-off file), then
    // starts Titos again.
    LaunchApp(String, Vec<String>),
}

pub fn run() -> Result<(), Error> {
    let mut exit_status = ExitStatus::Quit;

    // Before any thread is spawned (see `termination_events`).
    let termination = kindle::termination_events();
    // A new update is watched by titos.sh until its first frame: signs of life from here on.
    home::update::still_starting();

    let mut fb: Box<dyn Framebuffer> = Box::new(KindleFramebuffer::new(FB_DEVICE).context("can't create framebuffer")?);
    // Home starts in portrait, upright or upside down, as the apps do (`ui::app::start_rotation`):
    // started again by titos.sh while a book was read sideways, it stayed in landscape, for good
    // on a Kindle without a gyroscope (the Voyage). A book opened in landscape turns it again.
    let rotation = ui::app::start_rotation(fb.rotation());
    if fb.rotation() != rotation {
        fb.set_rotation(rotation).context("can't set the rotation")?;
    }

    let mut context = build_context(fb).context("can't build context")?;

    context.plugged = context.battery.status().is_ok_and(|v| v[0].is_wired());
    // wifid connects by itself: Titos may start online.
    context.online = context.settings.wifi && kindle::lipc::wifi_connected();

    home::update::still_starting();

    // The power button is left to `powerd`.
    let inputs = kindle::cached_inputs(INPUTS_CACHE);
    println!("Kindle inputs: {:?}.", inputs);
    if let Some(level) = context.settings.page_press {
        kindle::set_page_press(level);
    }
    let mut paths = Vec::new();
    paths.extend(inputs.touch);
    paths.extend(inputs.buttons);
    let accelerometer = inputs.accelerometer;

    let (raw_sender, raw_receiver) = raw_events(paths);
    if let Some(path) = accelerometer {
        kindle::accelerometer_events(path, raw_sender.clone());
    }
    let touch_screen = gesture_events(device_events(raw_receiver, context.display, context.settings.button_scheme));
    let system = kindle::system_events();

    let (tx, rx) = mpsc::channel();
    let tx2 = tx.clone();

    thread::spawn(move || {
        while let Ok(evt) = touch_screen.recv() {
            tx2.send(evt).ok();
        }
    });

    let tx3 = tx.clone();
    thread::spawn(move || {
        while let Ok(evt) = system.recv() {
            tx3.send(Event::Device(evt)).ok();
        }
    });

    let tx6 = tx.clone();
    thread::spawn(move || {
        while let Ok(evt) = termination.recv() {
            tx6.send(Event::Device(evt)).ok();
        }
    });

    let tx4 = tx.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(ui::app::until_next_minute());
            tx4.send(Event::ClockTick).ok();
        }
    });

    let tx5 = tx.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(BATTERY_REFRESH_INTERVAL);
            tx5.send(Event::BatteryTick).ok();
        }
    });

    // Dark mode is the reader's: Home starts black on white (`reader::follow_dark`).
    context.fb.set_inverted(false);

    if context.settings.wifi {
        Command::new("scripts/wifi-enable.sh").status().ok();
    } else {
        Command::new("scripts/wifi-disable.sh").status().ok();
    }
    home::update::still_starting();

    if context.settings.frontlight {
        let levels = context.settings.frontlight_levels;
        context.frontlight.set_warmth(levels.warmth);
        context.frontlight.set_intensity(levels.intensity);
    } else {
        context.frontlight.set_intensity(0.0);
        context.frontlight.set_warmth(0.0);
    }

    let mut tasks: Vec<Task> = Vec::new();
    let mut history: Vec<HistoryItem> = Vec::new();
    let mut rq = RenderQueue::new();
    // A book handed over by an app (File Manager) or `--open`: straight into the Reader. The
    // hand-off is read first: Home used to draw its whole screen, and lay out the book of its
    // "continue reading" card, before the book that was asked for. `home_unbuilt`: Home has
    // no screen yet (`Home::behind_book`).
    let requested = crate::open_path::take_requested(&mut context);
    let mut home_unbuilt = matches!(requested, Some(Ok(_)));
    let mut view: Box<dyn View> = Box::new(if home_unbuilt {
        Home::behind_book(context.fb.rect(), &tx, &mut context)?
    } else {
        Home::new(context.fb.rect(), &tx, &mut rq, &mut context)?
    });
    // Before every other event of the start.
    crate::open_path::send_requested(requested, &tx);

    // New books are looked for once Home is built from the database as it was saved, on a
    // thread of its own (it used to run before the first frame, at every start; Titos starts
    // again after every app). A database that was set aside is filled again whatever
    // `at-start` says.
    if context.settings.import.startup_trigger || context.library.db_set_aside {
        home::view::home::import_in_background(&tx, &context);
    }

    let mut updating = Vec::new();

    println!("{} is running on a {}.", APP_NAME,
                                            CURRENT_DEVICE.model);
    println!("The framebuffer resolution is {} by {}.", context.fb.rect().width(),
                                                        context.fb.rect().height());

    let mut bus = VecDeque::with_capacity(4);

    // Software updates (home::update): what titos.sh did since the last start, the menu's
    // entries, the daily check. `confirmed`: the first frame is up (see below).
    let mut updater = home::update::Updater::default();
    updater.started(&tx, &context);
    if context.online {
        tx.send(Event::Home(HomeAction::FeedsCheck)).ok();
    }
    let mut confirmed = false;
    for msg in home::view::home::startup_notices(&context) {
        tx.send(Event::Notify(msg)).ok();
    }

    schedule_task(TaskId::CheckBattery, Event::CheckBattery,
                  BATTERY_REFRESH_INTERVAL, &tx, &mut tasks);
    tx.send(Event::WakeUp).ok();
    // Started inside the night: dark mode and Wi-Fi as it wants them, now.
    home::night_schedule::update(&mut context, &tx);

    // TITOS_TRACE=1 (in config.sh): log every event handled by the main loop.
    let trace = env::var_os("TITOS_TRACE").is_some();
    let mut unlocker = Unlocker::default();
    // The sleep screen is up (`ScreenSaverOn` until `ScreenSaverOff`), and when powerd was
    // last asked whether it's really asleep (`check_awake`).
    let mut asleep = false;
    let mut wake_check: Option<Instant> = None;
    // What came while the sleep screen was up, for the wake-up: the way the device was last
    // turned, and the messages nobody could read.
    let mut turned: Option<i8> = None;
    let mut unread: Vec<String> = Vec::new();

    // A move held back by `next_event`, while it took the ones before it as one.
    let mut held = None;

    loop {
        let Some(evt) = next_event(&rx, &mut held) else { break };

        let started = Instant::now();
        if trace && !matches!(evt, Event::ClockTick | Event::BatteryTick) {
            let mut line = format!("{:?}", evt);
            if line.len() > 160 {
                let mut end = 160;
                while !line.is_char_boundary(end) {
                    end -= 1;
                }
                line.truncate(end);
            }
            eprintln!("[{}] {}", Local::now().format("%H:%M:%S%.3f"), line);
        }
        // The touch lock: what comes from the touchscreen goes nowhere.
        if touch_lock::swallows(&evt, touch_lock::locked()) {
            continue;
        }
        match evt {
            Event::ToggleTouchLock | Event::SetTouchLock(_) | Event::Select(EntryId::LockTouch) => {
                let on = touch_lock::requested(&evt).unwrap_or(false);
                if !on {
                    tasks.retain(|task| task.id != TaskId::TouchUnlock);
                }
                if let Some(msg) = touch_lock::set(on) {
                    // The views tidy up (the reader hides its toolbars, drops its selection);
                    // menus and popups, which only a finger closes, go.
                    handle_event(view.as_mut(), &Event::SetTouchLock(on), &tx, &mut bus, &mut rq, &mut context);
                    if on {
                        if let Some(rect) = touch_lock::close_transient(view.as_mut()) {
                            rq.add(RenderData::expose(rect, UpdateMode::Gui));
                        }
                    }
                    let notif = Notification::new(msg.to_string(), &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                }
            },
            Event::Device(de) => {
                // The page buttons, both held: the touch lock goes off.
                if let DeviceEvent::Button { code, status, .. } = de {
                    match unlocker.button(code, status, touch_lock::locked(), Instant::now()) {
                        Hold::Start => schedule_task(TaskId::TouchUnlock, Event::SetTouchLock(false),
                                                     touch_lock::UNLOCK_HOLD, &tx, &mut tasks),
                        Hold::Cancel => tasks.retain(|task| task.id != TaskId::TouchUnlock),
                        Hold::Nothing => (),
                    }
                }
                // Both page buttons together: no page turns.
                if unlocker.swallows(&evt) {
                    continue;
                }
                // Asleep (the sleep screen is up, until `ScreenSaverOff`): drop the buttons.
                // The sleep screen already swallows what reaches the views, but the light
                // button is handled here and would toggle the light, and a press would count
                // as reading time. A touch or a press there means someone is trying to read:
                // if powerd says the Kindle is awake, the wake-up was missed (`check_awake`).
                if matches!(de, DeviceEvent::Button { .. } | DeviceEvent::Finger { .. }) && locate::<Intermission>(view.as_ref()).is_some() {
                    if asleep {
                        check_awake(&tx, &mut wake_check, Duration::ZERO);
                    }
                    if matches!(de, DeviceEvent::Button { .. }) {
                        continue;
                    }
                }
                if matches!(de, DeviceEvent::ScreenSaverOn | DeviceEvent::ScreenSaverOff |
                                DeviceEvent::ReadyToSuspend(_) | DeviceEvent::WakeupFromSuspend) {
                    println!("[{}] powerd: {:?}.", Local::now().format("%H:%M:%S"), de);
                }
                // Touches and button presses: the reading time of the open book.
                // Not the fingers on the sleep screen (the buttons there were dropped above).
                if matches!(de, DeviceEvent::Finger { .. } | DeviceEvent::Button { .. }) &&
                   locate::<Intermission>(view.as_ref()).is_none() {
                    home::reading_stats::activity();
                }
                match de {
                    // Kindle: `powerd` handles the power button and suspends by itself,
                    // we only need to display the sleep screen in time.
                    DeviceEvent::ScreenSaverOn => {
                        if locate::<Intermission>(view.as_ref()).is_some() {
                            continue;
                        }
                        view.handle_event(&Event::Suspend, &tx, &mut bus, &mut rq, &mut context);
                        wait_for_all(&mut updating, &mut context);
                        // Read the light levels before saving, or the file gets the old ones.
                        if context.settings.frontlight {
                            context.settings.frontlight_levels = context.frontlight.levels();
                        }
                        save_settings(&context.settings).map_err(|e| eprintln!("Can't save settings: {:#}.", e)).ok();
                        context.library.flush();
                        let mut interm = Intermission::new(context.fb.rect(), IntermKind::Suspend, &context);
                        interm.prepare(&mut context);
                        interm.render(context.fb.as_mut(), *interm.rect(), &mut context.fonts);
                        if let Ok(token) = context.fb.update(interm.rect(), UpdateMode::Full) {
                            context.fb.wait(token).ok();
                        }
                        view.children_mut().push(Box::new(interm) as Box<dyn View>);
                        asleep = true;
                        wake_check = None;
                    },
                    // The desk clock (`clock:` sleep screen): wake up at midnight to show the
                    // new day. Otherwise `powerd` sleeps until the power button.
                    DeviceEvent::ReadyToSuspend(delay) => {
                        let clock = locate::<Intermission>(view.as_ref())
                            .and_then(|index| view.child(index).downcast_ref::<Intermission>())
                            .is_some_and(Intermission::wakes_at_midnight);
                        if clock {
                            let now = Local::now();
                            let of_day = now.num_seconds_from_midnight() as f64 + now.nanosecond() as f64 / 1e9;
                            kindle::set_rtc_wakeup(kindle::minute_wakeup(86_400.0 - of_day, delay));
                        }
                    },
                    // The thread sending `ClockTick` sleeps on a clock that stops while the
                    // device is suspended: tell the desk clock now.
                    DeviceEvent::WakeupFromSuspend => {
                        if locate::<Intermission>(view.as_ref()).is_some() {
                            tx.send(Event::ClockTick).ok();
                            // Woken by the power button, `outOfScreenSaver` follows at once;
                            // if it doesn't come, powerd is asked (the desk clock's wake-ups
                            // go back to sleep: powerd isn't active then).
                            if asleep {
                                wake_check = None;
                                check_awake(&tx, &mut wake_check, Duration::from_secs(3));
                            }
                        }
                    },
                    // Already awake: the one `check_awake` sent, then powerd's (or the other
                    // way round).
                    DeviceEvent::ScreenSaverOff if !asleep => (),
                    DeviceEvent::ScreenSaverOff => {
                        asleep = false;
                        if let Some(index) = locate::<Intermission>(view.as_ref()) {
                            let rect = *view.child(index).rect();
                            view.children_mut().remove(index);
                            rq.add(RenderData::expose(rect, UpdateMode::Full));
                        }
                        // Back on: the update check and the feeds, when Wi-Fi is (power-watch.sh
                        // turns it on again if it turned it off).
                        updater.woke();
                        if context.online {
                            updater.net_up(&tx, &context);
                            tx.send(Event::Home(HomeAction::FeedsCheck)).ok();
                        }
                        // Turned while asleep: the screen follows now.
                        if let Some(n) = turned.take() {
                            tx.send(Event::Device(DeviceEvent::RotateScreen(n))).ok();
                        }
                        for msg in unread.drain(..) {
                            tx.send(Event::Notify(msg)).ok();
                        }
                        // Woken with the power button: the touch lock goes off.
                        tx.send(Event::SetTouchLock(false)).ok();
                        tx.send(Event::ClockTick).ok();
                        tx.send(Event::BatteryTick).ok();
                    },
                    DeviceEvent::Button { code: ButtonCode::Light, status: ButtonStatus::Pressed, .. } => {
                        tx.send(Event::ToggleFrontlight).ok();
                    },
                    DeviceEvent::NetDown => {
                        context.online = false;
                        if view.is::<Home>() {
                            view.handle_event(&evt, &tx, &mut bus, &mut rq, &mut context);
                        }
                    },
                    DeviceEvent::NetUp => {
                        context.online = true;
                        updater.net_up(&tx, &context);
                        // New articles, if the last fetch is old (Home, shown or below the reader).
                        tx.send(Event::Home(HomeAction::FeedsCheck)).ok();
                        if ANNOUNCE_NET_UP.swap(false, std::sync::atomic::Ordering::Relaxed) {
                            let essid = Command::new("scripts/essid.sh").output()
                                                .map(|o| String::from_utf8_lossy(&o.stdout).trim_end().to_string())
                                                .unwrap_or_default();
                            let msg = if essid.is_empty() { "Connected to Wi-Fi.".to_string() }
                                      else { format!("Connected to {}.", essid) };
                            let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                            view.children_mut().push(Box::new(notif) as Box<dyn View>);
                        }
                        if view.is::<Home>() {
                            view.handle_event(&evt, &tx, &mut bus, &mut rq, &mut context);
                        } else if let Some(entry) = history.get_mut(0).filter(|entry| entry.view.is::<Home>()) {
                            let (tx, _rx) = mpsc::channel();
                            entry.view.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                        }
                    },
                    // Kindle: the books are about to be exported to the PC. Leave everything
                    // on `/mnt/us` alone from now on: save and quit, `titos.sh` restarts us
                    // once `volumd` gives the userstore back.
                    DeviceEvent::UserstoreUnavailable => {
                        close_views(view.as_mut(), &mut history, &mut context);
                        exit_status = ExitStatus::UserstoreUnavailable;
                        break;
                    },
                    // Kindle: `blanket` covered the screen with Amazon's "USB Drive Mode" screen,
                    // and Titos is still here (the drive mode was called off, or never started):
                    // paint everything again once it's done.
                    DeviceEvent::DriveModeChanged => {
                        schedule_task(TaskId::Repaint, Event::Select(EntryId::Refresh),
                                      DRIVE_MODE_REPAINT_DELAY, &tx, &mut tasks);
                    },
                    // Stopped from outside: close the book (saves the reading state) and quit.
                    DeviceEvent::Terminate => {
                        close_views(view.as_mut(), &mut history, &mut context);
                        break;
                    },
                    // Kindle: charging events.
                    DeviceEvent::Plug(..) => {
                        if context.plugged {
                            continue;
                        }
                        context.plugged = true;
                        tasks.retain(|task| task.id != TaskId::CheckBattery);
                        tx.send(Event::BatteryTick).ok();
                    },
                    DeviceEvent::Unplug(..) => {
                        if !context.plugged {
                            continue;
                        }
                        context.plugged = false;
                        schedule_task(TaskId::CheckBattery, Event::CheckBattery,
                                      BATTERY_REFRESH_INTERVAL, &tx, &mut tasks);
                        tx.send(Event::BatteryTick).ok();
                    },
                    DeviceEvent::RotateScreen(n) => {
                        // Asleep: the sleep screen stays as it was drawn. Turning the screen
                        // would draw the book or Home again over it, as if the Kindle had
                        // woken up, with powerd still asleep. Kept for the wake-up.
                        if locate::<Intermission>(view.as_ref()).is_some() {
                            turned = Some(n);
                            continue;
                        }
                        if let Some(rotation_lock) = context.settings.rotation_lock {
                            let orientation = CURRENT_DEVICE.orientation(n);
                            if rotation_lock == RotationLock::Current ||
                               (rotation_lock == RotationLock::Portrait && orientation == Orientation::Landscape) ||
                               (rotation_lock == RotationLock::Landscape && orientation == Orientation::Portrait) {
                                continue;
                            }
                        }

                        tx.send(Event::Select(EntryId::Rotate(n))).ok();
                    },
                    // Kindle: the framework normally resets powerd's screen saver timer,
                    // since it's stopped, we need to do it ourselves.
                    // Not asleep: a hand on the sleep screen mustn't hold the suspend back.
                    DeviceEvent::UserActivity => {
                        if !asleep {
                            kindle::reset_screensaver_timer();
                        }
                    },
                    // A tap on the locked screen: how to unlock, now and then.
                    DeviceEvent::TouchIgnored => {
                        if let Some(msg) = unlocker.hint(Instant::now()) {
                            let notif = Notification::new(msg.to_string(), &tx, &mut rq, &mut context);
                            view.children_mut().push(Box::new(notif) as Box<dyn View>);
                        }
                    },
                    _ => {
                        handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
                    }
                }
            },
            Event::CheckBattery => {
                schedule_task(TaskId::CheckBattery, Event::CheckBattery,
                              BATTERY_REFRESH_INTERVAL, &tx, &mut tasks);
                // Charging: never turned off for a low battery.
                let plugged = context.battery.status().is_ok_and(|v| v.first().is_some_and(|s| s.is_wired()));
                if let Ok(v) = context.battery.capacity().map(|v| v[0]) {
                    if v < context.settings.battery.power_off && !plugged {
                        power_off(view.as_mut(), &mut history, &mut updating, &mut context);
                        exit_status = ExitStatus::PowerOff;
                        break;
                    } else if v < context.settings.battery.warn && locate::<Intermission>(view.as_ref()).is_none() {
                        let notif = Notification::new("The battery capacity is getting low.".to_string(),
                                                      &tx, &mut rq, &mut context);
                        view.children_mut().push(Box::new(notif) as Box<dyn View>);
                    }
                }
            },
            // Both page buttons together: no chapter jumps.
            Event::Gesture(_) if unlocker.swallows(&evt) => (),
            // On the sleep screen: no screenshot, no refresh from two fingers.
            Event::Gesture(GestureEvent::MultiTap(..)) if locate::<Intermission>(view.as_ref()).is_some() => (),
            Event::Gesture(ge) => {
                match ge {
                    GestureEvent::HoldButtonLong(ButtonCode::Power) => {
                        power_off(view.as_mut(), &mut history, &mut updating, &mut context);
                        exit_status = ExitStatus::PowerOff;
                        break;
                    },
                    GestureEvent::MultiTap(mut points) => {
                        if points[0].x > points[1].x {
                            points.swap(0, 1);
                        }
                        let rect = context.fb.rect();
                        let r1 = Region::from_point(points[0], rect,
                                                    context.settings.reader.strip_width,
                                                    context.settings.reader.corner_width);
                        let r2 = Region::from_point(points[1], rect,
                                                    context.settings.reader.strip_width,
                                                    context.settings.reader.corner_width);
                        match (r1, r2) {
                            (Region::Corner(DiagDir::SouthWest), Region::Corner(DiagDir::NorthEast)) => {
                                rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Full));
                            },
                            (Region::Corner(DiagDir::NorthWest), Region::Corner(DiagDir::SouthEast)) => {
                                tx.send(Event::Select(EntryId::TakeScreenshot)).ok();
                            },
                            _ => (),
                        }
                    },
                    _ => {
                        handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
                    },
                }
            },
            Event::ToggleFrontlight => {
                context.set_frontlight(!context.settings.frontlight);
                view.handle_event(&Event::ToggleFrontlight, &tx, &mut bus, &mut rq, &mut context);
            },
            Event::Open(info) => {
                let rotation = context.display.rotation;
                let dithered = context.fb.dithered();
                if let Some(reader_info) = info.reader.as_ref() {
                    if let Some(n) = reader_info.rotation.map(|n| CURRENT_DEVICE.from_canonical(n)) {
                        if CURRENT_DEVICE.orientation(n) != CURRENT_DEVICE.orientation(rotation) {
                            wait_for_all(&mut updating, &mut context);
                            if let Ok(dims) = context.fb.set_rotation(n) {
                                raw_sender.send(display_rotate_event(n)).ok();
                                context.display.rotation = n;
                                context.display.dims = dims;
                            }
                        }
                    }
                    context.fb.set_dithered(reader_info.dithered);
                } else {
                    // Titos opens EPUB and HTML only: never dithered at first (Plato's
                    // `dithered-kinds` were images and comics).
                    context.fb.set_dithered(false);
                }
                let path = info.file.path.clone();
                // Kept for after the open: what to say if it fails, and where the book was
                // (the reading session starts once it's open, never for a book that isn't).
                let failure = home::library::cant_open_message(&context.library.home, &info);
                let before = info.reader.as_ref().map(home::library::progress_stub);
                // A reader given no reading state never saves over one the book has.
                context.library.note_open(&path, info.reader.is_some());
                // Its pages are laid out (pictures kept as they are) for the screen as it'll be.
                let inverted = context.fb.inverted();
                context.fb.set_inverted(context.settings.inverted);
                if let Some(r) = Reader::new(context.fb.rect(), *info, &tx, &mut context) {
                    // Home's screen is made when the book is closed (`Event::Reseed`).
                    home_unbuilt = false;
                    home::reading_stats::start(&path, before.as_ref());
                    let mut next_view = Box::new(r) as Box<dyn View>;
                    transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                    history.push(HistoryItem {
                        view,
                        rotation,
                        monochrome: context.fb.monochrome(),
                        dithered,
                    });
                    view = next_view;
                } else {
                    if context.display.rotation != rotation {
                        if let Ok(dims) = context.fb.set_rotation(rotation) {
                            raw_sender.send(display_rotate_event(rotation)).ok();
                            context.display.rotation = rotation;
                            context.display.dims = dims;
                        }
                    }
                    context.fb.set_dithered(dithered);
                    // As it was: no reader, no dark pages (and no full refresh to undo them).
                    context.fb.set_inverted(inverted);
                    eprintln!("Can't open {}.", path.display());
                    // The book handed over at start: Home has nothing on screen yet.
                    if std::mem::take(&mut home_unbuilt) {
                        view.handle_event(&Event::Reseed, &tx, &mut bus, &mut rq, &mut context);
                        rq.add(RenderData::new(view.id(), *view.rect(), UpdateMode::Full));
                    }
                    let notif = Notification::new(failure, &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                }
            },
            Event::Select(EntryId::About) => {
                let dialog = Dialog::new(ViewId::AboutDialog,
                                         None,
                                         home::version::describe(),
                                         &mut context);
                rq.add(RenderData::new(dialog.id(), *dialog.rect(), UpdateMode::Gui));
                view.children_mut().push(Box::new(dialog) as Box<dyn View>);
            },
            Event::Select(EntryId::SystemInfo) => {
                view.children_mut().retain(|child| !child.is::<Menu>());
                let html = sys_info_as_html();
                context.fb.set_inverted(context.settings.inverted);
                let r = Reader::from_html(context.fb.rect(), &html, None, &tx, &mut context);
                let mut next_view = Box::new(r) as Box<dyn View>;
                transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                history.push(HistoryItem {
                    view,
                    rotation: context.display.rotation,
                    monochrome: context.fb.monochrome(),
                    dithered: context.fb.dithered(),
                });
                view = next_view;
            },
            Event::OpenSearch(ref query) => {
                view.children_mut().retain(|child| !child.is::<Menu>());
                let mut next_view = Box::new(SearchView::new(context.fb.rect(), query, &tx, &mut context)) as Box<dyn View>;
                transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                history.push(HistoryItem {
                    view,
                    rotation: context.display.rotation,
                    monochrome: context.fb.monochrome(),
                    dithered: context.fb.dithered(),
                });
                view = next_view;
                // It paints itself whole: nothing of the screen below stays.
                rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Gui));
            },
            Event::OpenUrl(ref url, mode) => {
                reader::open_url(url, mode, &tx, &context);
            },
            Event::OpenWebPage(ref path) => {
                view.children_mut().retain(|child| !child.is::<Menu>());
                if let Some(r) = Reader::from_web_page(context.fb.rect(), path, &tx, &mut context) {
                    let mut next_view = Box::new(r) as Box<dyn View>;
                    transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                    history.push(HistoryItem {
                        view,
                        rotation: context.display.rotation,
                        monochrome: context.fb.monochrome(),
                        dithered: context.fb.dithered(),
                    });
                    view = next_view;
                } else {
                    tx.send(Event::Notify("Can't open the page.".to_string())).ok();
                }
            },
            Event::OpenHtml(ref html, ref link_uri) => {
                view.children_mut().retain(|child| !child.is::<Menu>());
                context.fb.set_inverted(context.settings.inverted);
                let r = Reader::from_html(context.fb.rect(), html, link_uri.as_deref(), &tx, &mut context);
                let mut next_view = Box::new(r) as Box<dyn View>;
                transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                history.push(HistoryItem {
                    view,
                    rotation: context.display.rotation,
                    monochrome: context.fb.monochrome(),
                    dithered: context.fb.dithered(),
                });
                view = next_view;
            },
            // Titos: the next feed article in place of the one read: no Home in between.
            Event::ReplaceHtml(ref html) => {
                view.children_mut().retain(|child| !child.is::<Menu>());
                context.fb.set_inverted(context.settings.inverted);
                let r = Reader::from_html(context.fb.rect(), html, None, &tx, &mut context);
                let mut next_view = Box::new(r) as Box<dyn View>;
                transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                if view.downcast_ref::<Reader>().is_some_and(Reader::is_article) {
                    view = next_view;
                } else {
                    // Back to Home while it was downloading: a reader of its own.
                    history.push(HistoryItem {
                        view,
                        rotation: context.display.rotation,
                        monochrome: context.fb.monochrome(),
                        dithered: context.fb.dithered(),
                    });
                    view = next_view;
                }
            },
            // Asleep on Home: the sleep screen takes every event, and what a download sends
            // back never reached Home (the feeds stuck on "Updating…" after a sleep during
            // their update, no article opening any more). Straight to Home; drawn on wake-up.
            Event::Home(_) if view.is::<Home>() && locate::<Intermission>(view.as_ref()).is_some() => {
                view.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
            },
            // The import's result while a book (or the search) is over Home: into the library
            // now, Home is rebuilt when it's come back to (`Event::Reseed`).
            Event::Home(HomeAction::Imported(ref result)) if !view.is::<Home>() => {
                home::view::home::finish_import(result, &tx, &mut context);
            },
            Event::Home(HomeAction::ImportAgain) if !view.is::<Home>() => {
                home::view::home::import_in_background(&tx, &context);
            },
            // Titos: the reader's Next and the article it waits for, for Home below it; and the
            // feeds' update, finished while a reader was open (else stuck on "Updating…").
            Event::Home(HomeAction::Feeds(FeedsAction::Next(..)) | HomeAction::ArticleFetched(..) |
                        HomeAction::FeedFetched(..) | HomeAction::FeedsDone { .. } |
                        HomeAction::FeedThumbs | HomeAction::ArticlesPrefetched |
                        HomeAction::ArticleRead(..) | HomeAction::FeedsCheck |
                        HomeAction::FeedsLoaded(..) |
                        // The chapter of the "continue reading" card, read while a book is open.
                        HomeAction::Chapter(..) | HomeAction::ChapterDropped(..)) if !view.is::<Home>() => {
                if let Some(entry) = history.get_mut(0).filter(|entry| entry.view.is::<Home>()) {
                    entry.view.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                } else if let Event::Home(HomeAction::ArticleRead(ref id)) = evt {
                    // No Home with a store of its own: nothing to save over.
                    home::view::home::mark_article_read(id);
                }
            },
            Event::Back => {
                if let Some(item) = history.pop() {
                    // What's still to be read (a reminder stays until tapped) comes along.
                    let mut closed = std::mem::replace(&mut view, item.view);
                    transfer_notifications(closed.as_mut(), view.as_mut(), &mut rq, &mut context);
                    if item.monochrome != context.fb.monochrome() {
                        context.fb.set_monochrome(item.monochrome);
                    }
                    if item.dithered != context.fb.dithered() {
                        context.fb.set_dithered(item.dithered);
                    }
                    if CURRENT_DEVICE.orientation(item.rotation) != CURRENT_DEVICE.orientation(context.display.rotation) {
                        wait_for_all(&mut updating, &mut context);
                        if let Ok(dims) = context.fb.set_rotation(item.rotation) {
                            raw_sender.send(display_rotate_event(item.rotation)).ok();
                            context.display.rotation = item.rotation;
                            context.display.dims = dims;
                        }
                    }
                    reader::follow_dark(view.as_ref(), &mut rq, &mut context);
                    view.handle_event(&Event::Reseed, &tx, &mut bus, &mut rq, &mut context);
                } else if !view.is::<Home>() {
                    break;
                }
            },
            Event::TogglePresetMenu(rect, index) => {
                if let Some(index) = locate_by_id(view.as_ref(), ViewId::PresetMenu) {
                    let rect = *view.child(index).rect();
                    view.children_mut().remove(index);
                    rq.add(RenderData::expose(rect, UpdateMode::Gui));
                } else {
                    let preset_menu = Menu::new(rect, ViewId::PresetMenu, MenuKind::Contextual,
                                                vec![EntryKind::Command("Remove".to_string(),
                                                                        EntryId::RemovePreset(index))],
                                                &mut context);
                    rq.add(RenderData::new(preset_menu.id(), *preset_menu.rect(), UpdateMode::Gui));
                    view.children_mut().push(Box::new(preset_menu) as Box<dyn View>);
                }
            },
            Event::Show(ViewId::Frontlight) => {
                if !context.settings.frontlight {
                    context.set_frontlight(true);
                    view.handle_event(&Event::ToggleFrontlight, &tx, &mut bus, &mut rq, &mut context);
                }
                let flw = FrontlightWindow::new(&mut context);
                rq.add(RenderData::new(flw.id(), *flw.rect(), UpdateMode::Gui));
                view.children_mut().push(Box::new(flw) as Box<dyn View>);
            },
            Event::ToggleInputHistoryMenu(id, rect) => {
                toggle_input_history_menu(view.as_mut(), id, rect, None, &mut rq, &mut context);
            },
            Event::Close(ViewId::Frontlight) => {
                if let Some(index) = locate::<FrontlightWindow>(view.as_ref()) {
                    let rect = *view.child(index).rect();
                    view.children_mut().remove(index);
                    rq.add(RenderData::expose(rect, UpdateMode::Gui));
                }
            },
            Event::Close(id) => {
                if let Some(index) = locate_by_id(view.as_ref(), id) {
                    let rect = overlapping_rectangle(view.child(index));
                    rq.add(RenderData::expose(rect, UpdateMode::Gui));
                    view.children_mut().remove(index);
                }
            },
            Event::Select(EntryId::Refresh) => {
                rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Full));
            },
            // Dark pages on or off (the reader's Theme sheet, a held button, the night): the
            // screen follows only in the reader (`reader::follow_dark`, below).
            Event::Select(EntryId::ToggleInverted) => {
                if view.is::<Reader>() {
                    // The reader keeps its pictures as they are on dark pages: it's told first.
                    handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
                }
                context.settings.inverted = !context.settings.inverted;
            },
            // No dithering on the Voyage (`has_hw_dithering`): nothing to flash the screen for.
            Event::Select(EntryId::ToggleDithered) if CURRENT_DEVICE.has_hw_dithering() => {
                context.fb.toggle_dithered();
                rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Full));
            },
            Event::Select(EntryId::Rotate(n)) if n != context.display.rotation && view.might_rotate() &&
                                                 locate::<Intermission>(view.as_ref()).is_none() => {
                wait_for_all(&mut updating, &mut context);
                if let Ok(dims) = context.fb.set_rotation(n) {
                    raw_sender.send(display_rotate_event(n)).ok();
                    context.display.rotation = n;
                    let fb_rect = Rectangle::from(dims);
                    if context.display.dims != dims {
                        context.display.dims = dims;
                        view.resize(fb_rect, &tx, &mut rq, &mut context);
                    } else {
                        rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Full));
                    }
                }
            },
            Event::Select(EntryId::SetRotationLock(rotation_lock)) => {
                context.settings.rotation_lock = rotation_lock;

            },
            Event::Select(EntryId::SetButtonScheme(button_scheme)) => {
                context.settings.button_scheme = button_scheme;

                // Sending a pseudo event into the raw_events channel toggles the inversion in the device_events channel
                match button_scheme {
                    ButtonScheme::Natural => {
                        raw_sender.send(button_scheme_event(VAL_RELEASE)).ok();
                    },
                    ButtonScheme::Inverted => {
                        raw_sender.send(button_scheme_event(VAL_PRESS)).ok();
                    }
                }
            },
            Event::SetWifi(enable) => {
                set_wifi(enable, &mut context);
            },
            Event::Select(EntryId::ToggleWifi) => {
                set_wifi(!context.settings.wifi, &mut context);
            },
            Event::Select(EntryId::TakeScreenshot) => {
                let name = Local::now().format("screenshot-%Y%m%d_%H%M%S.png");
                let msg = match context.fb.save(&name.to_string()) {
                    Err(e) => format!("{}", e),
                    Ok(_) => format!("Saved {}.", name),
                };
                let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                view.children_mut().push(Box::new(notif) as Box<dyn View>);
            },
            Event::CheckFetcher(..) |
            Event::FetcherAddDocument(..) |
            Event::FetcherRemoveDocument(..) |
            Event::FetcherSearch { .. } if !view.is::<Home>() => {
                if let Some(entry) = history.get_mut(0).filter(|entry| entry.view.is::<Home>()) {
                    let (tx, _rx) = mpsc::channel();
                    entry.view.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                }
            },
            // Asleep: it would be drawn over the sleep screen, and gone by the wake-up.
            Event::Notify(msg) if asleep => {
                if unread.len() < 4 && !unread.contains(&msg) {
                    unread.push(msg);
                }
            },
            Event::Notify(msg) => {
                let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                view.children_mut().push(Box::new(notif) as Box<dyn View>);
            },
            // Install an update or put back the previous version: titos.sh does it once Titos
            // has quit (exit status 0, /tmp/titos_update or /tmp/titos_rollback).
            ref e if home::update::Updater::handles(e) => {
                if updater.handle(e, &tx, view.as_mut(), &mut rq, &mut context) {
                    close_views(view.as_mut(), &mut history, &mut context);
                    break;
                }
            },
            Event::Select(EntryId::ToggleUsbSsh) => {
                toggle_usb_ssh(&tx);
            },
            Event::Select(EntryId::ToggleWifiSsh) => {
                toggle_wifi_ssh(&tx, &mut context);
            },
            Event::Select(EntryId::UsbDrive) => {
                usb_drive(&tx);
            },
            // These are caught here before any view sees them: close the views first so the
            // open book saves its reading state before the library is flushed below.
            Event::Select(EntryId::Reboot) => {
                close_views(view.as_mut(), &mut history, &mut context);
                exit_status = ExitStatus::Reboot;
                break;
            },
            Event::Select(EntryId::LaunchApp(ref name)) => {
                remember_home(view.as_ref(), &history);
                close_views(view.as_mut(), &mut history, &mut context);
                exit_status = ExitStatus::LaunchApp(name.clone(), Vec::new());
                break;
            },
            // Global search: a note opens in Notes.
            Event::Select(EntryId::OpenNote(ref path)) => {
                remember_home(view.as_ref(), &history);
                close_views(view.as_mut(), &mut history, &mut context);
                exit_status = ExitStatus::LaunchApp("notes".to_string(),
                                                    vec!["--open".to_string(), path.to_string_lossy().into_owned()]);
                break;
            },
            Event::Select(EntryId::Quit) => {
                close_views(view.as_mut(), &mut history, &mut context);
                break;
            },
            // The minute tick, and the one sent on wake-up: the warmth and night schedules follow, but not
            // on the sleep screen (the desk clock's minute wakeups): it catches up on wake-up.
            Event::ClockTick => {
                if locate::<Intermission>(view.as_ref()).is_none() {
                    home::warmth_schedule::update(&mut context);
                    home::night_schedule::update(&mut context, &tx);
                    // The calendar's reminders (Calendar, Notes), until tapped. On the sleep
                    // screen they wait: shown on wake-up.
                    for msg in ui::reminders::due_messages() {
                        let notif = Notification::sticky(msg, &tx, &mut rq, &mut context);
                        view.children_mut().push(Box::new(notif) as Box<dyn View>);
                    }
                }
                handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
            },
            // Kindle: `powerd` has its own inactivity timeout.
            _ => {
                handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
            },
        }

        let handled = started.elapsed();
        reader::follow_dark(view.as_ref(), &mut rq, &mut context);
        // A reader that was opened blank on a book that has a reading state.
        if let Some(msg) = home::view::home::unsaved_reading_notice(&mut context) {
            tx.send(Event::Notify(msg)).ok();
        }

        process_render_queue(view.as_ref(), &mut rq, &mut context, &mut updating);
        // Titos is up: an update that just installed it is good (titos.sh no longer goes back
        // to the version before it when it crashes).
        if !confirmed {
            home::update::confirm_started();
            confirmed = true;
        }
        if trace && started.elapsed() > Duration::from_millis(20) {
            eprintln!("    handled in {} ms, rendered in {} ms", handled.as_millis(), (started.elapsed() - handled).as_millis());
        }

        while let Some(ce) = bus.pop_front() {
            tx.send(ce).ok();
        }
    }

    if context.settings.frontlight {
        context.settings.frontlight_levels = context.frontlight.levels();
    }

    context.library.flush();
    home::feeds::flush_saves();

    // Otherwise the lipc listeners stay behind, one set per start.
    kindle::stop_system_events();

    // The hand-off to titos.sh first: a settings file that can't be saved mustn't turn an app
    // launch, a wait for USB or a reboot into "back to the Amazon UI".
    let handoff = match exit_status {
        ExitStatus::Reboot => Some(("/tmp/reboot", String::new())),
        ExitStatus::PowerOff => Some(("/tmp/power_off", String::new())),
        ExitStatus::UserstoreUnavailable => Some(("/tmp/titos_userstore", String::new())),
        _ => None,
    };
    // An app: the hand-off file (`ui::handoff`); `/tmp/titos_app` if it can't be written.
    let handoff = if let ExitStatus::LaunchApp(ref name, ref args) = exit_status {
        match ui::handoff::Handoff::app(name.clone(), args.clone()).write_to(ui::handoff::HANDOFF_PATH) {
            Ok(()) => None,
            Err(e) => {
                eprintln!("Can't hand off to {}: {:#}.", name, e);
                Some(("/tmp/titos_app", name.clone()))
            },
        }
    } else {
        handoff
    };
    if let Some((path, content)) = handoff {
        if let Err(e) = fs::write(path, content) {
            eprintln!("Can't write {}: {:#}.", path, e);
        }
    }

    // Not an error exit: titos.sh takes a non-zero exit for a crash and starts Titos again.
    if let Err(e) = save_settings(&context.settings) {
        eprintln!("Can't save settings: {:#}.", e);
    }

    Ok(())
}
