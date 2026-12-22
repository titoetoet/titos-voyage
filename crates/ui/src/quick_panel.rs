//! The Quick Panel: pulled down from the status bar (a swipe down from it, or a tap on it)
//! in Titos' home and in every app built on this crate. Quick toggles (Wi-Fi, Bluetooth,
//! airplane mode, automatic brightness, and auto-rotate where the screen turns),
//! the frontlight and warmth sliders, and a Now Playing bar that drives Audiobooks playing
//! in the background (play/pause, back 15 s, sleep timer) over its control channel
//! ([`widgets::now_playing_command`]).
//!
//! [`QuickPanel`] is a component, not a view: state, drawing and hit-testing, so that both
//! view trees use it (Titos' home wraps it in its own view, the apps get [`QuickPanelView`]).
//! It sets the frontlight itself (any [`Frontlight`]) and sends the player's commands; what
//! depends on the host comes back as [`PanelAction`]s: Wi-Fi (Titos keeps it in its settings),
//! rotation, closing, notifications. Dark mode isn't here: it's the reader's alone (its
//! Theme sheet), the rest of Titos and the apps stay black on white.
//!
//! In the apps the shell opens it ([`opens_panel`], from `app::dispatch`): no app has to do
//! anything. Settings there go to Titos' `titos.toml` (`connections.wifi`, `light.on`,
//! `light.intensity`, `light.warmth`), which Titos reads when it starts again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use crate::color::{BLACK, WHITE, GRAY06, GRAY08, GRAY09, GRAY10, GRAY11, GRAY12, GRAY13, GRAY14};
use crate::context::Context;
use crate::device::CURRENT_DEVICE;
use crate::font::{Fonts, Style};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::frontlight::{level_to_percent, percent_to_level, Frontlight, LightLevels, LEVEL_MAX};
use crate::geom::{BorderSpec, CornerSpec, Dir, Point, Rectangle};
use crate::gesture::GestureEvent;
use crate::input::{DeviceEvent, FingerStatus};
use crate::kindle::bluetooth;
use crate::view::{Bus, Event, Hub, Id, RenderData, RenderQueue, View, ID_FEEDER};
use crate::widgets::{self, bold, draw_icon, draw_text, draw_text_right, font, hline, px, rounded, sans, text_width,
                     NowPlaying, SleepTimer, STATUS_BAR_HEIGHT};

const LABEL: Style = sans(64);
const GROUP: Style = sans(60);
const TILE: Style = sans(54);
const VALUE: Style = sans(64);
const NP_TITLE: Style = bold(64);
const NP_META: Style = sans(56);
const NP_BUTTON: Style = bold(52);

// Geometry, in pixels at 300 DPI.
// A group's name and its line, from the top of the group's area.
const FRAME_TOP: f32 = 40.0;
// Below the name: room before the content, and after it.
const FRAME_HEAD: f32 = 40.0;
const FRAME_PAD: f32 = 22.0;
const SLIDER_H: f32 = 92.0;
const NP_H: f32 = 150.0;
// The header (clock, date, battery, Settings), then a row of toggles per group.
const HEAD_H: f32 = 140.0;
const ROW_H: f32 = 220.0;
const CLOCK: Style = bold(140);
const DAY: Style = sans(44);
const DATE: Style = sans(54);
const BATTERY: Style = sans(56);
const HANDLE_H: f32 = 64.0;
const MARGIN: f32 = 44.0;
const SHADOW: f32 = 10.0;
// A slider's −/+ buttons: their size, where the minus starts and where the plus ends (the
// level is right of it).
const STEP: f32 = 76.0;
const STEP_LEFT: f32 = 290.0;
const STEP_RIGHT: f32 = 170.0;
/// How far the Now Playing bar's back button jumps.
pub const BACK_SECONDS: u32 = 15;

/// The quick toggles.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Tile {
    Wifi,
    Bluetooth,
    /// Every radio off; leaving it turns Wi-Fi back on only.
    Airplane,
    AutoBright,
    /// Titos' home only: the apps are always upright.
    Rotate,
    /// Titos only: the touchscreen ignored, the buttons turn the pages.
    TouchLock,
}

impl Tile {
    fn title(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Airplane => "Airplane",
            Tile::AutoBright => "Auto bright",
            Tile::Rotate => "Rotate",
            Tile::TouchLock => "Touch lock",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tile::Wifi => "wifi",
            Tile::Bluetooth => "bluetooth",
            Tile::Airplane => "airplane",
            Tile::AutoBright => "sun-auto",
            Tile::Rotate => "rotate",
            Tile::TouchLock => "lock",
        }
    }
}

/// What the host carries out.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelAction {
    Close,
    /// Turn Wi-Fi on or off.
    Wifi(bool),
    /// Turn Bluetooth on or off: [`switch_bluetooth`].
    Bluetooth(bool),
    /// Auto-rotate on or off.
    Rotate(bool),
    /// The touch lock on (the panel closes too: it can't be touched any more).
    TouchLock(bool),
    /// The light was set by hand (the levels are in the host's frontlight).
    Light,
    Notify(String),
    /// Open the app of what plays (`apps/<app>.sh`).
    OpenApp(String),
    /// Open the Settings app (the gear of the header; the panel closes first).
    Settings,
}

/// What an event did: whether the panel took it, what to redraw (rectangle, mode, wait for
/// the updates under it), what the host does.
#[derive(Debug, Default)]
pub struct Response {
    pub captured: bool,
    pub redraw: Vec<(Rectangle, UpdateMode, bool)>,
    pub actions: Vec<PanelAction>,
}

impl Response {
    fn captured() -> Response {
        Response { captured: true, ..Default::default() }
    }

    fn redraw(&mut self, rect: Rectangle, mode: UpdateMode) {
        self.redraw.push((rect, mode, true));
    }

    // Waited for: the next draw of the row comes once this one is on the panel, from where
    // the finger is by then (the host takes the moves that waited meanwhile as one). Not
    // waited for, a draw was sent at every report and the EPDC's queue fell behind the finger.
    fn redraw_fast(&mut self, rect: Rectangle) {
        self.redraw.push((rect, UpdateMode::FastMono, true));
    }
}

/// What the host knows when it opens the panel.
#[derive(Debug, Clone)]
pub struct Setup {
    pub wifi: bool,
    /// `None` without Bluetooth (the emulator).
    pub bluetooth: Option<bool>,
    /// `Some` where the screen turns (Titos' home, the apps on the Kindle): auto-rotate on.
    pub auto_rotate: Option<bool>,
    /// The Now Playing bar opens the player's app on a tap on its title.
    pub can_open_app: bool,
    /// `Some` where the touch lock exists (Titos): on.
    pub touch_lock: Option<bool>,
    /// The gear in the header, that opens Settings: Titos' home only.
    pub settings: bool,
}

// A Bluetooth switch in progress: it takes a few seconds (starting btfd, the radio, the
// headphones reconnecting), and two at once would fight.
static BLUETOOTH_BUSY: AtomicBool = AtomicBool::new(false);

// Bluetooth as last known: 0 not known yet, 1 none, 2 off, 3 on.
static BLUETOOTH_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn store_bluetooth(state: Option<bool>) {
    BLUETOOTH_STATE.store(match state { None => 1, Some(false) => 2, Some(true) => 3 }, Ordering::SeqCst);
}

/// Bluetooth as the panel shows it: asked of btfd the first time (it takes lipc calls), then
/// as last known, asked again in the background for the next opening.
pub fn bluetooth_state() -> Option<bool> {
    let state = match BLUETOOTH_STATE.load(Ordering::SeqCst) {
        0 => {
            let state = bluetooth::is_on();
            store_bluetooth(state);
            return state;
        },
        1 => None,
        2 => Some(false),
        _ => Some(true),
    };
    if !BLUETOOTH_BUSY.load(Ordering::SeqCst) {
        thread::spawn(|| {
            if !BLUETOOTH_BUSY.load(Ordering::SeqCst) {
                store_bluetooth(bluetooth::is_on());
            }
        });
    }
    state
}

/// Turns Bluetooth on or off on a thread, and says how it went through `notify`. False when
/// a switch is already in progress.
pub fn switch_bluetooth<F: Fn(String) + Send + 'static>(on: bool, notify: F) -> bool {
    if BLUETOOTH_BUSY.swap(true, Ordering::SeqCst) {
        notify("Bluetooth is still switching…".to_string());
        return false;
    }
    thread::spawn(move || {
        let result = bluetooth::set(on);
        store_bluetooth(if result.is_ok() { Some(on) } else { bluetooth::is_on() });
        let msg = match result {
            Ok(Some(name)) => format!("Bluetooth on: {}.", name),
            Ok(None) if on => "Bluetooth on.".to_string(),
            Ok(None) => "Bluetooth off.".to_string(),
            Err(e) => e,
        };
        BLUETOOTH_BUSY.store(false, Ordering::SeqCst);
        notify(msg);
    });
    true
}

/// "12:03".
fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Pull-down panel below the status bar.
pub struct QuickPanel {
    pub rect: Rectangle,
    wifi: bool,
    bluetooth: Option<bool>,
    auto_rotate: Option<bool>,
    touch_lock: Option<bool>,
    // Intensity and warmth: powerd's levels, from 0 to LEVEL_MAX.
    levels: [u32; 2],
    has_warmth: bool,
    // powerd's automatic brightness; None without one (emulator).
    auto_bright: Option<bool>,
    // The light was set here: what the device said before that is out of date.
    light_touched: bool,
    active_slider: Option<usize>,
    // While dragging, the knob follows the finger (the level still moves by whole steps).
    drag_x: i32,
    // The Now Playing bar is there (decided when opened); what plays, if still playing.
    has_now: bool,
    now: Option<NowPlaying>,
    can_open_app: bool,
    settings: bool,
    // The clock as last drawn: the header is redrawn when it changes.
    clock: String,
    groups: [Vec<Tile>; 2],
}

impl QuickPanel {
    /// The panel under the status bar: across `width` (`min.x`, `max.x`), from `top` down.
    /// The levels are read back from `frontlight` (on the Kindle, from powerd: it turns the
    /// light back on by itself, whatever the settings say).
    pub fn new(width: &Rectangle, top: i32, setup: Setup, frontlight: &dyn Frontlight) -> QuickPanel {
        let (levels, auto) = frontlight.levels_and_auto();
        QuickPanel::with_light(width, top, setup, levels, auto)
    }

    /// As `new`, with levels and an automatic brightness already known (`set_light` when
    /// better ones come).
    pub fn with_light(width: &Rectangle, top: i32, setup: Setup, levels: LightLevels, auto: Option<bool>) -> QuickPanel {
        let now = widgets::now_playing();
        let mut display = vec![Tile::AutoBright];
        if setup.auto_rotate.is_some() {
            display.insert(0, Tile::Rotate);
        }
        if setup.touch_lock.is_some() {
            display.push(Tile::TouchLock);
        }
        let mut panel = QuickPanel {
            rect: rect![width.min.x, top, width.max.x, top],
            wifi: setup.wifi,
            bluetooth: setup.bluetooth,
            auto_rotate: setup.auto_rotate,
            touch_lock: setup.touch_lock,
            levels: [percent_to_level(levels.intensity), percent_to_level(levels.warmth)],
            has_warmth: CURRENT_DEVICE.has_natural_light(),
            auto_bright: auto,
            light_touched: false,
            active_slider: None,
            drag_x: 0,
            has_now: now.is_some(),
            now,
            can_open_app: setup.can_open_app,
            settings: setup.settings,
            clock: clock_text(),
            groups: [vec![Tile::Wifi, Tile::Bluetooth, Tile::Airplane], display],
        };
        panel.rect.max.y = top + panel.height();
        panel
    }

    /// Height of the panel, shadow included.
    pub fn height(&self) -> i32 {
        let light = px(FRAME_HEAD) + self.sliders_count() as i32 * px(SLIDER_H) + px(FRAME_PAD) / 2;
        let now = if self.has_now { px(FRAME_TOP) + px(FRAME_HEAD) + px(NP_H) } else { 0 };
        px(HEAD_H) + 2 * px(ROW_H) + px(FRAME_TOP) + light + now + px(HANDLE_H) + px(SHADOW)
    }

    pub fn levels(&self) -> [u32; 2] {
        self.levels
    }

    /// The light as just read from the device, when the panel opened with what was last
    /// known. Returns what to draw again; nothing once the light was set from the panel.
    pub fn set_light(&mut self, levels: LightLevels, auto: Option<bool>) -> Vec<Rectangle> {
        let mut rects = Vec::new();
        if !self.takes_light() {
            return rects;
        }
        let fresh = [percent_to_level(levels.intensity), percent_to_level(levels.warmth)];
        for index in 0..2 {
            if fresh[index] != self.levels[index] {
                self.levels[index] = fresh[index];
                if index < self.sliders_count() {
                    rects.push(self.slider_row(index));
                }
            }
        }
        if auto != self.auto_bright {
            self.auto_bright = auto;
            rects.push(self.tiles_area());
        }
        rects
    }

    /// Whether a read of the light started when the panel opened still says what the light
    /// is: not once the sliders or the switch were touched (it is older than the touch).
    pub fn takes_light(&self) -> bool {
        !(self.light_touched || self.active_slider.is_some())
    }

    fn sliders_count(&self) -> usize {
        if self.has_warmth { 2 } else { 1 }
    }

    fn card(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.max.y - px(SHADOW)]
    }

    /// The header: the clock and the date on the left, the battery and the gear on the right.
    fn header_rect(&self) -> Rectangle {
        rect![self.rect.min.x + px(MARGIN), self.rect.min.y, self.rect.max.x - px(MARGIN), self.rect.min.y + px(HEAD_H)]
    }

    /// The gear, that opens Settings.
    fn gear_rect(&self) -> Option<Rectangle> {
        if !self.settings {
            return None;
        }
        let head = self.header_rect();
        let (s, cy) = (px(110.0), head.center().y);
        Some(rect![head.max.x - s, cy - s / 2, head.max.x + px(16.0), cy + s / 2])
    }

    /// The row of group `g` (Connections, then Display), under the header.
    fn group_frame(&self, g: usize) -> Rectangle {
        let top = self.rect.min.y + px(HEAD_H) + g as i32 * px(ROW_H);
        rect![self.rect.min.x + px(MARGIN), top, self.rect.max.x - px(MARGIN), top + px(ROW_H)]
    }

    /// The tiles, with their rectangles: each its share of its row.
    fn tiles(&self) -> Vec<(Tile, Rectangle)> {
        let mut tiles = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            let frame = self.group_frame(g);
            let n = group.len().max(1) as i32;
            let w = frame.width() as i32 / n;
            for (i, tile) in group.iter().enumerate() {
                let x = frame.min.x + i as i32 * w;
                tiles.push((*tile, rect![x, frame.min.y, x + w, frame.max.y]));
            }
        }
        tiles
    }

    fn tiles_area(&self) -> Rectangle {
        rect![self.rect.min.x, self.group_frame(0).min.y, self.rect.max.x, self.group_frame(1).max.y]
    }

    /// Redraws the header when the clock changed (every minute).
    pub fn refresh_clock(&mut self) -> Option<Rectangle> {
        let clock = clock_text();
        if clock == self.clock {
            return None;
        }
        self.clock = clock;
        Some(rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(HEAD_H)])
    }

    // The state shown by a tile: on, and available.
    fn tile_state(&self, tile: Tile) -> (bool, bool) {
        match tile {
            Tile::Wifi => (self.wifi, true),
            Tile::Bluetooth => (self.bluetooth == Some(true), self.bluetooth.is_some()),
            Tile::Airplane => (!self.wifi && self.bluetooth != Some(true), true),
            Tile::Rotate => (self.auto_rotate == Some(true), true),
            Tile::AutoBright => (self.auto_bright == Some(true), self.auto_bright.is_some()),
            Tile::TouchLock => (self.touch_lock == Some(true), true),
        }
    }

    /// The Screen Light group, across the panel.
    fn light_frame(&self) -> Rectangle {
        let top = self.group_frame(1).max.y + px(FRAME_TOP);
        let h = px(FRAME_HEAD) + self.sliders_count() as i32 * px(SLIDER_H) + px(FRAME_PAD) / 2;
        rect![self.rect.min.x + px(MARGIN), top, self.rect.max.x - px(MARGIN), top + h]
    }

    fn slider_row(&self, index: usize) -> Rectangle {
        let frame = self.light_frame();
        let top = frame.min.y + px(FRAME_HEAD) - px(12.0) + index as i32 * px(SLIDER_H);
        rect![frame.min.x, top, frame.max.x, top + px(SLIDER_H)]
    }

    // The −/+ buttons of a slider, on each side of its track: a level at a time, without
    // dragging (as the reader's Light sheet).
    fn step_buttons(&self, index: usize) -> (Rectangle, Rectangle) {
        let frame = self.light_frame();
        let cy = self.slider_row(index).center().y;
        let (s, x0, x1) = (px(STEP), frame.min.x + px(STEP_LEFT), frame.max.x - px(STEP_RIGHT));
        (rect![x0, cy - s / 2, x0 + s, cy + s - s / 2], rect![x1 - s, cy - s / 2, x1, cy + s - s / 2])
    }

    // Horizontal extent of the slider tracks, between the buttons, room left for the knob.
    fn track(&self) -> (i32, i32) {
        let frame = self.light_frame();
        (frame.min.x + px(STEP_LEFT + STEP + 40.0), frame.max.x - px(STEP_RIGHT + STEP + 40.0))
    }

    fn clamp_x(&self, x: i32) -> i32 {
        let (x0, x1) = self.track();
        x.clamp(x0, x1)
    }

    // The level closest to `x`: the track is cut in LEVEL_MAX equal parts.
    fn step_at(&self, x: i32) -> u32 {
        let (x0, x1) = self.track();
        let t = (x - x0) as f32 / (x1 - x0) as f32;
        (t * LEVEL_MAX as f32).round().clamp(0.0, LEVEL_MAX as f32) as u32
    }

    // The slider under `pt`, with room around the track for the knob.
    fn slider_at(&self, pt: Point) -> Option<usize> {
        let (x0, x1) = self.track();
        if pt.x < x0 - px(40.0) || pt.x > x1 + px(40.0) {
            return None;
        }
        (0..self.sliders_count()).find(|&i| self.slider_row(i).includes(pt))
    }

    /// The Now Playing group, under the light.
    fn now_frame(&self) -> Option<Rectangle> {
        if !self.has_now {
            return None;
        }
        let top = self.light_frame().max.y + px(FRAME_TOP);
        Some(rect![self.rect.min.x + px(MARGIN), top, self.rect.max.x - px(MARGIN), top + px(FRAME_HEAD) + px(NP_H)])
    }

    fn now_row(&self) -> Option<Rectangle> {
        let frame = self.now_frame()?;
        Some(rect![frame.min.x, frame.min.y + px(FRAME_HEAD), frame.max.x, frame.max.y])
    }

    /// The Now Playing bar's buttons: back 15 s, play/pause, sleep timer; and the text.
    fn now_buttons(&self) -> Option<[Rectangle; 4]> {
        let row = self.now_row()?;
        let cy = row.center().y;
        let d = px(116.0);
        let sleep = rect![row.max.x - px(250.0), cy - px(50.0), row.max.x, cy + px(50.0)];
        let play_x = sleep.min.x - px(40.0) - d / 2;
        let play = rect![play_x - d / 2, cy - d / 2, play_x + d / 2, cy + d / 2];
        let back_x = play.min.x - px(30.0) - d / 2;
        let back = rect![back_x - d / 2, cy - d / 2, back_x + d / 2, cy + d / 2];
        let text = rect![row.min.x, row.min.y, back.min.x - px(24.0), row.max.y];
        Some([back, play, sleep, text])
    }

    fn handle_rect(&self) -> Rectangle {
        let card = self.card();
        let cx = card.center().x;
        let top = self.now_frame().unwrap_or_else(|| self.light_frame()).max.y;
        rect![cx - px(120.0), top, cx + px(120.0), card.max.y]
    }

    /// Sets a level through the frontlight, only when it changes. Returns whether it changed.
    fn set_level(&mut self, index: usize, level: u32, frontlight: &mut dyn Frontlight, resp: &mut Response) -> bool {
        let level = level.min(LEVEL_MAX);
        if level == self.levels[index] {
            return false;
        }
        self.levels[index] = level;
        self.light_touched = true;
        let percent = level_to_percent(level);
        if index == 0 {
            frontlight.set_intensity(percent);
            // Setting the light by hand turns powerd's automatic brightness off
            // (see `KindleFrontlight`).
            if self.auto_bright == Some(true) {
                self.auto_bright = Some(false);
                resp.redraw(self.tiles_area(), UpdateMode::Gui);
            }
        } else {
            frontlight.set_warmth(percent);
        }
        if !resp.actions.contains(&PanelAction::Light) {
            resp.actions.push(PanelAction::Light);
        }
        true
    }

    /// Reads what plays again (the player changed it, or the clock ticked). Returns the area
    /// to redraw when it changed.
    pub fn refresh_now_playing(&mut self) -> Option<Rectangle> {
        if !self.has_now {
            return None;
        }
        let now = widgets::now_playing();
        if now == self.now {
            return None;
        }
        self.now = now;
        self.now_row()
    }

    fn send_command(&mut self, command: &str, resp: &mut Response) {
        if !widgets::now_playing_command(command) {
            resp.actions.push(PanelAction::Notify("The player doesn't answer.".to_string()));
            return;
        }
        // Shown at once: the player writes the new state a moment later.
        if let Some(np) = self.now.as_mut() {
            let mut words = command.split_whitespace();
            match (words.next(), words.next()) {
                (Some("toggle"), _) => np.playing = !np.playing,
                (Some("back"), Some(s)) => {
                    if let (Some(p), Ok(s)) = (np.position, s.parse::<f64>()) {
                        np.position = Some((p - s).max(0.0));
                    }
                },
                (Some("sleep"), Some("off")) => np.sleep = None,
                (Some("sleep"), Some("chapter")) => np.sleep = Some(SleepTimer::EndOfChapter),
                (Some("sleep"), Some(m)) => {
                    if let Ok(m) = m.parse::<u32>() {
                        np.sleep = Some(SleepTimer::Minutes { minutes: m, left: m * 60 });
                    }
                },
                _ => (),
            }
        }
        if let Some(row) = self.now_row() {
            resp.redraw(row, UpdateMode::Gui);
        }
    }

    fn tap(&mut self, pt: Point, frontlight: &mut dyn Frontlight, resp: &mut Response) {
        for index in 0..self.sliders_count() {
            let (minus, plus) = self.step_buttons(index);
            let dir = if minus.includes(pt) { -1 } else if plus.includes(pt) { 1 } else { continue };
            let level = (self.levels[index] as i32 + dir).clamp(0, LEVEL_MAX as i32) as u32;
            if self.set_level(index, level, frontlight, resp) {
                resp.redraw(self.slider_row(index), UpdateMode::Gui);
            }
            return;
        }
        if self.gear_rect().is_some_and(|r| r.includes(pt)) {
            resp.actions.push(PanelAction::Close);
            resp.actions.push(PanelAction::Settings);
            return;
        }
        if let Some((tile, _)) = self.tiles().into_iter().find(|(_, r)| r.includes(pt)) {
            match tile {
                Tile::Wifi => {
                    self.wifi = !self.wifi;
                    resp.actions.push(PanelAction::Wifi(self.wifi));
                },
                Tile::Bluetooth => {
                    let Some(on) = self.bluetooth else {
                        resp.actions.push(PanelAction::Notify("No Bluetooth on this device.".to_string()));
                        return;
                    };
                    if BLUETOOTH_BUSY.load(Ordering::SeqCst) {
                        resp.actions.push(PanelAction::Notify("Bluetooth is still switching…".to_string()));
                        return;
                    }
                    self.bluetooth = Some(!on);
                    resp.actions.push(PanelAction::Bluetooth(!on));
                },
                Tile::Airplane => {
                    if self.wifi || self.bluetooth == Some(true) {
                        if self.bluetooth == Some(true) && !BLUETOOTH_BUSY.load(Ordering::SeqCst) {
                            self.bluetooth = Some(false);
                            resp.actions.push(PanelAction::Bluetooth(false));
                        }
                        if self.wifi {
                            self.wifi = false;
                            resp.actions.push(PanelAction::Wifi(false));
                        }
                    } else {
                        self.wifi = true;
                        resp.actions.push(PanelAction::Wifi(true));
                    }
                },
                Tile::Rotate => {
                    let on = !self.auto_rotate.unwrap_or(false);
                    self.auto_rotate = Some(on);
                    resp.actions.push(PanelAction::Rotate(on));
                },
                Tile::TouchLock => {
                    let on = !self.touch_lock.unwrap_or(false);
                    self.touch_lock = Some(on);
                    resp.actions.push(PanelAction::TouchLock(on));
                    resp.actions.push(PanelAction::Close);
                    return;
                },
                Tile::AutoBright => {
                    let Some(on) = self.auto_bright else {
                        resp.actions.push(PanelAction::Notify("No automatic brightness on this device.".to_string()));
                        return;
                    };
                    frontlight.set_auto(!on);
                    self.auto_bright = Some(!on);
                    self.light_touched = true;
                },
            }
            resp.redraw(self.tiles_area(), UpdateMode::Gui);
        } else if let Some([back, play, sleep, text]) = self.now_buttons().filter(|_| self.now.is_some()) {
            let np = self.now.clone().expect("now playing");
            if back.includes(pt) {
                self.send_command(&format!("back {}", BACK_SECONDS), resp);
            } else if play.includes(pt) {
                self.send_command("toggle", resp);
            } else if sleep.includes(pt) {
                self.send_command(&np.next_sleep_command(), resp);
            } else if text.includes(pt) && self.can_open_app {
                resp.actions.push(PanelAction::OpenApp(np.app));
            } else if self.handle_rect().includes(pt) {
                resp.actions.push(PanelAction::Close);
            }
        } else if self.handle_rect().includes(pt) {
            resp.actions.push(PanelAction::Close);
        }
    }

    /// A finger on the screen: the sliders follow it.
    pub fn finger(&mut self, status: FingerStatus, position: Point, frontlight: &mut dyn Frontlight) -> Response {
        let mut resp = Response::default();
        match status {
            FingerStatus::Down => {
                if let Some(index) = self.slider_at(position) {
                    self.active_slider = Some(index);
                    self.drag_x = self.clamp_x(position.x);
                    self.set_level(index, self.step_at(position.x), frontlight, &mut resp);
                    resp.redraw_fast(self.slider_row(index));
                }
                resp.captured = self.rect.includes(position);
            },
            FingerStatus::Motion => {
                if let Some(index) = self.active_slider {
                    let x = self.clamp_x(position.x);
                    let changed = self.set_level(index, self.step_at(position.x), frontlight, &mut resp);
                    // A2 updates are cheap: follow the finger, a few pixels at a time.
                    if changed || (x - self.drag_x).abs() >= px(8.0) {
                        self.drag_x = x;
                        resp.redraw_fast(self.slider_row(index));
                    }
                    resp.captured = true;
                } else {
                    resp.captured = self.rect.includes(position);
                }
            },
            FingerStatus::Up => {
                if let Some(index) = self.active_slider {
                    self.set_level(index, self.step_at(position.x), frontlight, &mut resp);
                    self.active_slider = None;
                    // A2 leaves ghosts of the knob behind, which a gray update (Gui) didn't
                    // clear on the Oasis 3: a full update of the row only, a short flash there.
                    resp.redraw(self.slider_row(index), UpdateMode::Full);
                    resp.captured = true;
                } else {
                    resp.captured = self.rect.includes(position);
                }
            },
        }
        resp
    }

    /// A gesture: taps on the tiles and buttons; a tap outside or a swipe up closes. The
    /// panel is modal: it takes every gesture.
    pub fn gesture(&mut self, gesture: &GestureEvent, frontlight: &mut dyn Frontlight) -> Response {
        let mut resp = Response::captured();
        match *gesture {
            GestureEvent::Tap(center) => {
                if self.rect.includes(center) {
                    self.tap(center, frontlight, &mut resp);
                } else {
                    resp.actions.push(PanelAction::Close);
                }
            },
            GestureEvent::Swipe { dir, start, .. } => {
                // Push it back up, or touch anything else.
                if (dir == Dir::North || !self.rect.includes(start)) && self.slider_at(start).is_none() {
                    resp.actions.push(PanelAction::Close);
                }
            },
            _ => (),
        }
        resp
    }

    /// Drawing is cheap, the e-ink update isn't: only the requested area is updated.
    pub fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
    }

    /// Draws what `rect` shows: a slider's row alone while it's dragged (the rest of the
    /// panel doesn't change), the whole panel otherwise.
    pub fn render_area(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle) {
        if let Some(index) = (0..self.sliders_count()).find(|&i| self.slider_row(i).contains(rect)) {
            fb.draw_rectangle(&self.slider_row(index), WHITE);
            self.render_slider(fb, fonts, index);
            return;
        }
        self.render(fb, fonts);
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let card = self.card();
        let radius = px(30.0);
        let line = px(1.5).max(1);

        // Shadow, then the card with rounded bottom corners.
        let sh = px(SHADOW);
        fb.draw_rounded_rectangle(&rect![card.min.x + px(4.0), card.min.y, card.max.x - px(4.0), card.max.y + sh],
                                  &CornerSpec::South(radius), GRAY13);
        fb.draw_rounded_rectangle(&rect![card.min.x + px(2.0), card.min.y, card.max.x - px(2.0), card.max.y + sh / 2],
                                  &CornerSpec::South(radius), GRAY10);
        fb.draw_rounded_rectangle_with_border(&card, &CornerSpec::South(radius),
                                              &BorderSpec { thickness: line as u16, color: GRAY09 }, &WHITE);
        // No border along the status bar.
        fb.draw_rectangle(&rect![card.min.x + line, card.min.y, card.max.x - line, card.min.y + line], WHITE);

        self.render_header(fb, fonts);

        // A thin line under the header and under each row of toggles.
        let (x0, x1) = (self.rect.min.x + px(MARGIN), self.rect.max.x - px(MARGIN));
        for y in [self.group_frame(0).min.y, self.group_frame(1).min.y, self.group_frame(1).max.y] {
            hline(fb, x0, x1, y, px(2.0).max(1), GRAY13);
        }
        // A toggle: its icon, its name, and a short bar under them, black when on.
        for (tile, r) in self.tiles() {
            let (on, enabled) = self.tile_state(tile);
            let fg = if enabled { BLACK } else { GRAY08 };
            draw_icon(fb, tile.icon(), px(66.0), pt!(r.center().x, r.min.y + px(82.0)), fg);
            let title = tile.title();
            let tw = text_width(fonts, &TILE, title).min(r.width() as i32 - px(8.0));
            draw_text(fb, fonts, &TILE, title, r.center().x - tw / 2, r.min.y + px(152.0),
                      Some(r.width() as i32 - px(8.0)), fg);
            let (bw, bh) = (px(38.0), px(8.0));
            let bar = rect![r.center().x - bw / 2, r.min.y + px(172.0), r.center().x + bw - bw / 2, r.min.y + px(172.0) + bh];
            rounded(fb, &bar, bh / 2, if on && enabled { BLACK } else if enabled { GRAY12 } else { GRAY13 }, None);
        }

        // Frontlight sliders. They move by whole powerd levels, as in the browser.
        let frame = self.light_frame();
        draw_group_label(fb, fonts, "Screen Light", &frame);
        for index in 0..self.sliders_count() {
            self.render_slider(fb, fonts, index);
        }

        if let Some(frame) = self.now_frame() {
            draw_group_label(fb, fonts, "Now Playing", &frame);
            self.render_now(fb, fonts);
        }

        // Handle: a chevron up, that pushes the panel back.
        let handle = self.handle_rect();
        draw_icon(fb, "chevron-up", px(52.0), pt!(handle.center().x, card.max.y - px(32.0)), GRAY06);
    }

    /// The clock big, the day and the date beside it; the battery and the gear on the right.
    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let head = self.header_rect();
        let now = chrono::Local::now();
        let cap = widgets::metrics(fonts, &CLOCK).cap_height;
        let base = head.center().y + cap / 2;
        draw_text(fb, fonts, &CLOCK, &self.clock, head.min.x, base, None, BLACK);
        let x = head.min.x + text_width(fonts, &CLOCK, &self.clock) + px(22.0);
        let day_cap = widgets::metrics(fonts, &DAY).cap_height;
        draw_text(fb, fonts, &DAY, &now.format("%A").to_string().to_uppercase(), x, base - cap + day_cap, None, BLACK);
        draw_text(fb, fonts, &DATE, &now.format("%B %-d").to_string(), x, base, None, GRAY06);

        let mut right = head.max.x;
        if let Some(gear) = self.gear_rect() {
            draw_icon(fb, "gear", px(64.0), pt!(head.max.x - px(32.0), head.center().y), BLACK);
            right = gear.min.x - px(24.0);
        }
        let status = widgets::Status::now();
        if let Some(capacity) = status.capacity {
            let label = format!("{}%", capacity.round().clamp(0.0, 100.0) as i32);
            let base = widgets::centered_baseline(fonts, &BATTERY, &head);
            draw_text_right(fb, fonts, &BATTERY, &label, right, base, BLACK);
            let icon = px(56.0);
            let ix = right - text_width(fonts, &BATTERY, &label) - px(14.0) - icon / 2;
            draw_icon(fb, if status.charging { "bolt" } else { "battery-wide" }, icon, pt!(ix, head.center().y), BLACK);
        }
    }

    fn render_slider(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, index: usize) {
        let frame = self.light_frame();
        let (x0, x1) = self.track();
        let cap = font(fonts, &VALUE).x_heights.1 as i32;
        let row = self.slider_row(index);
        let cy = row.center().y;
        let (icon, name) = if index == 0 { ("sun", "Frontlight") } else { ("thermometer", "Warmth") };
        draw_icon(fb, icon, px(52.0), pt!(frame.min.x + px(32.0), cy), BLACK);
        let (minus, plus) = self.step_buttons(index);
        draw_text(fb, fonts, &LABEL, name, frame.min.x + px(100.0), cy + cap / 2,
                  Some(minus.min.x - px(12.0) - frame.min.x - px(100.0)), BLACK);
        let level = self.levels[index];
        for (r, icon, enabled) in [(minus, "minus", level > 0), (plus, "plus", level < LEVEL_MAX)] {
            rounded(fb, &r, px(22.0), GRAY14, None);
            draw_icon(fb, icon, px(36.0), r.center(), if enabled { BLACK } else { GRAY10 });
        }
        let t = px(8.0);
        let active = self.active_slider == Some(index);
        let kx = if active {
            self.drag_x
        } else {
            x0 + (x1 - x0) * self.levels[index] as i32 / LEVEL_MAX as i32
        };
        if active {
            // Updated in black and white while dragging: a gray track would vanish.
            let h = px(2.0).max(1);
            fb.draw_rectangle(&rect![x0, cy - t / 2, x1, cy + t - t / 2], WHITE);
            fb.draw_rectangle(&rect![x0, cy - h / 2, x1, cy + h - h / 2], BLACK);
        } else {
            rounded(fb, &rect![x0, cy - t / 2, x1, cy + t - t / 2], t / 2, GRAY12, None);
        }
        rounded(fb, &rect![x0, cy - t / 2, kx.max(x0 + t), cy + t - t / 2], t / 2, BLACK, None);
        let d = px(46.0);
        let knob = rect![kx - d / 2, cy - d / 2, kx + d - d / 2, cy + d - d / 2];
        rounded(fb, &knob, d / 2, if active { BLACK } else { WHITE }, Some((px(4.0), BLACK)));
        let label = format!("{} / {}", self.levels[index], LEVEL_MAX);
        draw_text_right(fb, fonts, &VALUE, &label, frame.max.x, cy + cap / 2, BLACK);
    }

    /// The Now Playing bar: the app's icon, the title and where it is; −15 s, play/pause and
    /// the sleep timer.
    fn render_now(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let (Some(row), Some([back, play, sleep, text])) = (self.now_row(), self.now_buttons()) else { return };
        fb.draw_rectangle(&row, WHITE);
        let Some(np) = self.now.as_ref() else {
            let base = widgets::centered_baseline(fonts, &NP_META, &row);
            draw_text(fb, fonts, &NP_META, "Nothing playing any more.", row.min.x + px(4.0), base, None, GRAY06);
            return;
        };
        let cy = row.center().y;
        let icon = px(64.0);
        draw_icon(fb, if np.icon.is_empty() { "headphones" } else { &np.icon }, icon, pt!(text.min.x + icon / 2, cy), BLACK);
        let x = text.min.x + icon + px(24.0);
        let width = (text.max.x - x).max(0);
        draw_text(fb, fonts, &NP_TITLE, &np.text, x, cy - px(8.0), Some(width), BLACK);
        let mut meta = if np.playing { "Playing".to_string() } else { "Paused".to_string() };
        if let Some(p) = np.position {
            meta.push_str(" · ");
            meta.push_str(&clock(p));
            if let Some(d) = np.duration {
                meta.push_str(" / ");
                meta.push_str(&clock(d));
            }
        }
        draw_text(fb, fonts, &NP_META, &meta, x, cy + px(54.0), Some(width), GRAY06);

        // Back 15 s: the icon with the seconds in it.
        let c = back.center();
        draw_icon(fb, "rewind", px(104.0), c, BLACK);
        let base = c.y + widgets::metrics(fonts, &NP_BUTTON).cap_height / 2 + px(4.0);
        widgets::draw_text_centered(fb, fonts, &NP_BUTTON, &BACK_SECONDS.to_string(), c.x, base, BLACK);
        // Play/pause, a black disk.
        let c = play.center();
        widgets::disk(fb, c, play.width() as i32 / 2, BLACK, None);
        if np.playing {
            draw_icon(fb, "pause-bold", px(64.0), c, WHITE);
        } else {
            draw_icon(fb, "play-filled", px(64.0), pt!(c.x + px(6.0), c.y), WHITE);
        }
        // Sleep timer: a moon and what's left.
        let on = np.sleep.is_some();
        rounded(fb, &sleep, sleep.height() as i32 / 2, if on { BLACK } else { WHITE }, Some((px(3.0), BLACK)));
        let fg = if on { WHITE } else { BLACK };
        let label = np.sleep_label();
        let w = px(44.0) + px(14.0) + text_width(fonts, &NP_BUTTON, &label);
        let x = sleep.center().x - w / 2;
        draw_icon(fb, "moon", px(44.0), pt!(x + px(22.0), sleep.center().y), fg);
        let base = widgets::centered_baseline(fonts, &NP_BUTTON, &sleep);
        draw_text(fb, fonts, &NP_BUTTON, &label, x + px(58.0), base, None, fg);
    }
}

/// The time in the user's format, without AM/PM (the header shows the date beside it).
fn clock_text() -> String {
    let format = widgets::time_format().replace("%p", "").replace("%P", "");
    chrono::Local::now().format(format.trim()).to_string()
}

/// A group's name in gray on the top edge of its area, then a thin line to the end of it.
fn draw_group_label(fb: &mut dyn Framebuffer, fonts: &mut Fonts, name: &str, area: &Rectangle) {
    let cap = font(fonts, &GROUP).x_heights.1 as i32;
    let x = area.min.x + px(4.0);
    draw_text(fb, fonts, &GROUP, name, x, area.min.y + cap / 2, None, GRAY06);
    let start = x + text_width(fonts, &GROUP, name) + px(20.0);
    if start < area.max.x {
        hline(fb, start, area.max.x, area.min.y, px(2.0).max(1), GRAY11);
    }
}

// ------------------------------------------------------------------ In the apps

/// The status bar of an app whose screen is `rect`.
pub fn status_bar_rect(rect: &Rectangle) -> Rectangle {
    rect![rect.min.x, rect.min.y, rect.max.x, rect.min.y + px(STATUS_BAR_HEIGHT)]
}

/// Whether `evt` opens the panel in an app whose screen is `rect`: a tap on the status bar,
/// or a swipe down from it.
pub fn opens_panel(evt: &Event, rect: &Rectangle) -> bool {
    let bar = status_bar_rect(rect);
    match evt {
        Event::Gesture(GestureEvent::Tap(p)) => bar.includes(*p),
        Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start, .. }) => bar.includes(*start),
        _ => false,
    }
}

/// Wi-Fi is on: wifid powers `wlan0` with it. The emulator: Titos' `wifi` setting.
fn wifi_on() -> bool {
    if cfg!(feature = "emulator") {
        widgets::titos_setting(&["connections", "wifi"]).and_then(|v| v.as_bool()).unwrap_or(false)
    } else {
        std::path::Path::new("/sys/class/net/wlan0").exists()
    }
}

/// Turns Wi-Fi on or off (as Titos' `scripts/wifi-enable.sh`), on a thread.
fn set_wifi(on: bool) {
    if cfg!(feature = "emulator") {
        return;
    }
    thread::spawn(move || {
        std::process::Command::new("lipc-set-prop")
            .args(["com.lab126.cmd", "wirelessEnable", if on { "1" } else { "0" }])
            .status().ok();
    });
}

/// The panel in an app: a child of its root view, pushed by the shell (`app::dispatch`).
pub struct QuickPanelView {
    id: Id,
    panel: QuickPanel,
    children: Vec<Box<dyn View>>,
    light_changed: bool,
    settings_changed: bool,
    // The light read from the device on a thread, on its way (`Event::WakeUp` says it's in).
    light: Option<Receiver<(LightLevels, Option<bool>)>>,
}

impl QuickPanelView {
    /// Under the status bar of an app whose screen is `rect`.
    /// Nothing is asked of powerd before the panel shows: it opens with the light as last
    /// known (saved by Titos, the first time) and corrects its rows when the device's
    /// answer comes, through `hub`.
    pub fn new(rect: &Rectangle, hub: &Hub, context: &mut Context) -> QuickPanelView {
        context.use_device_frontlight();
        let (levels, auto) = context.frontlight.cached();
        let light = context.frontlight.reader().map(|read| {
            let (tx, rx) = mpsc::channel();
            let hub = hub.clone();
            thread::spawn(move || {
                if tx.send(read()).is_ok() {
                    hub.send(Event::WakeUp).ok();
                }
            });
            rx
        });
        let setup = Setup {
            wifi: wifi_on(),
            bluetooth: bluetooth_state(),
            // The apps turn upside down on the Kindle (`app::run_kindle`).
            // Only where an accelerometer turns them (not the Paperwhite 12).
            auto_rotate: (context.kindle && CURRENT_DEVICE.has_gyroscope()).then(crate::app::auto_rotation),
            can_open_app: false, settings: false,
            touch_lock: None,
        };
        // Over the status bar: the header shows the time and the battery.
        let top = rect.min.y;
        let panel = QuickPanel::with_light(rect, top, setup, levels, auto);
        QuickPanelView { id: ID_FEEDER.next(), panel, children: Vec::new(), light_changed: false, settings_changed: false, light }
    }

    fn save(&self, edits: &[(&[&str], toml::Value)], hub: &Hub) {
        if let Err(e) = widgets::set_titos_settings(edits) {
            hub.send(Event::Notify(e)).ok();
        }
    }

    fn apply(&mut self, resp: Response, hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        for (rect, mode, wait) in resp.redraw {
            if wait {
                rq.add(RenderData::new(self.id, rect, mode));
            } else {
                rq.add(RenderData::no_wait(self.id, rect, mode));
            }
        }
        for action in resp.actions {
            match action {
                PanelAction::Close => self.close(hub),
                PanelAction::Wifi(on) => {
                    set_wifi(on);
                    self.save(&[(&["connections", "wifi"], toml::Value::Boolean(on))], hub);
                    self.settings_changed = true;
                },
                PanelAction::Bluetooth(on) => {
                    let hub = hub.clone();
                    switch_bluetooth(on, move |msg| { hub.send(Event::Notify(msg)).ok(); });
                },
                // As in Titos: off locks the screen as it is, on follows the device.
                PanelAction::Rotate(auto) => {
                    let saved = if auto {
                        widgets::remove_titos_setting(&["reading", "rotation-lock"])
                    } else {
                        widgets::set_titos_settings(&[(&["reading", "rotation-lock"], toml::Value::String("current".to_string()))])
                    };
                    if let Err(e) = saved {
                        hub.send(Event::Notify(e)).ok();
                    }
                    self.settings_changed = true;
                },
                PanelAction::OpenApp(_) | PanelAction::TouchLock(_) | PanelAction::Settings => (),
                PanelAction::Light => self.light_changed = true,
                PanelAction::Notify(msg) => { hub.send(Event::Notify(msg)).ok(); },
            }
        }
        resp.captured
    }

    /// Saves the light (Titos sets its levels again when it starts) and goes.
    fn close(&mut self, hub: &Hub) {
        if self.light_changed {
            let [intensity, warmth] = self.panel.levels();
            let round = |l: u32| toml::Value::Float((level_to_percent(l) as f64 * 10.0).round() / 10.0);
            self.save(&[(&["light", "on"], toml::Value::Boolean(intensity > 0)),
                        (&["light", "intensity"], round(intensity)),
                        (&["light", "warmth"], round(warmth))], hub);
            self.light_changed = false;
            self.settings_changed = true;
        }
        if self.settings_changed {
            hub.send(Event::TitosSettings).ok();
            self.settings_changed = false;
        }
        hub.send(Event::Close(self.id)).ok();
    }
}

impl View for QuickPanelView {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match evt {
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                let resp = self.panel.finger(*status, *position, context.frontlight.as_mut());
                self.apply(resp, hub, rq, context)
            },
            Event::Gesture(gesture) => {
                let resp = self.panel.gesture(gesture, context.frontlight.as_mut());
                self.apply(resp, hub, rq, context)
            },
            Event::Back => {
                self.close(hub);
                true
            },
            // The device's answer about the light is in (an app's own `WakeUp` goes on).
            Event::WakeUp => {
                let Some(fresh) = self.light.as_ref().and_then(|rx| rx.try_recv().ok()) else { return false };
                self.light = None;
                // Older than a touch on the sliders: neither the rows nor the last known
                // levels take it (they'd go back to what the light was before the touch).
                if !self.panel.takes_light() {
                    return false;
                }
                let (levels, auto) = fresh;
                context.frontlight.sync(levels, auto);
                for rect in self.panel.set_light(levels, auto) {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                }
                true
            },
            // The clock ticks, or the player (Audiobooks itself) moved on: what plays.
            Event::ClockTick | Event::Update(_) => {
                for rect in [self.panel.refresh_now_playing(), self.panel.refresh_clock()].into_iter().flatten() {
                    rq.add(RenderData::new(self.id, rect, UpdateMode::Gui));
                }
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        self.panel.render_area(fb, fonts, &rect);
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        self.panel.render_rect(rect)
    }

    fn rect(&self) -> &Rectangle {
        &self.panel.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.panel.rect
    }

    fn children(&self) -> &Vec<Box<dyn View>> {
        &self.children
    }

    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> {
        &mut self.children
    }

    fn id(&self) -> Id {
        self.id
    }
}

/// Opens the panel in `app` when `evt` asks for it (and it isn't open yet). Returns whether
/// the event was taken.
pub fn open_in(app: &mut dyn View, evt: &Event, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) -> bool {
    if !opens_panel(evt, app.rect()) || app.children().iter().any(|c| c.as_ref().is::<QuickPanelView>()) {
        return false;
    }
    let view = QuickPanelView::new(&app.rect().clone(), hub, context);
    rq.add(RenderData::new(view.id(), *view.rect(), UpdateMode::Gui));
    app.children_mut().push(Box::new(view) as Box<dyn View>);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontlight::LightLevels;

    fn panel(now: bool) -> QuickPanel {
        let setup = Setup { wifi: true, bluetooth: Some(false), auto_rotate: None, can_open_app: false, settings: false,
                            touch_lock: None };
        let mut p = QuickPanel::new(&rect![0, 0, 1264, 1680], 72, setup, &LightLevels { intensity: 50.0, warmth: 0.0 });
        p.has_now = now;
        p.now = now.then(|| NowPlaying::new("audiobooks", "headphones", "Book"));
        p.rect.max.y = 72 + p.height();
        p
    }

    #[test]
    fn tiles_toggle_and_report() {
        let mut p = panel(false);
        let mut fl = LightLevels::default();
        let (_, wifi) = p.tiles()[0];
        let resp = p.gesture(&GestureEvent::Tap(wifi.center()), &mut fl);
        assert!(resp.captured);
        assert_eq!(resp.actions, vec![PanelAction::Wifi(false)]);
        // No dark mode tile: dark pages are the reader's (its Theme sheet).
        assert_eq!(p.tiles().len(), 4);
        // No rotation tile without auto_rotate (the emulator).
        assert!(p.tiles().iter().all(|(t, _)| *t != Tile::Rotate));
    }

    // Titos' panel: a Touch Lock tile, as wide as the other three of its row; a tap locks and closes.
    #[test]
    fn touch_lock_tile() {
        let setup = Setup { wifi: true, bluetooth: Some(false), auto_rotate: Some(true),
                            can_open_app: true, touch_lock: Some(false), settings: true };
        let mut p = QuickPanel::new(&rect![0, 0, 1264, 1680], 0, setup, &LightLevels::default());
        let tiles = p.tiles();
        assert_eq!(tiles.len(), 6);
        for row in [&tiles[..3], &tiles[3..]] {
            let widths: Vec<_> = row.iter().map(|(_, r)| r.width()).collect();
            assert!(widths.iter().all(|w| (*w as i32 - widths[0] as i32).abs() <= 1), "{:?}", widths);
        }
        assert!(tiles.iter().all(|(_, r)| r.max.x <= p.rect.max.x && r.min.x >= p.rect.min.x));
        let lock = tiles.iter().find(|(t, _)| *t == Tile::TouchLock).unwrap().1;
        let mut fl = LightLevels::default();
        let resp = p.gesture(&GestureEvent::Tap(lock.center()), &mut fl);
        assert_eq!(resp.actions, vec![PanelAction::TouchLock(true), PanelAction::Close]);
        // The apps have none.
        assert!(panel(false).tiles().iter().all(|(t, _)| *t != Tile::TouchLock));
    }

    // The gear of the header opens Settings, in Titos' panel only.
    // The panel opened with the light as last known; the device's answer moves the rows
    // that differ, unless the light was set from the panel meanwhile.
    #[test]
    fn late_light_levels() {
        let mut p = panel(false);
        assert!(p.set_light(LightLevels { intensity: 50.0, warmth: 0.0 }, None).is_empty());
        let rects = p.set_light(LightLevels { intensity: 100.0, warmth: 0.0 }, None);
        assert_eq!(rects, vec![p.slider_row(0)]);
        assert_eq!(p.levels()[0], LEVEL_MAX);
        let rects = p.set_light(LightLevels { intensity: 100.0, warmth: 0.0 }, Some(true));
        assert_eq!(rects, vec![p.tiles_area()]);
        assert_eq!(p.auto_bright, Some(true));

        // A step by hand: what the device said before it doesn't count any more.
        let mut light = LightLevels { intensity: 50.0, warmth: 0.0 };
        let mut p = panel(false);
        assert!(p.takes_light());
        let (minus, _) = p.step_buttons(0);
        p.gesture(&GestureEvent::Tap(minus.center()), &mut light);
        // (Nor for the frontlight's last known levels: the view asks before `sync`.)
        assert!(!p.takes_light());
        let level = p.levels()[0];
        assert!(p.set_light(LightLevels { intensity: 100.0, warmth: 0.0 }, None).is_empty());
        assert_eq!(p.levels()[0], level);
    }

    #[test]
    fn gear_opens_settings() {
        let setup = Setup { wifi: true, bluetooth: Some(false), auto_rotate: None,
                            can_open_app: true, touch_lock: Some(false), settings: true };
        let mut p = QuickPanel::new(&rect![0, 0, 1264, 1680], 0, setup, &LightLevels::default());
        let gear = p.gear_rect().unwrap();
        let resp = p.gesture(&GestureEvent::Tap(gear.center()), &mut LightLevels::default());
        assert_eq!(resp.actions, vec![PanelAction::Close, PanelAction::Settings]);
        assert!(panel(false).gear_rect().is_none());
    }

    // The light's −/+ buttons move a level at a time, stop at the ends, and are no slider.
    #[test]
    fn step_buttons_move_a_level() {
        let mut p = panel(false);
        let mut fl = LightLevels { intensity: 50.0, warmth: 0.0 };
        let level = p.levels()[0];
        let (minus, plus) = p.step_buttons(0);
        assert!(p.slider_at(minus.center()).is_none() && p.slider_at(plus.center()).is_none());
        let resp = p.gesture(&GestureEvent::Tap(plus.center()), &mut fl);
        assert_eq!(p.levels()[0], level + 1);
        assert_eq!(resp.actions, vec![PanelAction::Light]);
        p.gesture(&GestureEvent::Tap(minus.center()), &mut fl);
        p.gesture(&GestureEvent::Tap(minus.center()), &mut fl);
        assert_eq!(p.levels()[0], level - 1);
        // Warmth at 0 stays there.
        let (minus, _) = p.step_buttons(1);
        let resp = p.gesture(&GestureEvent::Tap(minus.center()), &mut fl);
        assert_eq!(p.levels()[1], 0);
        assert!(resp.actions.is_empty());
    }

    #[test]
    fn outside_and_swipe_up_close() {
        let mut p = panel(false);
        let mut fl = LightLevels::default();
        let below = pt!(600, p.rect.max.y + 100);
        assert_eq!(p.gesture(&GestureEvent::Tap(below), &mut fl).actions, vec![PanelAction::Close]);
        let start = p.tiles()[0].1.center();
        let swipe = GestureEvent::Swipe { dir: Dir::North, start, end: pt!(start.x, 0) };
        assert_eq!(p.gesture(&swipe, &mut fl).actions, vec![PanelAction::Close]);
    }

    #[test]
    fn slider_sets_the_light() {
        let mut p = panel(false);
        let mut fl = LightLevels::default();
        let (x0, x1) = p.track();
        let y = p.slider_row(0).center().y;
        p.finger(FingerStatus::Down, pt!(x0, y), &mut fl);
        let resp = p.finger(FingerStatus::Up, pt!(x1, y), &mut fl);
        assert!(resp.captured);
        assert_eq!(p.levels()[0], LEVEL_MAX);
        assert_eq!(fl.intensity, 100.0);
    }

    #[test]
    fn now_playing_makes_room() {
        let (a, b) = (panel(false), panel(true));
        assert!(b.height() > a.height());
        assert!(b.now_buttons().is_some() && a.now_buttons().is_none());
        let [back, play, sleep, text] = b.now_buttons().unwrap();
        assert!(text.max.x <= back.min.x && back.max.x <= play.min.x && play.max.x <= sleep.min.x);
        assert!(sleep.max.x <= b.rect.max.x);
    }

    #[test]
    fn opens_from_the_status_bar() {
        let r = rect![0, 0, 1264, 1680];
        assert!(opens_panel(&Event::Gesture(GestureEvent::Tap(pt!(1200, 30))), &r));
        assert!(!opens_panel(&Event::Gesture(GestureEvent::Tap(pt!(1200, 300))), &r));
        let swipe = Event::Gesture(GestureEvent::Swipe { dir: Dir::South, start: pt!(600, 20), end: pt!(600, 600) });
        assert!(opens_panel(&swipe, &r));
        let up = Event::Gesture(GestureEvent::Swipe { dir: Dir::North, start: pt!(600, 20), end: pt!(600, 0) });
        assert!(!opens_panel(&up, &r));
    }
}
