use std::fmt;
use std::collections::{BTreeSet, BTreeMap};
use std::path::{Path, PathBuf};
use std::cmp::Ordering;
use regex::Regex;
use chrono::{NaiveDateTime, Local};
use fxhash::FxHashMap;
use serde::{Serialize, Deserialize};
use lazy_static::lazy_static;
use crate::document::SimpleTocEntry;
use crate::document::book::{self, Pos};
use crate::helpers::datetime_format;

pub const DEFAULT_CONTRAST_EXPONENT: f32 = 1.0;
pub const DEFAULT_CONTRAST_GRAY: f32 = 224.0;

pub type Metadata = Vec<Info>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Info {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub year: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub series: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub edition: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub volume: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub number: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub identifier: String,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub categories: BTreeSet<String>,
    pub file: FileInfo,
    #[serde(skip_serializing)]
    pub reader: Option<ReaderInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader_info: Option<ReaderInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toc: Option<Vec<SimpleTocEntry>>,
    #[serde(with = "datetime_format")]
    pub added: NaiveDateTime,
    /// Hearted by the reader: on top of "Favorites" in the library.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FileInfo {
    pub path: PathBuf,
    pub kind: String,
    pub size: u64,
}

impl Default for FileInfo {
    fn default() -> Self {
        FileInfo {
            path: PathBuf::default(),
            kind: String::default(),
            size: u64::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Annotation {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The positions of the first and last words.
    pub selection: [Pos; 2],
    #[serde(with = "datetime_format")]
    pub modified: NaiveDateTime,
}

impl Default for Annotation {
    fn default() -> Self {
        Annotation {
            note: String::new(),
            text: String::new(),
            selection: [0, 1],
            modified: Local::now().naive_local(),
        }
    }
}

pub use document::config::TextAlign;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReaderInfo {
    #[serde(with = "datetime_format")]
    pub opened: NaiveDateTime,
    pub current_page: usize,
    pub pages_count: usize,
    pub finished: bool,
    pub dithered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_align: Option<TextAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast_exponent: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast_gray: Option<f32>,
    // Titos: how heavy the glyphs are drawn, index in `TEXT_WEIGHTS`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_weight: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast_theme: Option<ContrastTheme>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub page_names: BTreeMap<usize, String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub bookmarks: BTreeSet<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
    // Titos: the reader's Bilingual mode (the translation beside the page, in landscape).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bilingual: bool,
}

/// Titos: how the page's grays are mapped before being displayed.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ContrastTheme {
    #[default]
    Default,
    High,
    Low,
}

/// Titos: by how much the glyphs' strokes get thicker, in ems (`LayoutConfig::embolden`), from
/// light to heavy text.
pub const TEXT_WEIGHTS: [(&str, f32); 5] = [("Light", -0.012), ("Normal", 0.0), ("Medium", 0.018),
                                             ("Bold", 0.036), ("Heavy", 0.056)];
pub const DEFAULT_TEXT_WEIGHT: usize = 1;

impl ReaderInfo {
    pub fn progress(&self) -> f32 {
        if self.pages_count == 0 {
            return 0.0;
        }
        self.current_page as f32 / self.pages_count as f32
    }
}

impl Default for ReaderInfo {
    fn default() -> Self {
        ReaderInfo {
            opened: Local::now().naive_local(),
            current_page: 0,
            pages_count: 1,
            finished: false,
            dithered: false,
            rotation: None,
            margin_width: None,
            font_family: None,
            font_size: None,
            text_align: None,
            line_height: None,
            contrast_exponent: None,
            contrast_gray: None,
            text_weight: None,
            contrast_theme: None,
            page_names: BTreeMap::new(),
            bookmarks: BTreeSet::new(),
            annotations: Vec::new(),
            bilingual: false,
        }
    }
}

impl Default for Info {
    fn default() -> Self {
        Info {
            title: String::default(),
            subtitle: String::default(),
            author: String::default(),
            year: String::default(),
            language: String::default(),
            publisher: String::default(),
            series: String::default(),
            edition: String::default(),
            volume: String::default(),
            number: String::default(),
            identifier: String::default(),
            categories: BTreeSet::new(),
            file: FileInfo::default(),
            added: Local::now().naive_local(),
            reader: None,
            reader_info: None,
            toc: None,
            favorite: false,
        }
    }
}

#[derive(Debug, Copy, Clone)]
pub enum Status {
    New,
    Reading(f32),
    Finished,
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum SimpleStatus {
    New,
    Reading,
    Finished,
}

impl fmt::Display for SimpleStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl Info {
    pub fn status(&self) -> Status {
        if let Some(ref r) = self.reader {
            if r.finished {
                Status::Finished
            } else {
                Status::Reading(r.current_page as f32 / r.pages_count as f32)
            }
        } else {
            Status::New
        }
    }

    pub fn simple_status(&self) -> SimpleStatus {
        if let Some(ref r) = self.reader {
            if r.finished {
                SimpleStatus::Finished
            } else {
                SimpleStatus::Reading
            }
        } else {
            SimpleStatus::New
        }
    }

    pub fn file_stem(&self) -> String {
        self.file.path.file_stem().unwrap().to_string_lossy().into_owned()
    }

    pub fn title(&self) -> String {
        if self.title.is_empty() {
            return self.file_stem();
        }

        let mut title = self.title.clone();

        if !self.number.is_empty() && self.series.is_empty() {
            title = format!("{} #{}", title, self.number);
        }

        if !self.volume.is_empty() {
            title = format!("{} — vol. {}", title, self.volume);
        }

        if !self.subtitle.is_empty() {
            title = if self.subtitle.chars().next().unwrap().is_alphanumeric() &&
                       title.chars().last().unwrap().is_alphanumeric() {
                format!("{}: {}", title, self.subtitle)
            } else {
                format!("{} {}", title, self.subtitle)
            };
        }

        if !self.series.is_empty() && !self.number.is_empty() {
            title = format!("{} ({} #{})", title, self.series, self.number);
        }

        title
    }

    // TODO: handle the following case: *Walter M. Miller Jr.*?
    // NOTE: e.g.: John Le Carré: the space between *Le* and *Carré*
    // is a non-breaking space
    pub fn alphabetic_author(&self) -> &str {
        self.author.split(',').next()
                     .and_then(|a| a.split(' ').last())
                     .unwrap_or_default()
    }

    pub fn alphabetic_title(&self) -> &str {
        let mut start = 0;

        let lang = if self.language.is_empty() || self.language.starts_with("en") {
            "en"
        } else if self.language.starts_with("fr") {
            "fr"
        } else {
            &self.language
        };

        if let Some(m) = TITLE_PREFIXES.get(lang)
                                       .and_then(|re| re.find(&self.title)) {
            start = m.end()
        }

        &self.title[start..]
    }

    pub fn label(&self) -> String {
        if !self.author.is_empty() {
            format!("{} · {}", self.title(), &self.author)
        } else {
            self.title()
        }
    }
}

lazy_static! {
    // Every accented letter (Latin-1 to Latin Extended Additional, so all of Vietnamese)
    // grouped under the letter it folds to: a → aáàảãạăắ…âấ…
    static ref LETTER_FORMS: FxHashMap<char, String> = {
        let mut forms: FxHashMap<char, String> = FxHashMap::default();
        let ranges = ['\u{00C0}'..='\u{024F}', '\u{1E00}'..='\u{1EFF}'];
        for c in ranges.into_iter().flatten() {
            let folded = ui::text::fold(&c.to_string());
            let mut chars = folded.chars();
            if let (Some(base @ 'a'..='z'), None) = (chars.next(), chars.next()) {
                forms.entry(base).or_insert_with(|| base.to_string()).push(c);
            }
        }
        forms
    };
}

/// A case insensitive query where a plain letter stands for all its accented forms and an
/// accented one only for itself: `viet` finds "Việt" and "viết", `tôi` finds "Tôi" but
/// not "tới". The text is taken as typed (no regex syntax: `(` is a parenthesis).
pub fn make_query(text: &str) -> Option<Regex> {
    if text.trim().is_empty() {
        return None;
    }
    let mut pattern = String::from("(?i)");
    for c in text.chars().flat_map(char::to_lowercase) {
        match LETTER_FORMS.get(&c) {
            Some(forms) => {
                pattern.push('[');
                pattern.push_str(forms);
                pattern.push(']');
            },
            None => pattern.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    Regex::new(&pattern)
          .map_err(|e| eprintln!("Can't create query: {:#}.", e))
          .ok()
}

#[derive(Debug, Clone, Default)]
pub struct BookQuery {
    pub free: Option<Regex>,
    pub title: Option<Regex>,
    pub subtitle: Option<Regex>,
    pub author: Option<Regex>,
    pub year: Option<Regex>,
    pub language: Option<Regex>,
    pub publisher: Option<Regex>,
    pub series: Option<Regex>,
    pub edition: Option<Regex>,
    pub volume: Option<Regex>,
    pub number: Option<Regex>,
    pub reading: Option<bool>,
    pub new: Option<bool>,
    pub finished: Option<bool>,
    pub annotations: Option<bool>,
    pub bookmarks: Option<bool>,
    pub opened_after: Option<(bool, NaiveDateTime)>,
    pub added_after: Option<(bool, NaiveDateTime)>,
}

impl BookQuery {
    pub fn new(text: &str) -> Option<BookQuery> {
        let mut buf = Vec::new();
        let mut query = BookQuery::default();
        for word in text.rsplit(' ') {
            let mut chars = word.chars().peekable();
            match chars.next() {
                Some('\'') => {
                    let mut invert = false;
                    if chars.peek() == Some(&'!') {
                        invert = true;
                        chars.next();
                    }
                    match chars.next() {
                        Some('t') => { buf.reverse(); query.title = make_query(&buf.join(" ")); buf.clear(); },
                        Some('u') => { buf.reverse(); query.subtitle = make_query(&buf.join(" ")); buf.clear(); },
                        Some('a') => { buf.reverse(); query.author = make_query(&buf.join(" ")); buf.clear(); },
                        Some('y') => { buf.reverse(); query.year = make_query(&buf.join(" ")); buf.clear(); },
                        Some('l') => { buf.reverse(); query.language = make_query(&buf.join(" ")); buf.clear(); },
                        Some('p') => { buf.reverse(); query.publisher = make_query(&buf.join(" ")); buf.clear(); },
                        Some('s') => { buf.reverse(); query.series = make_query(&buf.join(" ")); buf.clear(); },
                        Some('e') => { buf.reverse(); query.edition = make_query(&buf.join(" ")); buf.clear(); },
                        Some('v') => { buf.reverse(); query.volume = make_query(&buf.join(" ")); buf.clear(); },
                        Some('n') => { buf.reverse(); query.number = make_query(&buf.join(" ")); buf.clear(); },
                        Some('R') => query.reading = Some(!invert),
                        Some('N') => query.new = Some(!invert),
                        Some('F') => query.finished = Some(!invert),
                        Some('A') => query.annotations = Some(!invert),
                        Some('B') => query.bookmarks = Some(!invert),
                        Some('O') => {
                            buf.reverse();
                            query.opened_after = NaiveDateTime::parse_from_str(&buf.join(" "),
                                                                               datetime_format::FORMAT)
                                                              .ok().map(|opened| (!invert, opened));
                            buf.clear();
                        },
                        Some('D') => {
                            buf.reverse();
                            query.added_after = NaiveDateTime::parse_from_str(&buf.join(" "),
                                                                              datetime_format::FORMAT)
                                                             .ok().map(|added| (!invert, added));
                            buf.clear();
                        },
                        Some('\'') => buf.push(&word[1..]),
                        _ => (),
                    }
                },
                _ => buf.push(word),
            }
        }
        buf.reverse();
        query.free = make_query(&buf.join(" "));
        if query.free.is_none() &&
           query.title.is_none() &&
           query.subtitle.is_none() &&
           query.author.is_none() &&
           query.year.is_none() &&
           query.language.is_none() &&
           query.publisher.is_none() &&
           query.series.is_none() &&
           query.edition.is_none() &&
           query.volume.is_none() &&
           query.number.is_none() &&
           query.reading.is_none() &&
           query.new.is_none() &&
           query.finished.is_none() &&
           query.annotations.is_none() &&
           query.bookmarks.is_none() &&
           query.opened_after.is_none() &&
           query.added_after.is_none() {
            None
        } else {
            Some(query)
        }
    }

    #[inline]
    pub fn is_match(&self, info: &Info) -> bool {
        self.free.as_ref().map(|re| re.is_match(&info.title) ||
                                    re.is_match(&info.subtitle) ||
                                    re.is_match(&info.author) ||
                                    re.is_match(&info.series) ||
                                    info.file.path.to_str()
                                        .map_or(false, |s| re.is_match(s))) != Some(false) &&
        self.title.as_ref().map(|re| re.is_match(&info.title)) != Some(false) &&
        self.subtitle.as_ref().map(|re| re.is_match(&info.subtitle)) != Some(false) &&
        self.author.as_ref().map(|re| re.is_match(&info.author)) != Some(false) &&
        self.year.as_ref().map(|re| re.is_match(&info.year)) != Some(false) &&
        self.language.as_ref().map(|re| re.is_match(&info.language)) != Some(false) &&
        self.publisher.as_ref().map(|re| re.is_match(&info.publisher)) != Some(false) &&
        self.series.as_ref().map(|re| re.is_match(&info.series)) != Some(false) &&
        self.edition.as_ref().map(|re| re.is_match(&info.edition)) != Some(false) &&
        self.volume.as_ref().map(|re| re.is_match(&info.volume)) != Some(false) &&
        self.number.as_ref().map(|re| re.is_match(&info.number)) != Some(false) &&
        self.reading.as_ref().map(|eq| info.simple_status().eq(&SimpleStatus::Reading) == *eq) != Some(false) &&
        self.new.as_ref().map(|eq| info.simple_status().eq(&SimpleStatus::New) == *eq) != Some(false) &&
        self.finished.as_ref().map(|eq| info.simple_status().eq(&SimpleStatus::Finished) == *eq) != Some(false) &&
        self.annotations.as_ref().map(|eq| info.reader.as_ref().map_or(false, |r| !r.annotations.is_empty()) == *eq) != Some(false) &&
        self.bookmarks.as_ref().map(|eq| info.reader.as_ref().map_or(false, |r| !r.bookmarks.is_empty()) == *eq) != Some(false) &&
        self.opened_after.as_ref().map(|(eq, opened)| info.reader.as_ref().map_or(false, |r| r.opened.gt(opened)) == *eq) != Some(false) &&
        self.added_after.as_ref().map(|(eq, added)| info.added.gt(added) == *eq) != Some(false)
    }

    #[inline]
    pub fn is_simple_match(&self, text: &str) -> bool {
        self.free.as_ref().map_or(true, |q| q.is_match(text))
    }
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum SortMethod {
    Opened,
    Added,
    Status,
    Progress,
    Title,
    Year,
    Author,
    Series,
    Pages,
    Size,
    Kind,
    FileName,
    FilePath,
}

impl SortMethod {
    pub fn reverse_order(self) -> bool {
        !matches!(self,
                  SortMethod::Author | SortMethod::Title |
                  SortMethod::Series | SortMethod::Kind |
                  SortMethod::FileName | SortMethod::FilePath)
    }

    pub fn is_status_related(self) -> bool {
        matches!(self,
                 SortMethod::Opened | SortMethod::Status |
                 SortMethod::Progress)
    }

    pub fn label(&self) -> &str {
        match *self {
            SortMethod::Opened => "Date Opened",
            SortMethod::Added => "Date Added",
            SortMethod::Status => "Status",
            SortMethod::Progress => "Progress",
            SortMethod::Author => "Author",
            SortMethod::Title => "Title",
            SortMethod::Year => "Year",
            SortMethod::Series => "Series",
            SortMethod::Size => "File Size",
            SortMethod::Kind => "File Type",
            SortMethod::Pages => "Pages Count",
            SortMethod::FileName => "File Name",
            SortMethod::FilePath => "File Path",
        }
    }

    pub fn title(self) -> String {
        format!("Sort by: {}", self.label())
    }
}

pub fn sort(md: &mut Metadata, sort_method: SortMethod, reverse_order: bool) {
    let sort_fn = sorter(sort_method);

    if reverse_order {
        md.sort_by(|a, b| sort_fn(a, b).reverse());
    } else {
        md.sort_by(sort_fn);
    }
}

#[inline]
pub fn sorter(sort_method: SortMethod) -> fn(&Info, &Info) -> Ordering {
    match sort_method {
        SortMethod::Opened => sort_opened,
        SortMethod::Added => sort_added,
        SortMethod::Status => sort_status,
        SortMethod::Progress => sort_progress,
        SortMethod::Author => sort_author,
        SortMethod::Title => sort_title,
        SortMethod::Year => sort_year,
        SortMethod::Series => sort_series,
        SortMethod::Size => sort_size,
        SortMethod::Kind => sort_kind,
        SortMethod::Pages => sort_pages,
        SortMethod::FileName => sort_filename,
        SortMethod::FilePath => sort_filepath,
    }
}

pub fn sort_opened(i1: &Info, i2: &Info) -> Ordering {
    i1.reader.as_ref().map(|r1| r1.opened)
      .cmp(&i2.reader.as_ref().map(|r2| r2.opened))
}

pub fn sort_added(i1: &Info, i2: &Info) -> Ordering {
    i1.added.cmp(&i2.added)
}

pub fn sort_pages(i1: &Info, i2: &Info) -> Ordering {
    i1.reader.as_ref().map(|r1| r1.pages_count)
      .cmp(&i2.reader.as_ref().map(|r2| r2.pages_count))
}

// FIXME: 'Z'.cmp('É') equals Ordering::Less
pub fn sort_author(i1: &Info, i2: &Info) -> Ordering {
    i1.alphabetic_author().cmp(i2.alphabetic_author())
}

pub fn sort_title(i1: &Info, i2: &Info) -> Ordering {
    i1.alphabetic_title().cmp(i2.alphabetic_title())
}

pub fn sort_status(i1: &Info, i2: &Info) -> Ordering {
    match (i1.simple_status(), i2.simple_status()) {
        (SimpleStatus::Reading, SimpleStatus::Reading) |
        (SimpleStatus::Finished, SimpleStatus::Finished) => sort_opened(i1, i2),
        (SimpleStatus::New, SimpleStatus::New) => sort_added(i1, i2),
        (SimpleStatus::New, SimpleStatus::Finished) => Ordering::Greater,
        (SimpleStatus::Finished, SimpleStatus::New) => Ordering::Less,
        (SimpleStatus::New, SimpleStatus::Reading) => Ordering::Less,
        (SimpleStatus::Reading, SimpleStatus::New) => Ordering::Greater,
        (SimpleStatus::Finished, SimpleStatus::Reading) => Ordering::Less,
        (SimpleStatus::Reading, SimpleStatus::Finished) => Ordering::Greater,
    }
}

// Ordering: Finished < New < Reading.
pub fn sort_progress(i1: &Info, i2: &Info) -> Ordering {
    match (i1.status(), i2.status()) {
        (Status::Finished, Status::Finished) => Ordering::Equal,
        (Status::New, Status::New) => Ordering::Equal,
        (Status::New, Status::Finished) => Ordering::Greater,
        (Status::Finished, Status::New) => Ordering::Less,
        (Status::New, Status::Reading(..)) => Ordering::Less,
        (Status::Reading(..), Status::New) => Ordering::Greater,
        (Status::Finished, Status::Reading(..)) => Ordering::Less,
        (Status::Reading(..), Status::Finished) => Ordering::Greater,
        (Status::Reading(p1), Status::Reading(p2)) => p1.partial_cmp(&p2)
                                                        .unwrap_or(Ordering::Equal),
    }
}

pub fn sort_size(i1: &Info, i2: &Info) -> Ordering {
    i1.file.size.cmp(&i2.file.size)
}

pub fn sort_kind(i1: &Info, i2: &Info) -> Ordering {
    i1.file.kind.cmp(&i2.file.kind)
}

pub fn sort_year(i1: &Info, i2: &Info) -> Ordering {
    i1.year.cmp(&i2.year)
}

pub fn sort_series(i1: &Info, i2: &Info) -> Ordering {
    i1.series.cmp(&i2.series).then_with(|| {
        usize::from_str_radix(&i1.number, 10).ok()
              .zip(usize::from_str_radix(&i2.number, 10).ok())
              .map_or_else(|| i1.number.cmp(&i2.number), |(a, b)| a.cmp(&b))
    })
}

pub fn sort_filename(i1: &Info, i2: &Info) -> Ordering {
    i1.file.path.file_name().cmp(&i2.file.path.file_name())
}

pub fn sort_filepath(i1: &Info, i2: &Info) -> Ordering {
    i1.file.path.cmp(&i2.file.path)
}

lazy_static! {
    pub static ref TITLE_PREFIXES: FxHashMap<&'static str, Regex> = {
        let mut p = FxHashMap::default();
        p.insert("en", Regex::new(r"^(The|An?)\s").unwrap());
        p.insert("fr", Regex::new(r"^(Les?\s|La\s|L’|Une?\s|Des?\s|Du\s)").unwrap());
        p
    };
}

#[inline]
pub fn extract_metadata_from_document(prefix: &Path, info: &mut Info) {
    let path = prefix.join(&info.file.path);

    match info.file.kind.as_ref() {
        "epub" | "html" | "htm" => {
            match book::read_info(&path) {
                Ok(mut book) => {
                    info.title = book.title;
                    info.author = book.author;
                    info.year = book.year;
                    info.publisher = book.publisher;
                    if let Some((title, index)) = book.series {
                        info.series = title;
                        info.number = index;
                    }
                    info.language = book.language;
                    info.categories.append(&mut book.categories);
                },
                Err(e) => eprintln!("Can't open {}: {:#}.", info.file.path.display(), e),
            }
        },
        _ => {
                eprintln!("Don't know how to extract metadata from {}.", &info.file.kind);
        },
    }
}

#[cfg(test)]
mod query_tests {
    use super::make_query;

    #[test]
    fn vietnamese_and_literal() {
        let q = make_query("viet").unwrap();
        assert!(q.is_match("Tiếng Việt"));
        let q = make_query("duong").unwrap();
        assert!(q.is_match("con Đường"));
        let q = make_query("Đường").unwrap();
        assert!(q.is_match("CON ĐƯỜNG"));
        assert!(!q.is_match("con duong"));
        let q = make_query("tôi").unwrap();
        assert!(q.is_match("Tôi đi"));
        assert!(!q.is_match("tới") && !q.is_match("tối"));
        let q = make_query("(c++) [x]").unwrap();
        assert!(q.is_match("notes (C++) [x]"));
        assert!(make_query("  ").is_none());
        assert!(make_query("elan").unwrap().is_match("Élan"));
        assert!(make_query("Élan").unwrap().is_match("élan"));
    }
}

#[cfg(test)]
mod reader_info_tests {
    use super::ReaderInfo;

    // A book read before the fixed-layout settings (zoom, scroll and cropping, for PDFs) were
    // dropped: its metadata still loads, keeps what Titos uses, and forgets the rest.
    #[test]
    fn old_metadata_loads() {
        let json = r#"{
            "opened": "2026-12-01 20:15:00",
            "currentPage": 123456,
            "pagesCount": 987654,
            "finished": false,
            "dithered": false,
            "zoomMode": "fitToWidth",
            "scrollMode": "page",
            "pageOffset": [0, 120],
            "croppingMargins": {"top": 0.1, "right": 0.0, "bottom": 0.1, "left": 0.0},
            "screenMarginWidth": 3,
            "fontSize": 14.0,
            "bookmarks": [42]
        }"#;
        let r: ReaderInfo = serde_json::from_str(json).unwrap();
        assert_eq!(r.current_page, 123456);
        assert_eq!(r.font_size, Some(14.0));
        assert!(r.bookmarks.contains(&42));
        let saved = serde_json::to_string(&r).unwrap();
        for key in ["zoomMode", "scrollMode", "pageOffset", "croppingMargins", "screenMarginWidth"] {
            assert!(!saved.contains(key), "{} is still saved", key);
        }
    }
}
