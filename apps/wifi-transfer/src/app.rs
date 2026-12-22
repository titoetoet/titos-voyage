//! The root view: Titos' status bar, a header (home, title), then
//!
//! - the address to open in a browser (`192.168.1.25:8080`) and the PIN the page asks for,
//!   or why there's none (Wi-Fi off, the server couldn't start);
//! - the folder files go to, chosen from the page;
//! - this session's files, newest first, with their progress;
//! - Stop Transfer, which quits (so does Home).
//!
//! The server runs while the app is open, unless nobody uses it for [`CLOSE_AFTER`]: a page
//! forgotten in a browser mustn't keep the port open for days. The screen says so then, and
//! the button starts it again (with a new PIN). It wakes the main loop (`Event::WakeUp`) when
//! something changes; only the parts that changed are drawn again.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use ui::color::{Color, BLACK, WHITE, GRAY06, GRAY08, GRAY12, GRAY13};
use ui::context::Context;
use ui::font::Fonts;
use ui::framebuffer::{Framebuffer, UpdateMode};
use ui::geom::{Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{DeviceEvent, FingerStatus};
use ui::view::{Bus, Event, Hub, Id, RenderData, RenderQueue, View, ID_FEEDER};
use ui::widgets::*;
use ui::{pt, rect};
use crate::net::{self, Network};
use crate::server::{spaced_pin, Server, State, Transfer, CLOSE_AFTER, PORT};
use crate::store::Store;

pub const TITLE: &str = "Wi-Fi Transfer";
/// How often the Wi-Fi is looked at.
const NETWORK_EVERY: Duration = Duration::from_secs(3);

// Geometry, in pixels at 300 DPI.
const MARGIN: f32 = 40.0;
const HERO_H: f32 = 760.0;
const DEST_H: f32 = 112.0;
const LIST_HEAD_H: f32 = 84.0;
const ROW_H: f32 = 106.0;
const STOP_H: f32 = 132.0;
// What a compact hero saves: the laptop → Kindle drawing (170 px below the text) and 56 px of
// the space between the lines.
const DRAWING_H: f32 = 226.0;
// Received files shown at least, else the hero goes without its drawing (the Voyage's 1448 px).
const MIN_ROWS: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Home,
    /// Stop Transfer, or Start Again once the server has closed.
    Stop,
}

struct Regions {
    status: Rectangle,
    header: Rectangle,
    hero: Rectangle,
    destination: Rectangle,
    list: Rectangle,
    stop: Rectangle,
}

/// What the screen shows of the shared state, to draw again only what changed.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    network: Network,
    closed: bool,
    destination: String,
    rows: Vec<(String, String, Option<u32>, u8)>,
}

pub struct App {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    server: Result<Server, String>,
    network: Arc<Mutex<Network>>,
    /// To start the server again: where files go, the prefs, the main loop.
    root: PathBuf,
    prefs: PathBuf,
    hub: Hub,
    /// How long unused before the server closes, and whether it did.
    close_after: Duration,
    closed: bool,
    shown: Shown,
    pressed: Option<Hit>,
}

/// `2.4 MB`.
pub fn size(n: u64) -> String {
    const K: f64 = 1024.0;
    let n = n as f64;
    if n < K {
        format!("{} B", n)
    } else if n < K * K {
        format!("{:.0} KB", n / K)
    } else if n < K * K * K {
        format!("{:.1} MB", n / K / K)
    } else {
        format!("{:.2} GB", n / K / K / K)
    }
}

fn state_code(state: &State) -> u8 {
    match state {
        State::Receiving => 0,
        State::Done => 1,
        State::Failed(_) => 2,
    }
}

impl App {
    /// Starts the server, files going below `root`, the destination kept in `prefs`.
    pub fn new(rect: Rectangle, root: &std::path::Path, prefs: &std::path::Path, hub: Hub) -> App {
        let network = Arc::new(Mutex::new(net::network()));
        let server = App::start(root, prefs, &network, &hub);
        let watched = network.clone();
        let events = hub.clone();
        thread::spawn(move || loop {
            thread::sleep(NETWORK_EVERY);
            let now = net::network();
            let changed = {
                let mut n = watched.lock().unwrap();
                std::mem::replace(&mut *n, now) != now
            };
            if changed && events.send(Event::WakeUp).is_err() {
                break;
            }
        });
        let mut app = App {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            server,
            network,
            root: root.to_path_buf(),
            prefs: prefs.to_path_buf(),
            hub,
            // For tests: seconds.
            close_after: std::env::var("WIFI_TRANSFER_CLOSE_AFTER").ok().and_then(|s| s.parse().ok())
                .map_or(CLOSE_AFTER, Duration::from_secs),
            closed: false,
            shown: Shown { network: Network::Offline, closed: false, destination: String::new(), rows: Vec::new() },
            pressed: None,
        };
        app.shown = app.snapshot();
        app
    }

    fn start(root: &std::path::Path, prefs: &std::path::Path, network: &Arc<Mutex<Network>>, hub: &Hub) -> Result<Server, String> {
        let server = Server::start(root, prefs, network.clone(), hub.clone());
        match &server {
            Ok(_) => println!("Listening on port {}, files below {}.", PORT, root.display()),
            Err(e) => eprintln!("Can't listen on port {}: {}.", PORT, e),
        }
        server
    }

    /// Starts the server again after it closed.
    fn start_again(&mut self, rq: &mut RenderQueue) {
        self.server = App::start(&self.root, &self.prefs, &self.network, &self.hub);
        self.closed = false;
        self.shown = self.snapshot();
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    /// Someone is at the Kindle: the server stays open.
    fn touch(&self) {
        if let Ok(server) = &self.server {
            server.touch();
        }
    }

    /// Stops the server (files half received are removed).
    pub fn quit(&mut self) {
        if let Ok(server) = &self.server {
            server.stop();
        }
    }

    fn snapshot(&self) -> Shown {
        let network = *self.network.lock().unwrap();
        let (destination, rows) = match &self.server {
            Ok(server) => {
                let shared = server.shared.lock().unwrap();
                let rows = shared.transfers.iter().rev().take(self.max_rows())
                    .map(|t| (t.name.clone(), t.dir.clone(), t.percent(), state_code(&t.state)))
                    .collect();
                (shared.destination.clone(), rows)
            },
            Err(_) => (String::new(), Vec::new()),
        };
        Shown { network, closed: self.closed, destination, rows }
    }

    fn regions(&self) -> Regions {
        let r = self.rect;
        let status = r.min.y + px(STATUS_BAR_HEIGHT);
        let header = status + px(HEADER_HEIGHT);
        let hero = header + self.hero_h();
        let destination = hero + px(DEST_H);
        let stop_top = r.max.y - px(MARGIN) - px(STOP_H);
        Regions {
            status: rect![r.min.x, r.min.y, r.max.x, status],
            header: rect![r.min.x, status, r.max.x, header],
            hero: rect![r.min.x, header, r.max.x, hero],
            destination: rect![r.min.x, hero, r.max.x, destination],
            list: rect![r.min.x, destination, r.max.x, stop_top - px(24.0)],
            stop: rect![r.min.x + px(MARGIN), stop_top, r.max.x - px(MARGIN), stop_top + px(STOP_H)],
        }
    }

    /// `HERO_H`, less the drawing where the list would then show fewer than `MIN_ROWS` files.
    fn hero_h(&self) -> i32 {
        let r = self.rect;
        let list = r.height() as i32 - px(STATUS_BAR_HEIGHT) - px(HEADER_HEIGHT) - px(HERO_H) - px(DEST_H)
            - px(MARGIN) - px(STOP_H) - px(24.0);
        if list - px(LIST_HEAD_H) >= MIN_ROWS * px(ROW_H) { px(HERO_H) } else { px(HERO_H) - px(DRAWING_H) }
    }

    fn compact(&self) -> bool {
        self.hero_h() < px(HERO_H)
    }

    fn max_rows(&self) -> usize {
        let list = self.regions().list;
        ((list.height() as i32 - px(LIST_HEAD_H)) / px(ROW_H)).max(0) as usize
    }

    fn header(&self) -> Header<'static> {
        Header::new(TITLE).lead("home-o")
              .pressed((self.pressed == Some(Hit::Home)).then_some(HeaderHit::Lead))
    }

    fn hit(&self, fonts: &mut Fonts, p: Point) -> Option<Hit> {
        if self.header().hit(fonts, &self.regions().header, p) == Some(HeaderHit::Lead) {
            Some(Hit::Home)
        } else if self.regions().stop.includes(p) {
            Some(Hit::Stop)
        } else {
            None
        }
    }

    fn hit_rect(&self, fonts: &mut Fonts, hit: Hit) -> Rectangle {
        match hit {
            Hit::Home => self.header().hit_rect(fonts, &self.regions().header, HeaderHit::Lead),
            Hit::Stop => self.regions().stop,
        }
    }

    /// Draws again what changed since the last time.
    fn refresh(&mut self, rq: &mut RenderQueue) {
        let now = self.snapshot();
        let r = self.regions();
        if now.closed != self.shown.closed {
            rq.add(RenderData::new(self.id, r.hero, UpdateMode::Gui));
            rq.add(RenderData::new(self.id, r.stop, UpdateMode::Gui));
        }
        if now.network != self.shown.network {
            rq.add(RenderData::new(self.id, r.hero, UpdateMode::Gui));
            rq.add(RenderData::new(self.id, r.status, UpdateMode::Gui));
        }
        if now.destination != self.shown.destination {
            rq.add(RenderData::new(self.id, r.destination, UpdateMode::Gui));
        }
        if now.rows != self.shown.rows {
            rq.add(RenderData::new(self.id, r.list, UpdateMode::Gui));
        }
        self.shown = now;
    }

    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        draw_status_bar(fb, fonts, &r, &Status::now());
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        self.header().draw(fb, fonts, &r);
    }

    /// A dashed arrow from `x0` to `x1` on `y`.
    fn dashed_arrow(fb: &mut dyn Framebuffer, x0: i32, x1: i32, y: i32, color: Color) {
        let (dash, gap, t) = (px(16.0), px(10.0), px(4.0));
        let head = px(18.0);
        let mut x = x0;
        while x + dash <= x1 - head / 2 {
            fb.draw_rectangle(&rect![x, y - t / 2, x + dash, y + t - t / 2], color);
            x += dash + gap;
        }
        // The head: two short strokes, drawn as small squares along the diagonals.
        for i in 0..head {
            let s = rect![x1 - i - t / 2, y - i - t / 2, x1 - i + t - t / 2, y - i + t - t / 2];
            fb.draw_rectangle(&s, color);
            let s = rect![x1 - i - t / 2, y + i - t / 2, x1 - i + t - t / 2, y + i + t - t / 2];
            fb.draw_rectangle(&s, color);
        }
    }

    fn render_hero(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        let cx = r.center().x;
        let width = r.width() as i32 - 2 * px(MARGIN);
        let mut y = r.min.y;
        let lines = |fb: &mut dyn Framebuffer, fonts: &mut Fonts, text: &str, y: &mut i32| {
            let style = sans(64);
            let plans = wrap_text(font(fonts, &style), text, width, 3);
            let lh = metrics(fonts, &style).line_height;
            for plan in plans {
                *y += lh;
                font(fonts, &style).render(fb, GRAY06, &plan, pt!(cx - plan.width / 2, *y));
            }
        };
        let online = match (&self.server, self.shown.network) {
            _ if self.closed => None,
            (Ok(server), Network::Online(ip)) => Some((ip, &server.pin)),
            _ => None,
        };
        let (icon, title, text) = match (&self.server, self.shown.network) {
            _ if self.closed => ("clock", "Transfer closed".to_string(),
                format!("It wasn't used for {} minutes. Start Again opens it with a new PIN.",
                        (self.close_after.as_secs() / 60).max(1))),
            (Err(e), _) => ("circle-x", "Can't start the server".to_string(),
                            format!("Port {}: {}. Close the app and open it again.", PORT, e)),
            (Ok(_), Network::Offline) => ("wifi-off", "Wi-Fi is off".to_string(),
                "Turn Wi-Fi on and join a network (Settings → Network). The address appears here once connected.".to_string()),
            (Ok(_), Network::Online(_)) => ("laptop", "Ready to receive".to_string(),
                "Connected to your local network".to_string()),
        };
        // Online, the drawing below shows the laptop: no icon above the title.
        if online.is_none() {
            y += px(60.0);
            draw_icon(fb, icon, px(120.0), pt!(cx, y), BLACK);
            y += px(90.0);
        }
        y += px(100.0);
        draw_text_centered(fb, fonts, &bold(116), &title, cx, y, BLACK);
        lines(fb, fonts, &text, &mut y);

        if let Some((ip, pin)) = online {
            // The laptop, a dashed arrow, the Kindle (`DRAWING_H` with the space around it).
            y += px(36.0);
            let s = px(170.0);
            let arrow = px(140.0);
            let gap = px(26.0);
            let total = 2 * s + arrow + 2 * gap;
            let left = cx - total / 2;
            let icy = y + s / 2;
            let compact = self.compact();
            if compact {
                y += px(64.0);
            } else {
                draw_icon(fb, "laptop", s, pt!(left + s / 2, icy), BLACK);
                App::dashed_arrow(fb, left + s + gap, left + s + gap + arrow, icy, BLACK);
                draw_icon(fb, "reader", s, pt!(left + total - s / 2, icy), BLACK);
                y += s + px(64.0);
            }
            draw_text_centered(fb, fonts, &sans(72), "Open this address in your browser", cx, y, BLACK);
            y += if compact { px(100.0) } else { px(130.0) };
            let address = format!("{}:{}", ip, PORT);
            draw_text_centered(fb, fonts, &bold(180), &address, cx, y, BLACK);
            y += px(8.0);
            lines(fb, fonts, "Use a computer or phone on the same Wi-Fi.", &mut y);
            lines(fb, fonts, "Not encrypted: send an AI key only on a Wi-Fi you trust.", &mut y);
            y += if compact { px(82.0) } else { px(108.0) };
            let label = sans(72);
            let digits = bold(120);
            let gap = px(36.0);
            let pin = spaced_pin(pin);
            let total = text_width(fonts, &label, "PIN") + gap + text_width(fonts, &digits, &pin);
            let x = cx - total / 2;
            let w = draw_text(fb, fonts, &label, "PIN", x, y, None, GRAY06);
            draw_text(fb, fonts, &digits, &pin, x + w + gap, y, None, BLACK);
        }
    }

    fn render_destination(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        let m = px(MARGIN);
        hline(fb, r.min.x + m, r.max.x - m, r.min.y, px(2.0), GRAY12);
        hline(fb, r.min.x + m, r.max.x - m, r.max.y - px(2.0), px(2.0), GRAY12);
        if self.server.is_err() {
            return;
        }
        let cy = r.center().y;
        draw_icon(fb, "folder", px(50.0), pt!(r.min.x + m + px(25.0), cy), BLACK);
        let style = sans(72);
        let baseline = centered_baseline(fonts, &style, &r);
        let label_x = r.min.x + m + px(76.0);
        let w = draw_text(fb, fonts, &style, "Saving to", label_x, baseline, None, BLACK);
        let path = Store::display(&self.shown.destination);
        let bstyle = bold(72);
        let max = r.max.x - m - (label_x + w + px(40.0));
        let pw = text_width(fonts, &bstyle, &path).min(max);
        draw_text(fb, fonts, &bstyle, &path, r.max.x - m - pw, baseline, Some(max), BLACK);
    }

    fn render_list(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        fb.draw_rectangle(&r, WHITE);
        if self.server.is_err() {
            return;
        }
        let m = px(MARGIN);
        let (left, right) = (r.min.x + m, r.max.x - m);
        let head = rect![r.min.x, r.min.y, r.max.x, r.min.y + px(LIST_HEAD_H)];
        let style = sans(66);
        let baseline = centered_baseline(fonts, &style, &head);
        draw_text(fb, fonts, &bold(70), "Received files", left, baseline, None, BLACK);
        let count = match &self.server {
            Ok(server) => server.shared.lock().unwrap().transfers.iter().filter(|t| t.state == State::Done).count(),
            Err(_) => 0,
        };
        let label = if count == 1 { "1 file".to_string() } else { format!("{} files", count) };
        draw_text_right(fb, fonts, &style, &label, right, baseline, GRAY06);

        let transfers: Vec<Transfer> = match &self.server {
            Ok(server) => server.shared.lock().unwrap().transfers.iter().rev().take(self.max_rows()).cloned().collect(),
            Err(_) => Vec::new(),
        };
        if transfers.is_empty() {
            let y = head.max.y + px(90.0);
            draw_text_centered(fb, fonts, &sans(64), "Files you send appear here.", r.center().x, y, GRAY08);
            return;
        }
        let mut y = head.max.y;
        for t in &transfers {
            let row = rect![left, y, right, y + px(ROW_H)];
            self.render_row(fb, fonts, t, row);
            y += px(ROW_H);
        }
    }

    fn render_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, t: &Transfer, r: Rectangle) {
        let cy = r.center().y;
        draw_icon(fb, "file", px(52.0), pt!(r.min.x + px(26.0), cy), BLACK);
        let x = r.min.x + px(80.0);
        let end_w = px(140.0);
        let name_style = sans(70);
        let meta_style = sans(54);
        let name_base = cy - px(6.0);
        let meta_base = cy + px(44.0);
        draw_text(fb, fonts, &name_style, &t.name, x, name_base, Some(r.max.x - end_w - x), BLACK);
        let meta = match &t.state {
            State::Receiving => match t.size {
                Some(s) => format!("{} / {} · Receiving", size(t.received), size(s)),
                None => format!("{} · Receiving", size(t.received)),
            },
            State::Done => format!("{} · {}", size(t.received), Store::display(&t.dir)),
            State::Failed(e) => format!("Failed: {}", e),
        };
        draw_text(fb, fonts, &meta_style, &meta, x, meta_base, Some(r.max.x - end_w - x), GRAY06);
        match &t.state {
            State::Receiving => {
                let label = t.percent().map_or_else(|| "…".to_string(), |p| format!("{}%", p));
                draw_text_right(fb, fonts, &bold(66), &label, r.max.x, name_base + px(20.0), BLACK);
                // A thin bar under the name.
                if let Some(p) = t.percent() {
                    let (bx0, bx1) = (x, r.max.x - end_w);
                    let by = meta_base + px(18.0);
                    hline(fb, bx0, bx1, by, px(4.0), GRAY13);
                    hline(fb, bx0, bx0 + (bx1 - bx0) * p as i32 / 100, by, px(4.0), BLACK);
                }
            },
            State::Done => draw_icon(fb, "circle-check", px(52.0), pt!(r.max.x - px(26.0), cy), BLACK),
            State::Failed(_) => draw_icon(fb, "circle-x", px(52.0), pt!(r.max.x - px(26.0), cy), BLACK),
        }
    }

    fn render_stop(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle) {
        let pressed = self.pressed == Some(Hit::Stop);
        let radius = px(22.0);
        if pressed {
            rounded(fb, &r, radius, WHITE, None);
            outline(fb, &r, radius, px(3.0), BLACK);
        } else {
            rounded(fb, &r, radius, BLACK, None);
        }
        let style = sans(76);
        let baseline = centered_baseline(fonts, &style, &r);
        let label = if self.closed { "Start Again" } else { "Stop Transfer" };
        draw_text_centered(fb, fonts, &style, label, r.center().x, baseline,
                           if pressed { BLACK } else { WHITE });
    }
}

impl View for App {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Device(DeviceEvent::Finger { status, position, .. }) => {
                match status {
                    FingerStatus::Down => {
                        self.touch();
                        if let Some(hit) = self.hit(&mut context.fonts, position) {
                            self.pressed = Some(hit);
                            rq.add(RenderData::new(self.id, self.hit_rect(&mut context.fonts, hit), UpdateMode::Fast));
                        }
                    },
                    FingerStatus::Up => {
                        if let Some(hit) = self.pressed.take() {
                            rq.add(RenderData::new(self.id, self.hit_rect(&mut context.fonts, hit), UpdateMode::Gui));
                        }
                    },
                    FingerStatus::Motion => (),
                }
                true
            },
            Event::Gesture(GestureEvent::Tap(p)) => {
                match self.hit(&mut context.fonts, p) {
                    Some(Hit::Stop) if self.closed => self.start_again(rq),
                    Some(_) => { hub.send(Event::Quit).ok(); },
                    None => (),
                }
                true
            },
            Event::Back => {
                hub.send(Event::Quit).ok();
                true
            },
            Event::WakeUp => {
                self.refresh(rq);
                true
            },
            Event::ClockTick => {
                if self.server.as_ref().is_ok_and(|s| s.close_if_unused(self.close_after)) {
                    println!("Not used for {} s: closed.", self.close_after.as_secs());
                    self.closed = true;
                    self.refresh(rq);
                }
                rq.add(RenderData::new(self.id, self.regions().status, UpdateMode::Gui));
                true
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        let r = self.regions();
        if r.status.overlaps(&rect) {
            self.render_status(fb, fonts, r.status);
        }
        if r.header.overlaps(&rect) {
            self.render_header(fb, fonts, r.header);
        }
        if r.hero.overlaps(&rect) {
            self.render_hero(fb, fonts, r.hero);
        }
        if r.destination.overlaps(&rect) {
            self.render_destination(fb, fonts, r.destination);
        }
        let lower = rect![self.rect.min.x, r.list.min.y, self.rect.max.x, self.rect.max.y];
        if let Some(area) = lower.intersection(&rect) {
            fb.draw_rectangle(&area, WHITE);
            self.render_list(fb, fonts, r.list);
            self.render_stop(fb, fonts, r.stop);
        }
    }

    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        // The status bar, the header and the list are drawn whole.
        let r = self.regions();
        let mut out = rect.intersection(&self.rect).unwrap_or(*rect);
        for section in [r.status, r.header] {
            if section.overlaps(rect) {
                out.absorb(&section);
            }
        }
        if r.list.overlaps(rect) || r.stop.overlaps(rect) {
            out.absorb(&rect![self.rect.min.x, r.list.min.y, self.rect.max.x, self.rect.max.y]);
        }
        out
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, rq: &mut RenderQueue, _context: &mut Context) {
        self.rect = rect;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Full));
    }

    fn is_background(&self) -> bool {
        true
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

impl ui::app::App for App {
    fn name(&self) -> &str { TITLE }
    fn on_quit(&mut self) { self.quit(); }

    /// The server keeps running: powerd turns the Wi-Fi off, and the page waits.
    fn on_sleep(&mut self) {}

    fn on_wake(&mut self) { self.touch(); }

    /// The screen left while the Kindle sleeps: a laptop.
    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let r = fb.rect();
        fb.draw_rectangle(&r, WHITE);
        draw_icon(fb, "laptop", px(200.0), pt!(r.center().x, r.center().y - px(200.0)), BLACK);
        let style = bold(140);
        let baseline = centered_baseline(fonts, &style, &r);
        draw_text_centered(fb, fonts, &style, TITLE, r.center().x, baseline + px(40.0), BLACK);
        draw_text_centered(fb, fonts, &sans(80), "Sleeping", r.center().x, baseline + px(160.0), GRAY08);
    }
}
