//! Bilingual mode (as in Boox NeoReader's): in landscape, the book is laid out in the left half
//! of the screen and the right half shows the Vietnamese translation of the same page, paragraph
//! by paragraph (`crate::translate`). Page turns move both: the translation of the next page is
//! asked as soon as a page is shown and the next one is found (on the prefetch thread).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};
use crate::translate::{ends_sentence, Failure, Retry};
use fxhash::{FxHashMap, FxHashSet};
use crate::document::book::Word;
use crate::font::{Fonts, Font, Style, Family, Variant, font_from_style};
use crate::framebuffer::Framebuffer;
use crate::geom::Rectangle;
use crate::color::{Color, BLACK, GRAY08, GRAY10};
use crate::device::CURRENT_DEVICE;
use crate::view::ui::px;
use super::block_break;

/// The translation's font size, as a share of the book's, tried in turn until the page fits.
const SCALES: [f32; 9] = [1.0, 0.94, 0.88, 0.82, 0.76, 0.7, 0.64, 0.58, 0.52];

/// The first wait after a failure that may pass, doubled after each one in a row, up to `MAX_WAIT`.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const MAX_WAIT: Duration = Duration::from_secs(15 * 60);

pub struct Bilingual {
    /// Bumped when the book is laid out again: the answers for the old pages are dropped.
    pub generation: u64,
    /// The translations of the pages, by location.
    pub pages: FxHashMap<usize, Vec<String>>,
    /// The pages being translated.
    pub pending: FxHashSet<usize>,
    /// The last failure, while it holds: no page is asked from the AI then, only from the cache.
    pub blocked: Option<Block>,
    /// The failures in a row: the wait after the next one.
    failures: u32,
    /// The pages looked for in the cache while blocked: not again until the block is lifted.
    checked: FxHashSet<usize>,
    /// The book's cache file.
    pub store: Option<PathBuf>,
    /// The page's margin, in pixels, and the book's font size, in points: the column's.
    pub margin: i32,
    pub points: f32,
}

/// A failure, and what lifts it (`Failure::retry`).
#[derive(Debug, Clone)]
pub struct Block {
    pub failure: Failure,
    until: Instant,
    settings: Option<SystemTime>,
}

impl Block {
    /// Whether the AI may be asked again: Wi-Fi back, the AI settings changed, the wait over.
    fn lifted(&self, now: Instant, online: bool, settings: Option<SystemTime>) -> bool {
        match self.failure.retry {
            Retry::Online => online,
            Retry::Settings => settings != self.settings,
            Retry::Later => now >= self.until,
        }
    }

    /// The failure's message, with what to do about it.
    pub fn message(&self) -> String {
        match self.failure.retry {
            Retry::Online => self.failure.message.clone(),
            Retry::Settings => format!("{}\nCheck Settings → Reading → Explain, or turn Bilingual off and on to try again.",
                                       self.failure.message),
            Retry::Later => format!("{}\nIt will be tried again in a while.", self.failure.message),
        }
    }
}

// Generations across every reader: an answer for the book closed a moment ago never matches the
// one open now.
static GENERATIONS: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    GENERATIONS.fetch_add(1, Ordering::Relaxed)
}

impl Bilingual {
    pub fn new(store: Option<PathBuf>) -> Bilingual {
        Bilingual { generation: next_generation(), pages: FxHashMap::default(), pending: FxHashSet::default(),
                    blocked: None, failures: 0, checked: FxHashSet::default(), store,
                    margin: 0, points: 11.0 }
    }

    /// The pages moved: nothing known about them holds. A failure still does.
    pub fn reset(&mut self) {
        self.generation = next_generation();
        self.pages.clear();
        self.pending.clear();
        self.checked.clear();
    }

    /// Which of `locations` to ask now, and the failure that keeps them from the AI (then
    /// they're looked for in the cache only, once). Lifts the failure if it no longer holds.
    pub fn wanted(&mut self, locations: &[usize], now: Instant, online: bool,
                  settings: Option<SystemTime>) -> (Vec<usize>, Option<Failure>) {
        if self.blocked.as_ref().is_some_and(|b| b.lifted(now, online, settings)) {
            self.blocked = None;
            self.checked.clear();
        }
        let blocked = self.blocked.as_ref().map(|b| b.failure.clone());
        let wanted: Vec<usize> = locations.iter().copied().filter(|l| {
            !self.pending.contains(l) && !self.pages.contains_key(l) &&
            !(blocked.is_some() && self.checked.contains(l))
        }).collect();
        if blocked.is_some() {
            self.checked.extend(wanted.iter().copied());
        }
        self.pending.extend(wanted.iter().copied());
        (wanted, blocked)
    }

    /// The answer for `location`.
    pub fn answered(&mut self, location: usize, result: Result<Vec<String>, Failure>, now: Instant,
                    settings: Option<SystemTime>) {
        self.pending.remove(&location);
        match result {
            Ok(paragraphs) => {
                self.failures = 0;
                self.pages.insert(location, paragraphs);
            },
            // The cache only was read, or the failure is already known.
            Err(_) if self.blocked.is_some() => {
                self.checked.insert(location);
            },
            Err(failure) => {
                let wait = FIRST_WAIT.saturating_mul(1 << self.failures.min(8)).min(MAX_WAIT);
                self.failures += 1;
                self.checked.insert(location);
                self.blocked = Some(Block { failure, until: now + wait, settings });
            },
        }
    }

    /// What to show for `location`: its translation, or why there's none, or `None` while
    /// it loads.
    pub fn state(&self, location: usize) -> Option<Result<&[String], String>> {
        match (self.pages.get(&location), &self.blocked) {
            (Some(p), _) => Some(Ok(p)),
            (None, Some(b)) if !self.pending.contains(&location) => Some(Err(b.message())),
            _ => None,
        }
    }
}

/// The paragraphs of a page, from its words (blocks broken as in `block_break`).
pub fn paragraphs(words: &[Word], separator: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut text = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 && block_break(&words[i - 1], w) && !text.trim().is_empty() {
            paragraphs.push(std::mem::take(&mut text).trim().to_string());
        }
        if text.ends_with('\u{00AD}') {
            text.pop();
        } else if !text.is_empty() && !text.ends_with('-') {
            text.push_str(separator);
        }
        text += &w.text;
    }
    if !text.trim().is_empty() {
        paragraphs.push(text.trim().to_string());
    }
    paragraphs
}

/// Which of a page's `paragraphs` are all there, not cut by the page's edge: the first if the
/// page before ends a sentence (`before`, its last word), the last if it ends one itself. A
/// guess, but a cut mostly falls in a sentence. The others always are.
pub fn whole(paragraphs: &[String], before: Option<&str>) -> Vec<bool> {
    let count = paragraphs.len();
    (0..count).map(|i| {
        (i > 0 || before.is_none_or(ends_sentence)) && (i + 1 < count || ends_sentence(&paragraphs[i]))
    }).collect()
}

/// Splits `text` in lines no wider than `width`, a paragraph per line of `text`.
fn wrap(font: &mut Font, text: &str, width: i32) -> Vec<crate::font::RenderPlan> {
    let mut lines = Vec::new();
    for paragraph in text.lines().map(str::trim).filter(|p| !p.is_empty()) {
        let mut plan = font.plan(paragraph, None, None);
        while plan.width > width {
            let (index, usable_width) = font.cut_point(&plan, width);
            if index == 0 {
                break;
            }
            let mut rest = plan.split_off(index, usable_width);
            font.trim_left(&mut rest);
            lines.push(plan);
            plan = rest;
        }
        font.crop_right(&mut plan, width);
        lines.push(plan);
    }
    lines
}

fn style(points: f32, variant: Variant) -> Style {
    Style { family: Family::Serif, variant, size: (points * 64.0).round().max(64.0) as u32 }
}

/// Draws the translation column in `rect`: `state` is the page's translation (`None` while it
/// loads), in the largest size up to `points` (the book's) where it fits.
pub fn render(fb: &mut dyn Framebuffer, fonts: &mut Fonts, rect: Rectangle,
              state: Option<Result<&[String], String>>, points: f32) {
    let dpi = CURRENT_DEVICE.dpi;
    let width = rect.width() as i32;
    let message = |fb: &mut dyn Framebuffer, fonts: &mut Fonts, text: &str, color: Color| {
        let font = font_from_style(fonts, &style(points.min(11.0), Variant::ITALIC), dpi);
        let line_height = font.line_height();
        let ascender = font.ascender();
        let lines = wrap(font, text, width);
        let mut y = rect.min.y + px(40.0);
        for plan in &lines {
            font.render(fb, color, plan, pt!(rect.min.x + (width - plan.width) / 2, y + ascender));
            y += line_height;
        }
    };

    let paragraphs = match state {
        None => return message(fb, fonts, "Translating…", GRAY08),
        Some(Err(e)) => return message(fb, fonts, &e, BLACK),
        Some(Ok(paragraphs)) => paragraphs,
    };

    let available = rect.height() as i32;
    for (n, scale) in SCALES.iter().enumerate() {
        let font = font_from_style(fonts, &style(points * scale, Variant::REGULAR), dpi);
        let line_height = font.line_height();
        let gap = line_height / 2;
        let blocks: Vec<_> = paragraphs.iter().map(|p| wrap(font, p, width)).collect();
        let height: i32 = blocks.iter().map(|b| b.len() as i32 * line_height).sum::<i32>() +
                          gap * (blocks.len() as i32 - 1).max(0);
        if height > available && n + 1 < SCALES.len() {
            continue;
        }
        let ascender = font.ascender();
        let mut y = rect.min.y;
        'blocks: for block in &blocks {
            for plan in block {
                if y + line_height > rect.max.y {
                    break 'blocks;
                }
                font.render(fb, BLACK, plan, pt!(rect.min.x, y + ascender));
                y += line_height;
            }
            y += gap;
        }
        break;
    }
}

/// The line between the columns.
pub fn render_separator(fb: &mut dyn Framebuffer, x: i32, rect: &Rectangle) {
    fb.draw_rectangle(&rect![x - px(1.0), rect.min.y + px(60.0), x + px(1.0), rect.max.y - px(60.0)], GRAY10);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(retry: Retry) -> Failure {
        Failure { message: "No.".to_string(), retry }
    }

    #[test]
    fn failures_hold_until_lifted() {
        let now = Instant::now();
        let mut bl = Bilingual::new(None);
        let (asked, blocked) = bl.wanted(&[1, 2], now, true, None);
        assert_eq!((asked, blocked), (vec![1, 2], None));
        // Asked once only.
        assert!(bl.wanted(&[1, 2], now, true, None).0.is_empty());

        bl.answered(1, Err(failure(Retry::Later)), now, None);
        assert_eq!(bl.state(1), Some(Err("No.\nIt will be tried again in a while.".to_string())));
        // Page 2's answer, with the same failure: the wait isn't doubled.
        bl.answered(2, Err(failure(Retry::Later)), now, None);
        // Redrawn, turned: page 1 isn't asked again; page 3 only from the cache.
        let (asked, blocked) = bl.wanted(&[1, 3], now, true, None);
        assert_eq!(asked, vec![3]);
        assert_eq!(blocked, Some(failure(Retry::Later)));
        bl.answered(3, Err(failure(Retry::Later)), now, None);
        assert!(bl.wanted(&[1, 2, 3], now + Duration::from_secs(10), true, None).0.is_empty());

        // The wait over: asked again, and the next wait is longer.
        let later = now + FIRST_WAIT;
        let (asked, blocked) = bl.wanted(&[1], later, true, None);
        assert_eq!((asked, blocked), (vec![1], None));
        bl.answered(1, Err(failure(Retry::Later)), later, None);
        assert!(bl.wanted(&[1], later + FIRST_WAIT, true, None).0.is_empty());
        assert_eq!(bl.wanted(&[1], later + FIRST_WAIT * 2, true, None).0, vec![1]);
        bl.answered(1, Ok(vec!["Một.".to_string()]), later, None);
        assert_eq!(bl.state(1), Some(Ok(&["Một.".to_string()][..])));
        assert_eq!(bl.failures, 0);
    }

    #[test]
    fn settings_and_wifi_lift_failures() {
        let now = Instant::now();
        let stamp = Some(SystemTime::UNIX_EPOCH);
        let mut bl = Bilingual::new(None);
        bl.wanted(&[1], now, true, stamp);
        bl.answered(1, Err(failure(Retry::Settings)), now, stamp);
        // No wait lifts it.
        assert!(bl.wanted(&[1], now + MAX_WAIT * 10, true, stamp).0.is_empty());
        // The settings saved again do.
        let saved = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
        assert_eq!(bl.wanted(&[1], now, true, saved).0, vec![1]);

        let mut bl = Bilingual::new(None);
        bl.wanted(&[1], now, false, None);
        bl.answered(1, Err(failure(Retry::Online)), now, None);
        assert!(bl.wanted(&[1], now + MAX_WAIT, false, None).0.is_empty());
        assert_eq!(bl.wanted(&[1], now, true, None).0, vec![1]);
    }

    #[test]
    fn whole_paragraphs() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(whole(&p(&["rest of it.", "Two.", "Three and"]), Some("the")), [false, true, false]);
        assert_eq!(whole(&p(&["One.", "Two."]), Some("end.")), [true, true]);
        assert_eq!(whole(&p(&["Alone"]), None), [false]);
        assert_eq!(whole(&p(&["Alone."]), None), [true]);
    }
}
