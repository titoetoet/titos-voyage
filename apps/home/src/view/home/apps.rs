//! Launcher panels: a card with a grid of tiles, opened from the Applications tab of the bar.
//! - Applications: the `apps/<name>.sh` launchers, Settings (also the Quick Panel's gear), the
//!   Tools folder and the Amazon UI.
//! - Tools, a folder inside Applications: system things (the USB drive, SSH over
//!   USB and over Wi-Fi, screenshot…). Its header arrow goes back to Applications.

use std::fs;
use crate::color::{BLACK, WHITE, GRAY07, GRAY10, GRAY12, GRAY13, GRAY14};
use crate::context::Context;
use crate::font::{Fonts, Style, Family, Variant};
use crate::framebuffer::Framebuffer;
use crate::geom::{Rectangle, CornerSpec, BorderSpec, Point};
use crate::gesture::GestureEvent;
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, EntryId};
use super::Action;
use crate::view::ui::{self, px, style, font, draw_icon, draw_text, rounded, wrap_text};

const TITLE: Style = style(Family::SansSerif, Variant::BOLD, 84);
const LABEL: Style = style(Family::SansSerif, Variant::REGULAR, 56);

const MAX_COLUMNS: usize = 5;
const MIN_COLUMNS: usize = 3;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LauncherKind {
    Apps,
    Tools,
}

struct Tile {
    label: String,
    icon: String,
    event: Event,
    // A switch: drawn inverted (black box, white icon) while on.
    on: Option<bool>,
}

impl Tile {
    fn new(label: &str, icon: &str, event: Event) -> Tile {
        Tile { label: label.to_string(), icon: icon.to_string(), event, on: None }
    }

    fn switch(label: &str, icon: &str, event: Event, on: bool) -> Tile {
        Tile { on: Some(on), ..Tile::new(label, icon, event) }
    }
}

/// Whether the USB cable carries SSH (USB networking) rather than the drive: `scripts/usb-ssh.sh`.
pub fn usb_ssh_enabled() -> bool {
    ui::usb_ssh_says_on(&["status"])
}

/// Whether SSH is open over Wi-Fi (the port on wlan0, key-only): `scripts/usb-ssh.sh wifi status`.
pub fn wifi_ssh_enabled() -> bool {
    ui::usb_ssh_says_on(&["wifi", "status"])
}

/// Whether the USB cable is in: `scripts/usb-ssh.sh cable`. Out, the cable does nothing, and
/// Tools has neither SSH USB nor USB Drive.
pub fn usb_cable_in() -> bool {
    ui::usb_ssh_says_on(&["cable"])
}

/// Whether Tools → USB Drive has something to do: the cable is in but doesn't carry the drive,
/// as it carries SSH or only charges (after an eject): `scripts/usb-ssh.sh drive-status`.
pub fn usb_drive_available() -> bool {
    ui::usb_ssh_says_on(&["drive-status"])
}

/// The `apps/<name>.sh` launchers next to Titos (`/var/local/titos/apps` on the Kindle),
/// Settings last of them (the Quick Panel's gear opens it too): `retsurf.sh` → "Retsurf".
fn apps() -> Vec<Tile> {
    let mut names: Vec<String> = fs::read_dir("apps").into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()
                         .and_then(|n| n.strip_suffix(".sh"))
                         .map(String::from))
        .filter(|name| name != "settings")
        // Left by an old deploy: web pages open in the reader now (`Event::OpenUrl`).
        .filter(|name| name != "browser")
        .collect();
    names.sort();
    names.into_iter().map(|name| {
        let (label, icon) = match name.as_str() {
            // The audiobook player (../audiobooks), also opened by a tap on the status bar
            // while it plays in the background.
            "audiobooks" => ("Audiobooks".to_string(), "headphones"),
            "calculator" => ("Calculator".to_string(), "calculator"),
            // The lunar calendar, quotes, events and reminders (../calendar).
            "calendar" => ("Calendar".to_string(), "calendar"),
            // The FSRS flashcards app (../flashcards).
            "flashcards" => ("Flashcards".to_string(), "flashcards"),
            // Markdown notes (../notes), also in the Amazon UI (;kpm launch notes).
            "notes" => ("Notes".to_string(), "notebook-pen"),
            "sudoku" => ("Sudoku".to_string(), "sudoku"),
            // The file manager (../file-manager) and Wi-Fi Transfer (../wifi-transfer).
            "files" => ("Files".to_string(), "folder-open"),
            "transfer" => ("Wi-Fi Transfer".to_string(), "upload"),
            _ => {
                let mut label = name.clone();
                if let Some(first) = label.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                (label, "apps")
            },
        };
        Tile::new(&label, icon, Event::Select(EntryId::LaunchApp(name)))
    }).chain([
        settings_tile(),
        // A folder: opens the Tools panel in place of this one.
        Tile::new("Tools", "tools", Event::Home(Action::ToolsMenu(Rectangle::default()))),
        Tile::new("Amazon UI", "logout", Event::Select(EntryId::Quit)),
    ]).collect()
}

/// The Settings app (apps/settings), apps/settings.sh: in Applications, one tap away (the
/// Quick Panel's gear opens it too).
fn settings_tile() -> Tile {
    Tile::new("Settings", "gear", Event::Select(EntryId::LaunchApp("settings".to_string())))
}

/// With the cable in, it's a drive (Titos isn't running then), SSH or only charging: USB Drive
/// and SSH USB switch between them. Out, it does nothing: neither shows.
fn tools() -> Vec<Tile> {
    // Settings: in Applications and the gear of the Quick Panel's header.
    let mut tiles = Vec::new();
    // Four runs of the script: at the same time, the panel waits for the slowest only.
    let (cable, drive, usb_ssh, wifi_ssh) = std::thread::scope(|s| {
        let cable = s.spawn(usb_cable_in);
        let drive = s.spawn(usb_drive_available);
        let usb_ssh = s.spawn(usb_ssh_enabled);
        let wifi_ssh = wifi_ssh_enabled();
        (cable.join().unwrap_or(false), drive.join().unwrap_or(false), usb_ssh.join().unwrap_or(false), wifi_ssh)
    });
    if cable {
        if drive {
            // The books to the computer (SSH over USB off): Titos quits until they're back.
            tiles.push(Tile::new("USB Drive", "drive", Event::Select(EntryId::UsbDrive)));
        }
        // On: SSH over USB. Off: only charging.
        tiles.push(Tile::switch("SSH USB", "ssh-usb", Event::Select(EntryId::ToggleUsbSsh), usb_ssh));
    }
    tiles.extend([
        // On: SSH over Wi-Fi too (key-only). Wi-Fi itself stays a quick setting.
        Tile::switch("SSH Wi-Fi", "ssh-wifi", Event::Select(EntryId::ToggleWifiSsh), wifi_ssh),
        Tile::new("Screenshot", "camera", Event::Select(EntryId::TakeScreenshot)),
    ]);
    tiles
}

pub struct LauncherPanel {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    pub kind: LauncherKind,
    tiles: Vec<Tile>,
    columns: usize,
    /// The height of a row of tiles: `ROW`, less when the rows wouldn't fit otherwise.
    row_h: i32,
}

// Geometry, in pixels at 300 DPI.
const PAD: f32 = 36.0;
const HEADER: f32 = 116.0;
const BOX: f32 = 128.0;
const ROW: f32 = 228.0;
const SHADOW: f32 = 8.0;
/// A tile no narrower than this, at 300 DPI, when the panel takes more columns to fit.
const MIN_TILE_WIDTH: f32 = 200.0;
/// A row no lower than this, at 300 DPI: the box and its label.
const MIN_ROW: f32 = 196.0;

impl LauncherPanel {
    /// The panel, its bottom edge on `bottom`, across `bounds` (as wide as the bottom bar's
    /// area, the same margin on both sides), its top edge no higher than `bounds`' (under the
    /// status bar): on a short screen (the Voyage on its side, 1072 pixels) more columns, then
    /// lower rows. Tools, a folder of Applications, opens in its
    /// place: the same card, as big, its tiles where Applications' are.
    pub fn new(kind: LauncherKind, bounds: Rectangle, bottom: i32, _context: &mut Context) -> LauncherPanel {
        let tiles = match kind {
            LauncherKind::Apps => apps(),
            LauncherKind::Tools => tools(),
        };
        let grid = |n: usize| {
            let columns = n.clamp(MIN_COLUMNS, MAX_COLUMNS);
            (columns, n.div_ceil(columns).max(1))
        };
        let (columns, rows) = match kind {
            LauncherKind::Apps => grid(tiles.len()),
            LauncherKind::Tools => {
                let (columns, rows) = grid(apps().len());
                (columns, rows.max(tiles.len().div_ceil(columns)))
            },
        };
        let (mut columns, mut rows) = (columns, rows);
        let room = bottom - bounds.min.y;
        let chrome = px(PAD) + px(HEADER) + px(PAD) / 2 + px(SHADOW);
        let inner_w = bounds.width() as i32 - 2 * px(PAD);
        let count = match kind {
            LauncherKind::Apps => tiles.len(),
            LauncherKind::Tools => apps().len().max(tiles.len()),
        };
        while chrome + rows as i32 * px(ROW) > room && columns < count &&
              inner_w / (columns as i32 + 1) >= px(MIN_TILE_WIDTH) {
            columns += 1;
            rows = match kind {
                LauncherKind::Apps => tiles.len().div_ceil(columns),
                LauncherKind::Tools => apps().len().div_ceil(columns).max(tiles.len().div_ceil(columns)),
            }.max(1);
        }
        let row_h = px(ROW).min(((room - chrome) / rows as i32).max(px(MIN_ROW)));
        let height = chrome + rows as i32 * row_h;
        // The card from edge to edge of `bounds`, its shadow out past the right one.
        let rect = rect![bounds.min.x, bottom - height, bounds.max.x + px(SHADOW), bottom];
        LauncherPanel { id: ID_FEEDER.next(), rect, children: Vec::new(), kind, tiles, columns, row_h }
    }

    fn title(&self) -> &'static str {
        match self.kind {
            LauncherKind::Apps => "Applications",
            LauncherKind::Tools => "Tools",
        }
    }

    fn title_icon(&self) -> &'static str {
        match self.kind {
            LauncherKind::Apps => "grid",
            // Back to Applications (`back_rect`).
            LauncherKind::Tools => "arrow-left",
        }
    }

    fn close_event(&self) -> Event {
        match self.kind {
            LauncherKind::Apps => Event::Home(Action::AppsMenu(self.rect)),
            LauncherKind::Tools => Event::Home(Action::ToolsMenu(self.rect)),
        }
    }

    fn card(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x - px(SHADOW), self.rect.max.y - px(SHADOW)]
    }

    fn inner(&self) -> Rectangle {
        let card = self.card();
        let p = px(PAD);
        rect![card.min.x + p, card.min.y + p, card.max.x - p, card.max.y - p / 2]
    }

    fn close_rect(&self) -> Rectangle {
        let inner = self.inner();
        let s = px(100.0);
        rect![inner.max.x - s, inner.min.y, inner.max.x, inner.min.y + s]
    }

    /// The header's icon and title: in Tools, the way back to Applications.
    fn back_rect(&self) -> Rectangle {
        let inner = self.inner();
        let close = self.close_rect();
        rect![inner.min.x - px(PAD) / 2, inner.min.y, close.min.x, close.max.y]
    }

    fn tile_rect(&self, index: usize) -> Rectangle {
        let inner = self.inner();
        let w = inner.width() as i32 / self.columns as i32;
        let (row, col) = (index / self.columns, index % self.columns);
        let x = inner.min.x + col as i32 * w;
        let y = inner.min.y + px(HEADER) + row as i32 * self.row_h;
        rect![x, y, x + w, y + self.row_h]
    }

    fn tap(&mut self, pt: Point, bus: &mut Bus) {
        if self.close_rect().includes(pt) {
            bus.push_back(self.close_event());
        } else if self.kind == LauncherKind::Tools && self.back_rect().includes(pt) {
            bus.push_back(self.close_event());
            bus.push_back(Event::Home(Action::AppsMenu(self.rect)));
        } else if let Some(index) = (0..self.tiles.len()).find(|&i| self.tile_rect(i).includes(pt)) {
            bus.push_back(self.close_event());
            bus.push_back(self.tiles[index].event.clone());
        }
    }
}

impl View for LauncherPanel {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, bus: &mut Bus, _rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(center)) => {
                if self.card().includes(center) {
                    self.tap(center, bus);
                } else {
                    // Tapping outside only closes the panel.
                    bus.push_back(self.close_event());
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { start, .. }) if self.rect.includes(start) => true,
            Event::Gesture(GestureEvent::Swipe { .. }) => {
                bus.push_back(self.close_event());
                true
            },
            Event::Gesture(..) => true,
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        let card = self.card();
        let radius = px(34.0);
        let line = px(2.0).max(1);
        let sh = px(SHADOW);

        // Shadow, then the card.
        fb.draw_rounded_rectangle(&rect![card.min.x + sh, card.min.y + sh, card.max.x + sh, card.max.y + sh],
                                  &CornerSpec::Uniform(radius), GRAY13);
        fb.draw_rounded_rectangle(&rect![card.min.x + sh / 2, card.min.y + sh / 2, card.max.x + sh / 2, card.max.y + sh / 2],
                                  &CornerSpec::Uniform(radius), GRAY10);
        fb.draw_rounded_rectangle_with_border(&card, &CornerSpec::Uniform(radius),
                                              &BorderSpec { thickness: line as u16, color: GRAY07 }, &WHITE);

        // Header: icon, title, close.
        let inner = self.inner();
        let cy = inner.min.y + px(50.0);
        draw_icon(fb, self.title_icon(), px(58.0), pt!(inner.min.x + px(30.0), cy), BLACK);
        let cap = font(fonts, &TITLE).x_heights.1 as i32;
        draw_text(fb, fonts, &TITLE, self.title(), inner.min.x + px(84.0), cy + cap / 2, None, BLACK);
        draw_icon(fb, "close", px(54.0), pt!(self.close_rect().center().x, cy), BLACK);

        let b = px(BOX);
        for (index, tile) in self.tiles.iter().enumerate() {
            let rect = self.tile_rect(index);
            let cx = rect.center().x;
            let icon_box = rect![cx - b / 2, rect.min.y + px(10.0), cx + b / 2, rect.min.y + px(10.0) + b];
            if tile.on == Some(true) {
                rounded(fb, &icon_box, px(28.0), BLACK, None);
                draw_icon(fb, &tile.icon, px(64.0), icon_box.center(), WHITE);
            } else {
                rounded(fb, &icon_box, px(28.0), GRAY14, Some((px(1.5).max(1), GRAY12)));
                draw_icon(fb, &tile.icon, px(64.0), icon_box.center(), BLACK);
            }
            let f = font(fonts, &LABEL);
            let line_height = f.line_height();
            let max_w = rect.width() as i32 - px(12.0);
            let mut y = icon_box.max.y + px(8.0);
            for plan in wrap_text(f, &tile.label, max_w, 2) {
                y += line_height;
                f.render(fb, BLACK, &plan, pt!(cx - plan.width / 2, y));
            }
        }
    }

    fn rect(&self) -> &Rectangle { &self.rect }
    fn rect_mut(&mut self) -> &mut Rectangle { &mut self.rect }
    fn children(&self) -> &Vec<Box<dyn View>> { &self.children }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> { &mut self.children }
    fn id(&self) -> Id { self.id }
}
