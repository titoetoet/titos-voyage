//! Audiobooks' screens, under Titos' status bar and a header (home, title, menu):
//! Library (continue listening, filters, books), Player (cover, chapter progress,
//! controls, speed), the Chapters sheet over the player, and Import (a file browser
//! from `/mnt/us` with check boxes).
//!
//! On the Kindle it can go on playing in the background (Home on the Library while playing,
//! or "Play in background" in the menu): the main loop stops drawing and reading the
//! screen, Titos comes back, and every status bar shows the file playing (`widgets::NOW_PLAYING`).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use ui::color::{Color, BLACK, WHITE, GRAY06, GRAY08, GRAY10, GRAY12, GRAY13, GRAY14};
use ui::context::Context;
use ui::image::Image;
use ui::font::{Family, Fonts, Style, Variant};
use ui::framebuffer::{Framebuffer, Pixmap, UpdateMode};
use ui::fxhash::FxHashMap;
use ui::geom::{Dir, Point, Rectangle};
use ui::gesture::GestureEvent;
use ui::input::{ButtonCode, ButtonStatus, DeviceEvent};
use ui::widgets::{self, Header, HeaderHit, HeaderItem, NowPlaying, SleepTimer, HEADER_HEIGHT, draw_icon, draw_text,
                          draw_text_centered, draw_text_right, hline, outline, px, rounded, text_width};
use ui::view::{Bus, Event, Hub, Id, RenderData, RenderQueue, View, ID_FEEDER};
use ui::{pt, rect};
use crate::library::{Book, Library, Status, SPEEDS};
use crate::media;
use crate::player::Player;

const TITLE: &str = "Audiobooks";
/// How far the skip buttons (and the page turn buttons on the player) jump.
const SKIP: f64 = 10.0;
/// Previous chapter goes to the start of the current one when past this.
const RESTART_THRESHOLD: f64 = 3.0;
/// The position is also saved on pause, sleep, quit and every chapter change: this only
/// bounds what a crash loses, at a write to the flash each time.
const SAVE_EVERY: Duration = Duration::from_secs(60);
/// While playing, the player's slider and times are redrawn this often (seconds): an e-ink
/// update each second costs more than it shows. Seeks, pauses and chapters redraw at once.
const PROGRESS_EVERY: i64 = 5;
/// powerd's screen saver would suspend the Kindle, and the playback with it.
const AWAKE_EVERY: Duration = Duration::from_secs(60);

// Geometry, in pixels at 300 DPI.
const MARGIN: f32 = 48.0;
const ROW_H: f32 = 212.0;
const CHAPTER_ROW_H: f32 = 118.0;
const IMPORT_ROW_H: f32 = 138.0;
const FOOTER_H: f32 = 150.0;

const fn serif(variant: Variant, tenth_points: u32) -> Style {
    widgets::style(Family::Serif, variant, tenth_points)
}

const HEADING: Style = serif(Variant::BOLD, 124);
const BIG_TITLE: Style = serif(Variant::BOLD, 116);
const BOOK_TITLE: Style = serif(Variant::BOLD, 90);
const BODY: Style = serif(Variant::REGULAR, 80);
const BODY_BOLD: Style = serif(Variant::BOLD, 80);
const META: Style = serif(Variant::REGULAR, 74);
const SMALL: Style = serif(Variant::REGULAR, 66);
const LABEL: Style = widgets::bold(66);
const SKIP_LABEL: Style = widgets::bold(52);

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Screen {
    Library,
    Player,
    Import,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Filter {
    All,
    Listening,
    Finished,
    NotStarted,
}

const FILTERS: [(Filter, &str); 4] = [
    (Filter::All, "All"),
    (Filter::Listening, "Listening"),
    (Filter::Finished, "Finished"),
    (Filter::NotStarted, "Not started"),
];

#[derive(Debug, Copy, Clone, PartialEq)]
pub enum Sleep {
    Minutes(u64),
    EndOfChapter,
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Home,
    HeaderMenu,
    Show(Screen),
    OpenBook(usize),
    PlayBook(usize),
    BookMenu(usize),
    SetFinished(usize, bool),
    Remove(usize),
    Filter(Filter),
    Page(bool),
    TogglePlay,
    Skip(f64),
    PrevChapter,
    NextChapter,
    SeekFraction(f64),
    ShowChapters,
    CloseSheet,
    GoToChapter(usize),
    SpeedMenu,
    SetSpeed(f32),
    SleepMenu,
    SetSleep(Option<Sleep>),
    Browse(PathBuf),
    PathMenu,
    ToggleFile(PathBuf),
    Import,
    /// Saves and quits, the playback stopped.
    Exit,
    /// Leaves the screen to Titos, still playing.
    Background,
    /// A tap on nothing in particular: closes a popup.
    Nothing,
}

type Popup = widgets::Menu<Action>;

struct Entry {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
}

struct Browser {
    dir: PathBuf,
    entries: Vec<Entry>,
    selected: BTreeSet<PathBuf>,
    page: usize,
}

/// What the progress parts of the screen last showed, to redraw only when it changed.
#[derive(Default, PartialEq, Clone, Copy)]
struct Shown {
    chapter: usize,
    second: i64,
    playing: bool,
    /// The sleep timer button's minutes (0: end of chapter, -1: off).
    sleep: i64,
}

/// Books being read on a thread, to be added to the library.
struct Import {
    selection: Vec<PathBuf>,
    state: Arc<Mutex<ImportState>>,
    /// Home was tapped meanwhile, and answered that it isn't over: again, it leaves.
    leaving: bool,
}

#[derive(Default)]
struct ImportState {
    /// Files read, of how many (0: not known yet).
    done: usize,
    total: usize,
    result: Option<Result<Vec<Book>, String>>,
}

pub struct AudiobooksApp {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    library: Library,
    player: Player,
    root: PathBuf,
    screen: Screen,
    filter: Filter,
    page: usize,
    sheet_page: Option<usize>,
    popup: Option<Popup>,
    browser: Browser,
    import: Option<Import>,
    sleep: Option<(Sleep, Instant, usize)>,
    shown: Shown,
    last_save: Instant,
    /// Whether the user knows the library can't be saved: said once, not at every save while
    /// it keeps failing.
    save_failure_said: bool,
    hub: Hub,
    /// `None`: due now (playback just started).
    last_awake: Option<Instant>,
    covers: RefCell<FxHashMap<(PathBuf, i32, i32), Option<Pixmap>>>,
    /// Whether it may go on playing in the background (the Kindle, started from Titos).
    pub background_allowed: bool,
    background_requested: bool,
    in_background: bool,
    /// Paused from the Quick Panel (the control channel): in the background it waits to be
    /// played again rather than quit, since when.
    remote_paused: Option<Instant>,
    /// What the status bars were last told is playing.
    published: Option<NowPlaying>,
    /// Quitting: nothing plays any more.
    quitting: bool,
}

/// How often the import screen shows how far an import is, at most: an e-ink refresh each.
const IMPORT_EVERY: Duration = Duration::from_secs(1);
/// The sleep timer's choices, in minutes (and the end of the chapter).
pub const SLEEP_MINUTES: [u64; 3] = [15, 30, 45];
/// Paused from the Quick Panel while in the background: how long it waits to be played
/// again before it quits (the Kindle usually sleeps before, and it quits then).
const BACKGROUND_PAUSE_LIMIT: Duration = Duration::from_secs(30 * 60);

fn now() -> i64 {
    ui::chrono::Local::now().timestamp()
}

/// "12:48", "1:02:03".
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// "7h 44m", "44m", "50s".
pub fn length(secs: f64) -> String {
    let s = secs.max(0.0).round() as i64;
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, s / 60 % 60)
    } else if s >= 60 {
        format!("{}m", s / 60)
    } else {
        format!("{}s", s)
    }
}

fn file_size(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("≈ {} MB", (bytes as f64 / 1e6).round())
    } else {
        format!("≈ {} KB", (bytes as f64 / 1e3).ceil())
    }
}

fn speed_label(speed: f32) -> String {
    let s = format!("{:.2}", speed);
    let s = s.trim_end_matches('0');
    let s = if s.ends_with('.') { format!("{}0", s) } else { s.to_string() };
    format!("{}×", s)
}

fn list_dir(dir: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = fs::read_dir(dir).map(|rd| {
        rd.filter_map(|e| e.ok()).filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with('$') {
                return None;
            }
            let meta = fs::metadata(&path).ok()?;
            if meta.is_dir() {
                Some(Entry { path, name, dir: true, size: 0 })
            } else if media::is_audio_file(&path) {
                Some(Entry { path, name, dir: false, size: meta.len() })
            } else {
                None
            }
        }).collect()
    }).unwrap_or_default();
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    entries
}

impl AudiobooksApp {
    /// `root` is where the import browser starts (`/mnt/us`).
    pub fn new(library: Library, root: &Path, hub: &Hub, context: &mut Context) -> AudiobooksApp {
        let tx = hub.clone();
        let player = Player::new(library.data.speed, move || {
            tx.send(Event::Update(UpdateMode::Gui)).ok();
        });
        let mut app = AudiobooksApp {
            id: ID_FEEDER.next(),
            rect: context.fb.rect(),
            children: Vec::new(),
            library,
            player,
            root: root.to_path_buf(),
            screen: Screen::Library,
            filter: Filter::All,
            page: 0,
            sheet_page: None,
            popup: None,
            browser: Browser { dir: root.to_path_buf(), entries: Vec::new(), selected: BTreeSet::new(), page: 0 },
            import: None,
            sleep: None,
            shown: Shown::default(),
            last_save: Instant::now(),
            save_failure_said: false,
            hub: hub.clone(),
            last_awake: Some(Instant::now()),
            covers: RefCell::new(FxHashMap::default()),
            background_allowed: false,
            background_requested: false,
            in_background: false,
            remote_paused: None,
            published: None,
            quitting: false,
        };
        // The Quick Panel of every app and of Titos drives it over this channel.
        let tx = hub.clone();
        if let Err(e) = widgets::listen_now_playing_commands(move |line| { tx.send(Event::Command(line)).ok(); }) {
            eprintln!("Can't open the control channel: {:#}.", e);
        }
        if let Some(trouble) = app.library.trouble.take() {
            hub.send(Event::Notify(trouble)).ok();
        }
        // Ready to resume where it was left, paused.
        if let Some(i) = app.library.current() {
            app.load_book(i, false);
        }
        app
    }

    pub fn save(&mut self) {
        self.sync_position();
        match self.library.save() {
            Ok(()) => self.save_failure_said = false,
            Err(e) => {
                eprintln!("Can't save the library: {:#}.", e);
                // In the background nobody would see it: said back in front, if it still fails.
                if !self.save_failure_said && !self.in_background {
                    self.save_failure_said = true;
                    self.hub.send(Event::Notify(format!("Can't save where you are in your books: {:#}.", e))).ok();
                }
            },
        }
        self.last_save = Instant::now();
    }

    /// Before sleeping, going to the PC or quitting.
    pub fn pause(&mut self) {
        if self.player.state().playing {
            self.player.pause();
        }
        self.save();
        self.publish();
    }

    // ------------------------------------------------------------------ Background

    /// Asked by the `Quit` it sent: go to the background rather than quit.
    pub fn take_background_request(&mut self) -> bool {
        std::mem::take(&mut self.background_requested)
    }

    fn can_background(&self) -> bool {
        self.background_allowed && self.is_playing()
    }

    fn go_background(&mut self, hub: &Hub) {
        self.save();
        self.background_requested = true;
        hub.send(Event::Quit).ok();
    }

    /// Entering or leaving the background: the status bars show the file playing meanwhile.
    pub fn set_background(&mut self, background: bool) {
        self.in_background = background;
        self.popup = None;
        self.sheet_page = None;
        self.children.clear();
        self.shown = Shown::default();
        self.publish();
    }

    /// In the background: stopped by itself (end of the book, sleep timer, error), or paused
    /// from the Quick Panel for too long. Then it quits.
    pub fn done_in_background(&self) -> bool {
        !self.is_playing() && self.import.is_none() && self.remote_paused.is_none_or(|t| t.elapsed() >= BACKGROUND_PAUSE_LIMIT)
    }

    /// Tells the status bars and the Quick Panels what is loaded, as long as it runs: the
    /// book, playing or paused, where in the chapter, the sleep timer. The status bars of
    /// Audiobooks itself don't show it (`widgets::draw_status_bar`).
    fn publish(&mut self) {
        let st = self.player.state();
        let now = self.current().filter(|_| st.file.is_some() && !self.quitting).map(|i| {
            let b = &self.library.data.books[i];
            let c = b.current_chapter();
            let duration = b.chapters[c].duration;
            let mut np = NowPlaying::new("audiobooks", "headphones", &b.title);
            np.playing = st.playing;
            np.position = Some(b.chapter_offset(c).clamp(0.0, duration.max(0.0)));
            np.duration = Some(duration);
            np.sleep = self.sleep_timer();
            np
        });
        if now != self.published {
            widgets::publish_now_playing(now.as_ref());
            self.published = now;
        }
    }

    /// Nothing plays any more: the now playing file goes.
    pub fn stop_publishing(&mut self) {
        self.quitting = true;
        self.publish();
    }

    fn sleep_timer(&self) -> Option<SleepTimer> {
        self.sleep.map(|(sleep, since, _)| match sleep {
            Sleep::Minutes(m) => SleepTimer::Minutes {
                minutes: m as u32,
                left: (m * 60).saturating_sub(since.elapsed().as_secs()) as u32,
            },
            Sleep::EndOfChapter => SleepTimer::EndOfChapter,
        })
    }

    /// A command of the control channel (`widgets::now_playing_command`, from a Quick Panel).
    fn command(&mut self, line: &str, hub: &Hub, rq: &mut RenderQueue) {
        let (verb, arg) = line.split_once(' ').map_or((line, ""), |(v, a)| (v, a.trim()));
        match verb {
            "toggle" | "play" | "pause" => {
                let playing = self.is_playing();
                if playing && verb != "play" {
                    self.player.pause();
                    self.save();
                    self.remote_paused = Some(Instant::now());
                } else if !playing && verb != "pause" {
                    self.start_playing();
                }
            },
            "back" | "forward" => {
                let secs = arg.parse::<f64>().unwrap_or(SKIP);
                self.skip(if verb == "back" { -secs } else { secs });
            },
            "sleep" => {
                let sleep = match arg {
                    "off" => None,
                    "chapter" => Some(Sleep::EndOfChapter),
                    m => match m.parse::<u64>() {
                        Ok(m) if m > 0 => Some(Sleep::Minutes(m)),
                        _ => return,
                    },
                };
                self.set_sleep(sleep, hub);
            },
            // `audiobooks.sh` taking the screen back: the main loop sees the marker as this
            // wakes it (it doesn't poll for it).
            "foreground" => return,
            "open" if !arg.is_empty() => {
                self.open_path(Path::new(arg), hub, rq);
                return;
            },
            _ => {
                eprintln!("Unknown command: {}.", line);
                return;
            },
        }
        self.publish();
        self.shown = Shown::default();
        self.refresh(rq, UpdateMode::Gui);
    }

    fn set_sleep(&mut self, sleep: Option<Sleep>, hub: &Hub) {
        let chapter = self.current().map_or(0, |i| self.library.data.books[i].current_chapter());
        self.sleep = sleep.map(|s| (s, Instant::now(), chapter));
        let msg = match sleep {
            None => "Sleep timer off.".to_string(),
            Some(Sleep::Minutes(m)) => format!("Pausing in {} minutes.", m),
            Some(Sleep::EndOfChapter) => "Pausing at the end of this chapter.".to_string(),
        };
        hub.send(Event::Notify(msg)).ok();
        self.publish();
    }

    /// Opens the book that has this file (imported alone when no book has it) and plays it
    /// from that file: `--open <path>` (File Manager), or `open <path>` on the control channel.
    pub fn open_path(&mut self, path: &Path, hub: &Hub, rq: &mut RenderQueue) {
        let find = |library: &Library| {
            let exact = library.data.books.iter().enumerate()
                .find_map(|(i, b)| b.files.iter().position(|f| f == path).map(|f| (i, f)));
            exact.or_else(|| {
                let canonical = fs::canonicalize(path).ok()?;
                library.data.books.iter().enumerate().find_map(|(i, b)| {
                    b.files.iter().position(|f| fs::canonicalize(f).ok().as_ref() == Some(&canonical)).map(|f| (i, f))
                })
            })
        };
        let found = find(&self.library).or_else(|| match self.library.import(&[path.to_path_buf()]) {
            Ok(_) => find(&self.library),
            Err(e) => {
                hub.send(Event::Notify(format!("{:#}", e))).ok();
                None
            },
        });
        let Some((i, file)) = found else {
            hub.send(Event::Notify(format!("Can't open {}.", path.display()))).ok();
            return;
        };
        self.pause();
        let book = &mut self.library.data.books[i];
        if book.progress.file != file || book.progress.finished {
            book.progress.file = file;
            book.progress.position = 0.0;
            book.progress.finished = false;
        }
        self.load_book(i, true);
        self.last_awake = None;
        self.remote_paused = None;
        self.save();
        self.publish();
        self.show(Screen::Player, rq);
    }

    fn refresh(&self, rq: &mut RenderQueue, mode: UpdateMode) {
        rq.add(RenderData::new(self.id, self.rect, mode));
    }

    // ------------------------------------------------------------------ Playback

    fn current(&self) -> Option<usize> {
        self.library.current()
    }

    fn load_book(&mut self, index: usize, play: bool) {
        let book = &mut self.library.data.books[index];
        if book.progress.finished && play {
            // Listening again from the start.
            book.reset();
        }
        if book.progress.file >= book.files.len() {
            book.progress.file = 0;
            book.progress.position = 0.0;
        }
        let path = book.files[book.progress.file].clone();
        let position = book.progress.position;
        if play {
            book.progress.last_played = Some(now());
        }
        self.library.data.current = Some(book.id.clone());
        self.player.load(&path, position, play);
        self.shown = Shown::default();
    }

    /// Copies the player's position into the current book.
    fn sync_position(&mut self) {
        let Some(i) = self.current() else { return };
        let st = self.player.state();
        let book = &mut self.library.data.books[i];
        if st.file.as_deref() == book.files.get(book.progress.file).map(PathBuf::as_path) && !st.ended {
            book.progress.position = st.position;
        }
    }

    pub fn is_playing(&self) -> bool {
        self.player.state().playing
    }

    /// Goes to `position` in file `file` of the current book.
    fn seek_to(&mut self, file: usize, position: f64) {
        let Some(i) = self.current() else { return };
        let playing = self.is_playing();
        let book = &mut self.library.data.books[i];
        let file = file.min(book.files.len() - 1);
        // Not the very end: a container can't seek there (the skip did nothing).
        let position = position.clamp(0.0, (book.durations[file] - 1.0).max(0.0));
        book.progress.finished = false;
        if file != book.progress.file {
            book.progress.file = file;
            book.progress.position = position;
            let path = book.files[file].clone();
            self.player.load(&path, position, playing);
        } else {
            book.progress.position = position;
            self.player.seek(position);
        }
    }

    fn go_to_chapter(&mut self, index: usize) {
        let Some(i) = self.current() else { return };
        if let Some(c) = self.library.data.books[i].chapters.get(index) {
            let (file, start) = (c.file, c.start);
            self.seek_to(file, start);
        }
    }

    fn skip(&mut self, delta: f64) {
        self.sync_position();
        let Some(i) = self.current() else { return };
        let book = &self.library.data.books[i];
        let (mut file, mut position) = (book.progress.file, book.progress.position + delta);
        // Across files, for books made of several.
        while position < 0.0 && file > 0 {
            file -= 1;
            position += book.durations[file];
        }
        while position > book.durations[file] && file + 1 < book.files.len() {
            position -= book.durations[file];
            file += 1;
        }
        self.seek_to(file, position);
    }

    /// Called on the player's ticks: follows the position, the end of files, the sleep
    /// timer, errors; redraws what changed.
    fn on_tick(&mut self, hub: &Hub, rq: &mut RenderQueue) {
        if let Some(error) = self.player.take_error() {
            hub.send(Event::Notify(error)).ok();
        }
        let Some(i) = self.current() else { return };
        let st = self.player.state();
        if st.ended {
            let book = &mut self.library.data.books[i];
            if book.progress.file + 1 < book.files.len() {
                book.progress.file += 1;
                book.progress.position = 0.0;
                let path = book.files[book.progress.file].clone();
                self.player.load(&path, 0.0, true);
            } else {
                book.progress.position = book.durations.last().copied().unwrap_or(0.0);
                book.progress.finished = true;
                // An "end of chapter" timer set in the last one: done (it paused the next
                // play at its first tick, the chapter being another).
                self.sleep = None;
                self.player.load(&book.files[0].clone(), 0.0, false);
                book.progress.file = 0;
                book.progress.position = 0.0;
                hub.send(Event::Notify(format!("Finished {}.", book.title))).ok();
                self.save();
                self.refresh(rq, UpdateMode::Gui);
                return;
            }
        } else {
            self.sync_position();
        }
        let playing = st.playing;
        if playing {
            self.library.data.books[i].progress.last_played = Some(now());
            if self.last_save.elapsed() >= SAVE_EVERY {
                self.save();
            }
            if due(self.last_awake, AWAKE_EVERY) {
                self.last_awake = Some(Instant::now());
                #[cfg(not(feature = "emulator"))]
                ui::kindle::reset_screensaver_timer();
            }
        }
        let chapter = self.library.data.books[i].current_chapter();
        if let Some((sleep, since, start_chapter)) = self.sleep {
            let due = match sleep {
                Sleep::Minutes(m) => since.elapsed() >= Duration::from_secs(m * 60),
                Sleep::EndOfChapter => chapter != start_chapter,
            };
            // Stopped as by the pause button: the output (gst-launch) is closed at once, the
            // position saved, and nothing keeps the Kindle awake any more (`AWAKE_EVERY` is
            // only while playing): powerd's screen saver comes in its time and the Kindle
            // sleeps. In the background, Audiobooks then quits (`done_in_background`).
            // Run out while paused by hand: it's over, or it would stop the book right after
            // the next play.
            if due {
                self.sleep = None;
            }
            if due && playing {
                self.remote_paused = None;
                self.player.pause();
                self.save();
                hub.send(Event::Notify("Sleep timer: paused.".to_string())).ok();
            }
        }
        self.publish();
        self.redraw_progress(rq);
    }

    fn redraw_progress(&mut self, rq: &mut RenderQueue) {
        let Some(i) = self.current() else { return };
        let book = &self.library.data.books[i];
        let shown = Shown {
            chapter: book.current_chapter(),
            second: book.elapsed().floor() as i64,
            playing: self.is_playing(),
            sleep: match self.sleep_timer() {
                None => -1,
                Some(SleepTimer::EndOfChapter) => 0,
                Some(SleepTimer::Minutes { left, .. }) => i64::from(left.div_ceil(60).max(1)),
            },
        };
        if shown == self.shown {
            return;
        }
        let old = std::mem::replace(&mut self.shown, shown);
        match self.screen {
            Screen::Player if self.sheet_page.is_none() && self.popup.is_none() => {
                if old.chapter != shown.chapter {
                    rq.add(RenderData::new(self.id, self.player_text_rect(), UpdateMode::Gui));
                }
                // A jump of more than the tick is a seek (skip, slider, a Quick Panel).
                let jumped = (shown.second - old.second).abs() > 1;
                if !shown.playing || old.playing != shown.playing || old.chapter != shown.chapter || jumped
                   || shown.second / PROGRESS_EVERY != old.second / PROGRESS_EVERY {
                    rq.add(RenderData::no_wait(self.id, self.progress_rect(), UpdateMode::Gui));
                }
                if old.playing != shown.playing {
                    rq.add(RenderData::new(self.id, self.controls_rect(), UpdateMode::Gui));
                }
                if old.sleep != shown.sleep {
                    rq.add(RenderData::no_wait(self.id, self.bottom_buttons()[2], UpdateMode::Gui));
                }
            },
            Screen::Library if self.popup.is_none() => {
                // The card's text changes slowly: every 30 s, on chapters and play/pause.
                if old.chapter != shown.chapter || old.playing != shown.playing || shown.second / 30 != old.second / 30 {
                    if let Some(card) = self.continue_card() {
                        rq.add(RenderData::no_wait(self.id, card, UpdateMode::Gui));
                    }
                }
            },
            _ => (),
        }
    }

    // ------------------------------------------------------------------ Layout

    fn status_rect(&self) -> Rectangle {
        let r = self.rect;
        rect![r.min.x, r.min.y, r.max.x, r.min.y + px(widgets::STATUS_BAR_HEIGHT)]
    }

    fn header_rect(&self) -> Rectangle {
        let s = self.status_rect();
        rect![s.min.x, s.max.y, s.max.x, s.max.y + px(HEADER_HEIGHT)]
    }

    fn top(&self) -> i32 {
        self.header_rect().max.y
    }

    /// Home leaves the app from the Library; on the other screens, an arrow goes back to it.
    fn header(&self) -> Header<'static> {
        let (lead, title) = match self.screen {
            Screen::Library => ("home-o", TITLE),
            Screen::Player => ("arrow-left", TITLE),
            Screen::Import => ("arrow-left", "Import Books"),
        };
        Header::new(title).lead(lead).item(HeaderItem::Icon("more"))
    }

    /// Where the header's menus hang: under the "more" button, below the header's line.
    fn menu_anchor(&self, fonts: &mut Fonts) -> Rectangle {
        let h = self.header_rect();
        let b = self.header().hit_rect(fonts, &h, HeaderHit::Item(0));
        rect![b.min.x, h.min.y, b.max.x, h.max.y]
    }

    // Library

    fn import_button(&self) -> Rectangle {
        let (m, t) = (px(MARGIN), self.top());
        rect![self.rect.max.x - m - px(320.0), t + px(36.0), self.rect.max.x - m, t + px(146.0)]
    }

    fn continue_card(&self) -> Option<Rectangle> {
        self.library.continue_listening()?;
        let (m, t) = (px(MARGIN), self.top());
        Some(rect![self.rect.min.x + m, t + px(262.0), self.rect.max.x - m, t + px(612.0)])
    }

    fn card_play_center(&self, card: &Rectangle) -> Point {
        pt!(card.max.x - px(100.0), card.center().y)
    }

    fn chips_rect(&self) -> Rectangle {
        let m = px(MARGIN);
        let y = self.continue_card().map_or(self.top() + px(180.0), |c| c.max.y + px(36.0));
        rect![self.rect.min.x + m, y, self.rect.max.x - m, y + px(96.0)]
    }

    fn chip_rects(&self, fonts: &mut Fonts) -> Vec<(Rectangle, Filter)> {
        let c = self.chips_rect();
        let pad = px(34.0);
        let widths: Vec<i32> = FILTERS.iter().map(|(_, l)| text_width(fonts, &BODY, l) + 2 * pad).collect();
        let gap = ((c.width() as i32 - widths.iter().sum::<i32>()) / (FILTERS.len() as i32 - 1)).max(px(8.0));
        let mut x = c.min.x;
        FILTERS.iter().zip(widths).map(|((f, _), w)| {
            let r = rect![x, c.min.y, x + w, c.max.y];
            x += w + gap;
            (r, *f)
        }).collect()
    }

    fn filtered(&self) -> Vec<usize> {
        let skip = self.library.continue_listening();
        self.library.data.books.iter().enumerate().filter(|(i, b)| {
            match self.filter {
                // The book in the card isn't listed twice.
                Filter::All => Some(*i) != skip,
                Filter::Listening => b.status() == Status::Listening,
                Filter::Finished => b.status() == Status::Finished,
                Filter::NotStarted => b.status() == Status::NotStarted,
            }
        }).map(|(i, _)| i).collect()
    }

    /// Rows of the current page, and the number of pages.
    fn book_rows(&self) -> (Vec<(Rectangle, usize)>, usize) {
        let m = px(MARGIN);
        let top = self.chips_rect().max.y + px(22.0);
        let bottom = self.rect.max.y - px(56.0);
        let row = px(ROW_H);
        let per_page = ((bottom - top) / row).max(1) as usize;
        let books = self.filtered();
        let pages = books.len().div_ceil(per_page).max(1);
        let page = self.page.min(pages - 1);
        let rows = books.into_iter().skip(page * per_page).take(per_page).enumerate().map(|(k, i)| {
            let y = top + k as i32 * row;
            (rect![self.rect.min.x + m, y, self.rect.max.x - m, y + row], i)
        }).collect();
        (rows, pages)
    }

    fn row_more_rect(&self, row: &Rectangle) -> Rectangle {
        rect![row.max.x - px(100.0), row.min.y, row.max.x, row.max.y]
    }

    // Player

    /// How much shorter than the Oasis' (1680 px) the player is: the cover gives it up, and
    /// what's under the cover moves up by as much. On the Voyage (1448 px) the controls would
    /// otherwise be under the bottom buttons.
    fn player_squeeze(&self) -> i32 {
        // Oasis: the bottom buttons start 1341 px under the top, 67 px under the controls.
        let need = self.top() + px(1341.0);
        (need - self.bottom_buttons()[0].min.y).clamp(0, px(300.0))
    }

    /// The top of what's under the cover: `top()` on the Oasis, higher on a shorter screen.
    fn player_top(&self) -> i32 {
        self.top() - self.player_squeeze()
    }

    fn cover_rect(&self) -> Rectangle {
        let (cx, t) = (self.rect.center().x, self.top());
        // 480 × 580 on the Oasis; as tall as there's room for, and as wide in proportion.
        let h = px(580.0) - self.player_squeeze();
        let half = px(240.0) * h / px(580.0);
        rect![cx - half, t + px(36.0), cx + half, t + px(36.0) + h]
    }

    /// Title, author, chapter.
    fn player_text_rect(&self) -> Rectangle {
        let t = self.player_top();
        rect![self.rect.min.x, t + px(626.0), self.rect.max.x, t + px(946.0)]
    }

    fn slider_y(&self) -> i32 {
        self.player_top() + px(990.0)
    }

    fn slider_span(&self) -> (i32, i32) {
        let m = px(MARGIN) + px(54.0);
        (self.rect.min.x + m, self.rect.max.x - m)
    }

    /// The slider and the times under it.
    fn progress_rect(&self) -> Rectangle {
        let y = self.slider_y();
        rect![self.rect.min.x, y - px(44.0), self.rect.max.x, y + px(92.0)]
    }

    fn controls_rect(&self) -> Rectangle {
        let y = self.player_top() + px(1178.0);
        rect![self.rect.min.x, y - px(96.0), self.rect.max.x, y + px(96.0)]
    }

    fn control_items(&self) -> [(Point, i32, Action); 5] {
        let c = self.controls_rect().center();
        let r = px(80.0);
        [
            (pt!(c.x - px(445.0), c.y), r, Action::PrevChapter),
            (pt!(c.x - px(235.0), c.y), r, Action::Skip(-SKIP)),
            (c, px(96.0), Action::TogglePlay),
            (pt!(c.x + px(235.0), c.y), r, Action::Skip(SKIP)),
            (pt!(c.x + px(445.0), c.y), r, Action::NextChapter),
        ]
    }

    /// Chapters, speed, sleep timer.
    fn bottom_buttons(&self) -> [Rectangle; 3] {
        let (m, b, gap) = (px(MARGIN), self.rect.max.y - px(30.0), px(24.0));
        let w = (self.rect.width() as i32 - 2 * m - 2 * gap) / 3;
        let x = |i: i32| self.rect.min.x + m + i * (w + gap);
        [rect![x(0), b - px(104.0), x(0) + w, b],
         rect![x(1), b - px(104.0), x(1) + w, b],
         rect![x(2), b - px(104.0), self.rect.max.x - m, b]]
    }

    // Chapters sheet

    fn sheet_rect(&self) -> Rectangle {
        let m = px(MARGIN) - px(14.0);
        rect![self.rect.min.x + m, self.top() + px(30.0), self.rect.max.x - m, self.bottom_buttons()[0].min.y - px(40.0)]
    }

    fn sheet_close_rect(&self) -> Rectangle {
        let s = self.sheet_rect();
        rect![s.max.x - px(130.0), s.min.y, s.max.x, s.min.y + px(150.0)]
    }

    fn chapters_per_page(&self) -> usize {
        let s = self.sheet_rect();
        ((s.height() as i32 - px(170.0) - px(70.0)) / px(CHAPTER_ROW_H)).max(1) as usize
    }

    fn chapter_rows(&self, page: usize) -> Vec<(Rectangle, usize)> {
        let Some(i) = self.current() else { return Vec::new() };
        let s = self.sheet_rect();
        let per = self.chapters_per_page();
        let row = px(CHAPTER_ROW_H);
        let top = s.min.y + px(170.0);
        let count = self.library.data.books[i].chapters.len();
        (page * per..count.min((page + 1) * per)).enumerate().map(|(k, c)| {
            let y = top + k as i32 * row;
            (rect![s.min.x + px(24.0), y, s.max.x - px(24.0), y + row], c)
        }).collect()
    }

    fn chapter_pages(&self) -> usize {
        self.current().map_or(1, |i| self.library.data.books[i].chapters.len().div_ceil(self.chapters_per_page()).max(1))
    }

    // Import

    fn path_box(&self) -> Rectangle {
        let (m, t) = (px(MARGIN), self.top());
        rect![self.rect.min.x + m, t + px(120.0), self.rect.max.x - m, t + px(232.0)]
    }

    fn footer_rect(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.max.y - px(FOOTER_H), self.rect.max.x, self.rect.max.y]
    }

    fn import_confirm(&self) -> Rectangle {
        let (f, m) = (self.footer_rect(), px(MARGIN));
        rect![f.max.x - m - px(320.0), f.min.y + px(26.0), f.max.x - m, f.max.y - px(26.0)]
    }

    fn entry_rows(&self) -> (Vec<(Rectangle, usize)>, usize) {
        let m = px(MARGIN);
        let top = self.path_box().max.y + px(24.0);
        let bottom = self.footer_rect().min.y - px(50.0);
        let row = px(IMPORT_ROW_H);
        let per = ((bottom - top) / row).max(1) as usize;
        let n = self.browser.entries.len();
        let pages = n.div_ceil(per).max(1);
        let page = self.browser.page.min(pages - 1);
        let rows = (page * per..n.min((page + 1) * per)).enumerate().map(|(k, e)| {
            let y = top + k as i32 * row;
            (rect![self.rect.min.x + m, y, self.rect.max.x - m, y + row], e)
        }).collect();
        (rows, pages)
    }

    // ------------------------------------------------------------------ Hits

    fn action_at(&self, p: Point, fonts: &mut Fonts) -> Option<Action> {
        if let Some(popup) = &self.popup {
            return Some(match popup.hit(p) {
                widgets::MenuHit::Item(a) => a.clone(),
                _ => Action::Nothing,
            });
        }

        if self.header_rect().includes(p) {
            return Some(match self.header().hit(fonts, &self.header_rect(), p) {
                Some(HeaderHit::Lead) => Action::Home,
                Some(HeaderHit::Item(_)) => Action::HeaderMenu,
                None => Action::Show(Screen::Library),
            });
        }
        match self.screen {
            Screen::Library => self.library_action(p, fonts),
            Screen::Player => self.player_action(p),
            Screen::Import => self.import_action(p),
        }
    }

    fn library_action(&self, p: Point, fonts: &mut Fonts) -> Option<Action> {
        if self.import_button().includes(p) {
            return Some(Action::Show(Screen::Import));
        }
        if let (Some(card), Some(i)) = (self.continue_card(), self.library.continue_listening()) {
            if card.includes(p) {
                let c = self.card_play_center(&card);
                let r = px(90.0);
                if (p.x - c.x).abs() < r && (p.y - c.y).abs() < r {
                    return Some(Action::PlayBook(i));
                }
                return Some(Action::OpenBook(i));
            }
        }
        if let Some((_, f)) = self.chip_rects(fonts).into_iter().find(|(r, _)| r.includes(p)) {
            return Some(Action::Filter(f));
        }
        let (rows, _) = self.book_rows();
        rows.into_iter().find(|(r, _)| r.includes(p)).map(|(r, i)| {
            if self.row_more_rect(&r).includes(p) { Action::BookMenu(i) } else { Action::OpenBook(i) }
        })
    }

    fn player_action(&self, p: Point) -> Option<Action> {
        if let Some(page) = self.sheet_page {
            let s = self.sheet_rect();
            if !s.includes(p) || self.sheet_close_rect().includes(p) {
                return Some(Action::CloseSheet);
            }
            return self.chapter_rows(page).into_iter().find(|(r, _)| r.includes(p)).map(|(_, c)| Action::GoToChapter(c));
        }
        self.current()?;
        let [chapters, speed, sleep] = self.bottom_buttons();
        if chapters.includes(p) {
            return Some(Action::ShowChapters);
        }
        if speed.includes(p) {
            return Some(Action::SpeedMenu);
        }
        if sleep.includes(p) {
            return Some(Action::SleepMenu);
        }
        for (c, r, action) in self.control_items() {
            if (p.x - c.x).abs() <= r && (p.y - c.y).abs() <= r {
                return Some(action);
            }
        }
        let (x0, x1) = self.slider_span();
        let y = self.slider_y();
        if (p.y - y).abs() <= px(50.0) && p.x >= x0 - px(30.0) && p.x <= x1 + px(30.0) {
            return Some(Action::SeekFraction(((p.x - x0) as f64 / (x1 - x0) as f64).clamp(0.0, 1.0)));
        }
        if self.cover_rect().includes(p) {
            return Some(Action::TogglePlay);
        }
        None
    }

    fn import_action(&self, p: Point) -> Option<Action> {
        if self.path_box().includes(p) {
            return Some(Action::PathMenu);
        }
        if self.import_confirm().includes(p) {
            return Some(Action::Import);
        }
        let (rows, _) = self.entry_rows();
        rows.into_iter().find(|(r, _)| r.includes(p)).map(|(r, e)| {
            let entry = &self.browser.entries[e];
            // A folder opens, but its check box selects it (all the books in it).
            let zone = import_row(entry, false).layout(&r).control;
            if entry.dir && zone.is_some_and(|z| !z.includes(p)) {
                Action::Browse(entry.path.clone())
            } else {
                Action::ToggleFile(entry.path.clone())
            }
        })
    }

    // ------------------------------------------------------------------ Actions

    fn show_popup(&mut self, items: Vec<(String, Action, bool)>, anchor: Rectangle, above: bool, fonts: &mut Fonts) {
        let items = items.into_iter().map(|(t, a, c)| widgets::MenuItem::new(t, a).checked(c)).collect();
        let menu = widgets::Menu::new(items, anchor, self.rect, fonts);
        self.popup = Some(if above { menu.above(anchor) } else { menu });
    }

    fn show(&mut self, screen: Screen, rq: &mut RenderQueue) {
        if screen == Screen::Import && self.screen != Screen::Import {
            let dir = if self.browser.dir.is_dir() { self.browser.dir.clone() } else { self.root.clone() };
            self.browse(dir);
            self.browser.selected.clear();
        }
        if screen == Screen::Library {
            self.page = 0;
        }
        self.screen = screen;
        self.sheet_page = None;
        self.shown = Shown::default();
        self.refresh(rq, UpdateMode::Full);
    }

    fn browse(&mut self, dir: PathBuf) {
        self.browser.entries = list_dir(&dir);
        self.browser.dir = dir;
        self.browser.page = 0;
    }

    /// Reads the books of `selection` on a thread, which wakes the app as it goes
    /// (`Event::WakeUp`, at most every `IMPORT_EVERY`) and when it's done.
    fn start_import(&mut self, selection: Vec<PathBuf>, hub: &Hub) {
        let state = Arc::new(Mutex::new(ImportState::default()));
        let importer = self.library.importer();
        let (state2, hub, files) = (state.clone(), hub.clone(), selection.clone());
        thread::spawn(move || {
            let mut told = Instant::now();
            let result = importer.read(&files, &mut |done, total| {
                {
                    let mut st = state2.lock().unwrap();
                    (st.done, st.total) = (done, total);
                }
                if done == 0 || told.elapsed() >= IMPORT_EVERY {
                    told = Instant::now();
                    hub.send(Event::WakeUp).ok();
                }
            }).map_err(|e| format!("{:#}", e));
            state2.lock().unwrap().result = Some(result);
            hub.send(Event::WakeUp).ok();
        });
        self.import = Some(Import { selection, state, leaving: false });
    }

    /// "Importing 3 / 40…", while books are being imported.
    fn import_label(&self) -> Option<String> {
        self.import.as_ref().map(|import| {
            let st = import.state.lock().unwrap();
            match st.total {
                0 => "Importing…".to_string(),
                total => format!("Importing {} / {}…", (st.done + 1).min(total), total),
            }
        })
    }

    /// The import's thread woke the app: how far it is, or its books.
    fn on_import(&mut self, hub: &Hub, rq: &mut RenderQueue) {
        let Some(import) = &self.import else { return };
        let Some(result) = import.state.lock().unwrap().result.take() else {
            if self.screen == Screen::Import {
                rq.add(RenderData::no_wait(self.id, self.footer_rect(), UpdateMode::Gui));
            }
            return;
        };
        let Some(import) = self.import.take() else { return };
        let mut added = 0;
        let msg = match result {
            Ok(books) => {
                added = self.library.add(books);
                match added {
                    0 => "Already in the library.".to_string(),
                    1 => "Imported 1 book.".to_string(),
                    n => format!("Imported {} books.", n),
                }
            },
            Err(e) => e,
        };
        hub.send(Event::Notify(msg)).ok();
        if added > 0 {
            // The books moved: a menu open on one would act on another.
            self.popup = None;
            self.filter = Filter::All;
            self.save();
            for path in &import.selection {
                self.browser.selected.remove(path);
            }
            if self.screen == Screen::Import && self.browser.selected.is_empty() {
                return self.show(Screen::Library, rq);
            }
        }
        self.refresh(rq, UpdateMode::Gui);
    }

    /// Leaving would stop the import: said the first time. Whether to stay.
    fn stay_for_import(&mut self, hub: &Hub) -> bool {
        let Some(label) = self.import_label() else { return false };
        match &mut self.import {
            Some(import) if !import.leaving => {
                import.leaving = true;
                hub.send(Event::Notify(format!("{} Leave again to stop it.", label))).ok();
                true
            },
            _ => false,
        }
    }

    fn do_action(&mut self, action: Action, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        self.popup = None;
        match action {
            Action::Nothing => (),
            Action::Home => match self.screen {
                // Back to Titos; still playing if it was.
                Screen::Library if self.can_background() => self.go_background(hub),
                Screen::Library => {
                    if !self.stay_for_import(hub) {
                        self.pause();
                        hub.send(Event::Quit).ok();
                    }
                },
                _ => self.show(Screen::Library, rq),
            },
            Action::Exit => {
                if !self.stay_for_import(hub) {
                    self.pause();
                    hub.send(Event::Quit).ok();
                }
            },
            Action::Background => {
                if self.can_background() {
                    self.go_background(hub);
                }
            },
            Action::Show(screen) => {
                if screen != self.screen || self.sheet_page.is_some() {
                    self.show(screen, rq);
                    return;
                }
            },
            Action::HeaderMenu => {
                let sleep = match self.sleep {
                    None => "Sleep timer".to_string(),
                    Some((Sleep::Minutes(m), since, _)) => {
                        let left = (m * 60).saturating_sub(since.elapsed().as_secs()).div_ceil(60);
                        format!("Sleep timer: {} min left", left)
                    },
                    Some((Sleep::EndOfChapter, _, _)) => "Sleep timer: end of chapter".to_string(),
                };
                let mut items = vec![("Library".to_string(), Action::Show(Screen::Library), false)];
                if self.current().is_some() {
                    items.push(("Now playing".to_string(), Action::Show(Screen::Player), false));
                }
                items.push(("Import books".to_string(), Action::Show(Screen::Import), false));
                items.push((sleep, Action::SleepMenu, false));
                if self.can_background() {
                    items.push(("Play in background".to_string(), Action::Background, false));
                    items.push(("Stop and exit".to_string(), Action::Exit, false));
                } else {
                    items.push(("Exit".to_string(), Action::Exit, false));
                }
                let anchor = self.menu_anchor(&mut context.fonts);
                self.show_popup(items, anchor, false, &mut context.fonts);
            },
            Action::SleepMenu => {
                let current = self.sleep.map(|(s, _, _)| s);
                let mut items = vec![("Off".to_string(), Action::SetSleep(None), current.is_none())];
                for m in SLEEP_MINUTES {
                    items.push((format!("{} minutes", m), Action::SetSleep(Some(Sleep::Minutes(m))),
                                current == Some(Sleep::Minutes(m))));
                }
                items.push(("End of chapter".to_string(), Action::SetSleep(Some(Sleep::EndOfChapter)),
                            current == Some(Sleep::EndOfChapter)));
                // From the player's button: above it.
                if self.screen == Screen::Player && self.sheet_page.is_none() {
                    let anchor = self.bottom_buttons()[2];
                    self.show_popup(items, anchor, true, &mut context.fonts);
                } else {
                    let anchor = self.menu_anchor(&mut context.fonts);
                    self.show_popup(items, anchor, false, &mut context.fonts);
                }
            },
            Action::SetSleep(sleep) => self.set_sleep(sleep, hub),
            Action::OpenBook(i) => {
                if self.current() != Some(i) {
                    self.pause();
                    self.load_book(i, false);
                }
                self.show(Screen::Player, rq);
                return;
            },
            Action::PlayBook(i) => {
                if self.current() != Some(i) {
                    self.pause();
                    self.load_book(i, true);
                } else if self.is_playing() {
                    self.player.pause();
                    self.save();
                } else {
                    self.start_playing();
                }
                self.show(Screen::Player, rq);
                return;
            },
            Action::BookMenu(i) => {
                let finished = self.library.data.books[i].progress.finished;
                let items = vec![
                    ("Play".to_string(), Action::PlayBook(i), false),
                    (if finished { "Mark as not started" } else { "Mark as finished" }.to_string(),
                     Action::SetFinished(i, !finished), false),
                    ("Remove from library".to_string(), Action::Remove(i), false),
                ];
                let (rows, _) = self.book_rows();
                if let Some((r, _)) = rows.iter().find(|(_, b)| *b == i) {
                    let anchor = self.row_more_rect(r);
                    let above = anchor.max.y + px(400.0) > self.rect.max.y;
                    self.show_popup(items, anchor, above, &mut context.fonts);
                }
            },
            Action::SetFinished(i, finished) => {
                if self.current() == Some(i) {
                    self.player.pause();
                }
                let book = &mut self.library.data.books[i];
                book.reset();
                book.progress.finished = finished;
                if finished {
                    book.progress.last_played = Some(now());
                }
                if self.current() == Some(i) {
                    self.load_book(i, false);
                }
                self.save();
            },
            Action::Remove(i) => {
                if self.current() == Some(i) {
                    self.player.pause();
                }
                let title = self.library.data.books[i].title.clone();
                self.library.remove(i);
                self.save();
                // No longer "now playing" in the status bars and the Quick Panels.
                self.publish();
                hub.send(Event::Notify(format!("Removed {} (the files are still on the Kindle).", title))).ok();
            },
            Action::Filter(f) => {
                self.filter = f;
                self.page = 0;
            },
            Action::Page(forward) => {
                match (self.screen, self.sheet_page) {
                    (Screen::Player, Some(page)) => {
                        let pages = self.chapter_pages();
                        let next = if forward { (page + 1).min(pages - 1) } else { page.saturating_sub(1) };
                        if next == page {
                            return;
                        }
                        self.sheet_page = Some(next);
                    },
                    (Screen::Library, _) => {
                        let (_, pages) = self.book_rows();
                        let next = if forward { (self.page + 1).min(pages - 1) } else { self.page.saturating_sub(1) };
                        if next == self.page {
                            return;
                        }
                        self.page = next;
                    },
                    (Screen::Import, _) => {
                        let (_, pages) = self.entry_rows();
                        let page = self.browser.page;
                        let next = if forward { (page + 1).min(pages - 1) } else { page.saturating_sub(1) };
                        if next == page {
                            return;
                        }
                        self.browser.page = next;
                    },
                    _ => return,
                }
            },
            Action::TogglePlay => {
                if self.is_playing() {
                    self.player.pause();
                    self.save();
                } else {
                    self.start_playing();
                }
                self.redraw_progress(rq);
                return;
            },
            Action::Skip(delta) => {
                self.skip(delta);
                self.redraw_progress(rq);
                return;
            },
            Action::PrevChapter | Action::NextChapter => {
                self.sync_position();
                if let Some(i) = self.current() {
                    let book = &self.library.data.books[i];
                    let c = book.current_chapter();
                    let target = if action == Action::NextChapter {
                        if c + 1 >= book.chapters.len() {
                            return;
                        }
                        c + 1
                    } else if book.chapter_offset(c) > RESTART_THRESHOLD || c == 0 {
                        c
                    } else {
                        c - 1
                    };
                    self.go_to_chapter(target);
                    self.redraw_progress(rq);
                }
                return;
            },
            Action::SeekFraction(fraction) => {
                if let Some(i) = self.current() {
                    let book = &self.library.data.books[i];
                    let c = &book.chapters[book.current_chapter()];
                    let (file, position) = (c.file, c.start + fraction * c.duration);
                    self.seek_to(file, position);
                    self.redraw_progress(rq);
                }
                return;
            },
            Action::ShowChapters => {
                let current = self.current().map_or(0, |i| self.library.data.books[i].current_chapter());
                self.sheet_page = Some(current / self.chapters_per_page());
            },
            Action::CloseSheet => {
                self.sheet_page = None;
                self.refresh(rq, UpdateMode::Full);
                return;
            },
            Action::GoToChapter(c) => {
                self.go_to_chapter(c);
                self.sheet_page = None;
                self.shown = Shown::default();
                self.refresh(rq, UpdateMode::Full);
                return;
            },
            Action::SpeedMenu => {
                let speed = self.library.data.speed;
                let items = SPEEDS.iter().map(|&s| (speed_label(s), Action::SetSpeed(s), s == speed)).collect();
                let anchor = self.bottom_buttons()[1];
                self.show_popup(items, anchor, true, &mut context.fonts);
            },
            Action::SetSpeed(speed) => {
                self.library.data.speed = speed;
                self.player.set_speed(speed);
                self.save();
            },
            Action::Browse(dir) => self.browse(dir),
            Action::PathMenu => {
                // The folders from `root` down to the current one.
                let mut items = Vec::new();
                let mut dir = Some(self.browser.dir.as_path());
                while let Some(d) = dir {
                    items.push((d.display().to_string(), Action::Browse(d.to_path_buf()), d == self.browser.dir));
                    if d == self.root {
                        break;
                    }
                    dir = d.parent();
                }
                items.reverse();
                let anchor = self.path_box();
                self.show_popup(items, anchor, false, &mut context.fonts);
                if let Some(p) = self.popup.as_mut() {
                    p.rect.min.x = anchor.min.x;
                    p.rect.max.x = anchor.max.x;
                }
            },
            Action::ToggleFile(path) => {
                if !self.browser.selected.remove(&path) {
                    self.browser.selected.insert(path);
                }
                rq.add(RenderData::new(self.id, rect![self.rect.min.x, self.path_box().max.y, self.rect.max.x, self.rect.max.y],
                                       UpdateMode::Gui));
                return;
            },
            Action::Import => {
                if self.import.is_some() {
                    return;
                }
                if self.browser.selected.is_empty() {
                    hub.send(Event::Notify("Select folders or files to import first.".to_string())).ok();
                    return;
                }
                let selection: Vec<PathBuf> = self.browser.selected.iter().cloned().collect();
                // Reading tags and durations takes a moment.
                self.start_import(selection, hub);
            },
        }
        self.refresh(rq, UpdateMode::Gui);
    }

    fn start_playing(&mut self) {
        let Some(i) = self.current() else { return };
        let st = self.player.state();
        let book = &self.library.data.books[i];
        let expected = book.files.get(book.progress.file);
        if book.progress.finished || st.file.as_ref() != expected {
            self.load_book(i, true);
        } else {
            self.library.data.books[i].progress.last_played = Some(now());
            self.player.play();
        }
        // Not `Instant::now() - AWAKE_EVERY`: that panics in the first minute after boot
        // (CLOCK_MONOTONIC starts at 0 there).
        self.last_awake = None;
        self.remote_paused = None;
    }

    /// The page turn buttons: pages on lists, skips on the player.
    fn page_button(&mut self, forward: bool, hub: &Hub, rq: &mut RenderQueue, context: &mut Context) {
        if self.popup.is_some() {
            return;
        }
        if self.screen == Screen::Player && self.sheet_page.is_none() {
            self.do_action(Action::Skip(if forward { SKIP } else { -SKIP }), hub, rq, context);
        } else {
            self.do_action(Action::Page(forward), hub, rq, context);
        }
    }

    // ------------------------------------------------------------------ Drawing

    fn render_status(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        widgets::draw_status_bar(fb, fonts, &self.status_rect(), &widgets::Status::now());
    }

    fn render_header(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        self.header().draw(fb, fonts, &self.header_rect());
    }

    fn cover_pixmap(&self, path: &Path, w: i32, h: i32) -> Option<Pixmap> {
        self.covers.borrow_mut().entry((path.to_path_buf(), w, h)).or_insert_with(|| {
            let image = Image::open(path)?;
            let (iw, ih) = image.dims();
            let scale = (w as f32 / iw).min(h as f32 / ih);
            image.pixmap(scale, 1)
        }).clone()
    }

    /// The book's cover in `r` (fitted, bottom-centered), or one drawn from its title.
    fn render_cover(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, book: usize, r: Rectangle, big: bool) {
        let b = &self.library.data.books[book];
        let (w, h) = (r.width() as i32, r.height() as i32);
        if let Some(pixmap) = b.cover.as_deref().and_then(|p| self.cover_pixmap(p, w, h)) {
            let (pw, ph) = (pixmap.width as i32, pixmap.height as i32);
            let x = r.center().x - pw / 2;
            let y = r.max.y - ph;
            fb.draw_pixmap(&pixmap, pt!(x, y));
            // Dark mode inverts the whole screen: the cover is inverted back.
            if fb.inverted() {
                fb.invert_region(&rect![x, y, x + pw, y + ph]);
            }
            outline(fb, &rect![x, y, x + pw, y + ph], 0, px(2.0), GRAY08);
            return;
        }
        fb.draw_rectangle(&r, WHITE);
        outline(fb, &r, 0, px(if big { 3.0 } else { 2.0 }), GRAY06);
        let pad = if big { px(44.0) } else { px(12.0) };
        // The largest size where no word has to be cut.
        let sizes: &[u32] = if big { &[190, 160, 130, 110] } else { &[58, 50, 42, 36] };
        let widest = |fonts: &mut Fonts, size: u32| {
            let style = serif(Variant::BOLD, size);
            b.title.split_whitespace().map(|w| text_width(fonts, &style, w)).max().unwrap_or(0)
        };
        let size = sizes.iter().copied().find(|&s| widest(fonts, s) <= w - 2 * pad).unwrap_or(sizes[sizes.len() - 1]);
        let title_style = serif(Variant::BOLD, size);
        let author_style = widgets::sans(if big { 64 } else { 34 });
        let tm = widgets::metrics(fonts, &title_style);
        let lines = {
            let font = widgets::font(fonts, &title_style);
            widgets::wrap_text(font, &b.title, w - 2 * pad, 4)
        };
        let mut y = r.min.y + pad + tm.ascender;
        let line_h = (tm.line_height as f32 * 0.92) as i32;
        let author_room = if b.author.is_some() { px(if big { 90.0 } else { 34.0 }) } else { 0 };
        {
            let font = widgets::font(fonts, &title_style);
            for plan in lines.iter() {
                if y > r.max.y - pad - author_room {
                    break;
                }
                font.render(fb, BLACK, plan, pt!(r.center().x - plan.width / 2, y));
                y += line_h;
            }
        }
        if big {
            // A pattern of dots, as on the design's covers; drawn for the Oasis' 580 px tall
            // cover, smaller on a smaller one (the Voyage's player).
            let s = |v: f32| px(v) * h / px(580.0);
            let cy = r.max.y - s(190.0);
            for k in 0..9 {
                for j in 0..3 {
                    let x = r.center().x - s(160.0) + k * s(40.0) + j * s(13.0);
                    let yy = cy + ((k * 7 + j * 3) % 5 - 2) * s(14.0);
                    fb.draw_disk(pt!(x, yy), px(3.0 + ((k + j) % 3) as f32), GRAY06);
                }
            }
        }
        if let Some(author) = &b.author {
            let base = r.max.y - pad + px(if big { -8.0 } else { 4.0 });
            draw_text_centered(fb, fonts, &author_style, &author.to_uppercase(), r.center().x, base, GRAY06);
        }
    }

    fn render_library(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle) {
        let m = px(MARGIN);
        let t = self.top();
        let body = rect![self.rect.min.x, t, self.rect.max.x, self.rect.max.y];
        if !body.overlaps(rect) {
            return;
        }
        fb.draw_rectangle(&body, WHITE);
        let import = self.import_button();
        let base = widgets::centered_baseline(fonts, &HEADING, &import);
        draw_text(fb, fonts, &HEADING, "Library", self.rect.min.x + m - px(4.0), base,
                  None, BLACK);
        outline(fb, &import, px(14.0), px(3.0), BLACK);
        let label_w = text_width(fonts, &BODY, "Import");
        let x = import.center().x - (px(52.0) + px(16.0) + label_w) / 2;
        draw_icon(fb, "upload", px(52.0), pt!(x + px(26.0), import.center().y), BLACK);
        let base = widgets::centered_baseline(fonts, &BODY, &import);
        draw_text(fb, fonts, &BODY, "Import", x + px(68.0), base, None, BLACK);

        if self.library.data.books.is_empty() {
            let cx = self.rect.center().x;
            let y = t + px(560.0);
            draw_icon(fb, "headphones", px(200.0), pt!(cx, y), GRAY08);
            draw_text_centered(fb, fonts, &BOOK_TITLE, "Your library is empty", cx, y + px(230.0), BLACK);
            draw_text_centered(fb, fonts, &META, "Copy audiobooks (.m4b, .mp3…) to the Kindle,", cx, y + px(320.0), GRAY06);
            draw_text_centered(fb, fonts, &META, "then tap Import.", cx, y + px(390.0), GRAY06);
            return;
        }

        if let (Some(card), Some(i)) = (self.continue_card(), self.library.continue_listening()) {
            draw_text(fb, fonts, &LABEL, "C O N T I N U E   L I S T E N I N G", card.min.x, card.min.y - px(44.0), None, BLACK);
            self.render_card(fb, fonts, card, i);
        }

        let chips = self.chip_rects(fonts);
        for (r, f) in &chips {
            let label = FILTERS.iter().find(|(g, _)| g == f).map_or("", |(_, l)| l);
            let active = *f == self.filter;
            if active {
                rounded(fb, r, px(16.0), BLACK, None);
            }
            let base = widgets::centered_baseline(fonts, &BODY, r);
            draw_text_centered(fb, fonts, &BODY, label, r.center().x, base, if active { WHITE } else { BLACK });
        }
        let chips_rect = self.chips_rect();
        hline(fb, self.rect.min.x + m, self.rect.max.x - m, chips_rect.max.y + px(14.0), px(2.0), GRAY10);

        let (rows, pages) = self.book_rows();
        if rows.is_empty() {
            let msg = match self.filter {
                Filter::All => "No other books.",
                Filter::Listening => "Nothing in progress.",
                Filter::Finished => "No finished books yet.",
                Filter::NotStarted => "No books left to start.",
            };
            draw_text_centered(fb, fonts, &META, msg, self.rect.center().x, chips_rect.max.y + px(150.0), GRAY06);
        }
        for (k, (r, i)) in rows.iter().enumerate() {
            self.render_book_row(fb, fonts, *r, *i);
            if k + 1 < rows.len() {
                hline(fb, r.min.x, r.max.x, r.max.y - px(1.0), px(2.0), GRAY12);
            }
        }
        if pages > 1 {
            let page = self.page.min(pages - 1);
            let label = format!("{} / {}", page + 1, pages);
            draw_text_centered(fb, fonts, &SMALL, &label, self.rect.center().x, self.rect.max.y - px(18.0), GRAY06);
        }
    }

    fn render_card(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, card: Rectangle, i: usize) {
        let b = &self.library.data.books[i];
        fb.draw_rectangle(&card, WHITE);
        outline(fb, &card, px(18.0), px(3.0), GRAY06);
        let cover = rect![card.min.x + px(26.0), card.min.y + px(26.0), card.min.x + px(26.0) + px(214.0), card.max.y - px(26.0)];
        self.render_cover(fb, fonts, i, cover, false);
        let x = cover.max.x + px(36.0);
        let play = self.card_play_center(&card);
        let room = play.x - px(90.0) - x;
        let mut y = card.min.y + px(82.0);
        draw_text(fb, fonts, &BOOK_TITLE, &b.title, x, y, Some(room), BLACK);
        y += px(64.0);
        if let Some(author) = &b.author {
            draw_text(fb, fonts, &META, author, x, y, Some(room), BLACK);
        }
        y += px(64.0);
        let c = b.current_chapter();
        let chapter = &b.chapters[c];
        let line = format!("Chapter {} · {} / {}", c + 1, clock(b.chapter_offset(c)), clock(chapter.duration));
        draw_text(fb, fonts, &META, &line, x, y, Some(room), BLACK);
        y += px(46.0);
        let bar_w = room.min(px(470.0));
        rounded(fb, &rect![x, y, x + bar_w, y + px(14.0)], px(7.0), GRAY13, None);
        let filled = (bar_w as f64 * b.fraction()).round() as i32;
        if filled > 0 {
            rounded(fb, &rect![x, y, x + filled.max(px(14.0)), y + px(14.0)], px(7.0), BLACK, None);
        }
        y += px(72.0);
        draw_text(fb, fonts, &META, &format!("{}% completed", (b.fraction() * 100.0).floor() as i32), x, y, None, BLACK);
        let playing = self.current() == Some(i) && self.is_playing();
        widgets::disk(fb, play, px(66.0), BLACK, None);
        if playing {
            draw_icon(fb, "pause-bold", px(64.0), play, WHITE);
        } else {
            draw_icon(fb, "play-filled", px(64.0), pt!(play.x + px(5.0), play.y), WHITE);
        }
    }

    fn render_book_row(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: Rectangle, i: usize) {
        let b = &self.library.data.books[i];
        let thumb = rect![r.min.x + px(4.0), r.min.y + px(22.0), r.min.x + px(148.0), r.max.y - px(22.0)];
        self.render_cover(fb, fonts, i, thumb, false);
        let x = thumb.max.x + px(40.0);
        let room = self.row_more_rect(&r).min.x - x;
        draw_text(fb, fonts, &BOOK_TITLE, &b.title, x, r.min.y + px(74.0), Some(room), BLACK);
        if let Some(author) = &b.author {
            draw_text(fb, fonts, &META, author, x, r.min.y + px(134.0), Some(room), BLACK);
        }
        let status = match b.status() {
            Status::NotStarted => "Not started".to_string(),
            Status::Finished => "Finished".to_string(),
            Status::Listening => format!("Listening ({}%)", (b.fraction() * 100.0).floor() as i32),
        };
        draw_text(fb, fonts, &META, &format!("{} · {}", length(b.total()), status), x, r.min.y + px(190.0), Some(room), BLACK);
        draw_icon(fb, "more", px(60.0), self.row_more_rect(&r).center(), BLACK);
    }

    fn render_player(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle) {
        let t = self.top();
        let body = rect![self.rect.min.x, t, self.rect.max.x, self.rect.max.y];
        let Some(i) = self.current() else {
            fb.draw_rectangle(&body, WHITE);
            draw_text_centered(fb, fonts, &BODY, "Nothing playing: pick a book in the Library.", self.rect.center().x,
                               t + px(500.0), GRAY06);
            return;
        };
        let b = &self.library.data.books[i];
        if let Some(clear) = body.intersection(rect) {
            fb.draw_rectangle(&clear, WHITE);
        }
        let cover = self.cover_rect();
        if cover.overlaps(rect) {
            self.render_cover(fb, fonts, i, cover, true);
        }
        let c = b.current_chapter();
        let chapter = &b.chapters[c];
        let cx = self.rect.center().x;
        let width = self.rect.width() as i32 - 2 * px(MARGIN);
        let text = self.player_text_rect();
        if text.overlaps(rect) {
            fb.draw_rectangle(&text, WHITE);
            let centered = |fb: &mut dyn Framebuffer, fonts: &mut Fonts, style: &Style, s: &str, y: i32| {
                let w = text_width(fonts, style, s).min(width);
                draw_text(fb, fonts, style, s, cx - w / 2, y, Some(width), BLACK);
            };
            let t = self.player_top();
            centered(fb, fonts, &BIG_TITLE, &b.title, t + px(716.0));
            if let Some(author) = &b.author {
                centered(fb, fonts, &BODY, author, t + px(784.0));
            }
            if b.chapters.len() > 1 {
                centered(fb, fonts, &BODY_BOLD, &format!("Chapter {}", c + 1), t + px(868.0));
                centered(fb, fonts, &META, &chapter.title, t + px(924.0));
            } else {
                centered(fb, fonts, &META, &chapter.title, t + px(886.0));
            }
        }
        let progress = self.progress_rect();
        if progress.overlaps(rect) {
            fb.draw_rectangle(&progress, WHITE);
            let (x0, x1) = self.slider_span();
            let y = self.slider_y();
            let offset = b.chapter_offset(c).min(chapter.duration);
            let fraction = if chapter.duration > 0.0 { offset / chapter.duration } else { 0.0 };
            let knob = x0 + ((x1 - x0) as f64 * fraction).round() as i32;
            rounded(fb, &rect![x0, y - px(4.0), x1, y + px(4.0)], px(4.0), GRAY12, None);
            rounded(fb, &rect![x0, y - px(5.0), knob, y + px(5.0)], px(5.0), BLACK, None);
            widgets::disk(fb, pt!(knob, y), px(22.0), WHITE, Some((px(5.0), BLACK)));
            let base = y + px(80.0);
            draw_text(fb, fonts, &META, &clock(offset), x0 - px(14.0), base, None, BLACK);
            draw_text_right(fb, fonts, &META, &format!("-{}", clock(chapter.duration - offset)), x1 + px(14.0), base, BLACK);
        }
        let controls = self.controls_rect();
        if controls.overlaps(rect) {
            fb.draw_rectangle(&controls, WHITE);
            let playing = self.is_playing();
            for (center, _, action) in self.control_items() {
                match action {
                    Action::PrevChapter => draw_icon(fb, "skip-back", px(64.0), center, BLACK),
                    Action::NextChapter => draw_icon(fb, "skip-forward", px(64.0), center, BLACK),
                    Action::Skip(d) => {
                        draw_icon(fb, if d < 0.0 { "rewind" } else { "forward" }, px(118.0), center, BLACK);
                        let base = center.y + widgets::metrics(fonts, &SKIP_LABEL).cap_height / 2 + px(4.0);
                        draw_text_centered(fb, fonts, &SKIP_LABEL, &format!("{}", SKIP as i32), center.x, base, BLACK);
                    },
                    Action::TogglePlay => {
                        widgets::disk(fb, center, px(92.0), WHITE, Some((px(6.0), BLACK)));
                        if playing {
                            draw_icon(fb, "pause-bold", px(86.0), center, BLACK);
                        } else {
                            draw_icon(fb, "play-filled", px(86.0), pt!(center.x + px(8.0), center.y), BLACK);
                        }
                    },
                    _ => (),
                }
            }
        }
        let [chapters, speed, sleep] = self.bottom_buttons();
        let buttons = rect![self.rect.min.x, chapters.min.y - px(10.0), self.rect.max.x, self.rect.max.y];
        if buttons.overlaps(rect) {
            fb.draw_rectangle(&buttons, WHITE);
            let timer = self.sleep_timer();
            let sleep_label = match timer {
                None => "Sleep".to_string(),
                Some(SleepTimer::EndOfChapter) => "Chapter".to_string(),
                Some(SleepTimer::Minutes { left, .. }) => format!("{} min", left.div_ceil(60).max(1)),
            };
            for (r, icon, label) in [(chapters, "list", "Chapters".to_string()),
                                     (speed, "gauge", speed_label(self.library.data.speed)),
                                     (sleep, "moon", sleep_label)] {
                outline(fb, &r, px(14.0), px(3.0), BLACK);
                let w = px(56.0) + px(22.0) + text_width(fonts, &BODY, &label);
                let x = r.center().x - w / 2;
                draw_icon(fb, icon, px(56.0), pt!(x + px(28.0), r.center().y), BLACK);
                let base = widgets::centered_baseline(fonts, &BODY, &r);
                draw_text(fb, fonts, &BODY, &label, x + px(78.0), base, None, BLACK);
            }
        }
    }

    fn render_sheet(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, page: usize) {
        let Some(i) = self.current() else { return };
        let b = &self.library.data.books[i];
        // The player stays visible, dimmed.
        let body = rect![self.rect.min.x, self.header_rect().min.y, self.rect.max.x, self.rect.max.y];
        fb.draw_blended_rectangle(&body, BLACK, 0.3);
        let s = self.sheet_rect();
        rounded(fb, &s, px(22.0), WHITE, Some((px(4.0), BLACK)));
        let m = px(36.0);
        let head = rect![s.min.x, s.min.y, s.max.x, s.min.y + px(150.0)];
        let base = widgets::centered_baseline(fonts, &HEADING, &head);
        draw_text(fb, fonts, &HEADING, "Chapters", s.min.x + m, base, None, BLACK);
        draw_icon(fb, "x", px(66.0), self.sheet_close_rect().center(), BLACK);
        hline(fb, s.min.x + px(24.0), s.max.x - px(24.0), head.max.y + px(8.0), px(2.0), GRAY10);
        let current = b.current_chapter();
        let num_x = s.min.x + px(70.0);
        for (r, c) in self.chapter_rows(page) {
            let chapter = &b.chapters[c];
            let active = c == current;
            if active {
                rounded(fb, &rect![r.min.x, r.min.y + px(4.0), r.max.x, r.max.y - px(4.0)], px(12.0), GRAY14, None);
                let (tx, cy) = (r.min.x + px(18.0), r.center().y);
                fb.draw_triangle(&[pt!(tx, cy - px(18.0)), pt!(tx, cy + px(18.0)), pt!(tx + px(28.0), cy)], BLACK);
            } else {
                hline(fb, r.min.x, r.max.x, r.max.y - px(1.0), px(2.0), GRAY13);
            }
            let (style, num_style) = if active { (BODY_BOLD, BODY_BOLD) } else { (BODY, BODY) };
            let base = widgets::centered_baseline(fonts, &style, &r);
            draw_text_centered(fb, fonts, &num_style, &format!("{}", c + 1), num_x + px(14.0), base, BLACK);
            let dur = clock(chapter.duration);
            let dur_w = draw_text_right(fb, fonts, &style, &dur, r.max.x - px(20.0), base, BLACK);
            let tx = num_x + px(76.0);
            let width = r.max.x - px(20.0) - dur_w - px(30.0) - tx;
            let m = widgets::metrics(fonts, &style);
            let font = widgets::font(fonts, &style);
            let lines = widgets::wrap_text(font, &chapter.title, width, 2);
            let line_h = (m.line_height as f32 * 0.9) as i32;
            let first = base - (lines.len() as i32 - 1) * line_h / 2;
            for (k, plan) in lines.iter().enumerate() {
                font.render(fb, BLACK, plan, pt!(tx, first + k as i32 * line_h));
            }
        }
        let pages = self.chapter_pages();
        if pages > 1 {
            draw_text_centered(fb, fonts, &SMALL, &format!("{} / {}", page + 1, pages), s.center().x, s.max.y - px(26.0), GRAY06);
        }
    }

    fn render_import(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: &Rectangle) {
        let m = px(MARGIN);
        let t = self.top();
        let body = rect![self.rect.min.x, t, self.rect.max.x, self.rect.max.y];
        if !body.overlaps(rect) {
            return;
        }
        fb.draw_rectangle(&body, WHITE);
        draw_text(fb, fonts, &BODY, "Tick a folder to import every book in it, or open it to pick files.", self.rect.min.x + m, t + px(80.0),
                  Some(self.rect.width() as i32 - 2 * m), BLACK);
        let pbox = self.path_box();
        outline(fb, &pbox, px(14.0), px(3.0), GRAY06);
        draw_icon(fb, "drive", px(56.0), pt!(pbox.min.x + px(52.0), pbox.center().y), BLACK);
        let chevron = pbox.max.x - px(52.0);
        draw_icon(fb, "chevron-down", px(50.0), pt!(chevron, pbox.center().y), BLACK);
        let path = self.browser.dir.display().to_string();
        let x = pbox.min.x + px(110.0);
        let base = widgets::centered_baseline(fonts, &BODY, &pbox);
        draw_text(fb, fonts, &BODY, &path, x, base, Some(chevron - px(40.0) - x), BLACK);

        let (rows, pages) = self.entry_rows();
        if rows.is_empty() {
            draw_text_centered(fb, fonts, &META, "No folders or audio files here.", self.rect.center().x,
                               pbox.max.y + px(160.0), GRAY06);
        }
        let in_library: BTreeSet<&Path> = self.library.data.books.iter()
            .flat_map(|b| b.files.iter().map(PathBuf::as_path)).collect();
        for (r, e) in rows {
            let entry = &self.browser.entries[e];
            let checked = self.browser.selected.contains(&entry.path);
            let mut meta = file_size(entry.size);
            if in_library.contains(entry.path.as_path()) {
                meta.push_str(" · in library");
            }
            let mut row = import_row(entry, checked);
            if !entry.dir {
                row = row.subtitle(meta.as_str());
            }
            row.draw(fb, fonts, &r);
        }
        if pages > 1 {
            let page = self.browser.page.min(pages - 1);
            draw_text_centered(fb, fonts, &SMALL, &format!("{} / {}", page + 1, pages), self.rect.center().x,
                               self.footer_rect().min.y - px(14.0), GRAY06);
        }
        let f = self.footer_rect();
        hline(fb, f.min.x + m, f.max.x - m, f.min.y, px(2.0), GRAY10);
        let n = self.browser.selected.len();
        let importing = self.import_label();
        let busy = importing.is_some();
        let label = importing.unwrap_or_else(|| match n {
            0 => "No item selected".to_string(),
            1 => "1 item selected".to_string(),
            n => format!("{} items selected", n),
        });
        let base = widgets::centered_baseline(fonts, &BODY, &f);
        draw_text(fb, fonts, &BODY, &label, f.min.x + m + px(10.0), base, None, BLACK);
        let button = self.import_confirm();
        let fill: Color = if n == 0 || busy { GRAY10 } else { BLACK };
        rounded(fb, &button, px(14.0), fill, None);
        let base = widgets::centered_baseline(fonts, &BODY_BOLD, &button);
        draw_text_centered(fb, fonts, &BODY_BOLD, "Import", button.center().x, base, WHITE);
    }

}

impl View for AudiobooksApp {
    fn handle_event(&mut self, evt: &Event, hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, context: &mut Context) -> bool {
        match *evt {
            Event::Gesture(GestureEvent::Tap(point)) => {
                if let Some(action) = self.action_at(point, &mut context.fonts) {
                    self.do_action(action, hub, rq, context);
                }
                true
            },
            Event::Gesture(GestureEvent::Swipe { dir, .. }) => {
                if self.popup.is_none() && (self.screen != Screen::Player || self.sheet_page.is_some()) {
                    match dir {
                        Dir::West | Dir::North => self.do_action(Action::Page(true), hub, rq, context),
                        Dir::East | Dir::South => self.do_action(Action::Page(false), hub, rq, context),
                    }
                }
                true
            },
            Event::Device(DeviceEvent::Button { code, status: ButtonStatus::Pressed, .. }) => {
                match code {
                    ButtonCode::Forward => self.page_button(true, hub, rq, context),
                    ButtonCode::Backward => self.page_button(false, hub, rq, context),
                    _ => return false,
                }
                true
            },
            Event::Back => {
                if self.popup.take().is_some() {
                    self.refresh(rq, UpdateMode::Gui);
                } else if self.sheet_page.is_some() {
                    self.do_action(Action::CloseSheet, hub, rq, context);
                } else {
                    // As the header's arrow: the library, then Titos (still playing if it was).
                    self.do_action(Action::Home, hub, rq, context);
                }
                true
            },
            Event::Command(ref line) => {
                self.command(line, hub, rq);
                true
            },
            Event::WakeUp => {
                self.on_import(hub, rq);
                true
            },
            // The player's ticks.
            Event::Update(UpdateMode::Gui) => {
                self.on_tick(hub, rq);
                true
            },
            Event::ClockTick => {
                rq.add(RenderData::no_wait(self.id, self.status_rect(), UpdateMode::Gui));
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, rect: Rectangle, fonts: &mut Fonts) {
        if self.status_rect().overlaps(&rect) {
            self.render_status(fb, fonts);
        }
        if self.header_rect().overlaps(&rect) {
            self.render_header(fb, fonts);
        }
        match self.screen {
            Screen::Library => self.render_library(fb, fonts, &rect),
            Screen::Player => {
                self.render_player(fb, fonts, &rect);
                if let Some(page) = self.sheet_page {
                    self.render_sheet(fb, fonts, page);
                }
            },
            Screen::Import => self.render_import(fb, fonts, &rect),
        }
        if let Some(popup) = self.popup.as_ref().filter(|p| p.rect.overlaps(&rect)) {
            popup.render(fb, fonts);
        }
    }

    fn is_background(&self) -> bool {
        true
    }

    // The part asked for, not the whole screen: the player's slider, the status bar's clock
    // and the library's card are partial updates of their own (the default, the whole view,
    // refreshed the whole e-ink screen for each).
    fn render_rect(&self, rect: &Rectangle) -> Rectangle {
        rect.intersection(&self.rect).unwrap_or(self.rect)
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

impl ui::app::App for AudiobooksApp {
    fn name(&self) -> &str {
        TITLE
    }

    /// Paused and saved: before quitting, sleeping (the playback would stop anyway) or
    /// `/mnt/us` going to the PC.
    fn on_quit(&mut self) {
        self.pause();
        self.stop_publishing();
    }

    /// Its own sleep screen: with the headphones.
    fn render_sleep(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        let rect = fb.rect();
        fb.draw_rectangle(&rect, WHITE);
        let c = rect.center();
        draw_icon(fb, "headphones", px(180.0), pt!(c.x, c.y - px(220.0)), BLACK);
        draw_text_centered(fb, fonts, &HEADING, TITLE, c.x, c.y, BLACK);
        draw_text_centered(fb, fonts, &META, "Sleeping — press the power button to wake up", c.x, c.y + px(100.0), GRAY08);
    }
}

/// Whether `every` has passed since `last` (always when there's no `last`).
fn due(last: Option<Instant>, every: Duration) -> bool {
    last.map_or(true, |t| t.elapsed() >= every)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awake_is_due_without_a_last_time() {
        assert!(due(None, AWAKE_EVERY));
        assert!(!due(Some(Instant::now()), AWAKE_EVERY));
        assert!(due(Some(Instant::now()), Duration::ZERO));
    }

    /// The app on a folder of its own, headless.
    fn bench(name: &str) -> (PathBuf, AudiobooksApp, Context, Hub, std::sync::mpsc::Receiver<Event>) {
        static SETUP: std::sync::Once = std::sync::Once::new();
        SETUP.call_once(|| {
            std::env::set_var("AUDIOBOOKS_SINK", "null");
            std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")).unwrap();
        });
        let dir = std::env::temp_dir().join(format!("titos-audiobooks-app-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("us")).unwrap();
        let (w, h) = ui::device::CURRENT_DEVICE.dims;
        let mut context = ui::app::build_context(Box::new(Pixmap::new(w, h, 1)), Box::new(ui::battery::FakeBattery::new())).unwrap();
        let (hub, rx) = std::sync::mpsc::channel();
        let app = AudiobooksApp::new(Library::load(&dir), &dir.join("us"), &hub, &mut context);
        (dir, app, context, hub, rx)
    }

    fn messages(rx: &std::sync::mpsc::Receiver<Event>) -> Vec<String> {
        rx.try_iter().filter_map(|e| match e { Event::Notify(msg) => Some(msg), _ => None }).collect()
    }

    /// The library's folder takes no new file (as when the partition is full), or does again.
    fn full(dir: &Path, full: bool) {
        use std::os::unix::fs::PermissionsExt;
        ui::testing::obey_permissions();
        fs::set_permissions(dir, fs::Permissions::from_mode(if full { 0o555 } else { 0o755 })).unwrap();
    }

    #[test]
    fn a_failing_save_is_said_once() {
        let (dir, mut app, _context, _hub, rx) = bench("full");
        full(&dir, true);
        app.set_background(true);
        app.save();
        assert!(messages(&rx).is_empty(), "nobody would see it");
        app.set_background(false);
        app.save();
        app.save();
        assert_eq!(messages(&rx).len(), 1);
        full(&dir, false);
        app.save();
        assert!(messages(&rx).is_empty());
        full(&dir, true);
        app.save();
        assert_eq!(messages(&rx).len(), 1);
        full(&dir, false);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imports_on_a_thread() {
        let (dir, mut app, mut context, hub, rx) = bench("import");
        let book = dir.join("us/Some Book");
        fs::create_dir_all(&book).unwrap();
        for name in ["1.mp3", "2.mp3"] {
            fs::write(book.join(name), b"").unwrap();
        }
        let mut rq = RenderQueue::new();
        app.show(Screen::Import, &mut rq);
        app.do_action(Action::ToggleFile(book.clone()), &hub, &mut rq, &mut context);
        app.do_action(Action::Import, &hub, &mut rq, &mut context);
        assert!(app.import.is_some());
        // Home: said that it isn't over.
        app.do_action(Action::Home, &hub, &mut rq, &mut context);
        app.do_action(Action::Home, &hub, &mut rq, &mut context);
        assert!(app.import.as_ref().is_some_and(|i| i.leaving));
        app.show(Screen::Import, &mut rq);
        let mut said = Vec::new();
        while app.import.is_some() {
            match rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Event::WakeUp => app.on_import(&hub, &mut rq),
                Event::Notify(msg) => said.push(msg),
                Event::Quit => panic!("left"),
                _ => (),
            }
        }
        said.extend(messages(&rx));
        assert_eq!(said.len(), 2, "{:?}", said);
        assert_eq!(said[1], "Imported 1 book.");
        assert_eq!(app.library.data.books[0].files.len(), 2);
        assert_eq!(Library::load(&dir).data.books.len(), 1, "saved");
        // Nothing to read: said too.
        app.start_import(vec![dir.join("nothing")], &hub);
        while app.import.is_some() {
            if let Event::WakeUp = rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                app.on_import(&hub, &mut rq);
            }
        }
        assert_eq!(messages(&rx), ["No audio files selected."]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_home_leaves_an_import() {
        let (dir, mut app, mut context, hub, rx) = bench("leave");
        let book = dir.join("us/Some Book");
        fs::create_dir_all(&book).unwrap();
        // Reading a pipe nobody writes to never ends: the import can't be over before Home.
        let pipe = book.join("1.mp3");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let mut rq = RenderQueue::new();
        app.start_import(vec![book], &hub);
        let quits = |rx: &std::sync::mpsc::Receiver<Event>| rx.try_iter().filter(|e| matches!(e, Event::Quit)).count();
        app.do_action(Action::Home, &hub, &mut rq, &mut context);
        assert_eq!(quits(&rx), 0, "said first");
        app.do_action(Action::Home, &hub, &mut rq, &mut context);
        assert_eq!(quits(&rx), 1);
        ui::app::App::on_quit(&mut app);
        assert!(app.import.is_some(), "it wasn't over");
        assert!(Library::load(&dir).data.books.is_empty());
        // Lets the thread go (the app's process would end here).
        drop(fs::File::options().read(true).write(true).open(&pipe).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn formats_times() {
        assert_eq!(clock(768.0), "12:48");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(length(27840.0), "7h 44m");
        assert_eq!(length(2700.0), "45m");
        assert_eq!(length(50.0), "50s");
        assert_eq!(speed_label(1.0), "1.0×");
        assert_eq!(speed_label(1.25), "1.25×");
        assert_eq!(speed_label(1.5), "1.5×");
        assert_eq!(file_size(278_400_000), "≈ 278 MB");
    }
}

/// A row of the import screen: a folder (opens; its box selects every book in it) or an audio file.
fn import_row<'a>(entry: &'a Entry, checked: bool) -> widgets::ListRow<'a> {
    let row = widgets::ListRow::new(&entry.name).icon(if entry.dir { "folder" } else { "file-audio" })
        .control(widgets::Control::Box(checked)).styles(&BODY, &SMALL).margin(0).separator(widgets::Separator::Full);
    if entry.dir { row.chevron() } else { row }
}
