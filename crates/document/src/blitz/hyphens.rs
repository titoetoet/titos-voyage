//! Hyphenation: soft hyphens (U+00AD) put into the words of a chapter's text nodes, where the
//! TeX patterns of its language allow a break (`hyphenation-patterns/`).
//!
//! Parley breaks lines after a soft hyphen but draws nothing there (HarfRust hides the character),
//! so `chapter::Chapter::render` draws the hyphen at the end of the lines broken on one. The
//! hyphens put in a text node are remembered by their offsets, for the positions of its words in
//! the source (`unhyphenated`).

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};
use fxhash::FxHashMap;
use kl_hyphenate::{Hyphenator, Load, Standard};

/// Where the patterns are, relative to the working directory (as for the rest of Titos).
const PATTERNS_DIR: &str = "hyphenation-patterns";
/// Shorter words are left whole.
const MIN_WORD_CHARS: usize = 5;
const SOFT_HYPHEN: char = '\u{AD}';
/// Its length in UTF-8.
pub const SOFT_HYPHEN_LEN: usize = 2;

/// The patterns for a language (a BCP 47 tag, or the ISO 639-2 code some EPUBs give), loaded
/// once; `None` for a language without patterns (Vietnamese, Chinese…).
pub fn dictionary(lang: &str) -> Option<Arc<Standard>> {
    static DICTIONARIES: Mutex<Option<FxHashMap<String, Option<Arc<Standard>>>>> = Mutex::new(None);
    let lang = lang.trim().to_ascii_lowercase().replace('_', "-");
    if lang.is_empty() {
        return None;
    }
    let mut dictionaries = DICTIONARIES.lock().unwrap_or_else(|e| e.into_inner());
    let dictionaries = dictionaries.get_or_insert_with(FxHashMap::default);
    if let Some(d) = dictionaries.get(&lang) {
        return d.clone();
    }
    let dictionary = codes(&lang).iter().find_map(|code| load(code)).map(Arc::new);
    dictionaries.insert(lang, dictionary.clone());
    dictionary
}

/// The pattern files that may be the language's, most precise first: `en-gb`, `en`, `en-us`.
fn codes(lang: &str) -> Vec<String> {
    let mut codes = Vec::new();
    let mut tag = lang;
    loop {
        codes.push(tag.to_string());
        match tag.rfind('-') {
            Some(i) => tag = &tag[..i],
            None => break,
        }
    }
    let default = match tag {
        "en" | "eng" => "en-us",
        "de" | "ger" | "deu" => "de-1996",
        "el" | "gre" | "ell" => "el-monoton",
        "sr" | "srp" => "sr-cyrl",
        "mn" | "mon" => "mn-cyrl",
        "sh" => "sh-latn",
        "no" | "nor" | "nob" => "nb",
        "nno" => "nn",
        "fre" | "fra" => "fr",
        "spa" => "es",
        "ita" => "it",
        "por" => "pt",
        "rus" => "ru",
        "dut" | "nld" => "nl",
        "pol" => "pl",
        "swe" => "sv",
        "dan" => "da",
        "fin" => "fi",
        "hun" => "hu",
        "cze" | "ces" => "cs",
        "slo" | "slk" => "sk",
        "tur" => "tr",
        "ukr" => "uk",
        "cat" => "ca",
        "rum" | "ron" => "ro",
        "lat" => "la",
        "ind" => "id",
        _ => tag,
    };
    codes.push(default.to_string());
    codes
}

fn load(code: &str) -> Option<Standard> {
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let base = Path::new(PATTERNS_DIR).join(code);
    // The Kindle's copy is zstd-compressed (its /var/local is small), the source tree's isn't.
    let zst = base.with_extension("standard.bincode.zst");
    let mut dictionary = if zst.exists() {
        let mut reader = BufReader::new(zstd::Decoder::new(File::open(&zst).ok()?).ok()?);
        Standard::any_from_reader(&mut reader).ok()?
    } else {
        let mut reader = BufReader::new(File::open(base.with_extension("standard.bincode")).ok()?);
        Standard::any_from_reader(&mut reader).ok()?
    };
    let mut bounds = String::new();
    if File::open(base.with_extension("bounds")).and_then(|mut f| f.read_to_string(&mut bounds)).is_ok() {
        let pair: Vec<usize> = bounds.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if let [left, right] = pair[..] {
            dictionary.minima = (left, right);
        }
    }
    Some(dictionary)
}

/// `text` with soft hyphens where its words may break, and where they were put (byte offsets in
/// the result); `None` if none was.
pub fn hyphenate(dictionary: &Standard, text: &str) -> Option<(String, Vec<u32>)> {
    let mut out = String::new();
    let mut inserted = Vec::new();
    let mut copied = 0;
    let mut start = None;
    let mut words = Vec::new();
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        if c.is_alphabetic() {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            words.push((s, i));
        }
    }
    for (s, e) in words {
        let word = &text[s..e];
        if word.chars().nth(MIN_WORD_CHARS - 1).is_none() {
            continue;
        }
        let breaks = dictionary.hyphenate(word).breaks;
        if breaks.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.reserve(text.len() + 2 * SOFT_HYPHEN_LEN * breaks.len());
        }
        out.push_str(&text[copied..s]);
        let mut previous = 0;
        for b in breaks {
            out.push_str(&word[previous..b]);
            inserted.push(out.len() as u32);
            out.push(SOFT_HYPHEN);
            previous = b;
        }
        out.push_str(&word[previous..]);
        copied = e;
    }
    if inserted.is_empty() {
        return None;
    }
    out.push_str(&text[copied..]);
    Some((out, inserted))
}

/// The offset in the text before hyphenation of `index` in the text with the hyphens `inserted`.
pub fn unhyphenated(inserted: &[u32], index: usize) -> usize {
    index - SOFT_HYPHEN_LEN * inserted.partition_point(|&p| (p as usize) < index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes() {
        assert_eq!(codes("en-GB".to_ascii_lowercase().as_str()), ["en-gb", "en", "en-us"]);
        assert_eq!(codes("eng"), ["eng", "en-us"]);
        assert_eq!(codes("vi"), ["vi", "vi"]);
    }

    #[test]
    fn offsets_back() {
        // "hy­phen­ate": hyphens put at 2 and 8 (after "hy", "hy­phen").
        let inserted = [2, 8];
        assert_eq!(unhyphenated(&inserted, 0), 0);
        assert_eq!(unhyphenated(&inserted, 4), 2);
        assert_eq!(unhyphenated(&inserted, 10), 6);
        assert_eq!(unhyphenated(&inserted, 14), 10);
    }
}
