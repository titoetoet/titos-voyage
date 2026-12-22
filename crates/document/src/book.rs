//! The narrow API the reader uses. A book is a run of positions laid out in pages; the engine
//! behind it (`crate::blitz`) can be replaced without the reader knowing.
//!
//! Positions are numbers that stay the same when the layout changes (font, size, margins…), so
//! they can be saved: reading position, bookmarks, highlights. For an EPUB, a position is the
//! start of a chapter (the sizes of the chapters before it, in bytes) plus a byte offset in the
//! chapter's source, the numbering the previous engine used, so that saved positions still hold.
//! A page is named by the position of its first word.

use std::collections::BTreeSet;
use std::path::Path;
use anyhow::Error;
use serde::{Serialize, Deserialize};
use crate::geom::{Boundary, CycleDir};
use crate::framebuffer::Pixmap;
use crate::config::LayoutConfig;

/// A position in a book (see the module's documentation).
pub type Pos = usize;

/// A word of a page, where it's drawn (in the page's pixels) and where it is in the book.
/// A word broken over two lines is two words, with the second one's position further on.
#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    pub rect: Boundary,
    pub pos: Pos,
}

/// A link on a page: where it points (as written in the book) and where it's drawn.
#[derive(Debug, Clone)]
pub struct Link {
    pub uri: String,
    pub rect: Boundary,
}

/// Where a table of contents entry or a link leads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Target {
    Pos(Pos),
    /// A path in the book with an optional fragment (`text/ch1.xhtml#note-3`).
    Uri(String),
}

/// An entry of a table of contents. `index` counts the entries in reading order (a parent before
/// its children), so that two entries can be compared.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub target: Target,
    pub index: usize,
    pub children: Vec<Chapter>,
}

/// What a book says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookInfo {
    pub title: String,
    pub author: String,
    pub year: String,
    pub publisher: String,
    /// The series and the book's number in it.
    pub series: Option<(String, String)>,
    pub language: String,
    pub categories: BTreeSet<String>,
}

pub trait Book: Send {
    /// What the book says about itself.
    fn info(&self) -> BookInfo;
    /// A `<meta name="key" content="…">` of an HTML book (the reader marks feed articles so).
    fn metadata(&self, key: &str) -> Option<String>;

    /// Lays the book out again with `cfg`. Positions don't change; pages do.
    /// With the layout it already has, nothing is laid out, but a chapter that couldn't be read
    /// is read again when next gone to: a reader calls this when it opens the book.
    fn set_layout(&mut self, cfg: &LayoutConfig);
    /// The size of a page in pixels.
    fn page_size(&self) -> (f32, f32);

    /// The position after the last one: progress is a position divided by this.
    fn end(&self) -> Pos;
    /// How many positions a page holds, for page numbers: measured on the pages laid out
    /// (they change with the font size, the margins…), or `BYTES_PER_PAGE`.
    fn bytes_per_page(&mut self) -> f64 {
        crate::BYTES_PER_PAGE
    }
    /// The page that holds `pos`.
    fn page_at(&mut self, pos: Pos) -> Option<Pos>;
    fn next_page(&mut self, page: Pos) -> Option<Pos>;
    fn previous_page(&mut self, page: Pos) -> Option<Pos>;
    /// Where `page` ends: the start of the next page of its chapter, or the end of the chapter
    /// (where the next one starts). Unlike `next_page`, it never lays out another chapter, so
    /// it's cheap for a page that is shown. `None` when the page itself can't be laid out.
    fn page_end(&mut self, page: Pos) -> Option<Pos>;
    /// The last call came back empty because something failed (a chapter that couldn't be
    /// read, the engine stopped), not because there was nothing there: not the end of the book.
    fn failed(&mut self) -> bool {
        false
    }

    /// The page drawn on a white pixmap of `page_size`, with 1 (gray) or 3 (RGB) samples.
    fn render_page(&mut self, page: Pos, samples: usize) -> Option<Pixmap>;
    /// Where the pictures are on a page (left as they are when the screen is inverted).
    fn page_images(&mut self, page: Pos) -> Vec<Boundary>;
    /// The picture `index` of `page` (in `page_images`' order): its path in the book and its
    /// file, to be shown on its own.
    fn page_picture(&mut self, _page: Pos, _index: usize) -> Option<(String, Vec<u8>)> {
        None
    }

    /// The words of a page in reading order: selection, highlights, Explain, search.
    fn page_words(&mut self, page: Pos) -> Vec<Word>;

    fn page_links(&mut self, page: Pos) -> Vec<Link>;
    /// Where a link of `page` leads, if it's in the book.
    fn follow_link(&mut self, page: Pos, uri: &str) -> Option<Pos>;
    /// The text of the footnote or endnote a link of `page` leads to, if it leads to one (see
    /// `blitz::notes`): the reader shows it over the page instead of jumping.
    fn note(&mut self, _page: Pos, _uri: &str) -> Option<String> {
        None
    }
    fn resolve(&mut self, target: &Target) -> Option<Pos>;
    /// The book's table of contents (empty when it has none).
    fn toc(&mut self) -> Vec<Chapter>;

    /// The picture the book names as its cover, to fit in `width`×`height`.
    fn cover(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap>;
    /// The cover, or else the first page made small (that needs the reader's fonts).
    fn thumbnail(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap>;
    /// Writes the book's source (an HTML document) to `path`.
    fn save(&self, path: &Path) -> Result<(), Error>;

    /// The entry of `toc` that `pos` is in, and how far into it `pos` is (0 to 1).
    fn chapter<'a>(&mut self, pos: Pos, toc: &'a [Chapter]) -> Option<(&'a Chapter, f32)> {
        let entries = self.resolved(toc);
        let end = self.end();
        entry_at(&entries, pos, end)
    }

    /// The entry before or after the one `pos` is in. Going back from inside an entry leads to
    /// the entry before it; the reader goes to the start of the current entry itself.
    fn chapter_relative<'a>(&mut self, pos: Pos, dir: CycleDir, toc: &'a [Chapter]) -> Option<&'a Chapter> {
        let entries = self.resolved(toc);
        entry_relative(&entries, pos, dir, || self.next_page(pos))
    }

    /// The entries of `toc` with their positions, in the book's order.
    fn resolved<'a>(&mut self, toc: &'a [Chapter]) -> Vec<(Pos, &'a Chapter)> {
        fn walk<'a, B: Book + ?Sized>(book: &mut B, toc: &'a [Chapter], out: &mut Vec<(Pos, &'a Chapter)>) {
            for entry in toc {
                if let Some(pos) = book.resolve(&entry.target) {
                    out.push((pos, entry));
                }
                walk(book, &entry.children, out);
            }
        }
        let mut entries = Vec::new();
        walk(self, toc, &mut entries);
        // Stable: an entry and its first child at the same position stay in that order, and the
        // child (the more precise one) is the one `chapter` finds.
        entries.sort_by_key(|(pos, _)| *pos);
        entries
    }
}

/// The entry of `entries` (sorted by position) that `pos` is in, and how far into it `pos` is
/// (0 to 1), the next entry or `end` closing it.
fn entry_at<T: Copy>(entries: &[(Pos, T)], pos: Pos, end: Pos) -> Option<(T, f32)> {
    let current = entries.iter().rposition(|(start, _)| *start <= pos)?;
    let start = entries[current].0;
    let end = entries[current + 1..].iter()
                                     .map(|(p, _)| *p)
                                     .find(|p| *p > start)
                                     .unwrap_or(end);
    let progress = if end > start { (pos - start) as f32 / (end - start) as f32 } else { 0.0 };
    Some((entries[current].1, progress.clamp(0.0, 1.0)))
}

/// The entry of `entries` (sorted by position) before or after the one `pos` is in. Forward,
/// the first one that starts on a page after `pos`'s (`next_page`).
fn entry_relative<T: Copy>(entries: &[(Pos, T)], pos: Pos, dir: CycleDir,
                           next_page: impl FnOnce() -> Option<Pos>) -> Option<T> {
    match dir {
        CycleDir::Next => {
            let next_page = next_page().unwrap_or(usize::MAX);
            entries.iter().find(|(start, _)| *start >= next_page).map(|(_, c)| *c)
        },
        CycleDir::Previous => {
            let current = entries.iter().rposition(|(start, _)| *start <= pos)?;
            let current_start = entries[current].0;
            entries.iter().rev().find(|(start, _)| *start < current_start).map(|(_, c)| *c)
        },
    }
}

/// A table of contents with its entries' positions, resolved once: resolving an entry that
/// points into a chapter (`Target::Uri`) is a round trip to the book's thread, which waits
/// while that thread lays out or renders a page. Positions don't change with the layout, so
/// it holds as long as the table of contents does.
#[derive(Debug, Clone, Default)]
pub struct ResolvedToc {
    pub chapters: Vec<Chapter>,
    /// The entries that resolve, in the book's order: position, `Chapter::index`, title.
    entries: Vec<(Pos, usize, String)>,
}

impl ResolvedToc {
    pub fn new(book: &mut dyn Book, chapters: Vec<Chapter>) -> ResolvedToc {
        ResolvedToc::with(chapters, |target| Some(book.resolve(target))).unwrap_or_default()
    }

    /// As `new`, with `resolve` asked for one entry at a time (`Book::resolve`): a thread that
    /// shares the book takes it for an entry, not for the whole table. `resolve` gives up
    /// with `None` (the table is no longer wanted), and so does this.
    pub fn with(chapters: Vec<Chapter>, mut resolve: impl FnMut(&Target) -> Option<Option<Pos>>) -> Option<ResolvedToc> {
        fn walk(toc: &[Chapter], resolve: &mut dyn FnMut(&Target) -> Option<Option<Pos>>,
                out: &mut Vec<(Pos, usize, String)>) -> Option<()> {
            for entry in toc {
                if let Some(pos) = resolve(&entry.target)? {
                    out.push((pos, entry.index, entry.title.clone()));
                }
                walk(&entry.children, resolve, out)?;
            }
            Some(())
        }
        let mut entries = Vec::new();
        walk(&chapters, &mut resolve, &mut entries)?;
        // Stable, as `Book::resolved`: of an entry and its first child at one position, the
        // child is the one `chapter` finds.
        entries.sort_by_key(|(pos, ..)| *pos);
        Some(ResolvedToc { chapters, entries })
    }

    fn keyed(&self) -> Vec<(Pos, usize)> {
        self.entries.iter().enumerate().map(|(i, e)| (e.0, i)).collect()
    }

    /// The entry `pos` is in (its index, title and position), and how far into it `pos` is.
    pub fn chapter(&self, pos: Pos, end: Pos) -> Option<(usize, &str, Pos, f32)> {
        let (i, progress) = entry_at(&self.keyed(), pos, end)?;
        let (start, index, ref title) = self.entries[i];
        Some((index, title.as_str(), start, progress))
    }

    /// The position of the entry before or after the one `pos` is in (see
    /// `Book::chapter_relative`).
    pub fn relative(&self, pos: Pos, dir: CycleDir, next_page: impl FnOnce() -> Option<Pos>) -> Option<Pos> {
        entry_relative(&self.keyed(), pos, dir, next_page).map(|i| self.entries[i].0)
    }

    /// The position of the entry with this `Chapter::index`.
    pub fn position(&self, index: usize) -> Option<Pos> {
        self.entries.iter().find(|e| e.1 == index).map(|e| e.0)
    }

    /// The positions and titles of the entries, in the book's order.
    pub fn entries(&self) -> impl Iterator<Item = (Pos, &str)> {
        self.entries.iter().map(|e| (e.0, e.2.as_str()))
    }
}

/// Opens an EPUB or HTML file.
pub fn open<P: AsRef<Path>>(path: P) -> Option<Box<dyn Book>> {
    crate::blitz::open(path.as_ref())
        .map_err(|e| eprintln!("{}: {:#}.", path.as_ref().display(), e))
        .ok()
}

/// A book made of one HTML document in memory (feed articles, the reader's own pages).
pub fn from_html(html: &str) -> Box<dyn Book> {
    crate::blitz::from_html(html)
}

/// What an EPUB or HTML file says about itself, without laying it out.
pub fn read_info<P: AsRef<Path>>(path: P) -> Result<BookInfo, Error> {
    crate::blitz::read_info(path.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_around_a_position() {
        let entries = [(0, 'a'), (100, 'b'), (100, 'c'), (300, 'd')];
        assert_eq!(entry_at(&entries, 50, 400), Some(('a', 0.5)));
        // Two entries at one position: the later (the more precise) one.
        assert_eq!(entry_at(&entries, 200, 400), Some(('c', 0.5)));
        assert_eq!(entry_at(&entries, 350, 400), Some(('d', 0.5)));
        assert_eq!(entry_at(&entries[1..], 50, 400), None);
        assert_eq!(entry_relative(&entries, 150, CycleDir::Next, || Some(250)), Some('d'));
        assert_eq!(entry_relative(&entries, 150, CycleDir::Previous, || None), Some('a'));
        assert_eq!(entry_relative(&entries, 50, CycleDir::Previous, || None), None);
        assert_eq!(entry_relative(&entries, 350, CycleDir::Next, || None), None);
    }

    #[test]
    fn table_of_contents_resolved_entry_by_entry() {
        let entry = |title: &str, pos: Pos, index: usize, children: Vec<Chapter>| Chapter {
            title: title.to_string(), target: Target::Pos(pos), index, children,
        };
        let chapters = vec![entry("One", 0, 1, vec![entry("One A", 0, 2, Vec::new()), entry("Gone", 7, 3, Vec::new())]),
                            entry("Two", 300, 4, Vec::new())];
        let mut asked = 0;
        let toc = ResolvedToc::with(chapters.clone(), |target| {
            asked += 1;
            // An entry that leads nowhere is left out.
            Some(match target { Target::Pos(7) => None, Target::Pos(p) => Some(*p), _ => None })
        }).unwrap();
        assert_eq!(asked, 4);
        assert_eq!(toc.entries().collect::<Vec<_>>(), vec![(0, "One"), (0, "One A"), (300, "Two")]);
        assert_eq!(toc.chapter(150, 400).map(|(index, title, ..)| (index, title)), Some((2, "One A")));
        assert_eq!(toc.position(4), Some(300));
        // Given up on the way: no table.
        assert!(ResolvedToc::with(chapters, |_| None).is_none());
    }
}
