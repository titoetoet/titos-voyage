//! What the PC emulators (Titos' and the apps') share, with the `emulator` feature: an SDL2
//! window as the framebuffer, mouse events as touches, and scripted sessions.
//!
//! Scripts are `;`-separated commands, run on a thread, each one once the screen has
//! settled (the main loop calls `set_idle(true)` when no event is pending):
//!   wait 1.5 · tap X Y · dtap X Y (two taps, 80 ms apart) · hold X Y · swipe X1 Y1 X2 Y2 · drag X1 Y1 X2 Y2 (raw finger
//!   events) · down|move|up X Y (one raw finger event) · shape arrow-east|corner-nw|multicorner-ne|cross|diamond…
//!   (a swipe with a sharp bend, or two at once, as the gesture recognizer names them) · button forward|backward ·
//!   type TEXT · key return|backspace|left|right · back · rotate N (0 to 3, canonical: 0 upright
//!   portrait, whatever the model's framebuffer says for it) · notify TEXT · sleep · wake (the
//!   sleep screen, as `powerd` would) · shot FILE.png · quit

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use anyhow::Error;
use sdl2::event::Event as SdlEvent;
use sdl2::pixels::PixelFormatEnum;
use sdl2::rect::Rect as SdlRect;
use sdl2::render::WindowCanvas;
use crate::color::Color;
use crate::device::CURRENT_DEVICE;
use crate::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use crate::geom::{DiagDir, Dir, LinearDir, Point, Rectangle};
use crate::gesture::GestureEvent;
use crate::input::{ButtonCode, ButtonStatus, DeviceEvent, FingerStatus};
use crate::view::{Event, KeyKind, KeyboardEvent, TextKind};

// ------------------------------------------------------------------ Framebuffer

/// An SDL window as the framebuffer. Drawing goes to an RGB pixmap in memory, which is
/// copied to the window on `update`: much faster than drawing every pixel through SDL,
/// and screenshots work without a display (`SDL_VIDEODRIVER=offscreen`).
pub struct SdlFramebuffer {
    canvas: WindowCanvas,
    pixmap: Pixmap,
    rotation: i8,
    // Dark mode: the Kindle inverts at update time (the EPDC), so the drawing stays as it is;
    // the window and the screenshots show it inverted.
    inverted: bool,
}

impl SdlFramebuffer {
    pub fn new(canvas: WindowCanvas) -> SdlFramebuffer {
        let (width, height) = canvas.window().size();
        // The window opens in upright portrait: the framebuffer's rotation for it is the model's
        // (`rotate` 3 on the Voyage, as on the device).
        SdlFramebuffer { canvas, pixmap: Pixmap::new(width, height, 3), rotation: CURRENT_DEVICE.startup_rotation(), inverted: false }
    }

    fn present(&mut self, rect: &Rectangle) -> Result<(), Error> {
        let (width, height) = (self.pixmap.width, self.pixmap.height);
        let r = rect.intersection(&rect![0, 0, width as i32, height as i32]);
        let Some(r) = r else { return Ok(()) };
        let creator = self.canvas.texture_creator();
        let mut texture = creator.create_texture_streaming(PixelFormatEnum::RGB24, r.width(), r.height())?;
        let pitch = 3 * width as usize;
        let start = 3 * (r.min.y as usize * width as usize + r.min.x as usize);
        if self.inverted {
            let data: Vec<u8> = self.pixmap.data[start..].iter().map(|v| 255 - v).collect();
            texture.update(None, &data, pitch)?;
        } else {
            texture.update(None, &self.pixmap.data[start..], pitch)?;
        }
        let dst = SdlRect::new(r.min.x, r.min.y, r.width(), r.height());
        self.canvas.copy(&texture, None, Some(dst)).map_err(Error::msg)?;
        self.canvas.present();
        Ok(())
    }
}

impl Framebuffer for SdlFramebuffer {
    fn set_pixel(&mut self, x: u32, y: u32, color: Color) {
        self.pixmap.set_pixel(x, y, color);
    }

    fn set_blended_pixel(&mut self, x: u32, y: u32, color: Color, alpha: f32) {
        self.pixmap.set_blended_pixel(x, y, color, alpha);
    }

    fn draw_alpha_mask(&mut self, mask: &[u8], width: u32, height: u32, pt: Point, color: Color) {
        self.pixmap.draw_alpha_mask(mask, width, height, pt, color);
    }

    fn invert_region(&mut self, rect: &Rectangle) {
        self.pixmap.invert_region(rect);
    }

    fn shift_region(&mut self, rect: &Rectangle, drift: u8) {
        self.pixmap.shift_region(rect, drift);
    }

    fn update(&mut self, rect: &Rectangle, _mode: UpdateMode) -> Result<u32, Error> {
        self.present(rect)?;
        Ok(1)
    }

    fn wait(&self, _token: u32) -> Result<i32, Error> {
        Ok(1)
    }

    fn save(&self, path: &str) -> Result<(), Error> {
        if self.inverted {
            let mut pixmap = self.pixmap.clone();
            let (w, h) = (pixmap.width as i32, pixmap.height as i32);
            pixmap.invert_region(&rect![0, 0, w, h]);
            return pixmap.save(path);
        }
        self.pixmap.save(path)
    }

    fn rotation(&self) -> i8 {
        self.rotation
    }

    fn set_rotation(&mut self, n: i8) -> Result<(u32, u32), Error> {
        let (mut width, mut height) = self.dims();
        let landscape = CURRENT_DEVICE.should_swap_axes(n);
        if (width > height && !landscape) || (width < height && landscape) {
            std::mem::swap(&mut width, &mut height);
        }
        self.canvas.window_mut().set_size(width, height).ok();
        self.pixmap = Pixmap::new(width, height, 3);
        self.rotation = n;
        Ok((width, height))
    }

    fn set_monochrome(&mut self, _enable: bool) {
    }

    fn set_dithered(&mut self, _enable: bool) {
    }

    fn set_inverted(&mut self, enable: bool) {
        self.inverted = enable;
    }

    fn monochrome(&self) -> bool {
        false
    }

    fn dithered(&self) -> bool {
        false
    }

    fn inverted(&self) -> bool {
        self.inverted
    }

    fn width(&self) -> u32 {
        self.pixmap.width
    }

    fn height(&self) -> u32 {
        self.pixmap.height
    }
}

// ------------------------------------------------------------------ Input

/// The mouse as a finger: pressed, moved while pressed, released.
pub fn device_event(event: &SdlEvent) -> Option<DeviceEvent> {
    let (status, timestamp, x, y) = match *event {
        SdlEvent::MouseButtonDown { timestamp, x, y, .. } => (FingerStatus::Down, timestamp, x, y),
        SdlEvent::MouseButtonUp { timestamp, x, y, .. } => (FingerStatus::Up, timestamp, x, y),
        SdlEvent::MouseMotion { timestamp, x, y, mousestate, .. } if mousestate.left() => (FingerStatus::Motion, timestamp, x, y),
        _ => return None,
    };
    Some(DeviceEvent::Finger { id: 0, status, position: pt!(x, y), time: timestamp as f64 / 1000.0 })
}

pub fn button_event<E: From<DeviceEvent>>(code: ButtonCode) -> E {
    E::from(DeviceEvent::Button { time: 0.0, code, status: ButtonStatus::Pressed })
}

/// A key, as an on-screen keyboard sends it.
pub fn key_event<E: From<KeyboardEvent>>(kind: KeyKind) -> E {
    E::from(match kind {
        KeyKind::Output(c) => KeyboardEvent::Append(c),
        KeyKind::Return => KeyboardEvent::Submit,
        KeyKind::Delete(dir) => KeyboardEvent::Delete { target: TextKind::Char, dir },
        KeyKind::Move(dir) => KeyboardEvent::Move { target: TextKind::Char, dir },
    })
}

// ------------------------------------------------------------------ Scripts

static IDLE: AtomicBool = AtomicBool::new(false);

/// Called by the main loop: `true` once every pending event has been handled and drawn.
pub fn set_idle(idle: bool) {
    IDLE.store(idle, Ordering::SeqCst);
}

fn wait_idle() {
    thread::sleep(Duration::from_millis(50));
    while !IDLE.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
    }
}

/// The events a script sends, in the event type of the app it drives (the apps' `view::Event`
/// or Titos').
pub trait ScriptEvent: From<DeviceEvent> + From<GestureEvent> + From<KeyboardEvent> + Send + 'static {
    fn back() -> Self;
    /// `rotate N`: `None` where the app doesn't turn.
    fn rotate(_n: i8) -> Option<Self> {
        None
    }
    /// `notify TEXT`: a notification showing TEXT.
    fn notify(_text: String) -> Option<Self> {
        None
    }
}

impl ScriptEvent for Event {
    fn back() -> Event {
        Event::Back
    }

    fn rotate(n: i8) -> Option<Event> {
        Some(Event::Device(DeviceEvent::RotateScreen(n)))
    }

    fn notify(text: String) -> Option<Event> {
        Some(Event::Notify(text))
    }
}

/// What the main loop does for the script, with the framebuffer at hand.
pub enum ScriptCommand {
    Shot(String),
    Quit,
}

/// Runs `script` (see the module's documentation), sending events to `tx` and the
/// screenshots and the end to `script_tx`. Meant for its own thread.
pub fn run_script<E: ScriptEvent>(script: &str, tx: &Sender<E>, script_tx: &Sender<ScriptCommand>) {
    for cmd in script.split(';').map(str::trim).filter(|c| !c.is_empty()) {
        wait_idle();
        set_idle(false);
        let (name, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let words: Vec<&str> = rest.split_whitespace().collect();
        let num = |i: usize| words.get(i).and_then(|w| w.parse::<i32>().ok()).unwrap_or(0);
        match name {
            "notify" => if let Some(evt) = E::notify(rest.to_string()) { tx.send(evt).ok(); },
            "wait" => thread::sleep(Duration::from_secs_f32(rest.trim().parse().unwrap_or(1.0))),
            "tap" => { tx.send(E::from(GestureEvent::Tap(pt!(num(0), num(1))))).ok(); },
            "dtap" => {
                tx.send(E::from(GestureEvent::Tap(pt!(num(0), num(1))))).ok();
                thread::sleep(Duration::from_millis(80));
                tx.send(E::from(GestureEvent::Tap(pt!(num(0), num(1))))).ok();
            },
            "hold" => { tx.send(E::from(GestureEvent::HoldFingerShort(pt!(num(0), num(1)), 0))).ok(); },
            "swipe" => {
                let (start, end) = (pt!(num(0), num(1)), pt!(num(2), num(3)));
                let dir = if (end.x - start.x).abs() > (end.y - start.y).abs() {
                    if end.x < start.x { Dir::West } else { Dir::East }
                } else if end.y < start.y { Dir::North } else { Dir::South };
                tx.send(E::from(GestureEvent::Swipe { dir, start, end })).ok();
            },
            // Raw finger events (sliders, selections).
            "drag" => {
                let (start, end) = (pt!(num(0), num(1)), pt!(num(2), num(3)));
                let finger = |status, position| E::from(DeviceEvent::Finger { id: 0, time: 0.0, status, position });
                tx.send(finger(FingerStatus::Down, start)).ok();
                for i in 1..=4 {
                    thread::sleep(Duration::from_millis(50));
                    tx.send(finger(FingerStatus::Motion, start + (end - start) * i / 4)).ok();
                }
                tx.send(finger(FingerStatus::Up, end)).ok();
            },
            // One finger event at a time, to look at the screen while the finger is down.
            "down" | "move" | "up" => {
                let status = match name { "down" => FingerStatus::Down, "move" => FingerStatus::Motion, _ => FingerStatus::Up };
                tx.send(E::from(DeviceEvent::Finger { id: 0, time: 0.0, status, position: pt!(num(0), num(1)) })).ok();
            },
            // The recognizer's bent swipes: nothing in Titos' reader answers them, the picture
            // viewer does.
            "shape" => {
                let (start, end) = (pt!(400, 700), pt!(800, 900));
                let (kind, to) = rest.trim().split_once('-').unwrap_or((rest.trim(), ""));
                let dir = match to { "west" => Dir::West, "east" => Dir::East, "north" => Dir::North, _ => Dir::South };
                let diag = match to {
                    "nw" => DiagDir::NorthWest, "ne" => DiagDir::NorthEast,
                    "sw" => DiagDir::SouthWest, _ => DiagDir::SouthEast,
                };
                let ge = match kind {
                    "arrow" => GestureEvent::Arrow { dir, start, end },
                    "corner" => GestureEvent::Corner { dir: diag, start, end },
                    "multicorner" => GestureEvent::MultiCorner { dir: diag, starts: [start, start], ends: [end, end] },
                    "cross" => GestureEvent::Cross(pt!(600, 800)),
                    "diamond" => GestureEvent::Diamond(pt!(600, 800)),
                    other => { eprintln!("Unknown shape: {}.", other); continue; },
                };
                tx.send(E::from(ge)).ok();
            },
            "button" => {
                let code = if rest.trim() == "backward" { ButtonCode::Backward } else { ButtonCode::Forward };
                // Pressed then Released: a page turn happens on the release (a hold runs an
                // action instead).
                tx.send(button_event::<E>(code)).ok();
                thread::sleep(Duration::from_millis(50));
                tx.send(E::from(DeviceEvent::Button { time: 0.0, code, status: ButtonStatus::Released })).ok();
            },
            "type" => {
                for c in rest.chars() {
                    tx.send(key_event::<E>(KeyKind::Output(c))).ok();
                    thread::sleep(Duration::from_millis(20));
                }
            },
            "key" => {
                let kind = match rest.trim() {
                    "return" => KeyKind::Return,
                    "backspace" => KeyKind::Delete(LinearDir::Backward),
                    "left" => KeyKind::Move(LinearDir::Backward),
                    "right" => KeyKind::Move(LinearDir::Forward),
                    other => { eprintln!("Unknown key: {}.", other); continue; },
                };
                tx.send(key_event::<E>(kind)).ok();
            },
            "back" => { tx.send(E::back()).ok(); },
            "sleep" => { tx.send(E::from(DeviceEvent::ScreenSaverOn)).ok(); },
            "wake" => { tx.send(E::from(DeviceEvent::ScreenSaverOff)).ok(); },
            "rotate" => {
                if let Some(evt) = E::rotate(CURRENT_DEVICE.from_canonical(num(0) as i8 & 3)) {
                    tx.send(evt).ok();
                }
            },
            "shot" => {
                let path = if rest.trim().is_empty() { "shot.png" } else { rest.trim() };
                script_tx.send(ScriptCommand::Shot(path.to_string())).ok();
            },
            "quit" => { script_tx.send(ScriptCommand::Quit).ok(); },
            other => eprintln!("Unknown script command: {}.", other),
        }
    }
}
