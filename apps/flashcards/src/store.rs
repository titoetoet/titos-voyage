//! Decks, the review schedule (FSRS) and the review log.
//!
//! A deck is a text file in the decks directory (`/mnt/us/flashcards`): `<name>.tsv` or
//! `<name>.txt`, one card per line, front and back separated by a tab (Anki's "Notes in
//! Plain Text" export works: its `#` header lines are skipped and its HTML is stripped).
//! A card is known by a hash of its two faces, so the file can be edited freely: the cards
//! whose text didn't change keep their schedule.
//!
//! Next to the decks:
//! - `review-log.tsv`: every answer (time, deck, card, rating, days since the previous
//!   review), to fit FSRS's parameters to this reader later. An undone answer adds a line
//!   with rating `0`: the time of the answer it takes back, and the card's state before it
//!   (JSON, `-` for a new card) in place of the days.
//! - `.schedule.json`: the memory state of every card, and how many bytes of the log it
//!   includes. The log is written first; if the schedule couldn't be written after it,
//!   the next start replays the rest of the log, so the two always agree. The schedule is
//!   replaced whole (temporary file, sync, rename); one that can't be read is set aside as
//!   `.schedule.json.bad-<time>` and rebuilt from the log, never written over.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use fsrs::{MemoryState, NextStates, FSRS};
use serde::{Deserialize, Serialize};
use ui::anyhow::{Context as ResultExt, Error};
use ui::chrono::{Local, Offset, TimeZone};

pub const SCHEDULE_FILE: &str = ".schedule.json";
pub const LOG_FILE: &str = "review-log.tsv";
/// The probability of remembering a card when it comes back.
pub const DESIRED_RETENTION: f32 = 0.9;
/// New cards shown per day, all decks together.
pub const NEW_PER_DAY: usize = 20;
/// A day starts at 4 am, like Anki's: a late session counts for the evening.
const DAY_START_HOURS: i64 = 4;
const DAY: i64 = 86_400;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Rating {
    Again = 1,
    Hard = 2,
    Good = 3,
    Easy = 4,
}

pub const RATINGS: [Rating; 4] = [Rating::Again, Rating::Hard, Rating::Good, Rating::Easy];

#[derive(Debug, Clone)]
pub struct Card {
    pub front: String,
    pub back: String,
    pub id: String,
}

#[derive(Debug, Clone)]
pub struct Deck {
    pub name: String,
    pub path: PathBuf,
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardState {
    pub stability: f32,
    pub difficulty: f32,
    #[serde(default)]
    pub stability_fast: f32,
    /// Unix times, in seconds.
    pub due: i64,
    pub last: i64,
    pub first: i64,
    pub reps: u32,
    pub lapses: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starred: bool,
    /// Buried (left out until this time) without being reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buried_until: Option<i64>,
}

impl CardState {
    fn memory(&self) -> Option<MemoryState> {
        (self.reps > 0).then_some(MemoryState {
            stability: self.stability,
            difficulty: self.difficulty,
            stability_fast: self.stability_fast,
        })
    }
}

/// A card of the library: its deck and its index in the deck.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct CardRef {
    pub deck: usize,
    pub card: usize,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct DeckCounts {
    pub total: usize,
    pub new: usize,
    pub due: usize,
    pub starred: usize,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    pub reviews_today: usize,
    pub streak: usize,
    /// Answers other than Again, over the last 30 days, in percent.
    pub retention: Option<f32>,
    pub total: usize,
    pub new: usize,
    /// Reviewed, next interval under 21 days.
    pub young: usize,
    /// Reviewed, next interval of 21 days or more.
    pub mature: usize,
    pub starred: usize,
    /// Cards due on each of the next 7 days (today first, including overdue ones).
    pub forecast: [usize; 7],
}

/// A line of the log, kept until the next save.
struct LogEntry {
    /// The answer's time (for an undo line, the time of the answer it takes back).
    time: i64,
    key: String,
    undo: bool,
    line: String,
}

/// A complete line of the log.
struct LogLine<'a> {
    time: i64,
    deck: &'a str,
    id: &'a str,
    rating: u8,
    rest: &'a str,
}

impl<'a> LogLine<'a> {
    fn parse(line: &'a str) -> Option<LogLine<'a>> {
        let line = line.strip_suffix('\n')?;
        let mut f = line.splitn(5, '\t');
        Some(LogLine {
            time: f.next()?.parse().ok()?,
            deck: f.next()?,
            id: f.next()?,
            rating: f.next()?.parse().ok()?,
            rest: f.next()?,
        })
    }
}

#[derive(Deserialize)]
struct ScheduleFile {
    /// Bytes of the log included in `states`.
    log: u64,
    states: HashMap<String, CardState>,
}

#[derive(Serialize)]
struct ScheduleFileRef<'a> {
    log: u64,
    states: &'a HashMap<String, CardState>,
}

pub struct Store {
    pub dir: PathBuf,
    pub decks: Vec<Deck>,
    states: HashMap<String, CardState>,
    /// Times and ratings of the answers in the log, for the statistics.
    history: Vec<(i64, u8)>,
    pending: Vec<LogEntry>,
    /// Bytes of the log written so far (all of them included in the schedule once saved).
    log_len: u64,
    fsrs: FSRS,
    dirty: bool,
    /// The schedule on disk couldn't be read nor set aside: never write over it.
    schedule_locked: bool,
}

/// Replaces `path` with `data` all at once: a temporary file in the same directory, synced,
/// then renamed over it. If anything fails, the old file is left as it was.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let written = fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    }).and_then(|_| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return written;
    }
    // The rename itself, on disk (vfat may not support syncing a directory).
    if let Some(dir) = path.parent() {
        let _ = fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// The saved states and how many bytes of the log they include, or `None` if the file is
/// damaged.
fn parse_schedule(bytes: &[u8], log_len: u64) -> Option<(HashMap<String, CardState>, u64)> {
    let text = std::str::from_utf8(bytes).ok()?;
    if let Ok(file) = ui::serde_json::from_str::<ScheduleFile>(text) {
        return Some((file.states, file.log));
    }
    // Written before the schedule kept its place in the log: it included all of it.
    ui::serde_json::from_str(text).ok().map(|states| (states, log_len))
}

fn rating_of(n: u8) -> Option<Rating> {
    RATINGS.into_iter().find(|r| *r as u8 == n)
}

fn elapsed_days(state: Option<&CardState>, now: i64) -> f32 {
    state.filter(|s| s.reps > 0).map_or(0.0, |s| (now - s.last).max(0) as f32 / DAY as f32)
}

fn state_key(deck: &str, id: &str) -> String {
    format!("{}/{}", deck, id)
}

pub fn card_id(front: &str, back: &str) -> String {
    use std::hash::Hasher;
    let mut hasher = ui::fxhash::FxHasher64::default();
    hasher.write(front.as_bytes());
    hasher.write_u8(0x1f);
    hasher.write(back.as_bytes());
    format!("{:016x}", hasher.finish())
}

/// The day of a unix time, in local time, days starting at 4 am.
pub fn day_of(time: i64) -> i64 {
    let offset = Local.timestamp_opt(time, 0).single()
                      .map_or(0, |t| t.offset().fix().local_minus_utc() as i64);
    (time + offset - DAY_START_HOURS * 3600).div_euclid(DAY)
}

/// Unix time at which `day` starts.
pub fn day_start(day: i64) -> i64 {
    let guess = day * DAY + DAY_START_HOURS * 3600;
    let offset = Local.timestamp_opt(guess, 0).single()
                      .map_or(0, |t| t.offset().fix().local_minus_utc() as i64);
    guess - offset
}

/// Anki's HTML, in exported text: line breaks kept, tags dropped, common entities decoded.
fn strip_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim_start_matches('/').to_ascii_lowercase();
        let name = tag.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        if matches!(name, "br" | "div" | "p" | "li") && !out.ends_with('\n') && !out.is_empty() {
            out.push('\n');
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    let out = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">")
                 .replace("&quot;", "\"").replace("&#39;", "'").replace("&#92;", "\\")
                 .replace("&amp;", "&");
    out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// A field of a text deck: Anki quotes fields with tabs or line breaks in them.
fn unquote(field: &str) -> String {
    let field = field.trim();
    let field = if field.len() >= 2 && field.starts_with('"') && field.ends_with('"') {
        field[1..field.len() - 1].replace("\"\"", "\"")
    } else {
        field.to_string()
    };
    // `\n` written by hand in a deck: a line break.
    strip_html(&field.replace("\\n", "\n"))
}

/// Splits a line at its tabs, except those inside a quoted field.
fn split_fields(line: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' if i == start => quoted = true,
            '"' if quoted && line[i + 1..].starts_with('\t') => quoted = false,
            '\t' if !quoted => {
                fields.push(&line[start..i]);
                start = i + 1;
            },
            _ => (),
        }
    }
    fields.push(&line[start..]);
    fields
}

pub fn parse_deck(text: &str) -> Vec<Card> {
    let mut cards = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = split_fields(line);
        let (Some(front), Some(back)) = (fields.first(), fields.get(1)) else { continue };
        let (front, back) = (unquote(front), unquote(back));
        if front.is_empty() || back.is_empty() {
            continue;
        }
        let id = card_id(&front, &back);
        if seen.insert(id.clone()) {
            cards.push(Card { front, back, id });
        }
    }
    cards
}

pub fn is_deck_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv") || e.eq_ignore_ascii_case("txt"))
}

impl Store {
    pub fn new(dir: &Path) -> Result<Store, Error> {
        fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
        // Unreadable (an I/O error): not taken as no answers, which would save a schedule that
        // has none of them and replay them all once the log reads again.
        let log_path = dir.join(LOG_FILE);
        let log = match fs::read(&log_path) {
            Ok(log) => log,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(Error::new(e).context(format!("can't read {}", log_path.display()))),
        };
        let schedule_path = dir.join(SCHEDULE_FILE);
        let mut schedule_locked = false;
        let (states, applied) = match fs::read(&schedule_path) {
            Ok(bytes) => match parse_schedule(&bytes, log.len() as u64) {
                Some(parsed) => parsed,
                // Cut short or garbled (the volume went away during a write): set it aside,
                // never overwrite it, and rebuild the schedule from the log.
                None => {
                    let aside = dir.join(format!("{}.bad-{}", SCHEDULE_FILE, Local::now().timestamp()));
                    match fs::rename(&schedule_path, &aside) {
                        Ok(()) => eprintln!("Unreadable schedule, kept as {}; rebuilt from the log.", aside.display()),
                        Err(e) => {
                            eprintln!("Unreadable schedule, can't set it aside ({}); it won't be saved over.", e);
                            schedule_locked = true;
                        },
                    }
                    (HashMap::new(), 0)
                },
            },
            // Never saved (or lost): the log has every answer.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (HashMap::new(), 0),
            // There but unreadable now (I/O error): rebuild from the log, and leave it alone.
            Err(e) => {
                eprintln!("Can't read the schedule ({}); it won't be saved over.", e);
                schedule_locked = true;
                (HashMap::new(), 0)
            },
        };
        let mut store = Store {
            dir: dir.to_path_buf(),
            decks: Vec::new(),
            states,
            history: Vec::new(),
            pending: Vec::new(),
            log_len: log.len() as u64,
            fsrs: FSRS::default(),
            // A schedule ahead of the log (the log was cut or replaced): nothing to replay,
            // and the next save records the log's real length.
            dirty: applied > log.len() as u64,
            schedule_locked,
        };
        let mut offset = 0;
        for raw in log.split_inclusive(|b| *b == b'\n') {
            let replay = offset >= applied;
            offset += raw.len() as u64;
            let Some(line) = std::str::from_utf8(raw).ok().and_then(LogLine::parse) else { continue };
            if line.rating == 0 {
                if let Some(i) = store.history.iter().rposition(|(t, _)| *t == line.time) {
                    store.history.remove(i);
                }
            } else {
                store.history.push((line.time, line.rating));
            }
            if replay {
                store.replay(&line);
            }
        }
        store.reload();
        Ok(store)
    }

    /// Applies a log line the saved schedule doesn't include yet.
    fn replay(&mut self, line: &LogLine) {
        let key = state_key(line.deck, line.id);
        if line.rating == 0 {
            let previous = if line.rest == "-" { None } else {
                match ui::serde_json::from_str(line.rest) { Ok(s) => Some(s), Err(_) => return }
            };
            self.set_key(key, previous);
        } else if let Some(rating) = rating_of(line.rating) {
            let _ = self.apply(&key, rating, line.time);
        }
    }

    /// Names that more than one deck file has (`Words.tsv` and `Words.txt`): the progress goes by
    /// name, so those decks share theirs. Said, not fixed: which file the progress was for, only
    /// whoever made them knows.
    pub fn same_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.decks.iter().map(|d| d.name.clone()).collect();
        names.sort();
        let mut same: Vec<String> = names.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0].clone()).collect();
        same.dedup();
        same
    }

    /// Reads the deck files again.
    pub fn reload(&mut self) {
        let mut paths: Vec<PathBuf> = fs::read_dir(&self.dir).into_iter().flatten().flatten()
            .map(|e| e.path())
            .filter(|p| is_deck_file(p) && !p.file_name().is_some_and(|n| n == LOG_FILE || n.to_string_lossy().starts_with('.')))
            .collect();
        paths.sort_by_key(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()));
        self.decks = paths.into_iter().filter_map(|path| {
            let text = fs::read(&path).ok()?;
            let text = String::from_utf8_lossy(&text);
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(Deck { name, cards: parse_deck(&text), path })
        }).collect();
    }

    pub fn card(&self, r: CardRef) -> &Card {
        &self.decks[r.deck].cards[r.card]
    }

    pub fn state(&self, r: CardRef) -> Option<&CardState> {
        let deck = &self.decks[r.deck];
        self.states.get(&state_key(&deck.name, &deck.cards[r.card].id))
    }

    fn state_mut(&mut self, r: CardRef) -> &mut CardState {
        let deck = &self.decks[r.deck];
        let key = state_key(&deck.name, &deck.cards[r.card].id);
        self.dirty = true;
        self.states.entry(key).or_default()
    }

    /// Restores a state saved before an answer (`None`: the card was new).
    pub fn set_state(&mut self, r: CardRef, state: Option<CardState>) {
        let deck = &self.decks[r.deck];
        let key = state_key(&deck.name, &deck.cards[r.card].id);
        self.set_key(key, state);
    }

    fn set_key(&mut self, key: String, state: Option<CardState>) {
        self.dirty = true;
        match state {
            Some(s) => { self.states.insert(key, s); },
            None => { self.states.remove(&key); },
        }
    }

    fn is_due(state: &CardState, now: i64) -> bool {
        if state.buried_until.is_some_and(|t| t > now) {
            return false;
        }
        // Short intervals (learning) are timed; longer ones count in days.
        if state.due - state.last < DAY {
            state.due <= now
        } else {
            day_of(state.due) <= day_of(now)
        }
    }

    fn is_new(state: Option<&CardState>) -> bool {
        state.is_none_or(|s| s.reps == 0)
    }

    pub fn new_today(&self, now: i64) -> usize {
        let today = day_of(now);
        self.states.values().filter(|s| s.reps > 0 && day_of(s.first) == today).count()
    }

    pub fn deck_counts(&self, deck: usize, now: i64) -> DeckCounts {
        let mut c = DeckCounts { total: self.decks[deck].cards.len(), ..Default::default() };
        for card in 0..c.total {
            let state = self.state(CardRef { deck, card });
            if state.is_some_and(|s| s.starred) {
                c.starred += 1;
            }
            match state {
                s if Self::is_new(s) => {
                    if s.is_none_or(|s| s.buried_until.is_none_or(|t| t <= now)) {
                        c.new += 1;
                    }
                },
                Some(s) if Self::is_due(s, now) => c.due += 1,
                _ => (),
            }
        }
        c
    }

    /// The cards to review now, from one deck or all of them: the due ones first (learning,
    /// then by due time), then new cards in the deck's order, up to today's limit.
    pub fn queue(&self, deck: Option<usize>, now: i64) -> VecDeque<CardRef> {
        let decks: Vec<usize> = match deck {
            Some(d) if d < self.decks.len() => vec![d],
            _ => (0..self.decks.len()).collect(),
        };
        let mut due = Vec::new();
        let mut new = Vec::new();
        for &d in &decks {
            for card in 0..self.decks[d].cards.len() {
                let r = CardRef { deck: d, card };
                match self.state(r) {
                    s if Self::is_new(s) => {
                        if s.is_none_or(|s| s.buried_until.is_none_or(|t| t <= now)) {
                            new.push(r);
                        }
                    },
                    Some(s) if Self::is_due(s, now) => due.push((s.due, r)),
                    _ => (),
                }
            }
        }
        due.sort_by_key(|(t, _)| *t);
        let new_left = NEW_PER_DAY.saturating_sub(self.new_today(now));
        due.into_iter().map(|(_, r)| r).chain(new.into_iter().take(new_left)).collect()
    }

    /// The four possible next states of a card answered now.
    pub fn preview(&self, r: CardRef, now: i64) -> Result<NextStates, Error> {
        self.next_states(self.state(r), now)
    }

    fn next_states(&self, state: Option<&CardState>, now: i64) -> Result<NextStates, Error> {
        self.fsrs.next_states_with_elapsed_days(state.and_then(CardState::memory), DESIRED_RETENTION, elapsed_days(state, now))
                 .map_err(|e| ui::anyhow::anyhow!("fsrs: {:?}", e))
    }

    /// Records an answer. Returns the interval until the card comes back, in days.
    pub fn answer(&mut self, r: CardRef, rating: Rating, now: i64) -> Result<f32, Error> {
        let deck = self.decks[r.deck].name.clone();
        let id = self.card(r).id.clone();
        let key = state_key(&deck, &id);
        let elapsed = elapsed_days(self.states.get(&key), now);
        let interval = self.apply(&key, rating, now)?;
        self.history.push((now, rating as u8));
        self.pending.push(LogEntry {
            time: now,
            key,
            undo: false,
            line: format!("{}\t{}\t{}\t{}\t{:.4}\n", now, deck.replace('\t', " "), id, rating as u8, elapsed),
        });
        Ok(interval)
    }

    /// The schedule part of an answer (also replayed from the log).
    fn apply(&mut self, key: &str, rating: Rating, now: i64) -> Result<f32, Error> {
        let next = self.next_states(self.states.get(key), now)?;
        let item = match rating {
            Rating::Again => next.again,
            Rating::Hard => next.hard,
            Rating::Good => next.good,
            Rating::Easy => next.easy,
        };
        let interval = item.interval.max(0.0);
        self.dirty = true;
        let state = self.states.entry(key.to_string()).or_default();
        if state.reps == 0 {
            state.first = now;
        }
        if rating == Rating::Again && state.reps > 0 {
            state.lapses += 1;
        }
        state.reps += 1;
        state.stability = item.memory.stability;
        state.difficulty = item.memory.difficulty;
        state.stability_fast = item.memory.stability_fast;
        state.last = now;
        // At least a minute: Again brings the card back later in the session.
        state.due = now + ((interval * DAY as f32) as i64).max(60);
        state.buried_until = None;
        Ok(interval)
    }

    /// Takes back the answer given to `r` at `time`, restoring `previous`. Still unsaved, the
    /// answer is dropped; already in the log, an undo line follows it there.
    pub fn undo(&mut self, r: CardRef, previous: Option<CardState>, time: i64) {
        let deck = self.decks[r.deck].name.clone();
        let id = self.card(r).id.clone();
        let key = state_key(&deck, &id);
        if self.pending.last().is_some_and(|e| !e.undo && e.time == time && e.key == key) {
            self.pending.pop();
        } else {
            let before = match &previous {
                Some(s) => ui::serde_json::to_string(s).unwrap_or_else(|_| "-".to_string()),
                None => "-".to_string(),
            };
            self.pending.push(LogEntry {
                time,
                key: key.clone(),
                undo: true,
                line: format!("{}\t{}\t{}\t0\t{}\n", time, deck.replace('\t', " "), id, before),
            });
        }
        if let Some(i) = self.history.iter().rposition(|(t, _)| *t == time) {
            self.history.remove(i);
        }
        self.set_key(key, previous);
    }

    pub fn toggle_star(&mut self, r: CardRef) -> bool {
        let state = self.state_mut(r);
        state.starred = !state.starred;
        state.starred
    }

    /// Leaves the card out until tomorrow, without reviewing it.
    pub fn bury(&mut self, r: CardRef, now: i64) {
        let until = day_start(day_of(now) + 1);
        self.state_mut(r).buried_until = Some(until);
    }

    /// Appends the new log lines, then writes the schedule. A failed step keeps what it
    /// didn't write for the next save; a schedule left behind the log is caught up from the
    /// log at the next start.
    pub fn save(&mut self) -> Result<(), Error> {
        if !self.pending.is_empty() {
            let mut text: String = self.pending.iter().map(|e| e.line.as_str()).collect();
            let mut log = OpenOptions::new().create(true).read(true).append(true).open(self.dir.join(LOG_FILE))
                                        .context("can't open the review log")?;
            let start = log.metadata()?.len();
            // A half line left by a write cut short (power, USB): end it, or the first new
            // line would be glued to it and lost.
            if start > 0 {
                let mut last = [0u8];
                log.seek(SeekFrom::Start(start - 1)).and_then(|_| log.read_exact(&mut last))
                   .context("can't read the review log")?;
                if last[0] != b'\n' {
                    text.insert(0, '\n');
                }
            }
            if let Err(e) = log.write_all(text.as_bytes()).and_then(|_| log.sync_data()) {
                // No half line for the next save to append to.
                let _ = log.set_len(start);
                return Err(Error::new(e).context("can't write the review log"));
            }
            self.pending.clear();
            self.log_len = start + text.len() as u64;
            self.dirty = true;
        }
        if self.dirty {
            if self.schedule_locked {
                // The answers are in the log: the next start replays them.
                return Err(ui::anyhow::anyhow!("the schedule on disk is unreadable, not saving over it"));
            }
            let text = ui::serde_json::to_string(&ScheduleFileRef { log: self.log_len, states: &self.states })?;
            write_atomic(&self.dir.join(SCHEDULE_FILE), text.as_bytes()).context("can't write the schedule")?;
            self.dirty = false;
        }
        Ok(())
    }

    pub fn reviews_today(&self, now: i64) -> usize {
        let today = day_of(now);
        self.history.iter().rev().take_while(|(t, _)| day_of(*t) >= today).filter(|(t, _)| day_of(*t) == today).count()
    }

    pub fn streak(&self, now: i64) -> usize {
        let mut days: Vec<i64> = self.history.iter().map(|(t, _)| day_of(*t)).collect();
        days.sort_unstable();
        days.dedup();
        let today = day_of(now);
        // A streak still counts in the morning, before today's reviews.
        let mut day = if days.last() == Some(&today) { today } else { today - 1 };
        let mut n = 0;
        while days.binary_search(&day).is_ok() {
            n += 1;
            day -= 1;
        }
        n
    }

    pub fn stats(&self, now: i64) -> Stats {
        let mut s = Stats {
            reviews_today: self.reviews_today(now),
            streak: self.streak(now),
            ..Default::default()
        };
        let since = now - 30 * DAY;
        let recent: Vec<u8> = self.history.iter().filter(|(t, _)| *t >= since).map(|(_, r)| *r).collect();
        if !recent.is_empty() {
            s.retention = Some(100.0 * recent.iter().filter(|r| **r > 1).count() as f32 / recent.len() as f32);
        }
        let today = day_of(now);
        for (d, deck) in self.decks.iter().enumerate() {
            for card in 0..deck.cards.len() {
                s.total += 1;
                match self.state(CardRef { deck: d, card }) {
                    Some(st) if st.reps > 0 => {
                        if st.starred {
                            s.starred += 1;
                        }
                        if st.due - st.last >= 21 * DAY {
                            s.mature += 1;
                        } else {
                            s.young += 1;
                        }
                        let ahead = (day_of(st.due) - today).max(0) as usize;
                        if ahead < 7 {
                            s.forecast[ahead] += 1;
                        }
                    },
                    st => {
                        if st.is_some_and(|st| st.starred) {
                            s.starred += 1;
                        }
                        s.new += 1;
                    },
                }
            }
        }
        s
    }

    /// Copies a text deck (from Documents) into the decks directory. Returns the deck's
    /// name and its number of cards.
    pub fn import(&mut self, path: &Path) -> Result<(String, usize), Error> {
        let text = fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
        let cards = parse_deck(&String::from_utf8_lossy(&text)).len();
        if cards == 0 {
            return Err(ui::anyhow::anyhow!("no cards (front<TAB>back) in {}", path.display()));
        }
        // Not a hidden name: the decks' list leaves those out.
        let stem = path.file_stem().map(|s| s.to_string_lossy().trim_start_matches('.').to_string())
                       .filter(|s| !s.is_empty()).unwrap_or_else(|| "Deck".to_string());
        let mut name = stem.clone();
        let mut n = 2;
        while self.dir.join(format!("{}.tsv", name)).exists() || self.dir.join(format!("{}.txt", name)).exists() {
            name = format!("{} {}", stem, n);
            n += 1;
        }
        // Whole or not at all: a deck cut short would look imported.
        write_atomic(&self.dir.join(format!("{}.tsv", name)), &text)
            .with_context(|| format!("can't copy {} into the decks", path.display()))?;
        self.reload();
        if !self.decks.iter().any(|d| d.name == name) {
            return Err(ui::anyhow::anyhow!("{} was copied but can't be read back", path.display()));
        }
        Ok((name, cards))
    }
}

/// An interval in days, as shown under the answer buttons: `< 1 min`, `10 min`, `5 h`,
/// `4 days`, `3 mo`, `1.2 y`.
pub fn format_interval(days: f32) -> String {
    let minutes = days * 1440.0;
    if minutes < 1.0 {
        "< 1 min".to_string()
    } else if minutes < 60.0 {
        format!("{} min", minutes.round() as u32)
    } else if days < 1.0 {
        format!("{} h", (minutes / 60.0).round() as u32)
    } else if days < 30.0 {
        let d = days.round() as u32;
        if d == 1 { "1 day".to_string() } else { format!("{} days", d) }
    } else if days < 365.0 {
        format!("{} mo", (days / 30.4).round() as u32)
    } else {
        format!("{:.1} y", days / 365.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flashcards-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_anki_text_export() {
        let text = "#separator:tab\n#html:true\nephemeral\tngắn ngủi<br>chóng tàn\n\"a\tb\"\t\"say \"\"hi\"\"\"\n\nonly-front\n";
        let cards = parse_deck(text);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].back, "ngắn ngủi\nchóng tàn");
        assert_eq!(cards[1].back, "say \"hi\"");
    }

    #[test]
    fn strips_tags_and_entities() {
        assert_eq!(strip_html("<b>A</b> &amp; <i>B</i>&nbsp;<div>C</div>"), "A & B\nC");
    }

    #[test]
    fn schedules_and_persists() {
        let dir = temp_dir("schedule");
        fs::write(dir.join("Words.tsv"), "one\tmột\ntwo\thai\nthree\tba\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.queue(None, now).len(), 3);
        let r = CardRef { deck: 0, card: 0 };
        let good = store.answer(r, Rating::Good, now).unwrap();
        assert!(good >= 1.0, "good interval {}", good);
        let again = CardRef { deck: 0, card: 1 };
        store.answer(again, Rating::Again, now).unwrap();
        // The Again card comes back within the session, the Good one doesn't.
        let later = store.queue(None, now + 600);
        assert!(later.contains(&again));
        assert!(!later.contains(&r));
        assert_eq!(store.reviews_today(now), 2);
        store.save().unwrap();

        let store = Store::new(&dir).unwrap();
        assert_eq!(store.state(r).unwrap().reps, 1);
        assert_eq!(store.reviews_today(now), 2);
        assert_eq!(store.streak(now), 1);
        let log = fs::read_to_string(dir.join(LOG_FILE)).unwrap();
        assert_eq!(log.lines().count(), 2);
        // Editing a card's text makes it a new card; the others keep their schedule.
        fs::write(dir.join("Words.tsv"), "one\tmột\ntwo\thai (2)\nthree\tba\n").unwrap();
        let store = Store::new(&dir).unwrap();
        assert!(store.state(CardRef { deck: 0, card: 0 }).is_some());
        assert!(store.state(CardRef { deck: 0, card: 1 }).is_none());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn undo_restores_state_and_log() {
        let dir = temp_dir("undo");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Easy, now).unwrap();
        store.undo(r, None, now);
        assert!(store.state(r).is_none());
        assert_eq!(store.reviews_today(now), 0);
        store.save().unwrap();
        assert!(fs::read_to_string(dir.join(LOG_FILE)).unwrap_or_default().is_empty());
        fs::remove_dir_all(dir).ok();
    }

    fn log_lines(dir: &Path) -> Vec<String> {
        fs::read_to_string(dir.join(LOG_FILE)).unwrap_or_default().lines().map(String::from).collect()
    }

    #[test]
    fn undo_after_save_is_logged() {
        let dir = temp_dir("undo-saved");
        fs::write(dir.join("A.tsv"), "x\ty\nz\tw\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let (a, b) = (CardRef { deck: 0, card: 0 }, CardRef { deck: 0, card: 1 });
        store.answer(a, Rating::Good, now).unwrap();
        let before = store.state(b).cloned();
        store.answer(b, Rating::Again, now + 5).unwrap();
        // The app saves every 20 answers and keeps its Undo button.
        store.save().unwrap();
        store.undo(b, before, now + 5);
        assert_eq!(store.reviews_today(now), 1);
        store.save().unwrap();
        assert_eq!(log_lines(&dir).len(), 3);

        let store = Store::new(&dir).unwrap();
        assert!(store.state(b).is_none());
        assert_eq!(store.state(a).unwrap().reps, 1);
        assert_eq!(store.reviews_today(now), 1);
        let stats = store.stats(now);
        assert_eq!(stats.retention, Some(100.0));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn failed_log_write_keeps_the_answers() {
        let dir = temp_dir("log-fail");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Good, now).unwrap();
        // The log can't be opened: nothing is written, not even the schedule.
        fs::create_dir(dir.join(LOG_FILE)).unwrap();
        assert!(store.save().is_err());
        assert!(!dir.join(SCHEDULE_FILE).exists());
        fs::remove_dir(dir.join(LOG_FILE)).unwrap();
        store.save().unwrap();

        let store = Store::new(&dir).unwrap();
        assert_eq!(store.state(r).unwrap().reps, 1);
        assert_eq!(log_lines(&dir).len(), 1);
        assert_eq!(store.reviews_today(now), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn schedule_behind_the_log_is_replayed() {
        let dir = temp_dir("replay");
        fs::write(dir.join("A.tsv"), "x\ty\nz\tw\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let (a, b) = (CardRef { deck: 0, card: 0 }, CardRef { deck: 0, card: 1 });
        store.answer(a, Rating::Good, now).unwrap();
        store.save().unwrap();
        let before = store.state(b).cloned();
        store.answer(b, Rating::Hard, now + 10).unwrap();
        store.answer(a, Rating::Again, now + 20).unwrap();
        let a_state = store.state(a).cloned();
        let b_state = store.state(b).cloned();
        // The schedule can't replace the old one (a non-empty directory in its place).
        fs::remove_file(dir.join(SCHEDULE_FILE)).unwrap();
        fs::create_dir_all(dir.join(SCHEDULE_FILE).join("x")).unwrap();
        assert!(store.save().is_err());
        assert_eq!(log_lines(&dir).len(), 3);
        fs::remove_dir_all(dir.join(SCHEDULE_FILE)).unwrap();

        // No schedule at all: everything comes back from the log.
        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.state(a).cloned(), a_state);
        assert_eq!(store.state(b).cloned(), b_state);
        store.undo(b, before, now + 10);
        store.save().unwrap();

        // An older schedule (one answer in): the rest of the log, the undo included, on top.
        let schedule = fs::read_to_string(dir.join(SCHEDULE_FILE)).unwrap();
        let mut file: ui::serde_json::Value = ui::serde_json::from_str(&schedule).unwrap();
        let first = log_lines(&dir)[0].len() as u64 + 1;
        file["log"] = first.into();
        file["states"] = ui::serde_json::json!({});
        fs::write(dir.join(SCHEDULE_FILE), file.to_string()).unwrap();
        let store = Store::new(&dir).unwrap();
        assert!(store.state(a).unwrap().reps == 1, "only the replayed answer on top of the empty schedule");
        assert!(store.state(b).is_none());
        assert_eq!(store.reviews_today(now), 2);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reads_the_old_schedule_format() {
        let dir = temp_dir("old-format");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Good, now).unwrap();
        store.save().unwrap();
        let schedule = fs::read_to_string(dir.join(SCHEDULE_FILE)).unwrap();
        let file: ui::serde_json::Value = ui::serde_json::from_str(&schedule).unwrap();
        fs::write(dir.join(SCHEDULE_FILE), file["states"].to_string()).unwrap();
        let store = Store::new(&dir).unwrap();
        assert_eq!(store.state(r).unwrap().reps, 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn damaged_schedule_is_set_aside_and_rebuilt() {
        let dir = temp_dir("damaged");
        fs::write(dir.join("A.tsv"), "x\ty\nz\tw\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let (a, b) = (CardRef { deck: 0, card: 0 }, CardRef { deck: 0, card: 1 });
        store.answer(a, Rating::Good, now).unwrap();
        store.answer(b, Rating::Again, now + 10).unwrap();
        store.save().unwrap();
        let (a_state, b_state) = (store.state(a).cloned(), store.state(b).cloned());
        // Cut short, as when the volume goes away during a write.
        let full = fs::read(dir.join(SCHEDULE_FILE)).unwrap();
        let cut = &full[..full.len() / 2];
        fs::write(dir.join(SCHEDULE_FILE), cut).unwrap();

        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.state(a).cloned(), a_state);
        assert_eq!(store.state(b).cloned(), b_state);
        let aside: Vec<PathBuf> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(".schedule.json.bad-")).collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(fs::read(&aside[0]).unwrap(), cut);
        store.toggle_star(a);
        store.save().unwrap();
        assert_eq!(fs::read(&aside[0]).unwrap(), cut, "the damaged schedule is never written over");
        let store = Store::new(&dir).unwrap();
        assert!(store.state(a).unwrap().starred);
        assert_eq!(store.state(b).cloned(), b_state);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unreadable_schedule_is_not_saved_over() {
        let dir = temp_dir("unreadable");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        // Can't be read (a directory stands for an I/O error): left alone.
        fs::create_dir_all(dir.join(SCHEDULE_FILE).join("x")).unwrap();
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Good, now).unwrap();
        assert!(store.save().is_err());
        assert!(dir.join(SCHEDULE_FILE).join("x").is_dir());
        // The answer is in the log all the same.
        assert_eq!(log_lines(&dir).len(), 1);
        fs::remove_dir_all(dir.join(SCHEDULE_FILE)).unwrap();
        let store = Store::new(&dir).unwrap();
        assert_eq!(store.state(r).unwrap().reps, 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn failed_schedule_write_keeps_the_old_one() {
        let dir = temp_dir("atomic");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Good, now).unwrap();
        store.save().unwrap();
        let before = fs::read(dir.join(SCHEDULE_FILE)).unwrap();
        // The temporary file can't be created.
        fs::create_dir(dir.join(".schedule.json.tmp")).unwrap();
        store.answer(r, Rating::Again, now + DAY).unwrap();
        assert!(store.save().is_err());
        assert_eq!(fs::read(dir.join(SCHEDULE_FILE)).unwrap(), before);
        fs::remove_dir(dir.join(".schedule.json.tmp")).unwrap();
        let reloaded = Store::new(&dir).unwrap();
        assert_eq!(reloaded.state(r).unwrap().reps, 2, "the log catches the old schedule up");
        store.save().unwrap();
        assert!(!dir.join(".schedule.json.tmp").exists());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn half_log_line_does_not_swallow_the_next() {
        let dir = temp_dir("half-line");
        fs::write(dir.join("A.tsv"), "x\ty\n").unwrap();
        let now = 1_765_000_000;
        fs::write(dir.join(LOG_FILE), "1764999000\tA\t0123").unwrap();
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.answer(r, Rating::Good, now).unwrap();
        store.save().unwrap();
        fs::remove_file(dir.join(SCHEDULE_FILE)).unwrap();
        let store = Store::new(&dir).unwrap();
        assert_eq!(store.state(r).unwrap().reps, 1);
        assert_eq!(store.reviews_today(now), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn new_cards_are_limited_per_day() {
        let dir = temp_dir("limit");
        let text: String = (0..30).map(|i| format!("q{}\ta{}\n", i, i)).collect();
        fs::write(dir.join("Many.tsv"), text).unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.queue(None, now).len(), NEW_PER_DAY);
        for card in 0..5 {
            store.answer(CardRef { deck: 0, card }, Rating::Good, now).unwrap();
        }
        assert_eq!(store.queue(None, now).len(), NEW_PER_DAY - 5);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn bury_and_star() {
        let dir = temp_dir("bury");
        fs::write(dir.join("A.tsv"), "x\ty\nz\tw\n").unwrap();
        let now = 1_765_000_000;
        let mut store = Store::new(&dir).unwrap();
        let r = CardRef { deck: 0, card: 0 };
        store.bury(r, now);
        assert_eq!(store.queue(None, now).len(), 1);
        assert_eq!(store.queue(None, now + DAY).len(), 2);
        assert!(store.toggle_star(r));
        assert_eq!(store.stats(now).starred, 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn imports_with_unique_names() {
        let dir = temp_dir("import");
        let src = temp_dir("import-src").join("Vocab.txt");
        fs::write(&src, "a\tb\n").unwrap();
        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.import(&src).unwrap(), ("Vocab".to_string(), 1));
        assert_eq!(store.import(&src).unwrap(), ("Vocab 2".to_string(), 1));
        assert_eq!(store.decks.len(), 2);
        fs::remove_dir_all(dir).ok();
    }

    /// A hidden file's deck shows (not "imported" and nowhere to be seen); two files with one
    /// name are said to share their progress.
    #[test]
    fn hidden_and_same_named_decks() {
        let dir = temp_dir("import-hidden");
        let src = temp_dir("import-hidden-src").join(".Words.tsv");
        fs::write(&src, "a\tb\n").unwrap();
        let mut store = Store::new(&dir).unwrap();
        assert_eq!(store.import(&src).unwrap(), ("Words".to_string(), 1));
        assert!(store.decks.iter().any(|d| d.name == "Words"));
        assert!(store.same_names().is_empty());
        fs::write(dir.join("Words.txt"), "c\td\n").unwrap();
        store.reload();
        assert_eq!(store.same_names(), vec!["Words".to_string()]);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn intervals() {
        assert_eq!(format_interval(0.0), "< 1 min");
        assert_eq!(format_interval(10.0 / 1440.0), "10 min");
        assert_eq!(format_interval(1.0), "1 day");
        assert_eq!(format_interval(4.4), "4 days");
        assert_eq!(format_interval(95.0), "3 mo");
    }
}
