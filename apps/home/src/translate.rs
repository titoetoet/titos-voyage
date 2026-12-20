//! The reader's Bilingual mode: Vietnamese translations of a page's paragraphs, from the AI
//! provider chosen in Settings → Reading → Explain (`ui::ai`).
//!
//! Translations are kept per paragraph, by a hash of its English text, so they outlive a new
//! layout (another font size, the screen turned): only the paragraphs cut by a page break are
//! asked again. They're kept on disk, one file per book (`Store`), in `.translations/` in the
//! library, a line per paragraph: the hash in hexadecimal, a tab, the translation with its
//! line breaks written `\n`. Only whole paragraphs are written: one cut by the page's edge
//! changes with the layout. A file written again too often is compacted when it's read.
//!
//! `TITOS_TRANSLATE_STUB=1` answers without the network ("[vi] " and the English), to try it on
//! the emulator; `TITOS_TRANSLATE_STUB=slow` after 3 s, to see the page while it loads.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use lazy_static::lazy_static;
use ui::ai::Config;

const SYSTEM_PROMPT: &str = "You translate English books into Vietnamese for a reader who reads both side by side on an e-reader. \
Translate faithfully and naturally, keeping the tone and the names. Write plain text only: no Markdown, no notes, no comments.";

/// The cache directory, in the library.
pub const DIR: &str = ".translations";

/// Past this size a book's cache file is cut, its oldest translations first.
const MAX_STORE_BYTES: usize = 4 << 20;

/// The books' translations kept in memory: the last few opened.
const MAX_STORES: usize = 2;

lazy_static! {
    // The books' translations loaded, by file, the last used at the end.
    static ref STORES: Mutex<Vec<(PathBuf, HashMap<u64, String>)>> = Mutex::new(Vec::new());
}

/// Why a page has no translation, and when to ask again.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// For the reader.
    pub message: String,
    pub retry: Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// When Wi-Fi is back.
    Online,
    /// When the AI settings change, or the reader turns Bilingual mode off and on: a missing
    /// or refused key, no credit left. Asking again would fail again.
    Settings,
    /// After a while (network trouble, the provider busy, an answer that can't be read).
    Later,
}

impl Failure {
    fn new(message: String, retry: Retry) -> Failure {
        Failure { message, retry }
    }

    /// From an error of `ui::ai::complete`: its message is all there is (an API's or curl's).
    pub fn from_ai(message: String) -> Failure {
        let retry = classify(&message);
        Failure { message, retry }
    }
}

/// Whether an AI error will last until the settings change. Rate limits pass; a refused key,
/// an exhausted quota, a missing model don't.
fn classify(message: &str) -> Retry {
    let m = message.to_lowercase();
    const LASTING: [&str; 16] = ["api key", "api_key", "x-api-key", "authentication", "unauthorized", "invalid key",
                                 "permission", "forbidden", "credit", "quota", "billing", "insufficient",
                                 "error: 401", "error: 402", "error: 403", "error: 404"];
    if m.starts_with("no address") || m.starts_with("no ai provider") || LASTING.iter().any(|w| m.contains(w)) {
        Retry::Settings
    } else {
        Retry::Later
    }
}

/// When `ai.toml` was last written: a change lifts a `Retry::Settings` failure.
pub fn settings_stamp() -> Option<SystemTime> {
    fs::metadata(ui::ai::CONFIG_FILE).and_then(|m| m.modified()).ok()
}

/// FNV-1a: stable across builds (the hashes are written to disk).
fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// The key of a paragraph: its words, whatever the spaces between them.
pub fn key(text: &str) -> u64 {
    let mut first = true;
    fnv(text.split_whitespace().flat_map(|w| {
        let sep = if first { None } else { Some(b' ') };
        first = false;
        sep.into_iter().chain(w.bytes())
    }))
}

/// Whether `text` ends a sentence: a paragraph cut by a page break mostly doesn't.
pub fn ends_sentence(text: &str) -> bool {
    let text = text.trim_end().trim_end_matches(|c: char| "\"'’”»)]*".contains(c));
    text.ends_with(|c: char| ".!?…:;。！？".contains(c))
}

/// The cache file of a book, named after `id` (its path in the library, or its title).
pub fn store_path(library: &Path, id: &str) -> PathBuf {
    library.join(DIR).join(format!("{:016x}.tsv", fnv(id.bytes())))
}

fn line(hash: u64, tr: &str) -> String {
    format!("{:016x}\t{}\n", hash, tr.replace('\n', "\\n").replace('\t', " "))
}

/// Reads a cache file. One written again (a key twice, the file grown past `MAX_STORE_BYTES`)
/// is rewritten: each key once, the latest, the oldest dropped to fit.
fn load(path: &Path) -> HashMap<u64, String> {
    let Ok(text) = fs::read_to_string(path) else { return HashMap::new() };
    // In order of their last line.
    let mut order: Vec<u64> = Vec::new();
    let mut map: HashMap<u64, String> = HashMap::new();
    let mut lines = 0;
    for l in text.lines() {
        let Some((hash, tr)) = l.split_once('\t') else { continue };
        let Ok(hash) = u64::from_str_radix(hash, 16) else { continue };
        lines += 1;
        if map.insert(hash, tr.replace("\\n", "\n")).is_some() {
            order.retain(|&h| h != hash);
        }
        order.push(hash);
    }
    if lines == order.len() && text.len() <= MAX_STORE_BYTES {
        return map;
    }
    let mut size: usize = order.iter().map(|h| line(*h, &map[h]).len()).sum();
    let mut first = 0;
    while size > MAX_STORE_BYTES * 3 / 4 && first < order.len() {
        size -= line(order[first], &map[&order[first]]).len();
        map.remove(&order[first]);
        first += 1;
    }
    let body: String = order[first..].iter().map(|h| line(*h, &map[h])).collect();
    let temp = path.with_extension("tsv.new");
    if let Err(e) = fs::write(&temp, body).and_then(|_| fs::rename(&temp, path)) {
        eprintln!("Can't compact {}: {}.", path.display(), e);
    }
    map
}

fn save(path: &Path, entries: &[(u64, String)]) {
    if entries.is_empty() {
        return;
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).ok();
    }
    let lines: String = entries.iter().map(|(hash, tr)| line(*hash, tr)).collect();
    let result = OpenOptions::new().create(true).append(true).open(path)
                                   .and_then(|mut f| f.write_all(lines.as_bytes()));
    if let Err(e) = result {
        eprintln!("Can't save translations in {}: {}.", path.display(), e);
    }
}

/// Runs `f` on the translations of the book `path`, loading them first if they aren't.
fn with_store<T>(path: &Path, f: impl FnOnce(&mut HashMap<u64, String>) -> T) -> T {
    let mut stores = STORES.lock().unwrap();
    let index = match stores.iter().position(|(p, _)| p == path) {
        Some(i) => i,
        None => {
            if stores.len() >= MAX_STORES {
                stores.remove(0);
            }
            stores.push((path.to_path_buf(), load(path)));
            stores.len() - 1
        },
    };
    let entry = stores.remove(index);
    stores.push(entry);
    f(&mut stores.last_mut().unwrap().1)
}

/// The translations of `paragraphs` already known, `None` for the others.
pub fn cached(store: Option<&Path>, paragraphs: &[String]) -> Vec<Option<String>> {
    match store {
        Some(path) => with_store(path, |map| paragraphs.iter().map(|p| map.get(&key(p)).cloned()).collect()),
        None => vec![None; paragraphs.len()],
    }
}

/// Translates `paragraphs` (a page of the book `title`) into Vietnamese, one translation per
/// paragraph: those in `store` are read from it, the others asked from the AI in one request
/// and added to it. `whole[i]` tells whether paragraph `i` is all there (not cut by the page's
/// edge): only those are written to disk, a fragment's key changing with the layout. With
/// `blocked` (an earlier failure that still holds), only the cache is read. Blocking: call it
/// from a thread.
pub fn translate(store: Option<&Path>, title: &str, paragraphs: &[String], whole: &[bool],
                 online: bool, blocked: Option<&Failure>) -> Result<Vec<String>, Failure> {
    let stub = std::env::var("TITOS_TRANSLATE_STUB").ok();
    if let Some(ref stub) = stub {
        return translate_with(store, paragraphs, whole, false, |texts| {
            if stub == "slow" {
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
            Ok(texts.iter().enumerate().map(|(n, t)| format!("[{}] [vi] {}\n", n + 1, t)).collect())
        });
    }
    translate_with(store, paragraphs, whole, true, |texts| {
        if let Some(failure) = blocked {
            return Err(failure.clone());
        }
        if !online {
            return Err(Failure::new("No Wi-Fi connection. Turn Wi-Fi on to translate this page.".to_string(), Retry::Online));
        }
        let config = Config::load(Path::new("."));
        let provider = config.current();
        let resolved = config.resolved(provider.id).ok_or_else(|| {
            Failure::new("No AI provider: choose one in Settings → Reading → Explain.".to_string(), Retry::Settings)
        })?;
        ui::ai::complete(&resolved, SYSTEM_PROMPT, &prompt(title, texts), 8000).map_err(Failure::from_ai)
    })
}

/// `translate`, asking with `ask` (the paragraphs to translate → the numbered answer).
fn translate_with(store: Option<&Path>, paragraphs: &[String], whole: &[bool], persist: bool,
                  mut ask: impl FnMut(&[&str]) -> Result<String, Failure>) -> Result<Vec<String>, Failure> {
    let mut result = cached(store, paragraphs);
    let missing: Vec<usize> = (0..paragraphs.len()).filter(|&i| result[i].is_none()).collect();
    if !missing.is_empty() {
        let texts: Vec<&str> = missing.iter().map(|&i| paragraphs[i].as_str()).collect();
        let answers = ask_all(&texts, &mut ask)?;
        let mut new = Vec::new();
        let mut kept = Vec::new();
        for (&i, tr) in missing.iter().zip(answers) {
            let entry = (key(&paragraphs[i]), tr.clone());
            if whole.get(i).copied().unwrap_or(false) {
                kept.push(entry.clone());
            }
            new.push(entry);
            result[i] = Some(tr);
        }
        if let Some(path) = store {
            if persist {
                save(path, &kept);
            }
            // Fragments too, in memory: for the pages turned back to.
            with_store(path, |map| map.extend(new));
        }
    }
    Ok(result.into_iter().map(Option::unwrap).collect())
}

/// The translations of `texts`, one each, in order. An answer numbered otherwise than asked
/// is asked once more, then each paragraph on its own: a translation is never matched with
/// the wrong paragraph.
fn ask_all(texts: &[&str], ask: &mut impl FnMut(&[&str]) -> Result<String, Failure>) -> Result<Vec<String>, Failure> {
    for _ in 0..2 {
        if let Some(answers) = split_answer(&ask(texts)?, texts.len()) {
            return Ok(answers);
        }
        eprintln!("Translation: {} paragraphs asked, the answer doesn't match.", texts.len());
        if texts.len() == 1 {
            break;
        }
    }
    if texts.len() == 1 {
        return Err(Failure::new("The translation can't be read. It will be asked again.".to_string(), Retry::Later));
    }
    texts.iter().map(|t| ask_all(&[t], ask).map(|mut a| a.remove(0))).collect()
}

fn prompt(title: &str, texts: &[&str]) -> String {
    let mut prompt = String::new();
    if !title.is_empty() {
        prompt += &format!("Book: {}\n", title);
    }
    prompt += "Translate these paragraphs of one page into Vietnamese. The first and the last may begin or end \
               in the middle of a sentence: translate just what is there. Headings stay headings. \
               Answer with the same numbers, each translation after its number in brackets, \
               e.g. \"[1] …\", and nothing else.\n\n";
    for (n, text) in texts.iter().enumerate() {
        prompt += &format!("[{}] {}\n\n", n + 1, text);
    }
    prompt
}

/// The translations in an answer numbered "[1] …", if there are `count` of them in order.
fn split_answer(answer: &str, count: usize) -> Option<Vec<String>> {
    let mut parts: Vec<String> = Vec::new();
    for line in answer.lines() {
        let trimmed = line.trim_start();
        let numbered = trimmed.strip_prefix('[').and_then(|rest| {
            let (n, rest) = rest.split_once(']')?;
            Some((n.trim().parse::<usize>().ok()?, rest))
        });
        match numbered {
            Some((n, rest)) if n == parts.len() + 1 => parts.push(rest.trim().to_string()),
            // Another number first.
            Some(_) if parts.is_empty() => return None,
            _ => match parts.last_mut() {
                Some(last) => {
                    if !last.is_empty() {
                        last.push('\n');
                    }
                    last.push_str(line.trim());
                },
                None if line.trim().is_empty() => (),
                // One paragraph asked: the answer is its translation, numbered or not.
                None if count == 1 => return Some(vec![clean(answer)]).filter(|v| !v[0].is_empty()),
                None => return None,
            },
        }
    }
    (parts.len() == count).then(|| parts.into_iter().map(|p| clean(&p)).collect())
}

/// Without the Markdown the model may still use, nor empty lines.
fn clean(text: &str) -> String {
    text.lines()
        .map(|l| l.trim().replace("**", "").replace("__", ""))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ignore_spacing() {
        assert_eq!(key("A  quick\nfox"), key("A quick fox"));
        assert_ne!(key("A quick fox"), key("A quick box"));
    }

    #[test]
    fn splits_numbered_answers() {
        assert_eq!(split_answer("[1] Một.\n\n[2] **Hai**\ndòng hai\n", 2),
                   Some(vec!["Một.".to_string(), "Hai\ndòng hai".to_string()]));
        assert_eq!(split_answer("[1] Một.", 2), None);
        assert_eq!(split_answer("Here: [1] Một.", 2), None);
        // One paragraph: numbered or not.
        assert_eq!(split_answer("Một.", 1), Some(vec!["Một.".to_string()]));
        assert_eq!(split_answer("[1] Một.", 1), Some(vec!["Một.".to_string()]));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titos-tr-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&dir).ok();
        dir
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn classifies_failures() {
        assert_eq!(classify("invalid x-api-key"), Retry::Settings);
        assert_eq!(classify("Your credit balance is too low to access the Anthropic API."), Retry::Settings);
        assert_eq!(classify("You exceeded your current quota, please check your plan and billing details."), Retry::Settings);
        assert_eq!(classify("The requested URL returned error: 401"), Retry::Settings);
        assert_eq!(classify("No API key for Claude yet: add one in Settings → Reading → Explain."), Retry::Settings);
        assert_eq!(classify("Rate limit reached for requests"), Retry::Later);
        assert_eq!(classify("Overloaded"), Retry::Later);
        assert_eq!(classify("Operation timed out after 60001 milliseconds"), Retry::Later);
    }

    #[test]
    fn misnumbered_answers_are_asked_again() {
        let texts = ["One.", "Two."];
        // Wrong, then right: asked twice, all at once.
        let mut calls = Vec::new();
        let answers = ask_all(&texts, &mut |t: &[&str]| {
            calls.push(t.len());
            Ok(if calls.len() == 1 { "Một. Hai.".to_string() } else { "[1] Một.\n[2] Hai.".to_string() })
        });
        assert_eq!(answers, Ok(strings(&["Một.", "Hai."])));
        assert_eq!(calls, [2, 2]);

        // Wrong twice: then a paragraph at a time.
        let mut calls = Vec::new();
        let answers = ask_all(&texts, &mut |t: &[&str]| {
            calls.push(t.len());
            Ok(match t {
                [_, _] => "[1] Một. Hai.".to_string(),
                ["One."] => "Một.".to_string(),
                _ => "[1] Hai.".to_string(),
            })
        });
        assert_eq!(answers, Ok(strings(&["Một.", "Hai."])));
        assert_eq!(calls, [2, 2, 1, 1]);

        // A paragraph with no answer: a failure, not an empty translation.
        let answers = ask_all(&["One."], &mut |_: &[&str]| Ok("[2] Hai.".to_string()));
        assert_eq!(answers.map_err(|f| f.retry), Err(Retry::Later));
    }

    #[test]
    fn misaligned_answers_are_not_kept() {
        let dir = temp_dir("misaligned");
        let path = store_path(&dir, "book.epub");
        let paragraphs = strings(&["One.", "Two."]);
        let whole = [true, true];
        let result = translate_with(Some(&path), &paragraphs, &whole, true, |t: &[&str]| {
            if t.len() == 2 { Ok("Một. Hai.".to_string()) } else { Err(Failure::new("busy".to_string(), Retry::Later)) }
        });
        assert_eq!(result.map_err(|f| f.message), Err("busy".to_string()));
        assert_eq!(cached(Some(&path), &paragraphs), [None, None]);
        assert!(!path.exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn keeps_whole_paragraphs_only() {
        let dir = temp_dir("whole");
        let path = store_path(&dir, "book.epub");
        let paragraphs = strings(&["cut at the top.", "Whole.", "Cut at the"]);
        let result = translate_with(Some(&path), &paragraphs, &[false, true, false], true, |t: &[&str]| {
            Ok(t.iter().enumerate().map(|(n, t)| format!("[{}] vi {}\n", n + 1, t)).collect())
        });
        assert_eq!(result, Ok(strings(&["vi cut at the top.", "vi Whole.", "vi Cut at the"])));
        let on_disk = load(&path);
        assert_eq!(on_disk.len(), 1);
        assert_eq!(on_disk.get(&key("Whole.")).map(String::as_str), Some("vi Whole."));
        // In memory, all three: a page turned back to isn't asked again.
        assert!(cached(Some(&path), &paragraphs).iter().all(Option::is_some));
        // Blocked: the cache still answers.
        let blocked = Failure::new("no".to_string(), Retry::Settings);
        let again = translate_with(Some(&path), &paragraphs[1..2], &[true], true, |_: &[&str]| Err(blocked.clone()));
        assert_eq!(again, Ok(strings(&["vi Whole."])));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn compacts_on_load() {
        let dir = temp_dir("compact");
        let path = store_path(&dir, "book.epub");
        save(&path, &[(1, "a".to_string()), (2, "b".to_string())]);
        save(&path, &[(1, "c".to_string())]);
        let map = load(&path);
        assert_eq!(map.get(&1).map(String::as_str), Some("c"));
        assert_eq!(map.get(&2).map(String::as_str), Some("b"));
        // Each key once, the latest last.
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{}{}", line(2, "b"), line(1, "c")));

        // Too big: cut, the oldest first.
        let big = "x".repeat(1 << 20);
        save(&path, &(10..16).map(|k| (k, big.clone())).collect::<Vec<_>>());
        let map = load(&path);
        assert!(fs::metadata(&path).unwrap().len() as usize <= MAX_STORE_BYTES);
        assert!(!map.contains_key(&1) && !map.contains_key(&10));
        assert!(map.contains_key(&15));
        assert_eq!(load(&path).len(), map.len());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sentence_ends() {
        assert!(ends_sentence("He left."));
        assert!(ends_sentence("“Why?”"));
        assert!(!ends_sentence("and then he"));
        assert!(!ends_sentence("Chapter 1"));
    }

    #[test]
    fn stores_on_disk() {
        let dir = std::env::temp_dir().join(format!("titos-tr-{}", std::process::id()));
        let path = store_path(&dir, "book.epub");
        save(&path, &[(key("Hello"), "Xin chào\nbạn".to_string())]);
        assert_eq!(load(&path).get(&key("Hello")).map(String::as_str), Some("Xin chào\nbạn"));
        fs::remove_dir_all(&dir).ok();
    }
}
