//! Global search: books (title, author), highlights and annotations (the reader's highlights,
//! without and with a note), notes (the Markdown files of Notes) and saved feed articles, in
//! one query; or the things of some kinds, most recent first ([`Index::browse`]). The kinds go
//! by [`Scope`] on the buttons that search only them. The queries searched last are kept
//! ([`History`]).
//!
//! An [`Index`] holds an [`Entry`] per thing to find, its text folded once (lowercase, no
//! accents: `ui::text::fold`), so "dac nhan tam" finds "Đắc Nhân Tâm". [`Index::search`]
//! keeps the entries that have every word of the query, ranks them (in the title before the
//! subtitle before the body, whole title, title's start, word starts, then the most recent)
//! and groups them by kind, each hit saying what to open ([`Target`]). The index is built
//! from the library, the notes directory and the feed store ([`Index::add_library`],
//! [`Index::add_notes`], [`Index::add_articles`]); the rest is pure and tested.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use ui::text::fold;
use crate::feeds::{self, FeedStore};
use crate::library::Library;

/// The kinds of things found, in the order their groups are shown.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Book,
    Highlight,
    /// A highlight with a note.
    Annotation,
    Note,
    Article,
}

pub const KINDS: [Kind; 5] = [Kind::Book, Kind::Highlight, Kind::Annotation, Kind::Note, Kind::Article];

impl Kind {
    /// The group's title.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Book => "Books",
            Kind::Highlight => "Highlights",
            Kind::Annotation => "Highlights with notes",
            Kind::Note => "Notes",
            Kind::Article => "Saved articles",
        }
    }

    /// The rows' icon (`icons/ui-<name>.svg`), as in the home screen's shortcuts.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Book => "book",
            Kind::Highlight => "pencil",
            Kind::Annotation => "note-edit",
            Kind::Note => "notebook-pen",
            Kind::Article => "newspaper",
        }
    }
}

/// What the buttons of Global Search search: books, what was written (the reader's highlights,
/// with and without a note, and the notes of Notes: "Highlights & Notes", as on the home
/// screen) or saved articles.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    Books,
    HighlightsNotes,
    Articles,
}

pub const SCOPES: [Scope; 3] = [Scope::Books, Scope::HighlightsNotes, Scope::Articles];

impl Scope {
    pub fn kinds(self) -> &'static [Kind] {
        match self {
            Scope::Books => &[Kind::Book],
            Scope::HighlightsNotes => &[Kind::Highlight, Kind::Annotation, Kind::Note],
            Scope::Articles => &[Kind::Article],
        }
    }

    /// The button's text.
    pub fn label(self) -> &'static str {
        match self {
            Scope::Books => "Books",
            Scope::HighlightsNotes => "Highlights & Notes",
            Scope::Articles => "Articles",
        }
    }

    /// The button's icon (`icons/ui-<name>.svg`).
    pub fn icon(self) -> &'static str {
        match self {
            Scope::Books => "book",
            Scope::HighlightsNotes => "pencil",
            Scope::Articles => "newspaper",
        }
    }
}

/// How the hits of a kind are ordered.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum Order {
    /// Where the query is found (title, subtitle, body…), then the most recent.
    #[default]
    BestMatch,
    MostRecent,
}

/// What a hit opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A book of the library, by its path in the library (as in `Info::file.path`).
    Book(PathBuf),
    /// A book at the highlight's position (its first word, a reader location).
    Highlight { book: PathBuf, position: usize },
    /// A note of Notes: its file.
    Note(PathBuf),
    /// A saved feed article: its item id.
    Article(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    /// Searched too, shown only as a snippet around what was found.
    pub body: String,
    pub target: Target,
    /// Unix time (opened, modified, published): the most recent first among equals.
    pub time: i64,
    folded_title: String,
    folded_subtitle: String,
    folded_body: String,
}

impl Entry {
    pub fn new(kind: Kind, title: &str, subtitle: &str, body: &str, target: Target, time: i64) -> Entry {
        let title = one_line(title);
        let subtitle = one_line(subtitle);
        Entry {
            kind,
            folded_title: fold(&title),
            folded_subtitle: fold(&subtitle),
            folded_body: fold(body),
            title,
            subtitle,
            body: body.to_string(),
            target,
            time,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub kind: Kind,
    pub title: String,
    /// The entry's subtitle, or a snippet of the body when that's where the query was found.
    pub subtitle: String,
    pub target: Target,
    pub score: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub kind: Kind,
    /// The best hits, at most the `per_group` asked for.
    pub hits: Vec<Hit>,
    /// All the hits of this kind.
    pub total: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Index {
    pub entries: Vec<Entry>,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `word` starts a word of `text` somewhere.
fn starts_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(i, _)| {
        text[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric())
    })
}

/// The score of `entry` for the folded query words, `None` if a word isn't in it.
fn score(entry: &Entry, words: &[&str], phrase: &str) -> Option<(u32, bool)> {
    let mut score = 0;
    let mut in_body = false;
    for word in words {
        score += if starts_word(&entry.folded_title, word) {
            30
        } else if entry.folded_title.contains(word) {
            20
        } else if starts_word(&entry.folded_subtitle, word) {
            15
        } else if entry.folded_subtitle.contains(word) {
            10
        } else if entry.folded_body.contains(word) {
            in_body = true;
            3
        } else {
            return None;
        };
    }
    if entry.folded_title == phrase {
        score += 100;
    } else if entry.folded_title.starts_with(phrase) {
        score += 50;
    } else if words.len() > 1 && entry.folded_title.contains(phrase) {
        score += 20;
    }
    Some((score, in_body))
}

/// About `width` characters of `text` around the first place where one of the folded
/// `words` is, cut at spaces, with ellipses where it was cut.
pub fn snippet(text: &str, words: &[&str], width: usize) -> String {
    let text = one_line(text);
    // The folded text, character by character, and where each folded character comes from.
    let mut folded = String::new();
    let mut origin = Vec::new();
    for (i, c) in text.chars().enumerate() {
        ui::text::fold_char(c, |f| {
            folded.push(f);
            origin.push(i);
        });
    }
    let found = words.iter().filter_map(|w| folded.find(w)).min().unwrap_or(0);
    let at = origin.get(folded[..found].chars().count()).copied().unwrap_or(0);
    let chars: Vec<char> = text.chars().collect();
    let mut start = at.saturating_sub(width / 4);
    while start > 0 && start < at && !chars[start - 1].is_whitespace() {
        start += 1;
    }
    let mut end = (start + width).min(chars.len());
    while end < chars.len() && end > at && !chars[end].is_whitespace() {
        end -= 1;
    }
    let mut out: String = chars[start..end].iter().collect::<String>().trim().to_string();
    if start > 0 {
        out.insert(0, '…');
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

impl Index {
    pub fn push(&mut self, entry: Entry) {
        self.entries.push(entry);
    }

    /// The hits of `query`, by kind (in [`KINDS`] order, empty groups left out), best first,
    /// at most `per_group` in each.
    pub fn search(&self, query: &str, per_group: usize) -> Vec<Group> {
        self.search_in(query, None, Order::BestMatch, per_group)
    }

    /// The things of `kinds`, a group per kind (in [`KINDS`] order, empty ones left out), most
    /// recent first, at most `per_group` in each: what there is to search.
    pub fn browse(&self, kinds: &[Kind], per_group: usize) -> Vec<Group> {
        KINDS.iter().filter(|k| kinds.contains(k)).filter_map(|&kind| {
            let mut all: Vec<&Entry> = self.entries.iter().filter(|e| e.kind == kind).collect();
            if all.is_empty() {
                return None;
            }
            all.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.title.cmp(&b.title)));
            let hits = all.iter().take(per_group).map(|e| Hit {
                kind,
                title: e.title.clone(),
                subtitle: e.subtitle.clone(),
                target: e.target.clone(),
                score: 0,
            }).collect();
            Some(Group { kind, hits, total: all.len() })
        }).collect()
    }

    /// [`Index::search`], only for `kinds` if given, ordered by `order`.
    pub fn search_in(&self, query: &str, kinds: Option<&[Kind]>, order: Order, per_group: usize) -> Vec<Group> {
        let phrase = one_line(&fold(query));
        let words: Vec<&str> = phrase.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(&Entry, u32, bool)> = self.entries.iter()
            .filter(|e| kinds.is_none_or(|k| k.contains(&e.kind)))
            .filter_map(|e| score(e, &words, &phrase).map(|(s, b)| (e, s, b)))
            .collect();
        match order {
            Order::BestMatch => found.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.time.cmp(&a.0.time)).then_with(|| a.0.title.cmp(&b.0.title))),
            Order::MostRecent => found.sort_by(|a, b| b.0.time.cmp(&a.0.time).then(b.1.cmp(&a.1)).then_with(|| a.0.title.cmp(&b.0.title))),
        }
        KINDS.iter().filter_map(|&kind| {
            let all: Vec<&(&Entry, u32, bool)> = found.iter().filter(|(e, ..)| e.kind == kind).collect();
            if all.is_empty() {
                return None;
            }
            let hits = all.iter().take(per_group).map(|&&(entry, score, in_body)| Hit {
                kind,
                title: entry.title.clone(),
                subtitle: if in_body {
                    let snip = snippet(&entry.body, &words, 90);
                    if entry.subtitle.is_empty() { snip } else { format!("{} · {}", entry.subtitle, snip) }
                } else {
                    entry.subtitle.clone()
                },
                target: entry.target.clone(),
                score,
            }).collect();
            Some(Group { kind, hits, total: all.len() })
        }).collect()
    }

    /// The books of the library (title, author, file name) and their highlights.
    pub fn add_library(&mut self, library: &Library) {
        let (books, _) = library.list(&library.home, None, false);
        for info in books {
            let path = info.file.path.clone();
            let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let title = if info.title.trim().is_empty() {
                path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            } else {
                info.title.clone()
            };
            let opened = info.reader.as_ref().map(|r| r.opened.and_utc().timestamp());
            let time = opened.unwrap_or_else(|| info.added.and_utc().timestamp());
            let body = format!("{} {} {}", file_name, info.series, info.subtitle);
            self.push(Entry::new(Kind::Book, &title, &info.author, &body, Target::Book(path.clone()), time));
            for annot in info.reader.iter().flat_map(|r| &r.annotations) {
                // As the home screen counts them: a highlight with a note is an annotation.
                let (kind, subtitle) = if annot.note.trim().is_empty() {
                    (Kind::Highlight, title.clone())
                } else {
                    (Kind::Annotation, format!("{} · {}", title, annot.note.trim()))
                };
                self.push(Entry::new(kind, &annot.text, &subtitle, &annot.note,
                                     Target::Highlight { book: path.clone(), position: annot.selection[0] },
                                     annot.modified.and_utc().timestamp()));
            }
        }
    }

    /// The notes of Notes in `dir` (not the trash): title, then the text.
    pub fn add_notes(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let ext = path.extension().and_then(|e| e.to_str()).map(str::to_lowercase);
            if name.starts_with('.') || !path.is_file()
                || !ext.is_some_and(|e| matches!(e.as_str(), "md" | "markdown" | "txt")) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            let mut lines = text.lines();
            let title = lines.by_ref().map(|l| l.trim().trim_start_matches('#').trim())
                             .find(|l| !l.is_empty()).unwrap_or("").to_string();
            let title = if title.is_empty() { path.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { title };
            let body: String = lines.collect::<Vec<_>>().join("\n");
            let first = body.lines().map(|l| l.trim().trim_start_matches(['#', '>', '-', '*']).trim())
                            .find(|l| !l.is_empty()).unwrap_or("").to_string();
            let time = entry.metadata().and_then(|m| m.modified()).ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            self.push(Entry::new(Kind::Note, &title, &first, &body, Target::Note(path), time));
        }
    }

    /// The saved articles of the feeds: title, source, summary and the downloaded text.
    pub fn add_articles(&mut self, store: &FeedStore) {
        for item in store.items.iter().filter(|i| i.saved) {
            let mut body = item.summary.clone();
            if let Some(html) = item.cached_article() {
                body.push('\n');
                body += &feeds::plain_text(&html, usize::MAX);
            } else if !item.content.is_empty() {
                body.push('\n');
                body += &feeds::plain_text(&item.content, usize::MAX);
            }
            self.push(Entry::new(Kind::Article, &item.title, &store.source(item), &body,
                                 Target::Article(item.id.clone()), item.published));
        }
    }

    /// The notes in `notes_dir` and the saved feed articles: files to read, made apart from
    /// the library (in the background).
    pub fn files(notes_dir: &Path, feeds: &FeedStore) -> Vec<Entry> {
        let mut index = Index::default();
        index.add_notes(notes_dir);
        index.add_articles(feeds);
        index.entries
    }

    /// Everything: the library, the notes in `notes_dir` and the saved feed articles.
    pub fn build(library: &Library, notes_dir: &Path, feeds: &FeedStore) -> Index {
        let mut index = Index::default();
        index.add_library(library);
        index.add_notes(notes_dir);
        index.add_articles(feeds);
        index
    }
}

/// The queries searched last, the latest first, in a file of their own (one per line).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History {
    pub queries: Vec<String>,
}

/// The queries kept.
const HISTORY_LEN: usize = 8;

impl History {
    pub fn load(path: &Path) -> History {
        let text = fs::read_to_string(path).unwrap_or_default();
        History { queries: text.lines().map(one_line).filter(|q| !q.is_empty()).take(HISTORY_LEN).collect() }
    }

    pub fn save(&self, path: &Path) {
        let mut text = self.queries.join("\n");
        text.push('\n');
        if let Err(e) = fs::write(path, text) {
            eprintln!("Can't save the searches to {}: {:#}.", path.display(), e);
        }
    }

    /// `query` first, without its other spellings ("dac nhan" and "Đắc Nhân" are one).
    pub fn remember(&mut self, query: &str) {
        let query = one_line(query);
        if query.is_empty() {
            return;
        }
        let folded = fold(&query);
        self.queries.retain(|q| fold(q) != folded);
        self.queries.insert(0, query);
        self.queries.truncate(HISTORY_LEN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        let mut index = Index::default();
        index.push(Entry::new(Kind::Book, "Đắc Nhân Tâm", "Dale Carnegie", "dac-nhan-tam.epub",
                              Target::Book("dac-nhan-tam.epub".into()), 10));
        index.push(Entry::new(Kind::Book, "Nhà Giả Kim", "Paulo Coelho", "", Target::Book("nha-gia-kim.epub".into()), 20));
        index.push(Entry::new(Kind::Book, "Tâm lý học đám đông", "Gustave Le Bon", "", Target::Book("dam-dong.epub".into()), 30));
        index.push(Entry::new(Kind::Highlight, "Muốn hái mật thì đừng phá tổ ong.", "Đắc Nhân Tâm", "",
                              Target::Highlight { book: "dac-nhan-tam.epub".into(), position: 1234 }, 5));
        index.push(Entry::new(Kind::Note, "Đọc sách", "Danh sách", "Tuần này: đọc lại Đắc Nhân Tâm, chương 3, và ghi chú.",
                              Target::Note("doc-sach.md".into()), 40));
        index.push(Entry::new(Kind::Article, "Máy tính lượng tử", "VnExpress", "Quantum computers are coming.",
                              Target::Article("a1".into()), 50));
        index
    }

    #[test]
    fn folds_case_and_accents() {
        let groups = index().search("dac nhan", 10);
        let kinds: Vec<Kind> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(kinds, vec![Kind::Book, Kind::Highlight, Kind::Note]);
        assert_eq!(groups[0].hits[0].target, Target::Book("dac-nhan-tam.epub".into()));
        assert_eq!(groups[1].hits[0].target, Target::Highlight { book: "dac-nhan-tam.epub".into(), position: 1234 });
        assert!(index().search("ĐẮC   NHÂN", 10) == groups);
        assert!(index().search("  ", 10).is_empty());
        assert!(index().search("xyz", 10).is_empty());
    }

    #[test]
    fn ranks_titles_first() {
        // "tâm" starts the third book's title, is a word of the first one's.
        let groups = index().search("tam", 10);
        let books: Vec<&str> = groups[0].hits.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(books, vec!["Tâm lý học đám đông", "Đắc Nhân Tâm"]);
        // In the author only.
        assert_eq!(index().search("coelho", 10)[0].hits[0].title, "Nhà Giả Kim");
        // Every word must be there.
        assert!(index().search("nha kim carnegie", 10).is_empty());
        // At most `per_group`, but the total is known.
        let g = &index().search("a", 1)[0];
        assert_eq!((g.hits.len(), g.total), (1, 3));
    }

    #[test]
    fn body_hits_get_a_snippet() {
        let groups = index().search("chuong 3", 10);
        assert_eq!(groups.len(), 1);
        let hit = &groups[0].hits[0];
        assert_eq!(hit.kind, Kind::Note);
        assert!(hit.subtitle.starts_with("Danh sách · "), "{}", hit.subtitle);
        assert!(hit.subtitle.contains("chương 3"), "{}", hit.subtitle);
        assert_eq!(index().search("quantum", 10)[0].hits[0].target, Target::Article("a1".into()));
    }

    #[test]
    fn snippets() {
        let text = "Một hai ba bốn năm sáu bảy tám chín mười mười một mười hai mười ba";
        assert_eq!(snippet(text, &["tam"], 20), "…bảy tám chín mười…");
        assert_eq!(snippet("ngắn", &["ngan"], 20), "ngắn");
        assert_eq!(snippet("Đà Nẵng xa", &["nang"], 40), "Đà Nẵng xa");
    }

    #[test]
    fn one_kind_and_recent_first() {
        let mut index = index();
        index.push(Entry::new(Kind::Annotation, "Ba người thầy", "Đắc Nhân Tâm · nhớ", "nhớ",
                              Target::Highlight { book: "dac-nhan-tam.epub".into(), position: 9 }, 60));
        let groups = index.search_in("tam", Some(Scope::Books.kinds()), Order::BestMatch, 10);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].hits[0].title, "Tâm lý học đám đông");
        let recent = index.search_in("tam", Some(Scope::Books.kinds()), Order::MostRecent, 10);
        let titles: Vec<&str> = recent[0].hits.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Tâm lý học đám đông", "Đắc Nhân Tâm"]);
        // Annotations have their own group, after the highlights.
        let kinds: Vec<Kind> = index.search("dac nhan", 10).iter().map(|g| g.kind).collect();
        assert_eq!(kinds, [Kind::Book, Kind::Highlight, Kind::Annotation, Kind::Note]);
        let books = &index.browse(Scope::Books.kinds(), 2)[0];
        assert_eq!((books.hits[0].title.as_str(), books.hits.len(), books.total), ("Tâm lý học đám đông", 2, 3));
        assert!(Index::default().browse(Scope::HighlightsNotes.kinds(), 5).is_empty());
        // Highlights & Notes: the highlights, with and without a note, and the notes of Notes.
        let written: Vec<Kind> = index.search_in("dac nhan", Some(Scope::HighlightsNotes.kinds()), Order::BestMatch, 10)
            .iter().map(|g| g.kind).collect();
        assert_eq!(written, [Kind::Highlight, Kind::Annotation, Kind::Note]);
        let browsed: Vec<Kind> = index.browse(Scope::HighlightsNotes.kinds(), 10).iter().map(|g| g.kind).collect();
        assert_eq!(browsed, [Kind::Highlight, Kind::Annotation, Kind::Note]);
    }

    #[test]
    fn history() {
        let dir = std::env::temp_dir().join(format!("titos-history-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history");
        let mut history = History::load(&path);
        assert!(history.queries.is_empty());
        for q in ["dac nhan", " housel ", "", "Đắc   Nhân"] {
            history.remember(q);
        }
        assert_eq!(history.queries, ["Đắc Nhân", "housel"]);
        for i in 0..20 {
            history.remember(&format!("q{}", i));
        }
        assert_eq!(history.queries.len(), HISTORY_LEN);
        assert_eq!(history.queries[0], "q19");
        history.save(&path);
        assert_eq!(History::load(&path), history);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_notes() {
        let dir = std::env::temp_dir().join(format!("titos-search-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".trash")).unwrap();
        fs::write(dir.join("a.md"), "# Đi chợ\n\n- rau muống\n- thịt").unwrap();
        fs::write(dir.join(".trash/b.md"), "# Đi chợ cũ").unwrap();
        fs::write(dir.join("c.png"), "x").unwrap();
        let mut index = Index::default();
        index.add_notes(&dir);
        assert_eq!(index.entries.len(), 1);
        let groups = index.search("rau", 5);
        assert_eq!(groups[0].hits[0].title, "Đi chợ");
        assert_eq!(groups[0].hits[0].target, Target::Note(dir.join("a.md")));
        fs::remove_dir_all(&dir).unwrap();
    }
}
