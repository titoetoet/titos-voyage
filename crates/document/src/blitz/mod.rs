//! The engine behind `Book`: rbook reads the EPUB, Blitz (Stylo, Taffy, Parley) lays each chapter
//! out at the page's width, `chapter` cuts it into pages, `paint` paints them.
//!
//! Blitz's documents can't move between threads, and the reader uses its book from several
//! (laying the next page out ahead, searching, preparing the book to open). So each book has a
//! thread of its own that holds the laid out chapters (`Engine`); `BlitzBook`, the `Book` the
//! reader holds, sends it what to do and waits for the answer.

mod chapter;
mod hyphens;
mod notes;
mod paint;
mod resources;
mod source;
mod style;

pub use self::style::{family_names, reload_fonts};

use std::fs::File;
use std::path::Path;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, mpsc};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use anyhow::{Error, format_err};
use blitz_dom::FontContext;
use fxhash::{FxHashMap, FxHashSet};
use rbook::Epub;
use crate::book::{Book, BookInfo, Chapter as TocEntry, Link, Pos, Target, Word};
use crate::config::LayoutConfig;
use crate::framebuffer::Pixmap;
use crate::geom::Boundary;
use crate::image::Image;
use self::chapter::{Chapter, ChapterSource};
use self::paint::Glyphs;
use self::resources::{Files, join, percent_decode};
use self::source::Source;

/// Chapters kept laid out: the current one and its neighbors.
const CHAPTERS_KEPT: usize = 3;
/// The next chapter is laid out, while the book has nothing else to do, from this many pages
/// before the end of the one read (a chapter takes up to 1.5 s on the Kindle).
const PAGES_AHEAD: usize = 3;
/// Shown in place of a chapter that can't be read or laid out, as a chapter of one page: the
/// pages before and after it are still reached by turning pages, and a jump into it lands
/// on something that says why there's nothing to read.
const UNSHOWN_CHAPTER: &str = "<html><body><p style=\"text-align: center; margin-top: 30%\">\
                               This chapter can't be shown.</p></body></html>";
/// Stylo can recurse deeply on nested markup.
const STACK_SIZE: usize = 8 << 20;

/// A part of the book laid out on its own (an EPUB's spine item).
#[derive(Debug, Clone)]
struct Item {
    /// In the book, `/` separated, without a leading `/`.
    path: String,
    start: Pos,
    size: usize,
    xml: bool,
}

/// What a book is made of, before any layout (can move to the book's thread).
struct Contents {
    files: Files,
    items: Vec<Item>,
    /// The text of a book of one document in memory.
    text: Option<Arc<String>>,
}

impl Contents {
    fn end(&self) -> Pos {
        self.items.last().map_or(0, |it| it.start + it.size)
    }
}

pub fn open(path: &Path) -> Result<Box<dyn Book>, Error> {
    let kind = crate::file_kind(path).unwrap_or_default();
    let contents = match kind.as_str() {
        "epub" => epub_contents(path)?,
        "html" | "htm" | "xhtml" => {
            let text = std::fs::read_to_string(path)?;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            Contents {
                files: Files::Dir(dir),
                items: vec![Item { path: name, start: 0, size: text.len(), xml: kind == "xhtml" }],
                text: Some(Arc::new(text)),
            }
        },
        _ => return Err(format_err!("not a book: {}", kind)),
    };
    let info = read_info_of(&contents);
    Ok(Box::new(BlitzBook::start(contents, info)))
}

pub fn from_html(html: &str) -> Box<dyn Book> {
    // Its style sheets (`css/toc.css`…) are the reader's own, next to it.
    let files = std::env::current_dir().map(Files::Dir).unwrap_or(Files::None);
    let contents = Contents {
        files,
        items: vec![Item { path: String::new(), start: 0, size: html.len().max(1), xml: false }],
        text: Some(Arc::new(html.to_string())),
    };
    let info = read_info_of(&contents);
    Box::new(BlitzBook::start(contents, info))
}

pub fn read_info(path: &Path) -> Result<BookInfo, Error> {
    let kind = crate::file_kind(path).unwrap_or_default();
    let contents = match kind.as_str() {
        "epub" => {
            let epub = Epub::options().skip_toc(true).skip_spine(true).open(path)
                                      .map_err(|e| format_err!("{}", e))?;
            Contents { files: Files::Epub(Arc::new(epub)), items: Vec::new(), text: None }
        },
        "html" | "htm" | "xhtml" => {
            Contents { files: Files::None, items: Vec::new(), text: Some(Arc::new(std::fs::read_to_string(path)?)) }
        },
        _ => return Err(format_err!("not a book: {}", kind)),
    };
    Ok(read_info_of(&contents))
}

fn epub_contents(path: &Path) -> Result<Contents, Error> {
    let epub = Epub::open(path).map_err(|e| format_err!("{}", e))?;
    // Sizes from the archive's directory, without inflating the chapters: the same numbers the
    // positions were made of before (`crate::book`).
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut items = Vec::new();
    let mut start = 0;
    for entry in epub.spine().iter() {
        let Some(manifest) = entry.manifest_entry() else { continue };
        let href = manifest.href().decode().into_owned();
        let name = href.trim_start_matches('/').to_string();
        let Ok(size) = archive.by_name(&name).map(|f| f.size() as usize) else {
            eprintln!("Can't find '{}' in the book.", name);
            continue;
        };
        let media = manifest.media_type();
        let xml = media.contains("xhtml") || media.contains("xml")
                  || name.ends_with(".xhtml") || name.ends_with(".xml");
        items.push(Item { path: name, start, size, xml });
        start += size;
    }
    if items.is_empty() {
        return Err(format_err!("the spine is empty"));
    }
    Ok(Contents { files: Files::Epub(Arc::new(epub)), items, text: None })
}

fn read_info_of(contents: &Contents) -> BookInfo {
    let mut info = BookInfo::default();
    match (&contents.files, &contents.text) {
        (Files::Epub(epub), _) => {
            let md = epub.metadata();
            info.title = md.title().map(|t| t.value().to_string()).unwrap_or_default();
            info.author = md.creators().map(|c| c.value().to_string()).collect::<Vec<_>>().join(", ");
            info.publisher = md.publishers().next().map(|p| p.value().to_string()).unwrap_or_default();
            info.language = md.language().map(|l| l.value().to_string()).unwrap_or_default();
            info.year = md.published().map(|d| d.date().year().to_string()).unwrap_or_default();
            info.categories = md.tags().map(|t| t.value().to_string()).collect();
            let series = md.by_property("calibre:series").next().map(|m| m.value().to_string())
                .or_else(|| md.by_property("belongs-to-collection").next().map(|m| m.value().to_string()));
            if let Some(series) = series {
                let index = md.by_property("calibre:series_index").next().map(|m| m.value().to_string())
                    .or_else(|| md.by_property("group-position").next().map(|m| m.value().to_string()))
                    .unwrap_or_default();
                info.series = Some((series, index));
            }
        },
        (_, Some(text)) => {
            let source = Source::scan(text);
            info.author = source.metas.get("author").cloned().unwrap_or_default();
            info.title = html_title(text).unwrap_or_default();
            info.language = html_lang(text).unwrap_or_default();
        },
        _ => (),
    }
    info
}

fn html_title(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let start = start + lower[start..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let source = Source::scan(&text[start..end]);
    Some(source.runs.iter().map(|r| r.text.as_str()).collect::<String>().trim().to_string())
}

// The `lang` of the `<html>` tag. Read from pages of the web: the value may be unquoted, in
// quotes of another kind (curly: several bytes), or missing.
fn html_lang(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let tag = lower.find("<html")?;
    let end = tag + lower[tag..].find('>')?;
    // `to_ascii_lowercase` keeps every byte's place: `text` is cut where `lower` was searched.
    let at = tag + lower[tag..end].find(" lang=")? + 6;
    let value = &text[at..end];
    let value = match value.chars().next()? {
        quote @ ('"' | '\'') => {
            let value = &value[1..];
            &value[..value.find(quote)?]
        },
        _ => value.split(|c: char| c.is_whitespace() || c == '/').next()?,
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

type Job = Box<dyn FnOnce(&mut Engine) + Send>;

pub struct BlitzBook {
    jobs: mpsc::Sender<Job>,
    info: BookInfo,
    metas: FxHashMap<String, String>,
    end: Pos,
    cfg: LayoutConfig,
    text: Option<Arc<String>>,
    /// The last call failed (see `Book::failed`).
    failed: Arc<AtomicBool>,
}

impl BlitzBook {
    fn start(contents: Contents, info: BookInfo) -> BlitzBook {
        let (jobs, rx) = mpsc::channel::<Job>();
        let end = contents.end();
        let text = contents.text.clone();
        let metas = text.as_ref().map(|t| Source::scan(t).metas).unwrap_or_default();
        let language = info.language.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let engine_failed = failed.clone();
        thread::Builder::new().name("book".to_string()).stack_size(STACK_SIZE).spawn(move || {
            let mut engine = Engine::new(contents, language, engine_failed);
            let run = |engine: &mut Engine, job: Job| {
                if catch_unwind(AssertUnwindSafe(|| job(engine))).is_err() {
                    eprintln!("The book's engine panicked: its chapters are laid out again.");
                    engine.failed.store(true, Ordering::Relaxed);
                    engine.chapters.clear();
                }
            };
            loop {
                let job = match rx.try_recv() {
                    Ok(job) => job,
                    Err(mpsc::TryRecvError::Empty) => {
                        // Nothing asked: the time to lay out the next chapter, if it's near.
                        if let Some(index) = engine.chapter_ahead() {
                            run(&mut engine, Box::new(move |engine: &mut Engine| { engine.chapter(index); }));
                            continue;
                        }
                        match rx.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        }
                    },
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                run(&mut engine, job);
            }
        }).expect("can't start the book's thread");
        BlitzBook { jobs, info, metas, end, cfg: LayoutConfig::default(), text, failed }
    }

    /// Runs `f` on the book's thread and waits for it. `None` when the thread is gone or `f`
    /// panicked: then `failed` says so.
    fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut Engine) -> R + Send + 'static) -> Option<R> {
        self.failed.store(false, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        let result = self.jobs.send(Box::new(move |engine: &mut Engine| { tx.send(f(engine)).ok(); })).ok()
                         .and_then(|()| rx.recv().ok());
        if result.is_none() {
            self.failed.store(true, Ordering::Relaxed);
        }
        result
    }
}

impl Book for BlitzBook {
    fn info(&self) -> BookInfo {
        self.info.clone()
    }

    fn metadata(&self, key: &str) -> Option<String> {
        self.metas.get(key).cloned()
    }

    fn set_layout(&mut self, cfg: &LayoutConfig) {
        self.cfg = cfg.clone();
        let cfg = cfg.clone();
        self.call(move |e| e.set_layout(cfg));
    }

    fn page_size(&self) -> (f32, f32) {
        (self.cfg.width as f32, self.cfg.height as f32)
    }

    fn end(&self) -> Pos {
        self.end
    }

    fn bytes_per_page(&mut self) -> f64 {
        self.call(|e| e.bytes_per_page()).flatten().unwrap_or(crate::BYTES_PER_PAGE)
    }

    fn page_at(&mut self, pos: Pos) -> Option<Pos> {
        self.call(move |e| e.page_at(pos)).flatten()
    }

    fn next_page(&mut self, page: Pos) -> Option<Pos> {
        self.call(move |e| e.next_page(page)).flatten()
    }

    fn previous_page(&mut self, page: Pos) -> Option<Pos> {
        self.call(move |e| e.previous_page(page)).flatten()
    }

    fn page_end(&mut self, page: Pos) -> Option<Pos> {
        self.call(move |e| e.page_end(page)).flatten()
    }

    fn failed(&mut self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn render_page(&mut self, page: Pos, samples: usize) -> Option<Pixmap> {
        self.call(move |e| e.render(page, samples)).flatten()
    }

    fn page_images(&mut self, page: Pos) -> Vec<Boundary> {
        self.call(move |e| e.with_page(page, |c, i| c.images(i))).flatten().unwrap_or_default()
    }

    fn page_words(&mut self, page: Pos) -> Vec<Word> {
        self.call(move |e| e.with_page(page, |c, i| c.words(i))).flatten().unwrap_or_default()
    }

    fn page_links(&mut self, page: Pos) -> Vec<Link> {
        self.call(move |e| e.with_page(page, |c, i| c.links(i))).flatten().unwrap_or_default()
    }

    fn follow_link(&mut self, page: Pos, uri: &str) -> Option<Pos> {
        let uri = uri.to_string();
        self.call(move |e| e.follow_link(page, &uri)).flatten()
    }

    fn note(&mut self, page: Pos, uri: &str) -> Option<String> {
        let uri = uri.to_string();
        self.call(move |e| e.note(page, &uri)).flatten()
    }

    fn page_picture(&mut self, page: Pos, index: usize) -> Option<(String, Vec<u8>)> {
        self.call(move |e| {
            let path = e.with_page(page, |c, i| c.picture_path(i, index)).flatten()?;
            let bytes = e.contents.files.read(&path)?;
            Some((path, bytes))
        }).flatten()
    }

    fn resolve(&mut self, target: &Target) -> Option<Pos> {
        match target {
            Target::Pos(pos) => Some(*pos),
            Target::Uri(uri) => {
                let uri = uri.clone();
                self.call(move |e| e.resolve_uri(&uri)).flatten()
            },
        }
    }

    fn toc(&mut self) -> Vec<TocEntry> {
        self.call(|e| e.toc()).unwrap_or_default()
    }

    fn cover(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap> {
        self.call(move |e| e.cover_image(width, height, samples)).flatten()
    }

    fn thumbnail(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap> {
        self.call(move |e| e.cover_image(width, height, samples).or_else(|| e.first_page(width, height, samples))).flatten()
    }

    fn save(&self, path: &Path) -> Result<(), Error> {
        let text = self.text.as_ref().ok_or_else(|| format_err!("this book can't be saved"))?;
        std::fs::write(path, text.as_bytes()).map_err(Into::into)
    }
}

struct Engine {
    contents: Contents,
    /// The book's, for its chapters that don't say (hyphenation).
    language: String,
    cfg: LayoutConfig,
    fonts: Option<FontContext>,
    /// Least recently used first.
    chapters: Vec<Chapter>,
    /// The items that couldn't be laid out with this layout (a panic): `UNSHOWN_CHAPTER`
    /// stands for them, without another try at each page turn (a layout takes seconds on the
    /// Kindle, and would panic again).
    unshown: FxHashSet<usize>,
    /// The items whose source couldn't be read: `UNSHOWN_CHAPTER` stands for them too, but
    /// not for good. The storage may have been away for a moment (`/mnt/us` while the USB
    /// drive was on), and the engine outlives the reader (the prepared slot): they are read
    /// again each time their page is rendered (the reader coming to it: `render`), and when
    /// a reader opens or closes the book (`set_layout`).
    unread: FxHashSet<usize>,
    ids: FxHashMap<usize, Arc<FxHashMap<String, usize>>>,
    toc: Option<Vec<TocEntry>>,
    /// The glyphs drawn so far, kept from page to page.
    glyphs: Glyphs,
    /// The chapter (item) and page last rendered.
    reading: Option<(usize, usize)>,
    /// Shared with `BlitzBook`: set when a chapter can't be read or a job panicked.
    failed: Arc<AtomicBool>,
}

impl Engine {
    fn new(contents: Contents, language: String, failed: Arc<AtomicBool>) -> Engine {
        Engine {
            contents,
            language,
            cfg: LayoutConfig::default(),
            fonts: None,
            chapters: Vec::new(),
            unshown: FxHashSet::default(),
            unread: FxHashSet::default(),
            ids: FxHashMap::default(),
            toc: None,
            glyphs: Glyphs::default(),
            reading: None,
            failed,
        }
    }

    fn set_layout(&mut self, cfg: LayoutConfig) {
        // A reader opening or closing the book, or giving it another look: what couldn't be
        // read gets another try, its stand-in forgotten.
        if !self.unread.is_empty() {
            let unread = std::mem::take(&mut self.unread);
            self.chapters.retain(|c| !unread.contains(&c.index));
        }
        if cfg == self.cfg {
            return;
        }
        self.glyphs.embolden = cfg.embolden;
        // Heavier or lighter glyphs: the pages are only painted again.
        if (LayoutConfig { embolden: self.cfg.embolden, ..cfg.clone() }) == self.cfg {
            self.cfg = cfg;
            return;
        }
        if cfg.font_family != self.cfg.font_family || cfg.font_path != self.cfg.font_path {
            self.fonts = None;
        }
        self.cfg = cfg;
        self.chapters.clear();
        // Another layout, another try.
        self.unshown.clear();
    }

    fn source_text(&self, index: usize) -> Option<Arc<String>> {
        if let Some(text) = &self.contents.text {
            return Some(text.clone());
        }
        let item = &self.contents.items[index];
        let bytes = self.contents.files.read(&item.path)?;
        Some(Arc::new(String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// Whether `UNSHOWN_CHAPTER` stands for item `index`.
    fn stands_in(&self, index: usize) -> bool {
        self.unshown.contains(&index) || self.unread.contains(&index)
    }

    /// The item `pos` is in.
    fn item_at(&self, pos: Pos) -> Option<usize> {
        if pos >= self.contents.end() {
            return None;
        }
        Some(self.contents.items.partition_point(|it| it.start <= pos).saturating_sub(1))
    }

    /// The chapter of item `index`, laid out.
    fn chapter(&mut self, index: usize) -> Option<&mut Chapter> {
        if let Some(i) = self.chapters.iter().position(|c| c.index == index) {
            let chapter = self.chapters.remove(i);
            self.chapters.push(chapter);
            return self.chapters.last_mut();
        }
        if self.cfg.width == 0 || self.cfg.height == 0 || index >= self.contents.items.len() {
            return None;
        }
        let cfg = self.cfg.clone();
        let fonts = self.fonts.get_or_insert_with(|| style::font_context(&cfg)).clone();
        let item = self.contents.items[index].clone();
        let path = if self.contents.text.is_some() && matches!(self.contents.files, Files::None) {
            None
        } else {
            Some(item.path.as_str())
        };
        let lay_out = |text: &str, path: Option<&str>, xml: bool| {
            let source = ChapterSource { index, start: item.start, text, path, xml, language: &self.language };
            // A panic is this chapter's alone: the others are kept.
            catch_unwind(AssertUnwindSafe(|| Chapter::lay_out(source, &cfg, &fonts, &self.contents.files))).ok()
        };
        let chapter = if self.unshown.contains(&index) {
            None
        } else {
            match self.source_text(index) {
                Some(text) => {
                    let chapter = lay_out(&text, path, item.xml);
                    if chapter.is_none() {
                        eprintln!("The book's item {} ({}) can't be laid out.", index, item.path);
                        self.unshown.insert(index);
                    }
                    chapter
                },
                // Not remembered as `unshown` is: the next try may read it.
                None => {
                    eprintln!("Can't read the book's item {} ({}).", index, item.path);
                    self.unread.insert(index);
                    None
                },
            }
        };
        let chapter = match chapter.or_else(|| lay_out(UNSHOWN_CHAPTER, None, false)) {
            Some(chapter) => chapter,
            None => {
                self.failed.store(true, Ordering::Relaxed);
                return None;
            },
        };
        if self.chapters.len() >= CHAPTERS_KEPT {
            self.chapters.remove(0);
        }
        self.chapters.push(chapter);
        self.chapters.last_mut()
    }

    fn with_page<R>(&mut self, page: Pos, f: impl FnOnce(&mut Chapter, usize) -> R) -> Option<R> {
        let index = self.item_at(page)?;
        let chapter = self.chapter(index)?;
        if chapter.pages.is_empty() {
            return None;
        }
        let i = chapter.page_index(page);
        Some(f(chapter, i))
    }

    fn render(&mut self, page: Pos, samples: usize) -> Option<Pixmap> {
        // The page that stands for an item that couldn't be read is about to be shown: if
        // the item can be read now, it's laid out instead (`page` is its first page then).
        // Only here: between two renders the book's pages stay what the reader was told.
        if let Some(index) = self.item_at(page).filter(|index| self.unread.contains(index)) {
            if self.source_text(index).is_some() {
                self.unread.remove(&index);
                self.chapters.retain(|c| c.index != index);
            }
        }
        let mut glyphs = std::mem::take(&mut self.glyphs);
        let pixmap = self.with_page(page, |c, i| {
            let pixmap = c.render(i, samples, &mut glyphs);
            (pixmap, (c.index, i))
        });
        self.glyphs = glyphs;
        let (pixmap, reading) = pixmap?;
        self.reading = Some(reading);
        Some(pixmap)
    }

    /// The chapter to lay out ahead of time: the next one with pages, when the page last
    /// rendered is among the last of its chapter and that one isn't laid out yet. Once.
    fn chapter_ahead(&mut self) -> Option<usize> {
        let (index, page) = self.reading?;
        let chapter = self.chapters.iter().find(|c| c.index == index)?;
        if page + PAGES_AHEAD < chapter.pages.len() {
            return None;
        }
        self.reading = None;
        let next = index + 1;
        if next >= self.contents.items.len() || self.chapters.iter().any(|c| c.index == next) {
            return None;
        }
        Some(next)
    }

    fn page_at(&mut self, pos: Pos) -> Option<Pos> {
        self.with_page(pos, |c, i| c.pages[i].pos)
    }

    /// Positions per page over the chapters laid out with the current layout.
    fn bytes_per_page(&self) -> Option<f64> {
        let (mut bytes, mut pages) = (0usize, 0usize);
        // Not the stand-ins of the chapters that can't be shown: one page, whatever their size.
        for c in self.chapters.iter().filter(|c| !c.pages.is_empty() && !self.stands_in(c.index)) {
            let end = self.contents.items.get(c.index + 1).map_or(self.contents.end(), |it| it.start);
            bytes += end.saturating_sub(c.start);
            pages += c.pages.len();
        }
        (pages > 0 && bytes > 0).then(|| bytes as f64 / pages as f64)
    }

    fn next_page(&mut self, page: Pos) -> Option<Pos> {
        let index = self.item_at(page)?;
        let chapter = self.chapter(index)?;
        let i = chapter.page_index(page);
        if i + 1 < chapter.pages.len() {
            return Some(chapter.pages[i + 1].pos);
        }
        (index + 1..self.contents.items.len())
            .find_map(|j| self.chapter(j).and_then(|c| c.pages.first().map(|p| p.pos)))
    }

    fn previous_page(&mut self, page: Pos) -> Option<Pos> {
        let index = self.item_at(page)?;
        let chapter = self.chapter(index)?;
        let i = chapter.page_index(page);
        if i > 0 {
            return Some(chapter.pages[i - 1].pos);
        }
        (0..index).rev()
            .find_map(|j| self.chapter(j).and_then(|c| c.pages.last().map(|p| p.pos)))
    }

    /// Where `page` ends (`Book::page_end`): only its own chapter is laid out.
    fn page_end(&mut self, page: Pos) -> Option<Pos> {
        let index = self.item_at(page)?;
        let chapter_end = self.contents.items.get(index + 1).map_or(self.contents.end(), |it| it.start);
        self.with_page(page, |c, i| c.pages.get(i + 1).map_or(chapter_end, |p| p.pos))
    }

    fn ids(&mut self, index: usize) -> Option<Arc<FxHashMap<String, usize>>> {
        if let Some(ids) = self.ids.get(&index) {
            return Some(ids.clone());
        }
        let text = self.source_text(index)?;
        let ids = Arc::new(Source::scan(&text).ids);
        self.ids.insert(index, ids.clone());
        Some(ids)
    }

    /// The item of a path in the book.
    fn item_of(&self, path: &str) -> Option<usize> {
        let path = percent_decode(path);
        let path = path.trim_start_matches('/');
        if path.is_empty() && self.contents.items.len() == 1 {
            return Some(0);
        }
        self.contents.items.iter().position(|it| it.path == path)
            .or_else(|| self.contents.items.iter().position(|it| it.path.ends_with(path) && !path.is_empty()))
    }

    /// A path in the book with an optional fragment, as a position.
    fn resolve_uri(&mut self, uri: &str) -> Option<Pos> {
        let (path, fragment) = match uri.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (uri, None),
        };
        let index = self.item_of(path)?;
        let start = self.contents.items[index].start;
        match fragment.filter(|f| !f.is_empty()) {
            // A chapter that can't be read: its start (where its stand-in page is).
            Some(fragment) => {
                let offset = self.ids(index).and_then(|ids| ids.get(&percent_decode(fragment)).copied());
                Some(start + offset.unwrap_or(0))
            },
            None => Some(start),
        }
    }

    fn follow_link(&mut self, page: Pos, uri: &str) -> Option<Pos> {
        let target = self.link_target(page, uri)?;
        self.resolve_uri(&target)
    }

    /// The text of the note a link of `page` leads to (`notes`).
    fn note(&mut self, page: Pos, uri: &str) -> Option<String> {
        let target = self.link_target(page, uri)?;
        let (path, fragment) = target.split_once('#')?;
        let index = self.item_of(path)?;
        let offset = *self.ids(index)?.get(&percent_decode(fragment))?;
        let here = self.source_text(self.item_at(page)?)?;
        let hint = notes::link_hint(&here, uri);
        let source = self.source_text(index)?;
        notes::note_text(&source, offset, &hint)
    }

    /// Where a link of `page` leads, as a path in the book with an optional fragment (`None`
    /// for a link out of the book).
    fn link_target(&mut self, page: Pos, uri: &str) -> Option<String> {
        let scheme = uri.find(':').filter(|&i| !uri[..i].contains('/') && !uri[..i].contains('#'));
        if scheme.is_some() {
            return None;
        }
        let index = self.item_at(page)?;
        let base = self.contents.items[index].path.clone();
        let target = match uri.strip_prefix('#') {
            Some(fragment) => format!("{}#{}", base, fragment),
            None => {
                let (path, fragment) = uri.split_once('#').map_or((uri, None), |(p, f)| (p, Some(f)));
                let joined = join(&base, &percent_decode(path));
                match fragment {
                    Some(f) => format!("{}#{}", joined, f),
                    None => joined,
                }
            },
        };
        Some(target)
    }

    fn toc(&mut self) -> Vec<TocEntry> {
        if let Some(toc) = &self.toc {
            return toc.clone();
        }
        let mut entries = Vec::new();
        if let Files::Epub(epub) = &self.contents.files {
            fn walk(entry: rbook::epub::toc::EpubTocEntry, index: &mut usize) -> Vec<TocEntry> {
                let mut out = Vec::new();
                for child in entry.iter() {
                    *index += 1;
                    let current = *index;
                    let target = child.href().map(|h| h.decode().trim_start_matches('/').to_string())
                                      .unwrap_or_default();
                    out.push(TocEntry {
                        title: child.label().trim().to_string(),
                        target: Target::Uri(target),
                        index: current,
                        children: walk(child, index),
                    });
                }
                out
            }
            if let Some(root) = epub.toc().contents() {
                entries = walk(root, &mut 0);
            }
        }
        self.toc = Some(entries.clone());
        entries
    }

    // The picture the EPUB names as its cover.
    fn cover_image(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap> {
        let Files::Epub(epub) = &self.contents.files else { return None };
        let entry = epub.manifest().cover_image()?;
        let path = entry.href().decode().into_owned();
        let bytes = entry.read_bytes().ok()?;
        let image = Image::from_memory(&path, &bytes)?;
        let (w, h) = image.dims();
        let scale = (width as f32 / w).min(height as f32 / h);
        image.pixmap(scale, samples)
    }

    // The first page, made small: laid out at three times the size asked (a page of a
    // readable size), then scaled down.
    fn first_page(&mut self, width: u32, height: u32, samples: usize) -> Option<Pixmap> {
        if self.cfg.width == 0 || self.cfg.height == 0 {
            self.set_layout(LayoutConfig { width: 3 * width, height: 3 * height, ..Default::default() });
        }
        let page = self.page_at(0)?;
        // Not the stand-in of a first chapter that can't be shown: no thumbnail then.
        if self.item_at(page).is_some_and(|index| self.stands_in(index)) {
            return None;
        }
        let full = self.render(page, samples)?;
        let scale = (width as f32 / full.width as f32).min(height as f32 / full.height as f32).min(1.0);
        let (w, h) = (((full.width as f32 * scale).round() as u32).max(1), ((full.height as f32 * scale).round() as u32).max(1));
        let filter = image::imageops::FilterType::Triangle;
        let data = if samples >= 3 {
            image::imageops::resize(&image::RgbImage::from_raw(full.width, full.height, full.data)?, w, h, filter).into_raw()
        } else {
            image::imageops::resize(&image::GrayImage::from_raw(full.width, full.height, full.data)?, w, h, filter).into_raw()
        };
        let mut pixmap = Pixmap::new(w, h, samples);
        pixmap.data = data;
        Some(pixmap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_languages() {
        assert_eq!(html_lang("<html lang=\"en-GB\"><body>").as_deref(), Some("en-GB"));
        assert_eq!(html_lang("<!DOCTYPE html><HTML class=x LANG='vi'>").as_deref(), Some("vi"));
        // Unquoted: to the next attribute, or to the end of the tag.
        assert_eq!(html_lang("<html lang=fr dir=ltr>").as_deref(), Some("fr"));
        assert_eq!(html_lang("<html lang=de>").as_deref(), Some("de"));
        assert_eq!(html_lang("<html lang=de/>").as_deref(), Some("de"));
        // Curly quotes (it panicked: the slice started inside the quote's bytes).
        assert_eq!(html_lang("<html lang=\u{201C}en\u{201D}>").as_deref(), Some("\u{201C}en\u{201D}"));
        assert_eq!(html_lang("<html lang=\u{E9}>").as_deref(), Some("\u{E9}"));
        // Missing, empty, cut short.
        assert_eq!(html_lang("<html><body lang=\"en\">"), None);
        assert_eq!(html_lang("<html lang=>"), None);
        assert_eq!(html_lang("<html lang=\"\">"), None);
        assert_eq!(html_lang("<html lang=\"en>"), None);
        assert_eq!(html_lang("<html lang="), None);
        assert_eq!(html_lang("no markup"), None);
    }
}
