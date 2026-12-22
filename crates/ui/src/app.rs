//! The shell of the apps built on the ui crate (Notes, Calculator, Settings…): what their
//! Kindle and emulator main loops share. An app is a root [`View`] implementing [`App`];
//! its `main` is one call:
//!
//! ```ignore
//! fn main() -> Result<(), Error> {
//!     app::run_kindle(&SPEC, |context, hub| Ok(CalcApp::new(context.fb.rect())))
//! }
//! ```
//!
//! On the Kindle `powerd` keeps the power button, sleep and the frontlight: the shell draws
//! the sleep screen in time, saves at the right moments, follows `/mnt/us` going to the PC
//! and stops the `lipc-wait-event` listeners when it quits. `<ID>_TRACE=1` logs every event
//! with its handling and drawing times. The emulator (feature `emulator`) runs the same app
//! in an SDL window, scripted by `<ID>_SCRIPT` (commands: [`crate::emulator::run_script`]).

use std::collections::VecDeque;
use std::fs::File;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};
use anyhow::{Context as ResultExt, Error};
use crate::battery::{Battery, FakeBattery, KindleBattery};
use crate::color::{BLACK, GRAY07, WHITE};
use crate::context::Context;
use crate::device::{Device, CURRENT_DEVICE};
use crate::font::Fonts;
use crate::framebuffer::{Framebuffer, KindleFramebuffer, UpdateMode};
use crate::frontlight::{Frontlight, LightLevels};
use crate::gesture::gesture_events_into;
use crate::input::{device_events, display_rotate_event, raw_events, DeviceEvent, FingerStatus};
use crate::kindle;
use crate::lightsensor::LightSensor;
use crate::notification::Notification;
use crate::quick_panel;
use crate::widgets::{self, bold, draw_centered, px, sans};
use crate::view::{handle_event, locate_by_id, overlapping_rectangle, process_render_queue, wait_for_all,
                  Bus, Event, Hub, RenderData, RenderQueue, View};

const FB_DEVICE: &str = "/dev/fb0";
/// How long until the next minute starts (and a bit): clock ticks sleep this, so the
/// clock changes with the minute, not up to 59 s after it.
pub fn until_next_minute() -> Duration {
    use chrono::Timelike;
    let now = chrono::Local::now();
    let elapsed = Duration::new(now.second().min(59) as u64, now.nanosecond() % 1_000_000_000);
    Duration::from_secs(60) - elapsed + Duration::from_millis(50)
}
// `kindle::cached_inputs`: the input devices found at the previous start.
const INPUTS_CACHE: &str = "inputs.cache";

/// Whether the apps' screen follows the device turned upside down (and back), as Titos'
/// `rotation-lock` says: not locked, or locked to portrait.
pub fn auto_rotation() -> bool {
    rotation_allowed(rotation_lock().as_deref(), CURRENT_DEVICE.from_canonical(2), false)
}

fn rotation_lock() -> Option<String> {
    widgets::titos_setting(&["reading", "rotation-lock"]).and_then(|v| v.as_str().map(str::to_string))
}

/// Whether the screen turns to rotation `n` (the framebuffer's, 0 to 3) with Titos'
/// `rotation-lock`. Apps are portrait (upright or upside down) unless they turn to
/// landscape too (`landscape`: their `View::might_rotate`), and then only when the
/// rotation isn't locked.
fn rotation_allowed(lock: Option<&str>, n: i8, landscape: bool) -> bool {
    rotation_allowed_on(&CURRENT_DEVICE, lock, n, landscape)
}

// Portrait or landscape by the device's canonical rotation (0: upright portrait), not the
// framebuffer's value: the Voyage is upright at `rotate` 3.
fn rotation_allowed_on(device: &Device, lock: Option<&str>, n: i8, landscape: bool) -> bool {
    let portrait = !device.should_swap_axes(n);
    match lock {
        None => portrait || landscape,
        Some("portrait") => portrait,
        _ => false,
    }
}

/// Whether an app (`landscape`: it turns to landscape too) follows the device to rotation
/// `n`, with Titos' `rotation-lock`. For the apps with a main loop of their own.
pub fn may_turn(n: i8, landscape: bool) -> bool {
    (0..4).contains(&n) && rotation_allowed(rotation_lock().as_deref(), n, landscape)
}

/// Turns the screen to rotation `n` and tells the app its new size.
pub fn turn<A: App>(app: &mut A, n: i8, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> Result<(), Error> {
    let dims = context.fb.set_rotation(n)?;
    let resized = dims != context.display.dims;
    context.display.rotation = n;
    context.display.dims = dims;
    if resized {
        app.resize(rect![0, 0, dims.0 as i32, dims.1 as i32], hub, rq, context);
    }
    rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
    Ok(())
}

/// The rotation an app starts in (the framebuffer's): Titos' (it leaves the framebuffer as it
/// was), if that's upside down; landscape (a book read sideways) gives upright portrait.
pub fn start_rotation(current: i8) -> i8 {
    start_rotation_on(&CURRENT_DEVICE, current)
}

fn start_rotation_on(device: &Device, current: i8) -> i8 {
    if device.to_canonical(current) == 2 { current } else { device.from_canonical(0) }
}

/// The upright portrait rotation of the framebuffer (`rotate` 3 on the Voyage, 0 elsewhere).
pub fn upright_rotation() -> i8 {
    CURRENT_DEVICE.from_canonical(0)
}

/// What happens when `/mnt/us` goes to the PC (USB drive mode).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Userstore {
    /// Nothing of the app is there: it goes on.
    Stay,
    /// Nothing left to do without it: save and quit.
    Quit,
    /// Save, quit and leave `/tmp/<id>_userstore`: the app's launcher waits for `/mnt/us`
    /// to come back and starts it again.
    Restart,
}

/// What the shell needs to know about an app.
#[derive(Debug, Clone)]
pub struct AppSpec {
    /// The app's directory and launcher name (`notes`): `NOTES_TRACE`, `NOTES_SCRIPT`,
    /// `/tmp/notes_userstore`.
    pub id: &'static str,
    /// For people: logs, the emulator's window.
    pub name: &'static str,
    pub userstore: Userstore,
}

impl AppSpec {
    /// `<ID>_<suffix>`: `file-manager`, `TRACE` → `FILE_MANAGER_TRACE`.
    pub fn env(&self, suffix: &str) -> String {
        format!("{}_{}", self.id.to_uppercase().replace('-', "_"), suffix)
    }
}

/// The root view of an app, and what it does at the turning points of its life.
pub trait App: View {
    /// On the sleep screen.
    fn name(&self) -> &str;

    /// Before the app goes: quit from its home button, SIGTERM, `/mnt/us` leaving. Saves.
    fn on_quit(&mut self) {}

    /// Before the Kindle sleeps. Saves, by default as when quitting.
    fn on_sleep(&mut self) {
        self.on_quit();
    }

    /// Back from sleep, before the full redraw.
    fn on_wake(&mut self) {}

    /// The sleep screen, drawn on the whole framebuffer.
    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        render_sleep_screen(fb, fonts, self.name());
    }
}

/// The apps' sleep screen: the name, and how to wake up.
pub fn render_sleep_screen(fb: &mut dyn Framebuffer, fonts: &mut Fonts, name: &str) {
    let rect = fb.rect();
    fb.draw_rectangle(&rect, WHITE);
    let c = rect.center();
    let top = rect![rect.min.x, c.y - px(120.0), rect.max.x, c.y];
    draw_centered(fb, fonts, &bold(98), name, &top, BLACK);
    let bottom = rect![rect.min.x, c.y + px(20.0), rect.max.x, c.y + px(120.0)];
    draw_centered(fb, fonts, &sans(66), "Sleeping — press the power button to wake up", &bottom, GRAY07);
}

/// The context of an app, in the system font the user set for Titos and every app (`font` in
/// Titos' `titos.toml`). Always black on white: dark mode is the reader's alone, an e-ink
/// screen ghosts too much inverted for menus, keyboards and quick redraws.
pub fn build_context(fb: Box<dyn Framebuffer>, battery: Box<dyn Battery>) -> Result<Context, Error> {
    let fonts = Fonts::load_with(widgets::ui_font()).context("can't load fonts")?;
    // Titos' levels (the emulators show them; on the Kindle the Quick Panel reads powerd's).
    let level = |key: &str| widgets::titos_setting(&["light", key]).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)));
    let levels = LightLevels { intensity: level("intensity").unwrap_or(0.0) as f32, warmth: level("warmth").unwrap_or(0.0) as f32 };
    let frontlight = Box::new(levels) as Box<dyn Frontlight>;
    let lightsensor = Box::new(0u16) as Box<dyn LightSensor>;
    Ok(Context::new(fb, fonts, battery, frontlight, lightsensor))
}

pub enum Flow {
    Continue,
    Quit,
}

/// Handles an event the main loop doesn't: quitting, notifications, closing children,
/// opening the Quick Panel (a tap on the status bar or a swipe down from it,
/// [`crate::quick_panel`]), then the app's views.
pub fn dispatch<A: App>(app: &mut A, evt: &Event, hub: &Hub, bus: &mut Bus,
                        rq: &mut RenderQueue, context: &mut Context) -> Flow {
    match evt {
        Event::Quit => {
            app.on_quit();
            return Flow::Quit;
        },
        Event::Notify(msg) => {
            // In the log too: what the user was told, when something went wrong.
            eprintln!("Notify: {}", msg);
            let notif = Notification::new(msg.clone(), hub, rq, context);
            app.children_mut().push(Box::new(notif) as Box<dyn View>);
        },
        Event::Close(id) => {
            if let Some(index) = locate_by_id(app, *id) {
                let rect = overlapping_rectangle(app.child(index));
                rq.add(RenderData::expose(rect, UpdateMode::Gui));
                app.children_mut().remove(index);
            }
        },
        _ => {
            // The calendar's reminders, whatever the app.
            if let Event::ClockTick = evt {
                for msg in crate::reminders::due_messages() {
                    let notif = Notification::sticky(msg, hub, rq, context);
                    app.children_mut().push(Box::new(notif) as Box<dyn View>);
                }
            }
            if !quick_panel::open_in(app, evt, hub, rq, context) {
                handle_event(app, evt, hub, bus, rq, context);
            }
        },
    }
    Flow::Continue
}

/// Forwards every event of `rx` to `tx`, on a thread.
fn forward<T: Send + 'static>(rx: Receiver<T>, tx: &Sender<Event>, wrap: fn(T) -> Event) {
    let tx = tx.clone();
    thread::spawn(move || {
        while let Ok(evt) = rx.recv() {
            if tx.send(wrap(evt)).is_err() {
                break;
            }
        }
    });
}

/// Queues `evt` behind `pending`. A finger's move takes the place of the move of the same
/// finger still waiting at the end of the queue (other fingers' moves between them or not):
/// when the loop is behind (a slow draw), the views get where the finger is, not every
/// point it went through. Never across another kind of event: their order stays. (The
/// gesture recognizer, ahead of the loop, still gets every point.)
fn enqueue(pending: &mut VecDeque<Event>, evt: Event) -> bool {
    if let Event::Device(DeviceEvent::Finger { status: FingerStatus::Motion, id, .. }) = evt {
        for queued in pending.iter_mut().rev() {
            match queued {
                Event::Device(DeviceEvent::Finger { status: FingerStatus::Motion, id: other, .. }) => {
                    if *other == id {
                        *queued = evt;
                        return false;
                    }
                },
                _ => break,
            }
        }
    }
    pending.push_back(evt);
    true
}

/// The next event of the loop: everything that waits in `rx` is taken at once (`enqueue`).
fn next_event(rx: &Receiver<Event>, pending: &mut VecDeque<Event>, dropped: &mut usize) -> Option<Event> {
    if pending.is_empty() {
        pending.push_back(rx.recv().ok()?);
    }
    while let Ok(evt) = rx.try_recv() {
        if !enqueue(pending, evt) {
            *dropped += 1;
        }
    }
    pending.pop_front()
}

/// A `ClockTick` at each minute. The returned sender re-aims it: a tick at once, then at the
/// next minute by the clock. For a wake-up: the wait for the minute doesn't advance while the
/// Kindle is suspended, so the first tick after it came up to a minute late (the clock on
/// the screen, a reminder).
fn clock_ticks(tx: &Sender<Event>) -> Sender<()> {
    let (aim, aimed) = mpsc::channel();
    let tx = tx.clone();
    thread::spawn(move || tick(&tx, &aimed, until_next_minute));
    aim
}

fn tick(tx: &Sender<Event>, aimed: &Receiver<()>, until_next: fn() -> Duration) {
    loop {
        match aimed.recv_timeout(until_next()) {
            // The minute, or a wake-up: a tick now. Several wake-ups waiting are one.
            Err(RecvTimeoutError::Timeout) => (),
            Ok(()) => while aimed.try_recv().is_ok() {},
            // Nobody to re-aim it (the emulator): the minutes only.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(until_next()),
        }
        if tx.send(Event::ClockTick).is_err() {
            break;
        }
    }
}

/// The app on the Kindle, until it quits.
pub fn run_kindle<A, F>(spec: &AppSpec, make: F) -> Result<(), Error>
where A: App, F: FnOnce(&mut Context, &Hub) -> Result<A, Error> {
    let start = Instant::now();
    let trace = std::env::var_os(spec.env("TRACE")).is_some();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    // Before any thread is spawned (see `termination_events`).
    let termination = kindle::termination_events();

    let mut fb = Box::new(KindleFramebuffer::new(FB_DEVICE).context("can't create framebuffer")?) as Box<dyn Framebuffer>;
    // Portrait, upright or upside down as Titos was (custom-mode.sh pauses Amazon's window
    // manager, which turned the framebuffer when the device was turned over).
    let rotation = start_rotation(fb.rotation());
    if fb.rotation() != rotation {
        fb.set_rotation(rotation).context("can't set the rotation")?;
    }
    let battery = match KindleBattery::new() {
        Ok(battery) => Box::new(battery) as Box<dyn Battery>,
        Err(e) => {
            eprintln!("Can't read the battery: {:#}.", e);
            Box::new(FakeBattery::new()) as Box<dyn Battery>
        },
    };
    println!("[{:7.1} ms] framebuffer", ms(start));
    let mut context = build_context(fb, battery).context("can't build context")?;
    context.kindle = true;
    println!("[{:7.1} ms] context (fonts)", ms(start));

    // The power button is left to `powerd`.
    let inputs = kindle::cached_inputs(INPUTS_CACHE);
    println!("[{:7.1} ms] inputs scanned: {:?}", ms(start), inputs);
    let mut paths = Vec::new();
    paths.extend(inputs.touch);
    paths.extend(inputs.buttons);
    let (raw_sender, raw_receiver) = raw_events(paths);
    // Turned upside down, the screen follows (`Event::Device(RotateScreen)` below).
    if let Some(path) = inputs.accelerometer {
        kindle::accelerometer_events(path, raw_sender.clone());
    }
    let (tx, rx) = mpsc::channel();
    // The gestures' thread sends straight into the hub.
    gesture_events_into(device_events(raw_receiver, context.display, context.button_scheme), tx.clone());
    forward(kindle::system_events(), &tx, Event::Device);
    forward(termination, &tx, Event::Device);
    let ticker = clock_ticks(&tx);
    println!("[{:7.1} ms] input and system event threads", ms(start));

    let mut app = make(&mut context, &tx)?;
    println!("[{:7.1} ms] app ready", ms(start));
    let mut rq = RenderQueue::new();
    rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
    let mut updating = Vec::new();
    process_render_queue(&app, &mut rq, &mut context, &mut updating);
    println!("[{:7.1} ms] first screen drawn", ms(start));
    let mut bus = VecDeque::with_capacity(4);
    let mut asleep = false;
    // When powerd was last asked whether the Kindle is really asleep (a touch on the sleep
    // screen): `outOfScreenSaver` can be missed over a long sleep.
    let mut wake_check: Option<Instant> = None;
    // The way the device was last turned while asleep: the screen follows on wake-up.
    let mut turned: Option<i8> = None;
    // The messages that came while asleep: they'd be gone (4 s) before anyone could read them.
    let mut unread: Vec<String> = Vec::new();
    println!("{} is running.", spec.name);

    // What waits behind the event being handled, and how many moves were folded (trace).
    let mut pending = VecDeque::new();
    let mut folded = 0;
    while let Some(evt) = next_event(&rx, &mut pending, &mut folded) {
        let started = Instant::now();
        if trace && folded > 0 {
            eprintln!("    {} finger moves folded, {} events waiting", folded, pending.len());
        }
        folded = 0;
        if trace && !matches!(evt, Event::ClockTick | Event::Device(DeviceEvent::Finger { .. }) | Event::Device(DeviceEvent::UserActivity)) {
            let mut line = format!("{:?}", evt);
            line.truncate(line.char_indices().nth(120).map_or(line.len(), |(i, _)| i));
            eprintln!("[{:9.1} ms] {}", ms(start), line);
        }
        // Awake for a moment behind the sleep screen (an alarm, the charger): the minute ticker
        // is re-aimed, as when waking up (below).
        if let Event::Device(DeviceEvent::WakeupFromSuspend) = evt {
            ticker.send(()).ok();
        }
        match evt {
            Event::Device(DeviceEvent::ScreenSaverOn) => {
                app.on_sleep();
                wait_for_all(&mut updating, &mut context);
                app.render_sleep(context.fb.as_mut(), &mut context.fonts);
                if let Ok(token) = context.fb.update(&context.fb.rect(), UpdateMode::Full) {
                    context.fb.wait(token).ok();
                }
                asleep = true;
            },
            Event::Device(DeviceEvent::ScreenSaverOff) if !asleep => (),
            Event::Device(DeviceEvent::ScreenSaverOff) => {
                asleep = false;
                // The clock and the reminders now, not when the minute that was being
                // waited for before the suspend ends.
                ticker.send(()).ok();
                app.on_wake();
                rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
                if let Some(n) = turned.take() {
                    tx.send(Event::Device(DeviceEvent::RotateScreen(n))).ok();
                }
                for msg in unread.drain(..) {
                    tx.send(Event::Notify(msg)).ok();
                }
            },
            // `/mnt/us` is about to go to the PC.
            Event::Device(DeviceEvent::UserstoreUnavailable) if spec.userstore != Userstore::Stay => {
                app.on_quit();
                if spec.userstore == Userstore::Restart {
                    File::create(format!("/tmp/{}_userstore", spec.id)).ok();
                }
                break;
            },
            Event::Device(DeviceEvent::UserstoreUnavailable) => (),
            Event::Device(DeviceEvent::Terminate) => {
                app.on_quit();
                break;
            },
            // Not asleep: a hand on the sleep screen mustn't hold the suspend back.
            Event::Device(DeviceEvent::UserActivity) => {
                if !asleep {
                    kindle::reset_screensaver_timer();
                }
            },
            // Portrait upside down and back: same size, the app is drawn again; landscape,
            // for the apps that turn to it, after a resize. The touch screen's mirroring
            // and the page turn buttons follow the rotation sent to `device_events`.
            Event::Device(DeviceEvent::RotateScreen(n)) => {
                if asleep {
                    turned = Some(n);
                    continue;
                }
                if !(0..4).contains(&n) || n == context.display.rotation ||
                   !rotation_allowed(rotation_lock().as_deref(), n, app.might_rotate()) {
                    continue;
                }
                wait_for_all(&mut updating, &mut context);
                match turn(&mut app, n, &tx, &mut rq, &mut context) {
                    Ok(()) => { raw_sender.send(display_rotate_event(n)).ok(); },
                    Err(e) => eprintln!("Can't turn the screen: {:#}.", e),
                }
            },
            Event::Device(DeviceEvent::Finger { .. } | DeviceEvent::Button { .. }) if asleep => {
                if wake_check.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                    wake_check = Some(Instant::now());
                    let tx = tx.clone();
                    thread::spawn(move || {
                        if kindle::lipc::powerd_state().as_deref() == Some("active") {
                            println!("powerd is active, the sleep screen still up: waking up.");
                            tx.send(Event::Device(DeviceEvent::ScreenSaverOff)).ok();
                        }
                    });
                }
            },
            Event::Gesture(_) if asleep => (),
            Event::Notify(msg) if asleep => {
                if unread.len() < 4 && !unread.contains(&msg) {
                    unread.push(msg);
                }
            },
            _ => {
                if let Flow::Quit = dispatch(&mut app, &evt, &tx, &mut bus, &mut rq, &mut context) {
                    break;
                }
            },
        }

        let handled = started.elapsed();
        if !asleep {
            process_render_queue(&app, &mut rq, &mut context, &mut updating);
        }
        if trace && started.elapsed() > Duration::from_millis(15) {
            eprintln!("    handled in {:.1} ms, drawn in {:.1} ms", handled.as_secs_f64() * 1000.0,
                      (started.elapsed() - handled).as_secs_f64() * 1000.0);
        }
        while let Some(ce) = bus.pop_front() {
            tx.send(ce).ok();
        }
    }

    wait_for_all(&mut updating, &mut context);
    // What starts next (Titos, the Amazon UI) finds the screen in portrait.
    if CURRENT_DEVICE.should_swap_axes(context.display.rotation) {
        context.fb.set_rotation(upright_rotation()).map_err(|e| eprintln!("Can't turn the screen back: {:#}.", e)).ok();
    }
    // The lipc-wait-event listeners would outlive the app (they ignore SIGTERM).
    kindle::stop_system_events();
    Ok(())
}

/// The app on the PC (SDL2), emulating a Kindle Oasis 3, until its window closes or it
/// quits. Mouse: touch. Typing on the PC keyboard goes to the app as on-screen keys.
/// Page Down / Page Up: the page turn buttons. Escape: back. F12: screenshot.
#[cfg(feature = "emulator")]
pub fn run_emulator<A, F>(spec: &AppSpec, make: F) -> Result<(), Error>
where A: App, F: FnOnce(&mut Context, &Hub) -> Result<A, Error> {
    use sdl2::event::Event as SdlEvent;
    use sdl2::keyboard::{Keycode, Mod};
    use sdl2::render::BlendMode;
    use crate::emulator::{self, button_event, key_event, ScriptCommand, SdlFramebuffer};
    use crate::geom::LinearDir;
    use crate::input::ButtonCode;
    use crate::view::KeyKind;

    let sdl_context = sdl2::init().map_err(Error::msg)?;
    let video_subsystem = sdl_context.video().map_err(Error::msg)?;
    let (width, height) = CURRENT_DEVICE.dims;
    let window = video_subsystem.window(&format!("{} Emulator", spec.name), width, height)
                                .position_centered()
                                .build()?;
    let mut canvas = window.into_canvas().software().build()?;
    canvas.set_blend_mode(BlendMode::Blend);
    video_subsystem.text_input().start();

    let battery = Box::new(FakeBattery::new()) as Box<dyn Battery>;
    let mut context = build_context(Box::new(SdlFramebuffer::new(canvas)), battery)?;

    let (tx, rx) = mpsc::channel();
    let (ty, ry) = mpsc::channel();
    gesture_events_into(ry, tx.clone());
    clock_ticks(&tx);

    let (script_tx, script_rx) = mpsc::channel::<ScriptCommand>();
    if let Ok(script) = std::env::var(spec.env("SCRIPT")) {
        let tx = tx.clone();
        thread::spawn(move || emulator::run_script(&script, &tx, &script_tx));
    }

    let mut app = make(&mut context, &tx)?;
    let mut rq = RenderQueue::new();
    rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
    let mut updating = Vec::new();
    let mut bus = VecDeque::with_capacity(4);
    println!("{} ({}).", spec.name, CURRENT_DEVICE.model);

    'outer: loop {
        while let Ok(cmd) = script_rx.try_recv() {
            match cmd {
                ScriptCommand::Shot(name) => {
                    if let Err(e) = context.fb.save(&name) {
                        eprintln!("Can't save {}: {:#}.", name, e);
                    }
                },
                ScriptCommand::Quit => { tx.send(Event::Quit).ok(); },
            }
        }

        let mut event_pump = sdl_context.event_pump().map_err(Error::msg)?;
        while let Some(sdl_evt) = event_pump.poll_event() {
            match sdl_evt {
                SdlEvent::Quit { .. } => {
                    app.on_quit();
                    break 'outer;
                },
                SdlEvent::KeyDown { keycode: Some(key), keymod, .. } => {
                    let plain = keymod & !(Mod::NUMMOD | Mod::CAPSMOD) == Mod::NOMOD;
                    let evt = match key {
                        Keycode::Escape => Some(Event::Back),
                        Keycode::PageDown => Some(button_event(ButtonCode::Forward)),
                        Keycode::PageUp => Some(button_event(ButtonCode::Backward)),
                        Keycode::Return | Keycode::KpEnter => Some(key_event(KeyKind::Return)),
                        Keycode::Backspace => Some(key_event(KeyKind::Delete(LinearDir::Backward))),
                        Keycode::Delete => Some(key_event(KeyKind::Delete(LinearDir::Forward))),
                        Keycode::Left => Some(key_event(KeyKind::Move(LinearDir::Backward))),
                        Keycode::Right => Some(key_event(KeyKind::Move(LinearDir::Forward))),
                        Keycode::F12 if plain => {
                            let name = chrono::Local::now().format("screenshot-%Y%m%d_%H%M%S.png").to_string();
                            context.fb.save(&name).ok();
                            None
                        },
                        _ => None,
                    };
                    if let Some(evt) = evt {
                        tx.send(evt).ok();
                    }
                },
                SdlEvent::TextInput { ref text, .. } => {
                    for c in text.chars() {
                        tx.send(key_event(KeyKind::Output(c))).ok();
                    }
                },
                _ => {
                    if let Some(evt) = emulator::device_event(&sdl_evt) {
                        ty.send(evt).ok();
                    }
                },
            }
        }

        while let Ok(evt) = rx.recv_timeout(Duration::from_millis(20)) {
            emulator::set_idle(false);
            // `rotate N` in a script: as on the Kindle, without the lock.
            if let Event::Device(DeviceEvent::RotateScreen(n)) = evt {
                if (0..4).contains(&n) && n != context.display.rotation && rotation_allowed(None, n, app.might_rotate()) {
                    wait_for_all(&mut updating, &mut context);
                    turn(&mut app, n, &tx, &mut rq, &mut context).map_err(|e| eprintln!("Can't turn the screen: {:#}.", e)).ok();
                    process_render_queue(&app, &mut rq, &mut context, &mut updating);
                }
                continue;
            }
            if let Flow::Quit = dispatch(&mut app, &evt, &tx, &mut bus, &mut rq, &mut context) {
                break 'outer;
            }
            process_render_queue(&app, &mut rq, &mut context, &mut updating);
            while let Some(ce) = bus.pop_front() {
                tx.send(ce).ok();
            }
        }
        process_render_queue(&app, &mut rq, &mut context, &mut updating);
        emulator::set_idle(true);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gesture::GestureEvent;

    // Canonical rotations (0: upright portrait), written to each device's framebuffer values.
    fn devices() -> [Device; 2] {
        [Device::kindle_oasis_3(), Device::kindle_voyage()]
    }

    #[test]
    fn rotation_lock() {
        for d in devices() {
            let allowed = |lock, n, landscape| rotation_allowed_on(&d, lock, d.from_canonical(n), landscape);
            assert!(allowed(None, 0, false));
            assert!(allowed(None, 2, false));
            assert!(allowed(Some("portrait"), 2, true));
            assert!(!allowed(Some("current"), 2, false));
            assert!(!allowed(Some("landscape"), 2, false));
            // Landscape: only the apps that turn to it, unlocked.
            assert!(!allowed(None, 1, false));
            assert!(allowed(None, 3, true));
            assert!(!allowed(Some("portrait"), 1, true));
            assert!(!allowed(Some("landscape"), 1, true));
        }
        // The Voyage's upright portrait is `rotate` 3, its `rotate` 0 landscape.
        let kv = Device::kindle_voyage();
        assert!(rotation_allowed_on(&kv, None, 3, false));
        assert!(!rotation_allowed_on(&kv, None, 0, false));
    }

    fn moved(id: i32, x: i32) -> Event {
        Event::Device(DeviceEvent::Finger { id, time: 0.0, status: FingerStatus::Motion, position: pt!(x, 0) })
    }

    fn summary(pending: &VecDeque<Event>) -> Vec<String> {
        pending.iter().map(|e| match e {
            Event::Device(DeviceEvent::Finger { id, status, position, .. }) => format!("{} {:?} {}", id, status, position.x),
            Event::Gesture(_) => "gesture".to_string(),
            other => format!("{:?}", other),
        }).collect()
    }

    // Only the last waiting move of each finger is kept, in its place; a move never jumps
    // over a lift, a landing or a gesture.
    #[test]
    fn waiting_moves_are_folded() {
        let (tx, rx) = mpsc::channel();
        let up = Event::Device(DeviceEvent::Finger { id: 0, time: 0.0, status: FingerStatus::Up, position: pt!(30, 0) });
        for evt in [moved(0, 10), moved(1, 100), moved(0, 20), moved(1, 110), moved(0, 30), up,
                    Event::Gesture(GestureEvent::Tap(pt!(30, 0))), moved(1, 120), Event::ClockTick, moved(1, 130), moved(1, 140)] {
            tx.send(evt).unwrap();
        }
        let (mut pending, mut dropped) = (VecDeque::new(), 0);
        let first = next_event(&rx, &mut pending, &mut dropped).unwrap();
        pending.push_front(first);
        assert_eq!(summary(&pending), ["0 Motion 30", "1 Motion 110", "0 Up 30", "gesture", "1 Motion 120", "ClockTick", "1 Motion 140"]);
        assert_eq!(dropped, 4);
        // Nothing waiting: the loop blocks on the channel, and ends with it.
        pending.clear();
        tx.send(moved(0, 1)).unwrap();
        assert!(next_event(&rx, &mut pending, &mut dropped).is_some());
        drop(tx);
        assert!(next_event(&rx, &mut pending, &mut dropped).is_none());
    }

    // The ticker waits for the minute (here: far away), but ticks at once when re-aimed,
    // once for several wake-ups; left alone it ticks at each "minute".
    #[test]
    fn ticker_re_aims() {
        let (tx, rx) = mpsc::channel();
        let (aim, aimed) = mpsc::channel();
        thread::spawn(move || tick(&tx, &aimed, || Duration::from_secs(30)));
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());
        aim.send(()).unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Event::ClockTick)));
        assert!(rx.recv_timeout(Duration::from_millis(150)).is_err());

        let (tx, rx) = mpsc::channel();
        let (_aim, aimed) = mpsc::channel();
        thread::spawn(move || tick(&tx, &aimed, || Duration::from_millis(20)));
        for _ in 0..3 {
            assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Event::ClockTick)));
        }
    }

    #[test]
    fn starts_portrait() {
        for d in devices() {
            let start = |n| d.to_canonical(start_rotation_on(&d, d.from_canonical(n)));
            assert_eq!(start(0), 0);
            assert_eq!(start(2), 2);
            assert_eq!(start(1), 0);
            assert_eq!(start(3), 0);
        }
        let kv = Device::kindle_voyage();
        assert_eq!((0..4).map(|n| start_rotation_on(&kv, n)).collect::<Vec<_>>(), [3, 1, 3, 3]);
        assert_eq!((0..4).map(|n| start_rotation_on(&Device::kindle_oasis_3(), n)).collect::<Vec<_>>(), [0, 0, 2, 0]);
    }
}
