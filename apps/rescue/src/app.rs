//! The root view: Titos' status bar, a header, what happened, then one row per way out.
//! "Show log" swaps the rows for the last lines of `info.log` (back: the header's arrow).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use ui::color::{BLACK, WHITE, GRAY06};
use ui::context::Context;
use ui::font::{Family, Fonts, Variant};
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::list::ListRow;
use ui::view::{Bus, Event, Hub, Id, RenderData, RenderQueue, View, ID_FEEDER};
use ui::widgets::*;
use ui::rect;

pub const TITLE: &str = "Titos didn't start";
/// Lines of the log shown.
pub const LOG_LINES: usize = 30;
const MARGIN: f32 = 40.0;
const LOG_STYLE_SIZE: u32 = 60;

/// The ways out, and the exit codes titos.sh reads (system/titos.sh, `rescue`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Retry,
    Settings,
    UsbDrive,
    AmazonUi,
    /// The version the last update replaced (.prev, docs/titos/UPDATE.md §5.4).
    Previous,
}

impl Choice {
    pub fn code(self) -> i32 {
        match self {
            Choice::Retry => 10,
            Choice::Settings => 11,
            Choice::UsbDrive => 12,
            Choice::AmazonUi => 13,
            Choice::Previous => 14,
        }
    }
}

/// The choice made, for `main`'s exit code (0: none, titos.sh then brings the Amazon UI back).
pub static CHOICE: AtomicI32 = AtomicI32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Choose(Choice),
    ShowLog,
}

const ROWS: [(Row, &str, &str, &str); 6] = [
    (Row::Choose(Choice::Retry), "refresh-cw", "Retry Titos", "Start Titos again"),
    (Row::Choose(Choice::Settings), "settings", "Open Settings", "The Settings app, then back here"),
    (Row::Choose(Choice::UsbDrive), "usb", "USB drive", "The Kindle's files on the computer (cable plugged in)"),
    (Row::Choose(Choice::Previous), "history", "Previous version", "Put back the Titos the last update replaced"),
    (Row::Choose(Choice::AmazonUi), "logout", "Amazon UI", "Leave Titos: the Kindle's own home screen"),
    (Row::ShowLog, "file", "Show log", "The last lines of info.log"),
];

/// Where the rescue screen looks (the Kindle's, or the emulator's).
#[derive(Debug, Clone)]
pub struct Paths {
    pub log: PathBuf,
    pub settings: PathBuf,
    /// What an update kept of the version before it (scripts/rollback.sh reads it).
    pub previous: PathBuf,
    /// `None`: ask `scripts/usb-ssh.sh cable`; the emulator says it.
    pub cable: Option<bool>,
}

impl Default for Paths {
    fn default() -> Paths {
        Paths {
            log: PathBuf::from("info.log"),
            settings: PathBuf::from("/var/local/settings/settings.sh"),
            previous: PathBuf::from(".prev/.items"),
            cable: None,
        }
    }
}

pub struct RescueApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    paths: Paths,
    /// The log's last lines, while they're shown.
    log: Option<Vec<String>>,
    pressed: Option<usize>,
}

/// The last `n` lines of `path`.
pub fn tail(path: &Path, n: usize) -> Vec<String> {
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(n)..].iter().map(|l| l.replace('\t', "    ")).collect()
        },
        Err(e) => vec![format!("Can't read {}: {}.", path.display(), e)],
    }
}

/// `text` cut to `width` pixels, with an ellipsis.
fn fit(fonts: &mut Fonts, style: &ui::font::Style, text: &str, width: i32) -> String {
    if text_width(fonts, style, text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let s: String = chars.iter().collect::<String>() + "…";
        if text_width(fonts, style, &s) <= width {
            return s;
        }
    }
    String::new()
}

impl RescueApp {
    pub fn new(rect: Rectangle, paths: Paths) -> RescueApp {
        RescueApp { id: ID_FEEDER.next(), rect, children: Vec::new(), paths, log: None, pressed: None }
    }

    fn status_rect(&self) -> Rectangle {
        let r = self.rect;
        rect![r.min.x, r.min.y, r.max.x, r.min.y + px(STATUS_BAR_HEIGHT)]
    }

    fn header_rect(&self) -> Rectangle {
        let s = self.status_rect();
        rect![s.min.x, s.max.y, s.max.x, s.max.y + px(HEADER_HEIGHT)]
    }

    fn body_rect(&self) -> Rectangle {
        let h = self.header_rect();
        rect![self.rect.min.x, h.max.y, self.rect.max.x, self.rect.max.y]
    }

    fn header(&self) -> Header<'static> {
        if self.log.is_some() {
            Header::new("Log").lead("arrow-left").subtitle("info.log")
        } else {
            Header::new(TITLE)
        }
    }

    fn row(&self, i: usize) -> ListRow<'static> {
        let (row, icon, title, sub) = ROWS[i];
        let dim = (row == Row::Choose(Choice::Settings) && !self.paths.settings.exists())
            || (row == Row::Choose(Choice::Previous) && !self.paths.previous.exists());
        ListRow::new(title).icon(icon).subtitle(sub).chevron().dim(dim).highlight(self.pressed == Some(i))
    }

    /// The rows, under the message.
    fn row_rects(&self) -> Vec<Rectangle> {
        let b = self.body_rect();
        let mut y = b.min.y + px(250.0);
        (0..ROWS.len()).map(|i| {
            let h = self.row(i).height();
            let r = rect![b.min.x, y, b.max.x, y + h];
            y += h;
            r
        }).collect()
    }

    fn cable(&self) -> bool {
        self.paths.cable.unwrap_or_else(|| {
            Command::new("sh").args(["scripts/usb-ssh.sh", "cable"]).output()
                .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
        })
    }

    fn choose(&mut self, row: Row, hub: &Hub, rq: &mut RenderQueue) {
        match row {
            Row::ShowLog => {
                self.log = Some(tail(&self.paths.log, LOG_LINES));
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
            },
            Row::Choose(Choice::Settings) if !self.paths.settings.exists() => {
                hub.send(Event::Notify("Settings isn't installed.".to_string())).ok();
            },
            Row::Choose(Choice::Previous) if !self.paths.previous.exists() => {
                hub.send(Event::Notify("No previous version: Titos wasn't updated.".to_string())).ok();
            },
            // Never switch the USB gadget with the cable out (it froze the Kindle).
            Row::Choose(Choice::UsbDrive) if !self.cable() => {
                hub.send(Event::Notify("Plug in the USB cable first.".to_string())).ok();
            },
            Row::Choose(choice) => {
                CHOICE.store(choice.code(), Ordering::Relaxed);
                hub.send(Event::Quit).ok();
            },
        }
    }

    fn tap(&mut self, p: Point, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.log.is_some() {
            let header = self.header();
            if header.hit(&mut context.fonts, &self.header_rect(), p) == Some(HeaderHit::Lead) {
                self.close_log(rq);
            }
            return;
        }
        if let Some(i) = self.row_rects().iter().position(|r| r.includes(p)) {
            self.choose(ROWS[i].0, hub, rq);
        }
    }

    fn close_log(&mut self, rq: &mut RenderQueue) {
        self.log = None;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
    }

    fn render_body(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let b = self.body_rect();
        fb.draw_rectangle(&b, WHITE);
        let m = px(MARGIN);
        let width = b.width() as i32 - 2 * m;
        if let Some(lines) = &self.log {
            let style = style(Family::Monospace, Variant::REGULAR, LOG_STYLE_SIZE);
            let line_h = (b.height() as i32 - 2 * m) / LOG_LINES as i32;
            let mut y = b.min.y + m + line_h;
            for line in lines {
                let text = fit(fonts, &style, line, width);
                draw_text(fb, fonts, &style, &text, b.min.x + m, y, None, BLACK);
                y += line_h;
            }
            return;
        }
        let message = "Titos stopped three times within a minute. Retry, or choose another way \
                       out. The log may tell why.";
        let style = sans(76);
        let mut y = b.min.y + px(90.0);
        for line in wrap_words(fonts, &style, message, width) {
            draw_text(fb, fonts, &style, &line, b.min.x + m, y, None, GRAY06);
            y += px(64.0);
        }
        for (i, r) in self.row_rects().iter().enumerate() {
            self.row(i).draw(fb, fonts, r);
        }
    }
}

impl View for RescueApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match evt {
            Event::Gesture(GestureEvent::Tap(p)) => {
                self.tap(*p, hub, rq, context);
                true
            },
            Event::Back if self.log.is_some() => {
                self.close_log(rq);
                true
            },
            Event::ClockTick => {
                rq.add(RenderData::no_wait(self.id, self.status_rect(), UpdateMode::Gui));
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        if self.status_rect().overlaps(&rect) {
            draw_status_bar(fb, fonts, &self.status_rect(), &Status::now());
        }
        if self.header_rect().overlaps(&rect) {
            self.header().draw(fb, fonts, &self.header_rect());
        }
        if self.body_rect().overlaps(&rect) {
            self.render_body(fb, fonts);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        let mut covered = *rect;
        for r in [self.status_rect(), self.header_rect(), self.body_rect()] {
            if r.overlaps(rect) {
                covered.absorb(&r);
            }
        }
        covered
    }

    fn is_background(&self) -> bool {
        true
    }

    fn might_rotate(&self) -> bool {
        false
    }

    fn rect(&self) -> &Rectangle {
        &self.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.rect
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

impl ui::app::App for RescueApp {
    fn name(&self) -> &str {
        "Titos"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_lines() {
        let path = std::env::temp_dir().join(format!("rescue-tail-{}.log", std::process::id()));
        let text: String = (1..=40).map(|i| format!("line {}\n", i)).collect();
        fs::write(&path, text).unwrap();
        let lines = tail(&path, LOG_LINES);
        assert_eq!(lines.len(), 30);
        assert_eq!(lines[0], "line 11");
        assert_eq!(lines[29], "line 40");
        fs::remove_file(&path).ok();
        assert!(tail(&path, 3)[0].starts_with("Can't read"));
    }

    #[test]
    fn codes() {
        let codes: Vec<i32> = [Choice::Retry, Choice::Settings, Choice::UsbDrive, Choice::AmazonUi, Choice::Previous]
            .iter().map(|c| c.code()).collect();
        assert_eq!(codes, [10, 11, 12, 13, 14]);
    }
}
