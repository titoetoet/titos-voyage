//! What the reader hands to the other apps, by writing their files:
//! - a word looked up in the dictionary or explained by the AI becomes a card of the `Reading`
//!   deck of Flashcards (`/mnt/us/flashcards/Reading.tsv`, the format of
//!   `apps/flashcards/src/store.rs`): front, the word and the sentence it was in; back, its
//!   pronunciation and its meaning. A word is saved once, whatever the sentence;
//! - a selection goes to the note of its book in Notes (`/var/local/notes/data`, the format of
//!   `apps/notes/src/store.rs`): one note per book, found by its title or created.
//!
//! `FLASHCARDS_DIR` and `NOTES_DIR` override the directories, like in those apps; the emulator
//! writes into its run directory (`flashcards-data/`, `notes-data/`, as their own emulators).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use anyhow::{Context as ResultExt, Error};
use ui::text::fold;

pub const READING_DECK: &str = "Reading.tsv";
const NOTE_EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];
const MAX_SLUG_LEN: usize = 48;

fn dir_from_env(var: &str, emulator: &str, kindle: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(if cfg!(feature = "emulator") { emulator } else { kindle })
    })
}

/// Where Flashcards keeps its decks.
pub fn flashcards_dir() -> PathBuf {
    dir_from_env("FLASHCARDS_DIR", "flashcards-data", "/mnt/us/flashcards")
}

/// Where Notes keeps its notes.
pub fn notes_dir() -> PathBuf {
    dir_from_env("NOTES_DIR", "notes-data", "/var/local/notes/data")
}

/// Notes' clipboard: what its Copy and Cut took, read by its Paste (`CLIPBOARD_PATH` in
/// `apps/notes/src/app.rs`, in the directory Notes runs in: its notes' one's parent,
/// `/var/local/notes`). Titos has no clipboard of its own: a copied selection is pasted in Notes.
pub fn notes_clipboard() -> PathBuf {
    let dir = notes_dir();
    dir.parent().map_or_else(|| PathBuf::from("clipboard.txt"), |p| p.join("clipboard.txt"))
}

/// Puts `text` in Notes' clipboard.
pub fn copy_for_notes(text: &str) -> Result<(), Error> {
    let path = notes_clipboard();
    fs::write(&path, text).with_context(|| format!("can't write {}", path.display()))
}

// ------------------------------------------------------------------ Flashcards

/// A face of a card as a field of a deck line: the deck reader splits lines at tabs, skips
/// lines starting with `#`, unquotes `"…"`, turns `\n` into a line break and strips HTML
/// (decoding `&lt;`, `&amp;`…). So tabs become spaces, line breaks `\n`, and the characters
/// it would take for markup or quoting are written as entities.
pub fn tsv_field(text: &str) -> String {
    // A backslash as an entity: Flashcards reads `\n` as a line break.
    let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
        .replace('\\', "&#92;");
    let lines: Vec<String> = text.lines()
        .map(|l| l.replace('\t', " ").split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    let field = lines.join("\\n");
    field.trim_start_matches('#').trim_start().to_string()
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Saved {
    Added,
    /// The deck already has a card for this word.
    AlreadyThere,
}

/// The word a card is for: the first line of its front (as a deck field, maybe quoted as
/// Anki quotes them), in lower case.
fn card_word(field: &str) -> String {
    let field = field.trim();
    let field = match field.strip_prefix('"') {
        Some(inner) => inner.strip_suffix('"').unwrap_or(inner).replace("\"\"", "\""),
        None => field.to_string(),
    };
    field.split("\\n").next().unwrap_or("").split(['\n', '<']).next().unwrap_or("").trim().to_lowercase()
}

/// Appends the card (`front`, `back`) to the deck `deck` in `dir`, unless the deck has a card
/// for the same word already (the first line of the front, case aside). A new card has no
/// schedule yet: Flashcards shows it as new.
pub fn add_card(dir: &Path, deck: &str, front: &str, back: &str) -> Result<Saved, Error> {
    let (front, back) = (tsv_field(front), tsv_field(back));
    if front.is_empty() || back.is_empty() {
        anyhow::bail!("empty card");
    }
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let path = dir.join(deck);
    let existing = fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let word = card_word(&front);
    if existing.lines().any(|l| l.trim_end_matches('\r').split('\t').next().is_some_and(|f| card_word(f) == word)) {
        return Ok(Saved::AlreadyThere);
    }
    let mut line = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        line.push('\n');
    }
    line += &format!("{}\t{}\n", front, back);
    let mut file = OpenOptions::new().create(true).append(true).open(&path)
        .with_context(|| format!("can't open {}", path.display()))?;
    file.write_all(line.as_bytes())?;
    file.sync_all()?;
    Ok(Saved::Added)
}

/// The front of a card: the word, then the sentence it was in.
fn front_face(word: &str, sentence: &str) -> String {
    let word = word.split_whitespace().collect::<Vec<_>>().join(" ");
    let sentence = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
    if sentence.is_empty() || sentence == word {
        word
    } else {
        format!("{}\n{}", word, sentence)
    }
}

/// The two faces of the card for a dictionary entry (the headword, "run" for "running").
pub fn dictionary_card_faces(entry: &crate::dictionary::Entry, sentence: &str) -> (String, String) {
    let meaning = crate::dictionary::card_meaning(entry);
    let back = match &entry.ipa {
        Some(ipa) if meaning.is_empty() => ipa.clone(),
        Some(ipa) => format!("{}\n{}", ipa, meaning),
        None => meaning,
    };
    (front_face(&entry.word, sentence), back)
}

/// The two faces of the card for a word explained by the AI: the word and the sentence it was
/// in; its pronunciation and its meaning.
pub fn card_faces(selection: &str, sentence: &str, answer: &str) -> (String, String) {
    let front = front_face(selection, sentence);
    let (ipa, meaning) = crate::ai::split_answer(answer);
    let back = match ipa {
        Some(ipa) => format!("{}\n{}", ipa, meaning),
        None => meaning,
    };
    (front, back)
}

// ------------------------------------------------------------------ Notes

/// The first non-empty line, without the Markdown heading marks (as Notes reads titles).
fn title_of(text: &str) -> Option<&str> {
    text.lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
}

/// A file name from the title, as Notes names a new note: "Việc cần làm!" → "viec-can-lam".
pub fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in fold(title).chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    let slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() { "note".to_string() } else { slug }
}

fn is_note_file(path: &Path) -> bool {
    let hidden = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_lowercase);
    !hidden && path.is_file() && ext.is_some_and(|e| NOTE_EXTENSIONS.contains(&e.as_str()))
}

/// The note titled `title` in `dir` (not in the trash), folded case and accents.
pub fn find_note(dir: &Path, title: &str) -> Option<PathBuf> {
    let wanted = fold(title.trim());
    let mut paths: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
        .filter(|p| is_note_file(p)).collect();
    paths.sort();
    paths.into_iter().find(|p| {
        fs::read(p).ok().is_some_and(|b| {
            let text = String::from_utf8_lossy(&b);
            title_of(&text).is_some_and(|t| fold(t) == wanted)
        })
    })
}

fn write_note(path: &Path, text: &str) -> Result<(), Error> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{}.tmp", name));
    {
        let mut file = fs::File::create(&tmp).with_context(|| format!("can't create {}", tmp.display()))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path).with_context(|| format!("can't rename {}", tmp.display()))
}

/// A quote of `text` then a line saying where it comes from, in Markdown.
pub fn quote_entry(text: &str, source: &str) -> String {
    let mut entry = String::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        entry += "> ";
        entry += &line.split_whitespace().collect::<Vec<_>>().join(" ");
        entry.push('\n');
    }
    if !source.is_empty() {
        entry += &format!("\n— {}\n", source);
    }
    entry
}

/// Appends `entry` to the note titled `title`, created (with `intro` under the title) if
/// there's none. Returns the note's path.
pub fn append_to_note(dir: &Path, title: &str, intro: &str, entry: &str) -> Result<PathBuf, Error> {
    fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
    let title = title.trim();
    let title = if title.is_empty() { "Quotes" } else { title };
    let (path, mut text) = match find_note(dir, title) {
        Some(path) => {
            let bytes = fs::read(&path).with_context(|| format!("can't read {}", path.display()))?;
            (path, String::from_utf8_lossy(&bytes).into_owned())
        },
        None => {
            let stem = slug(title);
            let mut path = dir.join(format!("{}.md", stem));
            let mut n = 2;
            while path.exists() {
                path = dir.join(format!("{}-{}.md", stem, n));
                n += 1;
            }
            let mut text = format!("# {}\n", title);
            if !intro.trim().is_empty() {
                text += &format!("\n{}\n", intro.trim());
            }
            (path, text)
        },
    };
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    text += "\n\n";
    text += entry.trim_end();
    text.push('\n');
    write_note(&path, &text)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titos-crossapp-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn fields_survive_the_deck_format() {
        assert_eq!(tsv_field("run\tfast\nline two\r\n\n"), "run fast\\nline two");
        assert_eq!(tsv_field("\"a\" <b> & c"), "&quot;a&quot; &lt;b&gt; &amp; c");
        assert_eq!(tsv_field("# not a comment"), "not a comment");
    }

    #[test]
    fn cards_are_appended_once() {
        let dir = temp_dir("cards");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(READING_DECK), "old\tcard").unwrap();
        assert_eq!(add_card(&dir, READING_DECK, "run\nHe runs a shop.", "/rʌn/\nđiều hành").unwrap(), Saved::Added);
        assert_eq!(add_card(&dir, READING_DECK, "run\nHe runs a shop.", "khác").unwrap(), Saved::AlreadyThere);
        // The same word in another sentence.
        assert_eq!(add_card(&dir, READING_DECK, "Run\nRun, Forrest!", "chạy").unwrap(), Saved::AlreadyThere);
        let text = fs::read_to_string(dir.join(READING_DECK)).unwrap();
        assert_eq!(text, "old\tcard\nrun\\nHe runs a shop.\t/rʌn/\\nđiều hành\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saved_cards_show_up_in_flashcards() {
        let dir = temp_dir("flashcards");
        let entry = crate::dictionary::Entry {
            word: "run".into(),
            ipa: Some("/rʌn/".into()),
            definition: "v. to move fast on foot\nv. to manage (a business)".into(),
            dictionary: "Test".into(),
        };
        let (front, back) = dictionary_card_faces(&entry, "She  runs a <small> shop.");
        assert_eq!(add_card(&dir, READING_DECK, &front, &back).unwrap(), Saved::Added);
        let (front2, back2) = card_faces("ubiquitous", "Phones are ubiquitous.", "ubiquitous /juːˈbɪkwɪtəs/ (tính từ) — có mặt khắp nơi");
        assert_eq!(add_card(&dir, READING_DECK, &front2, &back2).unwrap(), Saved::Added);
        assert_eq!(add_card(&dir, READING_DECK, &front, "again").unwrap(), Saved::AlreadyThere);
        // A backslash stays one, not a line break.
        assert_eq!(add_card(&dir, READING_DECK, "path\nC:\\new", "a folder").unwrap(), Saved::Added);
        // A card written by hand, its front quoted as Anki quotes fields.
        fs::OpenOptions::new().append(true).open(dir.join(READING_DECK)).unwrap()
            .write_all(b"\"Zebra\\nA \"\"zebra\"\".\"\tan animal\n").unwrap();
        assert_eq!(add_card(&dir, READING_DECK, "zebra\nAnother zebra.", "x").unwrap(), Saved::AlreadyThere);

        let store = flashcards::store::Store::new(&dir).unwrap();
        let deck = store.decks.iter().find(|d| d.name == "Reading").expect("the Reading deck");
        assert_eq!(deck.cards.len(), 4);
        assert_eq!(deck.cards[0].front, "run\nShe runs a <small> shop.");
        assert_eq!(deck.cards[0].back, "/rʌn/\nv. to move fast on foot\nv. to manage (a business)");
        assert_eq!(deck.cards[1].front, "ubiquitous\nPhones are ubiquitous.");
        assert_eq!(deck.cards[1].back, "/juːˈbɪkwɪtəs/\n(tính từ) có mặt khắp nơi");
        assert_eq!(deck.cards[2].front, "path\nC:\\new");
        // New cards, due for review today.
        let now = ui::chrono::Local::now().timestamp();
        assert_eq!(store.queue(None, now).len(), 4);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn faces() {
        let (front, back) = card_faces("ubiquitous", "Phones are  ubiquitous now.",
                                       "ubiquitous /juːˈbɪkwɪtəs/ (tính từ) — có mặt khắp nơi\nDùng để nói…");
        assert_eq!(front, "ubiquitous\nPhones are ubiquitous now.");
        assert_eq!(back, "/juːˈbɪkwɪtəs/\n(tính từ) có mặt khắp nơi");
    }

    #[test]
    fn notes_found_or_created() {
        let dir = temp_dir("notes");
        let a = append_to_note(&dir, "Đắc Nhân Tâm", "", &quote_entry("Một\n câu  hay.", "Chương 1 · tr. 3")).unwrap();
        assert_eq!(a.file_name().unwrap(), "dac-nhan-tam.md");
        let b = append_to_note(&dir, "đắc nhân tâm", "", &quote_entry("Câu hai.", "")).unwrap();
        assert_eq!(a, b);
        assert_eq!(fs::read_to_string(&a).unwrap(),
                   "# Đắc Nhân Tâm\n\n> Một\n> câu hay.\n\n— Chương 1 · tr. 3\n\n> Câu hai.\n");
        // Another note with the same file name but another title.
        fs::write(dir.join("other.md"), "# Other").unwrap();
        let c = append_to_note(&dir, "Other!", "Nguồn: x", "> y").unwrap();
        assert_eq!(c.file_name().unwrap(), "other-2.md");
        assert_eq!(fs::read_to_string(&c).unwrap(), "# Other!\n\nNguồn: x\n\n> y\n");
        fs::remove_dir_all(&dir).unwrap();
    }
}
