//! Time spent reading, per day and per book: minutes read today, the streak of reading days
//! and the time left in the current book on the home screen, and the "Insights" page.
//!
//! A session starts when a book is opened. While it's open, the time between two touches or
//! button presses counts as reading, up to `IDLE_CAP` (a page that stays on screen longer
//! than that was left alone). The clock is `CLOCK_MONOTONIC`, which stops while the device
//! sleeps. Pages are the pages turned forward. The session ends when the reader saves its
//! state (`Library::sync_reader_info`): its time, pages and the progress made are added to
//! `reading-stats.json`, next to Titos. Everything stays on the device.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use chrono::{Local, NaiveDate, Duration};
use lazy_static::lazy_static;
use serde::{Serialize, Deserialize};
use crate::metadata::ReaderInfo;

const STATS_FILE: &str = "reading-stats.json";
/// Longer than this without touching the screen isn't reading anymore.
const IDLE_CAP: f64 = 4.0 * 60.0;
/// Faster than this (one whole book in 2 hours) is a jump, not reading.
const MAX_SPEED: f64 = 1.0 / (2.0 * 3600.0);
/// A book's pace is trusted after this much reading.
const MIN_SECONDS_FOR_PACE: f64 = 10.0 * 60.0;
/// A session shorter than this (the book opened and closed, a look at a page) isn't one
/// in the list of sessions nor in their average.
pub const SHORT_SESSION: f64 = 30.0;
/// A session turning pages faster than this was leafing through, not reading: it doesn't
/// count for a pace (20 seconds a page).
const MAX_PAGES_PER_HOUR: f64 = 180.0;
/// Days are kept this long.
const KEEP_DAYS: i64 = 400;
/// Sessions kept in the log.
const KEEP_SESSIONS: usize = 500;
/// A day with at least this much reading counts for the streak.
pub const STREAK_SECONDS: f64 = 60.0;

pub const DAILY_GOALS: [u32; 6] = [10, 15, 20, 30, 45, 60];
pub const YEARLY_GOALS: [u32; 6] = [6, 12, 24, 36, 52, 100];

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BookStats {
    /// Reading time at a reading pace, in seconds.
    pub seconds: f64,
    /// Fraction of the book read during that time.
    pub progress: f64,
    /// All the time spent in the book, jumps included.
    pub total_seconds: f64,
    /// Pages turned forward.
    pub pages: u32,
    /// Last day it was read.
    pub last: String,
}

/// One stretch of reading, from opening a book to closing it.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionLog {
    /// Local time it started, `YYYY-MM-DD HH:MM`.
    pub start: String,
    /// The book, by path relative to the library.
    pub path: String,
    pub seconds: f64,
    pub pages: u32,
}

impl SessionLog {
    pub fn day(&self) -> &str {
        self.start.get(..10).unwrap_or("")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// Seconds read per day (`YYYY-MM-DD`).
    pub days: BTreeMap<String, f64>,
    /// Pages turned per day.
    pub pages: BTreeMap<String, u32>,
    /// Per book, by path relative to the library.
    pub books: BTreeMap<String, BookStats>,
    /// Most recent last.
    pub sessions: Vec<SessionLog>,
    /// Day each book was finished, by path.
    pub finished: BTreeMap<String, String>,
    /// Words looked up (Explain), lowercase, with the day they were first looked up.
    pub words: BTreeMap<String, String>,
    /// Minutes to read every day.
    pub daily_goal: u32,
    /// Books to finish in a year.
    pub yearly_goal: u32,
}

impl Default for Stats {
    fn default() -> Self {
        Stats {
            days: BTreeMap::new(),
            pages: BTreeMap::new(),
            books: BTreeMap::new(),
            sessions: Vec::new(),
            finished: BTreeMap::new(),
            words: BTreeMap::new(),
            daily_goal: 30,
            yearly_goal: 24,
        }
    }
}

struct Session {
    path: PathBuf,
    /// When it started: also identifies its entry in the log.
    log_start: String,
    start_progress: f64,
    seconds: f64,
    pages: u32,
    last_activity: f64,
}

lazy_static! {
    static ref SESSION: Mutex<Option<Session>> = Mutex::new(None);
}

fn now() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

fn progress_of(reader: Option<&ReaderInfo>) -> f64 {
    match reader {
        Some(r) if r.finished => 1.0,
        Some(r) if r.pages_count > 0 => (r.current_page as f64 / r.pages_count as f64).clamp(0.0, 1.0),
        _ => 0.0,
    }
}

pub fn day_key(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// A book was opened.
pub fn start(path: &Path, reader: Option<&ReaderInfo>) {
    *SESSION.lock().unwrap() = Some(Session {
        path: path.to_path_buf(),
        log_start: Local::now().format("%Y-%m-%d %H:%M").to_string(),
        start_progress: progress_of(reader),
        seconds: 0.0,
        pages: 0,
        last_activity: now(),
    });
}

/// The screen was touched or a button pressed.
pub fn activity() {
    if let Some(session) = SESSION.lock().unwrap().as_mut() {
        let t = now();
        session.seconds += (t - session.last_activity).clamp(0.0, IDLE_CAP);
        session.last_activity = t;
    }
}

/// The reader went to the next page.
pub fn page_turned() {
    if let Some(session) = SESSION.lock().unwrap().as_mut() {
        session.pages += 1;
    }
}

/// A word was looked up while reading.
pub fn word_looked_up(word: &str) {
    // Lowercase only: folding accents would merge different Vietnamese words.
    let word = word.trim().to_lowercase();
    if word.is_empty() || word.split_whitespace().count() > 3 {
        return;
    }
    let mut stats = load();
    if !stats.words.contains_key(&word) {
        stats.words.insert(word, day_key(Local::now().date_naive()));
        stats.save();
    }
}

/// The reader saved the state of `path`: the session so far goes into the statistics.
/// The session goes on from there (the reader may stay open).
pub fn record(path: &Path, reader: &ReaderInfo) {
    let mut guard = SESSION.lock().unwrap();
    let Some(session) = guard.as_mut().filter(|s| s.path == path) else { return };
    let t = now();
    let seconds = session.seconds + (t - session.last_activity).clamp(0.0, IDLE_CAP);
    let pages = session.pages;
    let end_progress = progress_of(Some(reader));
    let delta = end_progress - session.start_progress;
    let log_start = session.log_start.clone();
    session.seconds = 0.0;
    session.pages = 0;
    session.last_activity = t;
    session.start_progress = end_progress;
    drop(guard);

    let key = path.to_string_lossy().into_owned();
    let mut stats = load();
    let today = day_key(Local::now().date_naive());
    let newly_finished = reader.finished && !stats.finished.contains_key(&key);
    if newly_finished {
        stats.finished.insert(key.clone(), today.clone());
    }
    if seconds < 5.0 && pages == 0 {
        if newly_finished {
            stats.save();
        }
        return;
    }

    *stats.days.entry(today.clone()).or_insert(0.0) += seconds;
    if pages > 0 {
        *stats.pages.entry(today.clone()).or_insert(0) += pages;
    }
    let oldest = day_key(Local::now().date_naive() - Duration::days(KEEP_DAYS));
    stats.days.retain(|day, _| *day >= oldest);
    stats.pages.retain(|day, _| *day >= oldest);

    let book = stats.books.entry(key.clone()).or_default();
    book.total_seconds += seconds;
    book.pages += pages;
    book.last = today;
    // Going back, or jumping ahead (table of contents, links…): only the time counts for
    // the day, the pace of the book stays as it was.
    if delta > 0.0 && delta / seconds.max(1.0) <= MAX_SPEED {
        book.seconds += seconds;
        book.progress += delta;
    }

    match stats.sessions.iter_mut().rev().find(|s| s.start == log_start && s.path == key) {
        Some(log) => {
            log.seconds += seconds;
            log.pages += pages;
        },
        None => stats.sessions.push(SessionLog { start: log_start, path: key, seconds, pages }),
    }
    if stats.sessions.len() > KEEP_SESSIONS {
        let excess = stats.sessions.len() - KEEP_SESSIONS;
        stats.sessions.drain(..excess);
    }
    stats.save();
}

#[cfg(not(test))]
fn stats_file() -> PathBuf {
    PathBuf::from(STATS_FILE)
}

#[cfg(test)]
fn stats_file() -> PathBuf {
    std::env::temp_dir().join(format!("titos-{}-{}", std::process::id(), STATS_FILE))
}

// The file was there but couldn't be read when last loaded.
static UNREADABLE: AtomicBool = AtomicBool::new(false);

lazy_static! {
    // The file as last read or written, with its time and size: the home screen's cards
    // each ask for it, a rebuild reads it once.
    static ref LOADED: Mutex<Option<(std::time::SystemTime, u64, Stats)>> = Mutex::new(None);
}

fn stamp() -> Option<(std::time::SystemTime, u64)> {
    let meta = fs::metadata(stats_file()).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub fn load() -> Stats {
    let stamp = stamp();
    let mut loaded = LOADED.lock().unwrap();
    if let (Some((time, len)), Some((t, l, stats))) = (stamp, loaded.as_ref()) {
        if time == *t && len == *l {
            return stats.clone();
        }
    }
    // Unreadable (an I/O error, a format this version doesn't know): no stats are shown, and
    // `save` leaves the file as it is.
    let (stats, readable) = match fs::read_to_string(stats_file()) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(stats) => (stats, true),
            Err(e) => {
                eprintln!("Can't parse {}: {:#}.", STATS_FILE, e);
                (Stats::default(), false)
            },
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Stats::default(), true),
        Err(e) => {
            eprintln!("Can't read {}: {:#}.", STATS_FILE, e);
            (Stats::default(), false)
        },
    };
    UNREADABLE.store(!readable, Ordering::Relaxed);
    *loaded = stamp.map(|(t, l)| (t, l, stats.clone()));
    stats
}

impl Stats {
    pub fn save(&self) {
        if UNREADABLE.load(Ordering::Relaxed) {
            eprintln!("{} couldn't be read: not saving over it.", STATS_FILE);
            return;
        }
        if let Ok(text) = serde_json::to_string(self) {
            // Next to it, then renamed over it: a crash or a power cut while writing never
            // leaves half a file, which `load` would read as no stats at all.
            match crate::feeds::write_atomically(&stats_file(), text.as_bytes()) {
                Ok(()) => *LOADED.lock().unwrap() = stamp().map(|(t, l)| (t, l, self.clone())),
                // Read again next time: what's shown is what's in the file.
                Err(e) => {
                    eprintln!("Can't save {}: {:#}.", STATS_FILE, e);
                    *LOADED.lock().unwrap() = None;
                },
            }
        }
    }

    /// Seconds read on `day`.
    pub fn seconds_on(&self, day: NaiveDate) -> f64 {
        self.days.get(&day_key(day)).copied().unwrap_or(0.0)
    }

    pub fn pages_on(&self, day: NaiveDate) -> u32 {
        self.pages.get(&day_key(day)).copied().unwrap_or(0)
    }

    /// Seconds read from `first` to `last`, both included.
    pub fn seconds_between(&self, first: NaiveDate, last: NaiveDate) -> f64 {
        self.days.range(day_key(first)..=day_key(last)).map(|(_, s)| s).sum()
    }

    pub fn pages_between(&self, first: NaiveDate, last: NaiveDate) -> u32 {
        self.pages.range(day_key(first)..=day_key(last)).map(|(_, p)| p).sum()
    }

    /// Seconds read today.
    pub fn today(&self) -> f64 {
        self.seconds_on(Local::now().date_naive())
    }

    /// Days in a row with at least a minute of reading, up to today (or yesterday, when
    /// nothing was read yet today).
    pub fn streak(&self) -> u32 {
        let read = |day: NaiveDate| self.seconds_on(day) >= STREAK_SECONDS;
        let mut day = Local::now().date_naive();
        if !read(day) {
            day -= Duration::days(1);
        }
        let mut count = 0;
        while read(day) {
            count += 1;
            day -= Duration::days(1);
        }
        count
    }

    /// The longest streak on record.
    pub fn best_streak(&self) -> u32 {
        let mut best = 0;
        let mut run = 0;
        let mut previous: Option<NaiveDate> = None;
        for (day, &seconds) in &self.days {
            let Ok(day) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else { continue };
            if seconds < STREAK_SECONDS {
                continue;
            }
            run = if previous == Some(day - Duration::days(1)) { run + 1 } else { 1 };
            best = best.max(run);
            previous = Some(day);
        }
        best
    }

    /// Words first looked up from `first` to `last`.
    pub fn words_between(&self, first: NaiveDate, last: NaiveDate) -> usize {
        let (first, last) = (day_key(first), day_key(last));
        self.words.values().filter(|day| **day >= first && **day <= last).count()
    }

    /// Seconds left to finish the book at `path`, at the pace it was read so far.
    pub fn time_left(&self, path: &Path, reader: Option<&ReaderInfo>) -> Option<f64> {
        let book = self.books.get(path.to_string_lossy().as_ref())?;
        if book.seconds < MIN_SECONDS_FOR_PACE || book.progress <= 0.0 {
            return None;
        }
        let left = 1.0 - progress_of(reader);
        Some(left * book.seconds / book.progress)
    }

    /// Pages an hour in the book at `path`, from its sessions of a minute or more, but
    /// those turning pages faster than one can read them (a flip through the book): none
    /// before `MIN_SECONDS_FOR_PACE` of such reading.
    pub fn pages_per_hour(&self, path: &str) -> Option<f64> {
        let (seconds, pages) = self.sessions.iter()
            .filter(|s| s.path == path && s.seconds >= 60.0 && s.pages > 0)
            .filter(|s| s.pages as f64 * 3600.0 / s.seconds <= MAX_PAGES_PER_HOUR)
            .fold((0.0, 0u32), |(t, p), s| (t + s.seconds, p + s.pages));
        (seconds >= MIN_SECONDS_FOR_PACE && pages > 0).then(|| pages as f64 * 3600.0 / seconds)
    }

    /// The next value of a goal, in a loop.
    pub fn next_goal(goals: &[u32], current: u32) -> u32 {
        goals.iter().copied().find(|&g| g > current).unwrap_or(goals[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_a_session() {
        fs::remove_file(stats_file()).ok();
        let path = Path::new("books/a.epub");
        let mut reader = ReaderInfo { pages_count: 100, current_page: 10, ..Default::default() };
        start(path, Some(&reader));
        page_turned();
        page_turned();
        page_turned();
        reader.current_page = 13;
        record(path, &reader);
        word_looked_up("Thiên");
        word_looked_up("thiên");

        let stats = load();
        let today = day_key(Local::now().date_naive());
        assert_eq!(stats.pages.get(&today), Some(&3));
        assert_eq!(stats.sessions.len(), 1);
        assert_eq!(stats.sessions[0].pages, 3);
        assert_eq!(stats.books["books/a.epub"].pages, 3);
        assert_eq!(stats.words.len(), 1);
        assert_eq!(stats.daily_goal, 30);

        // Saved again while the book stays open: the same session goes on.
        page_turned();
        reader.current_page = 14;
        reader.finished = true;
        record(path, &reader);
        let stats = load();
        assert_eq!(stats.sessions.len(), 1);
        assert_eq!(stats.sessions[0].pages, 4);
        assert_eq!(stats.finished.get("books/a.epub"), Some(&today));
        fs::remove_file(stats_file()).ok();
    }

    #[test]
    fn streaks_and_goals() {
        let mut stats = Stats::default();
        for day in ["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-05"] {
            stats.days.insert(day.to_string(), 600.0);
        }
        stats.days.insert("2026-01-04".to_string(), 30.0);
        assert_eq!(stats.best_streak(), 3);
        assert_eq!(Stats::next_goal(&DAILY_GOALS, 30), 45);
        assert_eq!(Stats::next_goal(&DAILY_GOALS, 60), 10);
    }

    #[test]
    fn pace_leaves_flips_out() {
        let mut stats = Stats::default();
        let log = |seconds: f64, pages: u32| SessionLog { start: "2026-01-01 10:00".to_string(),
                                                          path: "a.epub".to_string(), seconds, pages };
        // 20 minutes at 60 pages an hour, a flip through 200 pages in 5 minutes, a glance.
        stats.sessions = vec![log(1200.0, 20), log(300.0, 200), log(20.0, 3)];
        assert_eq!(stats.pages_per_hour("a.epub").map(f64::round), Some(60.0));
        assert_eq!(stats.pages_per_hour("b.epub"), None);
        stats.sessions = vec![log(300.0, 5)];
        assert_eq!(stats.pages_per_hour("a.epub"), None);
    }
}
