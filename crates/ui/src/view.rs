//! The apps' view tree: a lean copy of Plato's (Titos' home keeps the full one). Views are
//! organized as a tree; a view might receive or send events and render itself.
//!
//! Events travel from the root to the leaves: only the leaves handle the root events, but any
//! view can send events to its parent (the bus). From the events it receives from its
//! children, a view resends the ones it doesn't handle to its own parent; an event that
//! reaches the root goes to the main channel (the hub) and to every leaf on a next turn.

use std::ops::{Deref, DerefMut};
use std::time::{Instant, Duration};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::atomic::{AtomicU64, Ordering};
use std::collections::VecDeque;
use std::fmt::{self, Debug};
use fxhash::FxHashMap;
use downcast_rs::{Downcast, impl_downcast};
use crate::font::Fonts;
use crate::geom::{LinearDir, Rectangle};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::input::DeviceEvent;
use crate::gesture::GestureEvent;
use crate::context::Context;

pub type Bus = VecDeque<Event>;
pub type Hub = Sender<Event>;

pub trait View: Downcast {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool;
    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts);
    fn rect(&self) -> &Rectangle;
    fn rect_mut(&mut self) -> &mut Rectangle;
    fn children(&self) -> &Vec<Box<dyn View>>;
    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>>;
    fn id(&self) -> Id;

    fn render_rect(&self, _rect: &Rectangle) -> Rectangle {
        *self.rect()
    }

    fn resize(&mut self, rect: Rectangle, _hub: &Hub, _rq: &mut RenderQueue, _context: &mut Context) {
        *self.rect_mut() = rect;
    }

    fn child(&self, index: usize) -> &dyn View {
        self.children()[index].as_ref()
    }

    fn child_mut(&mut self, index: usize) -> &mut dyn View {
        self.children_mut()[index].as_mut()
    }

    fn len(&self) -> usize {
        self.children().len()
    }

    fn might_skip(&self, _evt: &Event) -> bool {
        false
    }

    fn might_rotate(&self) -> bool {
        true
    }

    fn is_background(&self) -> bool {
        false
    }
}

impl_downcast!(View);

impl Debug for Box<dyn View> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Box<dyn View>")
    }
}

/// What travels in the apps: input, a few requests to the shell, and wake-ups from the
/// apps' own threads.
#[derive(Debug, Clone)]
pub enum Event {
    Device(DeviceEvent),
    Gesture(GestureEvent),
    Keyboard(KeyboardEvent),
    /// Redraw the whole app with this mode.
    Update(UpdateMode),
    /// A short message in a corner, gone after a few seconds.
    Notify(String),
    /// Remove the child with this id (notifications close themselves this way).
    Close(Id),
    Back,
    /// Save and quit (the home button, the emulator's script).
    Quit,
    ClockTick,
    Suspend,
    /// Something the app's own threads changed: look again.
    WakeUp,
    /// Settings: the time zone or the clock changed.
    Reseed,
    /// File Manager: a copy or a move is done.
    Finished,
    /// File Manager: the cover of this book is ready.
    Thumbnail(PathBuf),
    /// A line of the app's control channel (Audiobooks: `widgets::listen_now_playing_commands`).
    Command(String),
    /// The Quick Panel changed Titos' `titos.toml` (dark mode, Wi-Fi, the light): an app
    /// that keeps a copy of it reads it again before saving it.
    TitosSettings,
}

impl From<DeviceEvent> for Event {
    fn from(evt: DeviceEvent) -> Event {
        Event::Device(evt)
    }
}

impl From<GestureEvent> for Event {
    fn from(evt: GestureEvent) -> Event {
        Event::Gesture(evt)
    }
}

impl From<KeyboardEvent> for Event {
    fn from(evt: KeyboardEvent) -> Event {
        Event::Keyboard(evt)
    }
}

#[derive(Debug, Clone)]
pub enum KeyboardEvent {
    Append(char),
    /// A suggested word in place of the letters before the cursor, and a space (as typed:
    /// no Telex).
    Word(String),
    Partial(char),
    Move { target: TextKind, dir: LinearDir },
    Delete { target: TextKind, dir: LinearDir },
    Submit,
}

#[derive(Debug, Copy, Clone)]
pub enum TextKind {
    Char,
    Word,
    Extremum,
}

/// A key of the PC's keyboard in the emulators (`ui::emulator::key_event`).
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum KeyKind {
    Output(char),
    Delete(LinearDir),
    Move(LinearDir),
    Return,
}


/// The child of `view` with this id.
pub fn locate_by_id(view: &dyn View, id: Id) -> Option<usize> {
    view.children().iter().position(|c| c.id() == id)
}

/// The rectangle covered by `view` and all its children.
pub fn overlapping_rectangle(view: &dyn View) -> Rectangle {
    let mut rect = *view.rect();
    for child in view.children() {
        rect.absorb(&overlapping_rectangle(child.as_ref()));
    }
    rect
}

// We start delivering events from the highest z-level to prevent views from capturing
// gestures that occurred in higher views.
// The consistency must also be ensured by the views: popups, for example, need to
// capture any tap gesture with a touch point inside their rectangle.
// A child can send events to the main channel through the *hub* or communicate with its parent through the *bus*.
// A view that wants to render can write to the rendering queue.
pub fn handle_event(view: &mut dyn View, evt: &Event, hub: &Hub, parent_bus: &mut Bus,
                    rq: &mut RenderQueue, context: &mut Context) -> bool {
    if view.len() > 0 {
        let mut captured = false;

        if view.might_skip(evt) {
            return captured;
        }

        let mut child_bus: Bus = VecDeque::with_capacity(1);

        for i in (0..view.len()).rev() {
            if handle_event(view.child_mut(i), evt, hub, &mut child_bus, rq, context) {
                captured = true;
                break;
            }
        }

        let mut temp_bus: Bus = VecDeque::with_capacity(1);

        child_bus.retain(|child_evt| !view.handle_event(child_evt, hub, &mut temp_bus, rq, context));

        parent_bus.append(&mut child_bus);
        parent_bus.append(&mut temp_bus);

        captured || view.handle_event(evt, hub, parent_bus, rq, context)
    } else {
        view.handle_event(evt, hub, parent_bus, rq, context)
    }
}

// We render from bottom to top. For a view to render it has to either appear in `ids` or intersect
// one of the rectangles in `bgs`. When we're about to render a view, if `wait` is true, we'll wait
// for all the updates in `updating` that intersect with the view.
// TITOS_TRACE: log slow renders.
static TRACE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("TITOS_TRACE").is_some());

/// Set to `lazy` to wait for the e-ink updates in flight under a view only where drawing
/// over them would show: before a flashing `Full` update, and before an A2 one (`Fast`,
/// `FastMono`) over a gray one (`Gui`, `Partial`, `Full`). Anything else (the default): before
/// every draw that asks for it, as always. To compare the two on a device.
pub const RENDER_WAIT_ENV: &str = "TITOS_RENDER_WAIT";

static LAZY_WAIT: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var(RENDER_WAIT_ENV).is_ok_and(|v| v == "lazy"));

// Whether a draw going out as `next` waits for the update `in_flight` under it.
fn must_wait(lazy: bool, wait: bool, next: UpdateMode, in_flight: UpdateMode) -> bool {
    let a2 = |mode| matches!(mode, UpdateMode::Fast | UpdateMode::FastMono);
    wait && (!lazy || next == UpdateMode::Full || (a2(next) && !a2(in_flight)))
}

// Before drawing `rect` for an update `mode`: waits for the updates in flight under it
// (`must_wait`), which leave `updating`; the ones not waited for stay, for a later draw.
fn wait_for_overlapping(updating: &mut Vec<UpdateData>, rect: &Rectangle, wait: bool, mode: UpdateMode,
                        lazy: bool, fb: &dyn Framebuffer) {
    updating.retain(|update| {
        if !rect.overlaps(&update.rect) {
            return true;
        }
        if update.has_completed() {
            return false;
        }
        if !must_wait(lazy, wait, mode, update.mode) {
            return true;
        }
        let started = Instant::now();
        fb.wait(update.token)
          .map_err(|e| eprintln!("Can't wait for {}, {}: {:#}",
                                 update.token, update.rect, e))
          .ok();
        if *TRACE {
            eprintln!("      waited {} ms for {:?} {} (in flight for {} ms) before {:?}", started.elapsed().as_millis(),
                      update.mode, update.rect, update.time.elapsed().as_millis(), mode);
        }
        false
    });
}

pub fn render(view: &dyn View, wait: bool, mode: UpdateMode, ids: &FxHashMap<Id, Vec<Rectangle>>, rects: &mut Vec<Rectangle>,
              bgs: &mut Vec<Rectangle>, fb: &mut dyn Framebuffer, fonts: &mut Fonts, updating: &mut Vec<UpdateData>) {
    let mut render_rects = Vec::new();

    if view.len() == 0 || view.is_background() {
        for rect in ids.get(&view.id()).cloned().into_iter().flatten()
                       .chain(rects.iter().filter_map(|r| r.intersection(view.rect())))
                       .chain(bgs.iter().filter_map(|r| r.intersection(view.rect()))) {
            let render_rect = view.render_rect(&rect);

            if wait {
                wait_for_overlapping(updating, &render_rect, wait, mode, *LAZY_WAIT, fb);
            }

            let started = std::time::Instant::now();
            view.render(fb, rect, fonts);
            if *TRACE && started.elapsed().as_millis() >= 15 {
                eprintln!("      render {} ms: view {} {}", started.elapsed().as_millis(), view.id(), rect);
            }
            render_rects.push(render_rect);

            // Most views can't render a subrectangle of themselves.
            if *view.rect() == render_rect {
                break;
            }
        }
    } else {
        bgs.extend(ids.get(&view.id()).cloned().into_iter().flatten());
    }

    // Merge the contiguous zones to avoid having to schedule lots of small frambuffer updates.
    for rect in render_rects.into_iter() {
        if rects.is_empty() {
            rects.push(rect);
        } else {
            if let Some(last) = rects.last_mut() {
                if rect.extends(last) {
                    last.absorb(&rect);
                    let mut i = rects.len();
                    while i > 1 && rects[i-1].extends(&rects[i-2]) {
                        if let Some(rect) = rects.pop() {
                            if let Some(last) = rects.last_mut() {
                                last.absorb(&rect);
                            }
                        }
                        i -= 1;
                    }
                } else {
                    let mut i = rects.len();
                    while i > 0 && !rects[i-1].contains(&rect) {
                        i -= 1;
                    }
                    if i == 0 {
                        rects.push(rect);
                    }
                }
            }
        }
    }

    for i in 0..view.len() {
        render(view.child(i), wait, mode, ids, rects, bgs, fb, fonts, updating);
    }
}

#[inline]
pub fn process_render_queue(view: &dyn View, rq: &mut RenderQueue, context: &mut Context, updating: &mut Vec<UpdateData>) {
    // Updates old enough to be done don't need a wait any more.
    updating.retain(|update| !update.has_completed());
    for ((mode, wait), pairs) in rq.drain(..) {
        let mut ids = FxHashMap::default();
        let mut rects = Vec::new();
        let mut bgs = Vec::new();

        for (id, rect) in pairs.into_iter().rev() {
            if let Some(id) = id {
                ids.entry(id).or_insert_with(Vec::new).push(rect);
            } else {
                bgs.push(rect);
            }
        }

        let started = Instant::now();
        render(view, wait, mode, &ids, &mut rects, &mut bgs,
               context.fb.as_mut(), &mut context.fonts, updating);
        if *TRACE {
            eprintln!("      render pass {:?}: {} ms, {} rects", mode, started.elapsed().as_millis(), rects.len());
        }

        send_updates(context.fb.as_mut(), rects, mode, updating);
    }
}

// Asks the screen to show `rects`, each cut to the screen: the driver refuses a region that
// goes past an edge, and what was drawn of it on the screen would never show. One that is
// wholly off the screen is not sent.
fn send_updates(fb: &mut dyn Framebuffer, rects: Vec<Rectangle>, mode: UpdateMode, updating: &mut Vec<UpdateData>) {
    let screen = fb.rect();
    for rect in rects {
        let Some(rect) = rect.intersection(&screen) else { continue };
        let started = Instant::now();
        let result = fb.update(&rect, mode);
        if *TRACE {
            eprintln!("      update {} {:?}: {} ms", rect, mode, started.elapsed().as_millis());
        }
        match result {
            Ok(token) => { updating.push(UpdateData { token, rect, mode, time: Instant::now() }); },
            Err(err) => { eprintln!("Can't update {}: {:#}.", rect, err); },
        }
    }
}

#[inline]
pub fn wait_for_all(updating: &mut Vec<UpdateData>, context: &mut Context) {
    for update in updating.drain(..) {
        if update.has_completed() {
            continue;
        }
        context.fb.wait(update.token)
               .map_err(|e| eprintln!("Can't wait for {}, {}: {:#}",
                                      update.token, update.rect, e))
               .ok();
    }
}

pub struct RenderData {
    pub id: Option<Id>,
    pub rect: Rectangle,
    pub mode: UpdateMode,
    pub wait: bool,
}

impl RenderData {
    pub fn new(id: Id, rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: Some(id),
            rect,
            mode,
            wait: true,
        }
    }

    pub fn no_wait(id: Id, rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: Some(id),
            rect,
            mode,
            wait: false,
        }
    }

    pub fn expose(rect: Rectangle, mode: UpdateMode) -> RenderData {
        RenderData {
            id: None,
            rect,
            mode,
            wait: true,
        }
    }
}

pub struct UpdateData {
    pub token: u32,
    pub time: Instant,
    pub rect: Rectangle,
    /// Its waveform: what may be drawn over it while it runs (`RENDER_WAIT_ENV`).
    pub mode: UpdateMode,
}

// Longer than a full GC16 refresh: past it, an update is taken as done without asking.
pub const MAX_UPDATE_DELAY: Duration = Duration::from_millis(1000);

impl UpdateData {
    pub fn has_completed(&self) -> bool {
        self.time.elapsed() >= MAX_UPDATE_DELAY
    }
}

// By mode and wait, in the order they were first added: the updates go out in that order
// (a map gave them in any order, a Gui before or after a Partial of the same frame).
type RQ = Vec<((UpdateMode, bool), Vec<(Option<Id>, Rectangle)>)>;
pub struct RenderQueue(RQ);

impl RenderQueue {
    pub fn new() -> RenderQueue {
        RenderQueue(Vec::new())
    }

    pub fn add(&mut self, data: RenderData) {
        let key = (data.mode, data.wait);
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, pairs)) => pairs.push((data.id, data.rect)),
            None => self.0.push((key, vec![(data.id, data.rect)])),
        }
    }
}

impl Default for RenderQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for RenderQueue {
    type Target = RQ;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for RenderQueue {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub static ID_FEEDER: IdFeeder = IdFeeder::new(1);
pub struct IdFeeder(AtomicU64);
pub type Id = u64;

impl IdFeeder {
    pub const fn new(id: Id) -> Self {
        IdFeeder(AtomicU64::new(id))
    }

    pub fn next(&self) -> Id {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framebuffer::Pixmap;

    #[test]
    fn lazy_wait_only_where_it_shows() {
        use UpdateMode::*;
        for next in [Gui, Partial, Full, Fast, FastMono] {
            for in_flight in [Gui, Partial, Full, Fast, FastMono] {
                // Today's behaviour: every draw that asks waits; `no_wait` never does.
                assert!(must_wait(false, true, next, in_flight));
                assert!(!must_wait(false, false, next, in_flight));
                assert!(!must_wait(true, false, next, in_flight));
            }
        }
        // Lazy: a flash waits for anything, A2 for a gray update, nothing else.
        assert!(must_wait(true, true, Full, Gui) && must_wait(true, true, Full, Fast));
        assert!(must_wait(true, true, Fast, Gui) && must_wait(true, true, FastMono, Partial) && must_wait(true, true, Fast, Full));
        assert!(!must_wait(true, true, Fast, FastMono) && !must_wait(true, true, FastMono, Fast));
        assert!(!must_wait(true, true, Gui, Gui) && !must_wait(true, true, Partial, Full) && !must_wait(true, true, Gui, Fast));
    }

    // A screen that refuses, as the EPDC does, a region that isn't wholly on it.
    struct Strict {
        dims: (u32, u32),
        sent: Vec<Rectangle>,
    }

    impl Framebuffer for Strict {
        fn set_pixel(&mut self, _: u32, _: u32, _: crate::color::Color) {}
        fn set_blended_pixel(&mut self, _: u32, _: u32, _: crate::color::Color, _: f32) {}
        fn invert_region(&mut self, _: &Rectangle) {}
        fn shift_region(&mut self, _: &Rectangle, _: u8) {}
        fn update(&mut self, rect: &Rectangle, _: UpdateMode) -> Result<u32, anyhow::Error> {
            if rect.is_empty() || !self.rect().contains(rect) {
                return Err(anyhow::format_err!("EINVAL"));
            }
            self.sent.push(*rect);
            Ok(self.sent.len() as u32)
        }
        fn wait(&self, _: u32) -> Result<i32, anyhow::Error> { Ok(1) }
        fn save(&self, _: &str) -> Result<(), anyhow::Error> { Ok(()) }
        fn set_rotation(&mut self, _: i8) -> Result<(u32, u32), anyhow::Error> { Ok(self.dims) }
        fn set_monochrome(&mut self, _: bool) {}
        fn set_dithered(&mut self, _: bool) {}
        fn set_inverted(&mut self, _: bool) {}
        fn monochrome(&self) -> bool { false }
        fn dithered(&self) -> bool { false }
        fn inverted(&self) -> bool { false }
        fn width(&self) -> u32 { self.dims.0 }
        fn height(&self) -> u32 { self.dims.1 }
    }

    // A region partly off the screen is refreshed where it is on it, and tracked as such;
    // one wholly off it is neither sent nor tracked.
    #[test]
    fn updates_are_cut_to_the_screen() {
        let mut fb = Strict { dims: (1264, 1680), sent: Vec::new() };
        let mut updating = Vec::new();
        let rects = vec![rect![10, 20, 110, 220],
                         rect![-30, 1600, 200, 1700],
                         rect![1200, -5, 1300, 40],
                         rect![1264, 0, 1400, 100],
                         rect![0, -50, 100, 0],
                         rect![0, 0, 1264, 1680]];
        send_updates(&mut fb, rects, UpdateMode::Gui, &mut updating);
        let expected = [rect![10, 20, 110, 220], rect![0, 1600, 200, 1680],
                        rect![1200, 0, 1264, 40], rect![0, 0, 1264, 1680]];
        assert_eq!(fb.sent, expected);
        assert_eq!(updating.iter().map(|u| u.rect).collect::<Vec<Rectangle>>(), expected);
        assert_eq!(updating.iter().map(|u| u.token).collect::<Vec<u32>>(), [1, 2, 3, 4]);
    }

    // An update waited for is done with; one drawn over without waiting stays in flight,
    // for the flash that comes later.
    #[test]
    fn updates_not_waited_for_stay() {
        let fb = Pixmap::new(100, 100, 1);
        let flying = |mode| vec![UpdateData { token: 1, rect: rect![0, 0, 50, 50], mode, time: Instant::now() },
                                 UpdateData { token: 2, rect: rect![60, 60, 90, 90], mode, time: Instant::now() }];
        let tokens = |u: &Vec<UpdateData>| u.iter().map(|d| d.token).collect::<Vec<u32>>();
        let rect = rect![10, 10, 20, 20];

        let mut updating = flying(UpdateMode::Gui);
        wait_for_overlapping(&mut updating, &rect, true, UpdateMode::Gui, false, &fb);
        assert_eq!(tokens(&updating), [2]);

        let mut updating = flying(UpdateMode::Gui);
        wait_for_overlapping(&mut updating, &rect, true, UpdateMode::Gui, true, &fb);
        assert_eq!(tokens(&updating), [1, 2]);
        wait_for_overlapping(&mut updating, &rect, true, UpdateMode::Fast, true, &fb);
        assert_eq!(tokens(&updating), [2]);

        let mut updating = flying(UpdateMode::Fast);
        wait_for_overlapping(&mut updating, &rect, true, UpdateMode::Full, true, &fb);
        assert_eq!(tokens(&updating), [2]);

        // Old enough to be done: gone without a wait, whatever the mode.
        let mut updating = flying(UpdateMode::Gui);
        updating[0].time = Instant::now() - MAX_UPDATE_DELAY;
        wait_for_overlapping(&mut updating, &rect, true, UpdateMode::Gui, true, &fb);
        assert_eq!(tokens(&updating), [2]);
    }
}
