//! Word suggestions for the keyboard: the words of English and the syllables of Vietnamese that
//! start like the word being typed, without its marks ("viet" → việt, viết, viên…), the most
//! frequent first.
//!
//! The lists are `suggest/en.txt` and `suggest/vi.txt` next to the app (Titos' `assets/suggest`,
//! made by `tools/make-suggest-words.py`): one "word count" per line. They're read the first
//! time a word is looked up.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use crate::text::fold;

/// Which list comes first: the keyboard's language (Telex on: Vietnamese).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    English,
    Vietnamese,
}

struct Entry {
    word: String,
    // `word`, folded (lower case, without marks): what the typed word is matched against.
    key: String,
    count: u32,
}

/// One language's words, sorted by key.
pub struct Words {
    entries: Vec<Entry>,
}

impl Words {
    /// From "word count" lines.
    pub fn parse(text: &str) -> Words {
        let mut entries: Vec<Entry> = text.lines().filter_map(|line| {
            let (word, count) = line.trim().rsplit_once(' ')?;
            let count = count.parse().ok()?;
            Some(Entry { key: fold(word), word: word.to_string(), count })
        }).collect();
        entries.sort_by(|a, b| a.key.cmp(&b.key).then(b.count.cmp(&a.count)));
        Words { entries }
    }

    fn load(name: &str) -> Words {
        let text = fs::read_to_string(list_path(name)).unwrap_or_else(|e| {
            eprintln!("Can't read the word list {}: {}.", name, e);
            String::new()
        });
        Words::parse(&text)
    }

    /// The words whose key starts with `key`, with a score: their count, much less when
    /// the marks typed already (`lower`, the typed word in lower case) don't fit.
    fn matches<'a>(&'a self, key: &str, lower: &str) -> impl Iterator<Item = (&'a str, f64)> + 'a {
        let start = self.entries.partition_point(|e| e.key.as_str() < key);
        let marked = !lower.is_ascii();
        let lower = lower.to_string();
        let key = key.to_string();
        self.entries[start..].iter().take_while(move |e| e.key.starts_with(&key)).filter_map(move |e| {
            if e.word == lower {
                return None;
            }
            let fits = !marked || e.word.starts_with(&lower);
            Some((e.word.as_str(), e.count as f64 * if fits { 1.0 } else { 0.02 }))
        })
    }

    fn total(&self) -> f64 {
        self.entries.iter().map(|e| e.count as f64).sum::<f64>().max(1.0)
    }
}

fn list_path(name: &str) -> PathBuf {
    let path = Path::new("suggest").join(format!("{}.txt", name));
    // The emulators run in the apps' folders: Titos' lists, in the source tree.
    #[cfg(feature = "emulator")]
    let path = if path.exists() { path } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/suggest").join(format!("{}.txt", name))
    };
    path
}

struct Lists {
    en: Words,
    vi: Words,
    // Each list's total, so that a count is weighed against its own list.
    en_total: f64,
    vi_total: f64,
}

static LISTS: OnceLock<Lists> = OnceLock::new();

fn lists() -> &'static Lists {
    LISTS.get_or_init(|| {
        let (en, vi) = (Words::load("en"), Words::load("vi"));
        Lists { en_total: en.total(), vi_total: vi.total(), en, vi }
    })
}

/// Reads the lists now (on a thread of its own), so that the first suggestion is quick.
pub fn preload() {
    std::thread::spawn(lists);
}

/// Up to `n` words to put in place of `typed` (the letters before the cursor), the best
/// first, written like it: "Viet" → "Việt", "VIE" → "VIỆT".
pub fn suggest(typed: &str, lang: Lang, n: usize) -> Vec<String> {
    if typed.is_empty() || !typed.chars().all(|c| c.is_alphabetic() || c == '\'') {
        return Vec::new();
    }
    let lists = lists();
    let (first, second) = match lang {
        Lang::English => ((&lists.en, lists.en_total), (&lists.vi, lists.vi_total)),
        Lang::Vietnamese => ((&lists.vi, lists.vi_total), (&lists.en, lists.en_total)),
    };
    pick(typed, first, second, n)
}

// The other language's words weigh less: a third of their share of their own list.
const SECOND_WEIGHT: f64 = 0.3;

fn pick(typed: &str, (first, first_total): (&Words, f64), (second, second_total): (&Words, f64), n: usize) -> Vec<String> {
    let lower = typed.to_lowercase();
    let key = fold(&lower);
    let mut found: Vec<(&str, f64)> = first.matches(&key, &lower).map(|(w, s)| (w, s / first_total))
        .chain(second.matches(&key, &lower).map(|(w, s)| (w, SECOND_WEIGHT * s / second_total)))
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut words: Vec<String> = Vec::with_capacity(n);
    for (word, _) in found {
        let word = like(typed, word);
        if !words.contains(&word) {
            words.push(word);
            if words.len() == n {
                break;
            }
        }
    }
    words
}

// `word` in the case of `typed`: all capitals (two letters or more), a capital first, or as is.
fn like(typed: &str, word: &str) -> String {
    let mut chars = typed.chars();
    let first_upper = chars.next().is_some_and(char::is_uppercase);
    if first_upper && typed.chars().count() > 1 && typed.chars().all(|c| !c.is_lowercase()) {
        return word.to_uppercase();
    }
    if first_upper {
        let mut w = word.chars();
        return w.next().map(|c| c.to_uppercase().chain(w).collect()).unwrap_or_default();
    }
    word.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists() -> ((Words, f64), (Words, f64)) {
        let vi = Words::parse("việt 500\nviết 6000\nviên 7000\nviệc 22000\nhọc 9000\nhọ 8000\nhoa 3000\n");
        let en = Words::parse("how 2000\nhome 2200\nhouse 3000\nvia 100\nview 900\n");
        let (vt, et) = (vi.total(), en.total());
        ((vi, vt), (en, et))
    }

    #[test]
    fn unmarked_letters_find_the_marked_words() {
        let ((vi, vt), (en, et)) = lists();
        let words = pick("viet", (&vi, vt), (&en, et), 3);
        assert_eq!(words, ["viết", "việt"]);
    }

    #[test]
    fn marks_typed_put_the_words_that_have_them_first() {
        let ((vi, vt), (en, et)) = lists();
        let words = pick("việ", (&vi, vt), (&en, et), 3);
        assert_eq!(words[..2], ["việc", "việt"]);
    }

    #[test]
    fn both_languages_in_the_order_of_the_keyboard() {
        let ((vi, vt), (en, et)) = lists();
        let vi_first = pick("ho", (&vi, vt), (&en, et), 3);
        assert_eq!(vi_first[0], "học");
        let en_first = pick("ho", (&en, et), (&vi, vt), 3);
        assert_eq!(en_first[0], "house");
        assert!(en_first.contains(&"home".to_string()));
    }

    #[test]
    fn written_like_the_typed_word() {
        assert_eq!(like("Vie", "việt"), "Việt");
        assert_eq!(like("VIE", "việt"), "VIỆT");
        assert_eq!(like("V", "việt"), "Việt");
        assert_eq!(like("vie", "việt"), "việt");
    }

    #[test]
    fn nothing_for_digits_or_an_empty_word() {
        assert!(suggest("", Lang::English, 3).is_empty());
        assert!(suggest("12", Lang::English, 3).is_empty());
    }
}
