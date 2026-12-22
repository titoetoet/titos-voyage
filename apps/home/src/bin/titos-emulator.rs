#[path = "../open_path.rs"]
mod open_path;

use std::thread;
use std::sync::mpsc;
use std::collections::VecDeque;
use std::time::Duration;
use home::anyhow::{Error, Context as ResultExt};
use home::chrono::Local;
use sdl2::event::Event as SdlEvent;
use sdl2::keyboard::{Scancode, Keycode, Mod};
use sdl2::render::BlendMode;
use sdl2::mouse::MouseState;
use home::framebuffer::{Framebuffer, UpdateMode};
use home::emulator::{self, SdlFramebuffer, ScriptCommand};
use home::input::{DeviceEvent, ButtonCode, ButtonStatus};
use home::document::sys_info_as_html;
use home::view::{View, Event, ViewId, EntryId, EntryKind};
use home::view::{process_render_queue, wait_for_all, handle_event, RenderQueue, RenderData};
use home::view::home::{Home, Action as HomeAction};
use home::view::home::feeds::FeedsAction;
use home::view::reader::{self, Reader};
use home::view::search::SearchView;
use home::view::notification::Notification;
use home::view::dialog::Dialog;
use home::view::frontlight::FrontlightWindow;
use home::view::menu::{Menu, MenuKind};
use home::view::intermission::Intermission;
use home::view::common::{locate, locate_by_id, transfer_notifications, overlapping_rectangle};
use home::view::common::toggle_input_history_menu;

use home::settings::{IntermKind, load_settings, save_settings};
use home::geom::{Rectangle, Axis};
use home::gesture::{GestureEvent, gesture_events};
use home::touch_lock;
use home::device::CURRENT_DEVICE;
use home::battery::{Battery, FakeBattery};
use home::frontlight::{Frontlight, LightLevels};
use home::lightsensor::LightSensor;
use home::library::Library;
use home::font::Fonts;
use home::context::Context;
use home::pt;

pub const APP_NAME: &str = "Titos";
// Upright portrait, in the emulated model's framebuffer rotation (`rotate` 3 on the Voyage).
fn default_rotation() -> i8 {
    CURRENT_DEVICE.startup_rotation()
}


pub fn build_context(fb: Box<dyn Framebuffer>) -> Result<Context, Error> {
    let mut settings = load_settings()?;
    if settings.selected_library >= settings.libraries.len() {
        settings.selected_library = 0;
    }
    let library_settings = &settings.libraries[settings.selected_library];
    let library = Library::new(&library_settings.path, library_settings.mode)?;

    let battery = Box::new(FakeBattery::new()) as Box<dyn Battery>;
    let frontlight = Box::new(LightLevels::default()) as Box<dyn Frontlight>;
    let lightsensor = Box::new(0u16) as Box<dyn LightSensor>;
    let fonts = Fonts::load_with(home::font::UiFont::from_key(&settings.ui_font))?;

    Ok(Context::new(fb, library, settings,
                    fonts, battery, frontlight, lightsensor))
}

#[inline]
fn seconds(timestamp: u32) -> f64 {
    timestamp as f64 / 1000.0
}

fn code_from_key(key: Scancode) -> Option<ButtonCode> {
    match key {
        Scancode::B => Some(ButtonCode::Backward),
        Scancode::F => Some(ButtonCode::Forward),
        Scancode::P => Some(ButtonCode::Power),
        Scancode::L => Some(ButtonCode::Light),
        Scancode::H => Some(ButtonCode::Home),
        Scancode::E => Some(ButtonCode::Erase),
        Scancode::G => Some(ButtonCode::Highlight),
        _ => None,
    }
}

fn main() -> Result<(), Error> {
    let sdl_context = sdl2::init().unwrap();
    let video_subsystem = sdl_context.video().unwrap();
    let (width, height) = CURRENT_DEVICE.dims;
    let window = video_subsystem
                 .window("Titos Emulator", width, height)
                 .position_centered()
                 .build()
                 .unwrap();

    let mut fb = window.into_canvas().software().build().unwrap();
    fb.set_blend_mode(BlendMode::Blend);

    let mut context = build_context(Box::new(SdlFramebuffer::new(fb)))?;


    let (tx, rx) = mpsc::channel();
    let (ty, ry) = mpsc::channel();
    let touch_screen = gesture_events(ry);

    let tx2 = tx.clone();
    thread::spawn(move || {
        while let Ok(evt) = touch_screen.recv() {
            tx2.send(evt).ok();
        }
    });

    let tx3 = tx.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(ui::app::until_next_minute());
            tx3.send(Event::ClockTick).ok();
        }
    });

    let mut history: Vec<Box<dyn View>> = Vec::new();
    let mut rq = RenderQueue::new();
    // `TITOS_HANDOFF=<file>` (a hand-off for Titos) or `--open <book>`: as on the Kindle
    // (`app.rs`), read before Home is made, which draws nothing under the book.
    let requested = open_path::take_requested(&mut context);
    let mut home_unbuilt = matches!(requested, Some(Ok(_)));
    let mut view: Box<dyn View> = Box::new(if home_unbuilt {
        Home::behind_book(context.fb.rect(), &tx, &mut context)?
    } else {
        Home::new(context.fb.rect(), &tx, &mut rq, &mut context)?
    });
    open_path::send_requested(requested, &tx);

    // As on the Kindle (`app.rs`): Home first, the import on its own thread.
    if context.settings.import.startup_trigger || context.library.db_set_aside {
        home::view::home::import_in_background(&tx, &context);
    }

    let mut updating = Vec::new();
    home::night_schedule::update(&mut context, &tx);

    if context.settings.frontlight {
        let levels = context.settings.frontlight_levels;
        context.frontlight.set_intensity(levels.intensity);
        context.frontlight.set_warmth(levels.warmth);
    } else {
        context.frontlight.set_warmth(0.0);
        context.frontlight.set_intensity(0.0);
    }

    println!("{} is emulating a {}.", APP_NAME,
                                            CURRENT_DEVICE.model);
    println!("The framebuffer resolution is {} by {}.", context.fb.rect().width(),
                                                        context.fb.rect().height());

    let mut bus = VecDeque::with_capacity(4);
    for msg in home::view::home::startup_notices(&context) {
        tx.send(Event::Notify(msg)).ok();
    }

    // Scripted session, for checking the UI without a mouse:
    // (commands: home::emulator) TITOS_SCRIPT="wait 2; tap 600 900; swipe 900 1100 300 1100; drag 200 300 800 300; button forward; shot home.png; quit"
    let (script_tx, script_rx) = mpsc::channel::<ScriptCommand>();
    if let Ok(script) = std::env::var("TITOS_SCRIPT") {
        let tx4 = tx.clone();
        thread::spawn(move || emulator::run_script(&script, &tx4, &script_tx));
    }

    'outer: loop {
        while let Ok(cmd) = script_rx.try_recv() {
            match cmd {
                ScriptCommand::Shot(name) => {
                    if let Err(e) = context.fb.save(&name) {
                        eprintln!("Can't save {}: {:#}.", name, e);
                    }
                },
                ScriptCommand::Quit => {
                    tx.send(Event::Select(EntryId::Quit)).ok();
                },
            }
        }
        let mut event_pump = sdl_context.event_pump().unwrap();
        while let Some(sdl_evt) = event_pump.poll_event() {
            match sdl_evt {
                SdlEvent::Quit { .. } |
                SdlEvent::KeyDown { keycode: Some(Keycode::Escape), keymod: Mod::NOMOD, .. } => {
                    view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                    while let Some(mut view) = history.pop() {
                        view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                    }
                    break 'outer;
                },
                SdlEvent::KeyUp { scancode: Some(scancode), keymod: Mod::NOMOD, timestamp, .. } => {
                    if let Some(code) = code_from_key(scancode) {
                        ty.send(DeviceEvent::Button {
                            time: seconds(timestamp),
                            code,
                            status: ButtonStatus::Released,
                        }).ok();
                    }
                },
                SdlEvent::KeyDown { scancode: Some(scancode), keymod, timestamp, repeat, .. } => {
                    match keymod {
                        Mod::NOMOD => {
                            match scancode {
                                Scancode::LeftBracket => {
                                    let rot = (3 + context.display.rotation) % 4;
                                    ty.send(DeviceEvent::RotateScreen(rot)).ok();
                                },
                                Scancode::RightBracket => {
                                    let rot = (5 + context.display.rotation) % 4;
                                    ty.send(DeviceEvent::RotateScreen(rot)).ok();
                                },
                                Scancode::S => {
                                    tx.send(Event::Select(EntryId::TakeScreenshot)).ok();
                                },
                                Scancode::B | Scancode::F | Scancode::P | Scancode::L | Scancode::H |
                                    Scancode::E | Scancode::G => {
                                    if let Some(code) = code_from_key(scancode) {
                                        let status = if repeat {
                                            ButtonStatus::Repeated
                                        } else {
                                            ButtonStatus::Pressed
                                        };
                                        ty.send(DeviceEvent::Button {
                                            time: seconds(timestamp),
                                            code,
                                            status,
                                        }).ok();
                                    }
                                },
                                Scancode::I | Scancode::O => {
                                    let mouse_state = MouseState::new(&event_pump);
                                    let x = mouse_state.x() as i32;
                                    let y = mouse_state.y() as i32;
                                    let center = pt!(x, y);
                                    if scancode == Scancode::I {
                                        tx.send(Event::Gesture(GestureEvent::Spread { center,
                                                                                      factor: 2.0,
                                                                                      axis: Axis::Diagonal })).ok();
                                    } else {
                                        tx.send(Event::Gesture(GestureEvent::Pinch { center,
                                                                                     factor: 0.5,
                                                                                     axis: Axis::Diagonal })).ok();
                                    }
                                },
                                _ => (),
                            }
                        },
                        Mod::LSHIFTMOD | Mod::RSHIFTMOD => {
                            match scancode {
                                Scancode::S | Scancode::P | Scancode::C => {
                                    if let Some(index) = locate::<Intermission>(view.as_ref()) {
                                        let rect = *view.child(index).rect();
                                        view.children_mut().remove(index);
                                        rq.add(RenderData::expose(rect, UpdateMode::Full));
                                    } else {
                                        view.handle_event(&Event::Suspend, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                                        let kind = match scancode {
                                            Scancode::S => IntermKind::Suspend,
                                            Scancode::P => IntermKind::PowerOff,
                                            _ => unreachable!(),
                                        };
                                        let interm = Intermission::new(context.fb.rect(), kind, &context);
                                        rq.add(RenderData::new(interm.id(), *interm.rect(), UpdateMode::Full));
                                        view.children_mut().push(Box::new(interm) as Box<dyn View>);
                                    }
                                },
                                _ => (),
                            }
                        },
                        _ => (),
                    }
                },
                _ => {
                    if let Some(dev_evt) = emulator::device_event(&sdl_evt) {
                        ty.send(dev_evt).ok();
                    }
                },
            }
        }

        while let Ok(evt) = rx.recv_timeout(Duration::from_millis(20)) {
            emulator::set_idle(false);
            // The touch lock (`home::touch_lock`): the mouse and the script's touches go nowhere.
            if touch_lock::swallows(&evt, touch_lock::locked()) {
                println!("Touch locked: {:?} ignored.", evt);
                continue;
            }
            if let Event::ClockTick = evt {
                home::warmth_schedule::update(&mut context);
                home::night_schedule::update(&mut context, &tx);
            }
            match evt {
                Event::ToggleTouchLock | Event::SetTouchLock(_) | Event::Select(EntryId::LockTouch) => {
                    if let Some(msg) = touch_lock::set(touch_lock::requested(&evt).unwrap_or(false)) {
                        handle_event(view.as_mut(), &Event::SetTouchLock(touch_lock::locked()), &tx, &mut bus, &mut rq, &mut context);
                        if touch_lock::locked() {
                            if let Some(rect) = touch_lock::close_transient(view.as_mut()) {
                                rq.add(RenderData::expose(rect, UpdateMode::Gui));
                            }
                        }
                        tx.send(Event::Notify(msg.to_string())).ok();
                    }
                },
                Event::Open(info) => {
                    let rotation = context.display.rotation;
                    if let Some(n) = info.reader.as_ref()
                                         .and_then(|r| r.rotation.map(|n| CURRENT_DEVICE.from_canonical(n))) {
                        if n != rotation {
                            if let Ok(dims) = context.fb.set_rotation(n) {
                                context.display.rotation = n;
                                context.display.dims = dims;
                            }
                        }
                    }
                    let failure = home::library::cant_open_message(&context.library.home, &info);
                    context.library.note_open(&info.file.path, info.reader.is_some());
                    let inverted = context.fb.inverted();
                    context.fb.set_inverted(context.settings.inverted);
                    if let Some(r) = Reader::new(context.fb.rect(), *info, &tx, &mut context) {
                        home_unbuilt = false;
                        let mut next_view = Box::new(r) as Box<dyn View>;
                        transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                        history.push(view as Box<dyn View>);
                        view = next_view;
                    } else {
                        if context.display.rotation != rotation {
                            if let Ok(dims) = context.fb.set_rotation(rotation) {
                                context.display.rotation = rotation;
                                context.display.dims = dims;
                            }
                        }
                        context.fb.set_inverted(inverted);
                        if std::mem::take(&mut home_unbuilt) {
                            view.handle_event(&Event::Reseed, &tx, &mut bus, &mut rq, &mut context);
                            rq.add(RenderData::new(view.id(), *view.rect(), UpdateMode::Full));
                        }
                        eprintln!("{}", failure);
                        let notif = Notification::new(failure, &tx, &mut rq, &mut context);
                        view.children_mut().push(Box::new(notif) as Box<dyn View>);
                    }
                },
                Event::OpenSearch(ref query) => {
                    view.children_mut().retain(|child| !child.is::<Menu>());
                    let mut next_view = Box::new(SearchView::new(context.fb.rect(), query, &tx, &mut context)) as Box<dyn View>;
                    transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                    history.push(view as Box<dyn View>);
                    view = next_view;
                    // It paints itself whole: nothing of the screen below stays.
                    rq.add(RenderData::new(view.id(), context.fb.rect(), UpdateMode::Gui));
                },
                // On the Kindle, Titos quits for the app and starts again after it (`app.rs`):
                // here Home only writes down where it is, as it does there, for the next run.
                Event::Select(EntryId::LaunchApp(ref name)) => {
                    let home = view.downcast_ref::<Home>()
                                   .or_else(|| history.first().and_then(|view| view.downcast_ref::<Home>()));
                    if let Some(home) = home {
                        home.save_resume_state();
                    }
                    eprintln!("Hand-off: {}", name);
                    let notif = Notification::new("Apps run on the Kindle only.".to_string(), &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                },
                // On the Kindle, Titos hands the note to Notes (`app.rs`).
                Event::Select(EntryId::OpenNote(ref path)) => {
                    eprintln!("Hand-off: notes --open {}", path.display());
                },
                Event::OpenUrl(ref url, mode) => {
                    reader::open_url(url, mode, &tx, &context);
                },
                Event::OpenWebPage(ref path) => {
                    view.children_mut().retain(|child| !child.is::<Menu>());
                    if let Some(r) = Reader::from_web_page(context.fb.rect(), path, &tx, &mut context) {
                        let mut next_view = Box::new(r) as Box<dyn View>;
                        transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                        history.push(view as Box<dyn View>);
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
                    history.push(view as Box<dyn View>);
                    view = next_view;
                },
                Event::ReplaceHtml(ref html) => {
                    view.children_mut().retain(|child| !child.is::<Menu>());
                    context.fb.set_inverted(context.settings.inverted);
                    let r = Reader::from_html(context.fb.rect(), html, None, &tx, &mut context);
                    let mut next_view = Box::new(r) as Box<dyn View>;
                    transfer_notifications(view.as_mut(), next_view.as_mut(), &mut rq, &mut context);
                    if !view.downcast_ref::<Reader>().is_some_and(Reader::is_article) {
                        history.push(view as Box<dyn View>);
                    }
                    view = next_view;
                },
                Event::Home(HomeAction::Imported(ref result)) if !view.is::<Home>() => {
                    home::view::home::finish_import(result, &tx, &mut context);
                },
                Event::Home(HomeAction::ImportAgain) if !view.is::<Home>() => {
                    home::view::home::import_in_background(&tx, &context);
                },
                Event::Home(HomeAction::Feeds(FeedsAction::Next(..)) | HomeAction::ArticleFetched(..) |
                            HomeAction::ArticleRead(..) |
                            HomeAction::Chapter(..) | HomeAction::ChapterDropped(..)) if !view.is::<Home>() => {
                    if let Some(home) = history.get_mut(0).filter(|view| view.is::<Home>()) {
                        home.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                    } else if let Event::Home(HomeAction::ArticleRead(ref id)) = evt {
                        home::view::home::mark_article_read(id);
                    }
                },
                Event::Back => {
                    if let Some(v) = history.pop() {
                        view = v;
                        if view.is::<Home>() {
                            if CURRENT_DEVICE.should_swap_axes(context.display.rotation) {
                                if let Ok(dims) = context.fb.set_rotation(default_rotation()) {
                                    context.display.rotation = default_rotation();
                                    context.display.dims = dims;
                                }
                            }
                        }
                        view.handle_event(&Event::Reseed, &tx, &mut bus, &mut rq, &mut context);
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
                Event::ToggleFrontlight => {
                    context.set_frontlight(!context.settings.frontlight);
                    view.handle_event(&Event::ToggleFrontlight, &tx, &mut bus, &mut rq, &mut context);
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
                // Updates are installed by titos.sh on the Kindle.
                Event::Select(EntryId::SoftwareUpdate) => {
                    let msg = format!("{}. Software updates run on the Kindle.", home::version::describe());
                    let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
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
                    history.push(view as Box<dyn View>);
                    view = next_view;
                },
                // Not on the sleep screen, as on the Kindle (`app.rs`).
                Event::Select(EntryId::Rotate(n)) if n != context.display.rotation && view.might_rotate() &&
                                                     locate::<Intermission>(view.as_ref()).is_none() => {
                    wait_for_all(&mut updating, &mut context);
                    if let Ok(dims) = context.fb.set_rotation(n) {
                        context.display.rotation = n;
                        let fb_rect = Rectangle::from(dims);
                        if context.display.dims != dims {
                            context.display.dims = dims;
                            view.resize(fb_rect, &tx, &mut rq, &mut context);
                        }
                    }
                },
                Event::Select(EntryId::SetButtonScheme(button_scheme)) => {
                    context.settings.button_scheme = button_scheme;
                },
                // As on the Kindle: dark pages in the reader only (`reader::follow_dark`).
                Event::Select(EntryId::ToggleInverted) => {
                    if view.is::<Reader>() {
                        handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
                    }
                    context.settings.inverted = !context.settings.inverted;
                },
                Event::Select(EntryId::TakeScreenshot) => {
                    let name = Local::now().format("screenshot-%Y%m%d_%H%M%S.png");
                    let msg = match context.fb.save(&name.to_string()) {
                        Err(e) => format!("Couldn't take screenshot: {}).", e),
                        Ok(_) => format!("Saved {}.", name),
                    };
                    let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                },
                Event::Select(EntryId::ToggleUsbSsh | EntryId::ToggleWifiSsh | EntryId::UsbDrive) => {
                    let notif = Notification::new("USB and SSH switch on the Kindle only.".to_string(), &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                },
                Event::Notify(msg) => {
                    let notif = Notification::new(msg, &tx, &mut rq, &mut context);
                    view.children_mut().push(Box::new(notif) as Box<dyn View>);
                },
                Event::Device(DeviceEvent::NetUp) |
                Event::CheckFetcher(..) |
                Event::FetcherAddDocument(..) |
                Event::FetcherRemoveDocument(..) |
                Event::FetcherSearch { .. } if !view.is::<Home>() => {
                    if let Some(home) = history.get_mut(0).filter(|view| view.is::<Home>()) {
                        let (tx, _rx) = mpsc::channel();
                        home.handle_event(&evt, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                    }
                },
                Event::SetWifi(enable) => {
                    if context.settings.wifi != enable {
                        context.settings.wifi = enable;
                        if enable {
                            let tx2 = tx.clone();
                            thread::spawn(move || {
                                thread::sleep(Duration::from_secs(2));
                                tx2.send(Event::Device(DeviceEvent::NetUp)).ok();
                            });
                        } else {
                            context.online = false;
                        }
                    }
                },
                Event::Device(DeviceEvent::RotateScreen(n)) => {
                    tx.send(Event::Select(EntryId::Rotate(n))).ok();
                },
                // Scripts' `sleep` and `wake`: the sleep screen, like Shift+S.
                Event::Device(DeviceEvent::ScreenSaverOn) => {
                    if locate::<Intermission>(view.as_ref()).is_none() {
                        view.handle_event(&Event::Suspend, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
                        let mut interm = Intermission::new(context.fb.rect(), IntermKind::Suspend, &context);
                        interm.prepare(&mut context);
                        rq.add(RenderData::new(interm.id(), *interm.rect(), UpdateMode::Full));
                        view.children_mut().push(Box::new(interm) as Box<dyn View>);
                    }
                },
                Event::Device(DeviceEvent::ScreenSaverOff) => {
                    if let Some(index) = locate::<Intermission>(view.as_ref()) {
                        let rect = *view.child(index).rect();
                        view.children_mut().remove(index);
                        rq.add(RenderData::expose(rect, UpdateMode::Full));
                    }
                },
                Event::Select(EntryId::Quit) => {
                    break 'outer;
                },
                _ => {
                    handle_event(view.as_mut(), &evt, &tx, &mut bus, &mut rq, &mut context);
                },
            }
        }

        reader::follow_dark(view.as_ref(), &mut rq, &mut context);
        // A reader that was opened blank on a book that has a reading state.
        if let Some(msg) = home::view::home::unsaved_reading_notice(&mut context) {
            tx.send(Event::Notify(msg)).ok();
        }

        process_render_queue(view.as_ref(), &mut rq, &mut context, &mut updating);

        while let Some(ce) = bus.pop_front() {
            tx.send(ce).ok();
        }
        emulator::set_idle(true);
    }

    if !history.is_empty() {
        let (tx, _rx) = mpsc::channel();
        view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
        while let Some(mut view) = history.pop() {
            view.handle_event(&Event::Back, &tx, &mut VecDeque::new(), &mut RenderQueue::new(), &mut context);
        }
    }

    if context.settings.frontlight {
        context.settings.frontlight_levels = context.frontlight.levels();
    }

    context.library.flush();
    home::feeds::flush_saves();

    save_settings(&context.settings).context("can't save settings")?;

    Ok(())
}
