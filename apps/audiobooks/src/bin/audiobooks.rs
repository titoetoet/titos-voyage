//! Audiobooks on a jailbroken Kindle Oasis 3, started by `audiobooks.sh`.
//! `powerd` keeps the power button, sleep and the frontlight. The library is in the
//! working directory (`/var/local/audiobooks`), the audio files under `/mnt/us`.
//!
//! Background playback (`AUDIOBOOKS_BACKGROUND=1`, set by `audiobooks.sh` when Titos is there
//! to come back): Home while playing leaves the screen and the input to Titos but keeps the
//! process and the sound going. `BACKGROUND_MARKER` exists meanwhile (`audiobooks.sh` returns,
//! Titos starts again); `audiobooks.sh` creates `FOREGROUND_MARKER` to get the screen back.
//! In the background it quits, saved, as soon as the playback stops (end of the book, sleep
//! timer, paused from a Quick Panel for half an hour), the Kindle goes to sleep or `/mnt/us`
//! goes to the PC. Paused from a Quick Panel (the control channel, `widgets::now_playing_command`)
//! it stays, to be played again.
//!
//! `--open <path>`: opens the book that has this audio file (imported alone if none has it)
//! and plays it from there.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use ui::anyhow::{Context as ResultExt, Error};
use ui::app::{self, App, AppSpec, Userstore};
use ui::battery::{Battery, FakeBattery, KindleBattery};
use ui::context::Context;
use ui::framebuffer::{Framebuffer, KindleFramebuffer, UpdateMode};
use ui::gesture::gesture_events;
use ui::input::{device_events, display_rotate_event, raw_events, DeviceEvent};
use ui::kindle;
use ui::view::{process_render_queue, wait_for_all, Bus, Event, Hub, RenderData, RenderQueue, View};
use std::path::PathBuf;
use audiobooks::app::AudiobooksApp;
use audiobooks::library::Library;

// `run_kindle`'s loop, plus the background playback (not in ui crate's shell).
// `userstore`: `audiobooks.sh` waits for `/mnt/us` to come back from the PC when
// `/tmp/audiobooks_userstore` exists.
const SPEC: AppSpec = AppSpec { id: "audiobooks", name: "Audiobooks", userstore: Userstore::Restart };
const FB_DEVICE: &str = "/dev/fb0";
const BACKGROUND_MARKER: &str = "/tmp/audiobooks_background";
const FOREGROUND_MARKER: &str = "/tmp/audiobooks_foreground";

// `kindle::cached_inputs`: the input devices found at the previous start.
const INPUTS_CACHE: &str = "inputs.cache";

enum Flow {
    Continue,
    Quit,
    /// Leave the screen, go on playing (only when `background_allowed`).
    Background,
}

/// `app::dispatch`, but the `Quit` sent by Home while playing means the background.
fn dispatch(app: &mut AudiobooksApp, evt: &Event, hub: &Hub, bus: &mut Bus,
            rq: &mut RenderQueue, context: &mut Context) -> Flow {
    if let Event::Quit = evt {
        if app.take_background_request() {
            return Flow::Background;
        }
    }
    match app::dispatch(app, evt, hub, bus, rq, context) {
        app::Flow::Quit => Flow::Quit,
        app::Flow::Continue => Flow::Continue,
    }
}

/// `--open <path>`: the book of this audio file (File Manager hands .mp3, .m4b… over this way).
fn open_arg() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--open" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

pub fn main() -> Result<(), Error> {
    // No exclusive grab of the touchscreen (crates/platform, input.rs): playing in the
    // background keeps this process and its input thread alive while Titos is in front, and a
    // grab would take every touch from Titos. Set before any thread starts.
    std::env::set_var(ui::input::NO_GRAB_ENV, "1");
    let start = Instant::now();
    // AUDIOBOOKS_TRACE=1 (in config.sh): log every event with its handling and drawing times.
    let trace = std::env::var_os(SPEC.env("TRACE")).is_some();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    // Before any thread is spawned (see `termination_events`).
    let termination = kindle::termination_events();

    let mut fb = Box::new(KindleFramebuffer::new(FB_DEVICE).context("can't create framebuffer")?) as Box<dyn Framebuffer>;
    // Portrait, upright or upside down as Titos was, like the other apps (`ui::app`).
    let rotation = app::start_rotation(fb.rotation());
    if fb.rotation() != rotation {
        fb.set_rotation(rotation).context("can't set the rotation")?;
    }
    let data = std::env::var_os("AUDIOBOOKS_DATA").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let root = std::env::var_os("AUDIOBOOKS_ROOT").map_or_else(|| PathBuf::from("/mnt/us"), PathBuf::from);
    let battery = match KindleBattery::new() {
        Ok(battery) => Box::new(battery) as Box<dyn Battery>,
        Err(e) => {
            eprintln!("Can't read the battery: {:#}.", e);
            Box::new(FakeBattery::new()) as Box<dyn Battery>
        },
    };
    println!("[{:7.1} ms] framebuffer", ms(start));
    let mut context = app::build_context(fb, battery).context("can't build context")?;
    context.kindle = true;
    println!("[{:7.1} ms] context (fonts)", ms(start));
    let library = Library::load(&data);
    println!("[{:7.1} ms] library: {} books", ms(start), library.data.books.len());

    // The power button is left to `powerd`.
    let inputs = kindle::cached_inputs(INPUTS_CACHE);
    println!("[{:7.1} ms] inputs scanned: {:?}", ms(start), inputs);
    let mut paths = Vec::new();
    paths.extend(inputs.touch);
    paths.extend(inputs.buttons);
    let (raw_sender, raw_receiver) = raw_events(paths);
    // Turned upside down, the screen follows (`RotateScreen` below), as in the other apps.
    if let Some(path) = inputs.accelerometer {
        kindle::accelerometer_events(path, raw_sender.clone());
    }
    let touch_screen = gesture_events(device_events(raw_receiver, context.display, context.button_scheme));
    let system = kindle::system_events();
    println!("[{:7.1} ms] input and system event threads", ms(start));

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
    let tx4 = tx.clone();
    thread::spawn(move || {
        while let Ok(evt) = termination.recv() {
            tx4.send(Event::Device(evt)).ok();
        }
    });
    let tx5 = tx.clone();
    thread::spawn(move || loop {
        thread::sleep(ui::app::until_next_minute());
        tx5.send(Event::ClockTick).ok();
    });

    let mut rq = RenderQueue::new();
    let mut app = AudiobooksApp::new(library, &root, &tx, &mut context);
    app.background_allowed = std::env::var_os("AUDIOBOOKS_BACKGROUND").is_some_and(|v| v == "1");
    if let Some(path) = open_arg() {
        app.open_path(&path, &tx, &mut rq);
    }
    rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
    let mut updating = Vec::new();
    process_render_queue(&app, &mut rq, &mut context, &mut updating);
    println!("[{:7.1} ms] first screen drawn", ms(start));
    let mut bus = VecDeque::with_capacity(4);
    let mut asleep = false;
    // When powerd was last asked whether the Kindle is really asleep (a touch on the sleep
    // screen): `outOfScreenSaver` can be missed over a long sleep (as in `ui::app`).
    let mut wake_check: Option<Instant> = None;
    // The way the device was last turned while asleep: the screen follows on wake-up.
    let mut turned: Option<i8> = None;
    // The messages that came while asleep: they'd be gone before anyone could read them.
    let mut unread: Vec<String> = Vec::new();
    let mut background = false;
    println!("Audiobooks is running, library in {}.", data.display());

    loop {
        // No polling, in the background either: `audiobooks.sh` writes `foreground` to the
        // control channel after creating `FOREGROUND_MARKER`, which wakes this; the minute's
        // `ClockTick` checks how long a Quick Panel's pause has lasted.
        let Ok(evt) = rx.recv() else { break };
        // Opened again from Titos: the screen is ours again (Titos may have turned it).
        if background && Path::new(FOREGROUND_MARKER).exists() {
            fs::remove_file(FOREGROUND_MARKER).ok();
            background = false;
            ui::input::pause_input(false);
            app.set_background(false);
            // Upright, or upside down as Titos left it; never landscape.
            let n = app::start_rotation(context.fb.rotation());
            match context.fb.set_rotation(n) {
                Ok(dims) => {
                    context.display.rotation = n;
                    context.display.dims = dims;
                    raw_sender.send(display_rotate_event(n)).ok();
                },
                Err(e) => eprintln!("Can't set the rotation: {:#}.", e),
            }
            tx.send(Event::ClockTick).ok();
            rq = RenderQueue::new();
            rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
            process_render_queue(&app, &mut rq, &mut context, &mut updating);
            fs::remove_file(BACKGROUND_MARKER).ok();
            println!("In the foreground again.");
        }
        let started = Instant::now();
        if trace && !matches!(evt, Event::ClockTick | Event::Device(DeviceEvent::Finger { .. }) | Event::Device(DeviceEvent::UserActivity)) {
            let mut line = format!("{:?}", evt);
            line.truncate(line.char_indices().nth(120).map_or(line.len(), |(i, _)| i));
            eprintln!("[{:9.1} ms] {}", ms(start), line);
        }
        match evt {
            // In the background: Titos has the screen and the input; quit once it's silent.
            Event::Device(DeviceEvent::ScreenSaverOn | DeviceEvent::UserstoreUnavailable) if background => {
                app.pause();
                break;
            },
            Event::Gesture(_) | Event::Back | Event::Notify(_) if background => (),
            Event::Device(DeviceEvent::Finger { .. } | DeviceEvent::Button { .. }) if background => (),
            // Titos has the screen: it turns it.
            Event::Device(DeviceEvent::RotateScreen(_)) if background => (),
            Event::Device(DeviceEvent::RotateScreen(n)) if asleep => turned = Some(n),
            Event::Device(DeviceEvent::RotateScreen(n)) => {
                if n != context.display.rotation && app::may_turn(n, app.might_rotate()) {
                    wait_for_all(&mut updating, &mut context);
                    match app::turn(&mut app, n, &tx, &mut rq, &mut context) {
                        Ok(()) => { raw_sender.send(display_rotate_event(n)).ok(); },
                        Err(e) => eprintln!("Can't turn the screen: {:#}.", e),
                    }
                }
            },
            // The minute, in the background: the sleep timer and the pause limit, but not the
            // calendar's reminders (`dispatch`), which Titos, in front, shows: taken here,
            // they'd be lost with the hidden screen.
            Event::ClockTick if background => {
                app.handle_event(&evt, &tx, &mut bus, &mut rq, &mut context);
            },
            // The Kindle suspends: the playback would stop anyway.
            Event::Device(DeviceEvent::ScreenSaverOn) => {
                app.pause();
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
                if let Some(n) = turned.take() {
                    tx.send(Event::Device(DeviceEvent::RotateScreen(n))).ok();
                }
                rq.add(RenderData::new(app.id(), *app.rect(), UpdateMode::Full));
                for msg in unread.drain(..) {
                    tx.send(Event::Notify(msg)).ok();
                }
            },
            // `/mnt/us` is about to go to the PC: save and quit.
            Event::Device(DeviceEvent::UserstoreUnavailable) => {
                app.pause();
                File::create(format!("/tmp/{}_userstore", SPEC.id)).ok();
                break;
            },
            Event::Device(DeviceEvent::Terminate) => {
                app.pause();
                break;
            },
            // Not asleep: a hand on the sleep screen mustn't hold the suspend back.
            Event::Device(DeviceEvent::UserActivity) => {
                if !asleep {
                    kindle::reset_screensaver_timer();
                }
            },
            // Asleep: nothing from the screen or the page buttons (a press in a bag skipped
            // 30 s). Someone trying: if powerd is awake, the wake-up was missed.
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
            _ => match dispatch(&mut app, &evt, &tx, &mut bus, &mut rq, &mut context) {
                Flow::Quit => break,
                Flow::Background => {
                    wait_for_all(&mut updating, &mut context);
                    background = true;
                    // Titos has the touchscreen: its touches no longer wake this process.
                    ui::input::pause_input(true);
                    app.set_background(true);
                    fs::remove_file(FOREGROUND_MARKER).ok();
                    File::create(BACKGROUND_MARKER).ok();
                    println!("Playing in the background.");
                },
                Flow::Continue => (),
            },
        }
        // Stopped while in the background (end of the book, sleep timer, error, paused from
        // the Quick Panel for too long): done.
        if background && app.done_in_background() {
            app.pause();
            break;
        }

        let handled = started.elapsed();
        if background {
            rq = RenderQueue::new();
        } else if !asleep {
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
    app.set_background(false);
    app.stop_publishing();
    fs::remove_file(BACKGROUND_MARKER).ok();
    fs::remove_file(FOREGROUND_MARKER).ok();
    // The lipc-wait-event listeners would outlive Audiobooks (they ignore SIGTERM).
    kindle::stop_system_events();
    Ok(())
}
