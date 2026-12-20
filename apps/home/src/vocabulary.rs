//! The words looked up in each book: what the reader's Look Up found in the dictionaries,
//! with the sentence it was in and where. The reader underlines them faintly where they come
//! again, lists them in its contents ("Words"), and sends them to the `Reading` deck of
//! Flashcards in one go. Kept in `vocabulary.json`, next to Titos; everything stays on the
//! device.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use chrono::Local;
use lazy_static::lazy_static;
use serde::{Serialize, Deserialize};

const VOCABULARY_FILE: &str = "vocabulary.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Word {
    /// As it was selected, lowercase ("running").
    pub word: String,
    /// The sentence it was in, for the card's front.
    pub sentence: String,
    /// Where it was in the book (`document::book::Pos`).
    pub pos: usize,
    /// The day it was first looked up.
    pub date: String,
    /// It's in the `Reading` deck of Flashcards.
    pub carded: bool,
}

impl Default for Word {
    fn default() -> Word {
        Word { word: String::new(), sentence: String::new(), pos: 0, date: String::new(), carded: false }
    }
}

/// The words of each book, by the book's path, in the order they were first looked up.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Vocabulary {
    books: BTreeMap<String, Vec<Word>>,
}

lazy_static! {
    // The words, and whether the file may be written: not when it was there but couldn't be
    // read (an I/O error, a version's format this one doesn't know), the words stay in it.
    static ref CACHE: Mutex<Option<(Vocabulary, bool)>> = Mutex::new(None);
}

/// The form a word is kept and matched in: lowercase, its punctuation left out.
pub fn normalize(text: &str) -> String {
    text.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

#[cfg(not(test))]
fn file() -> PathBuf {
    PathBuf::from(VOCABULARY_FILE)
}

#[cfg(test)]
fn file() -> PathBuf {
    std::env::temp_dir().join(format!("titos-{}-{}", std::process::id(), VOCABULARY_FILE))
}

fn read() -> (Vocabulary, bool) {
    match fs::read_to_string(file()) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(vocabulary) => (vocabulary, true),
            Err(e) => {
                eprintln!("Can't parse {}: {:#}.", VOCABULARY_FILE, e);
                (Vocabulary::default(), false)
            },
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vocabulary::default(), true),
        Err(e) => {
            eprintln!("Can't read {}: {:#}.", VOCABULARY_FILE, e);
            (Vocabulary::default(), false)
        },
    }
}

fn with<T>(f: impl FnOnce(&mut Vocabulary, bool) -> T) -> T {
    let mut cache = CACHE.lock().unwrap();
    let (vocabulary, writable) = cache.get_or_insert_with(read);
    f(vocabulary, *writable)
}

fn save(vocabulary: &Vocabulary, writable: bool) {
    if !writable {
        eprintln!("{} couldn't be read: not saving over it.", VOCABULARY_FILE);
        return;
    }
    if let Ok(text) = serde_json::to_string(vocabulary) {
        if let Err(e) = crate::feeds::write_atomically(&file(), text.as_bytes()) {
            eprintln!("Can't save {}: {:#}.", VOCABULARY_FILE, e);
        }
    }
}

/// `word` was looked up in `book`, at `pos`, in `sentence`. False if it was already listed.
pub fn add(book: &str, word: &str, sentence: &str, pos: usize) -> bool {
    let word = normalize(word);
    if word.is_empty() {
        return false;
    }
    with(|v, writable| {
        let words = v.books.entry(book.to_string()).or_default();
        if words.iter().any(|w| w.word == word) {
            return false;
        }
        words.push(Word {
            word,
            sentence: sentence.trim().to_string(),
            pos,
            date: Local::now().format("%Y-%m-%d").to_string(),
            carded: false,
        });
        save(v, writable);
        true
    })
}

/// The words looked up in `book`, the first first.
pub fn words(book: &str) -> Vec<Word> {
    with(|v, _| v.books.get(book).cloned().unwrap_or_default())
}

/// `word` is no longer listed for `book`.
pub fn remove(book: &str, word: &str) {
    with(|v, writable| {
        if let Some(words) = v.books.get_mut(book) {
            let len = words.len();
            words.retain(|w| w.word != word);
            if words.len() != len {
                save(v, writable);
            }
        }
    })
}

/// These words of `book` are in Flashcards now.
pub fn set_carded(book: &str, carded: &[String]) {
    with(|v, writable| {
        if let Some(words) = v.books.get_mut(book) {
            for w in words.iter_mut().filter(|w| carded.contains(&w.word)) {
                w.carded = true;
            }
            save(v, writable);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_kept_once_per_book() {
        fs::remove_file(file()).ok();
        *CACHE.lock().unwrap() = None;
        assert!(add("a.epub", "Traveller,", "The traveller wanders.", 12));
        assert!(!add("a.epub", "traveller", "Another one.", 40));
        assert!(add("b.epub", "traveller", "Elsewhere.", 3));
        assert!(!add("a.epub", "…", "", 0));
        let words = words("a.epub");
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].word, "traveller");
        assert_eq!(words[0].pos, 12);
        assert!(!words[0].carded);

        set_carded("a.epub", &["traveller".to_string()]);
        // Read back from the file.
        *CACHE.lock().unwrap() = None;
        assert!(super::words("a.epub")[0].carded);
        remove("a.epub", "traveller");
        assert!(super::words("a.epub").is_empty());
        assert_eq!(super::words("b.epub").len(), 1);
        fs::remove_file(file()).ok();
    }
}
