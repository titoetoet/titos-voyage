// The `Book` API on a generated EPUB: pages, positions (byte offsets in the source), words,
// links, table of contents, rendering. Fonts are looked up in `fonts/`, so the tests run from
// the repository's `assets/`.

use std::fs::File;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Once;
use document::book::{self, Book, Target};
use document::LayoutConfig;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn in_assets() {
    static CD: Once = Once::new();
    CD.call_once(|| {
        if Path::new("fonts").is_dir() {
            return;
        }
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        std::env::set_current_dir(assets).unwrap();
    });
}

fn chapter_1() -> String {
    let mut body = String::from("<h1 id=\"start\">Chapter one</h1>\n<p>Alpha caf&eacute; &amp; \
                                 <a href=\"ch2.xhtml#target\">the link</a>.</p>\n\
                                 <p><img src=\"../images/black.png\" alt=\"\"/></p>\n");
    for i in 0..60 {
        body.push_str(&format!("<p>Paragraph {} of the first chapter, long enough to wrap over a few lines \
                                of the page so that the chapter needs several pages.</p>\n", i));
    }
    xhtml("One", &body)
}

fn chapter_2() -> String {
    xhtml("Two", "<h1>Chapter two</h1>\n<p>Before.</p>\n<p id=\"target\">Omega is here.</p>\n")
}

fn xhtml(title: &str, body: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html>\n\
             <html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{}</title></head>\n<body>\n{}</body></html>\n",
            title, body)
}

fn make_epub(path: &Path) {
    write_epub(path, &[("ch1", chapter_1()), ("ch2", chapter_2())]);
}

/// An EPUB of `chapters` (name, XHTML) in `OEBPS/text/`, with a nav for the first two and an
/// 80×40 black picture at `OEBPS/images/black.png`.
fn write_epub(path: &Path, chapters: &[(&str, String)]) {
    write_epub_as(path, chapters, false);
}

/// `stored`: the chapters aren't compressed, so that a test can damage one (`damage`).
fn write_epub_as(path: &Path, chapters: &[(&str, String)], stored_chapters: bool) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default();
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    zip.start_file("META-INF/container.xml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#).unwrap();
    zip.start_file("OEBPS/content.opf", deflated).unwrap();
    let items: String = chapters.iter().map(|(n, _)| format!(
        "    <item id=\"{n}\" href=\"text/{n}.xhtml\" media-type=\"application/xhtml+xml\"/>\n")).collect();
    let spine: String = chapters.iter().map(|(n, _)| format!("<itemref idref=\"{n}\"/>")).collect();
    zip.write_all(format!(r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">titos-test</dc:identifier>
    <dc:title>Book test</dc:title><dc:creator>Someone</dc:creator><dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
{items}    <item id="img" href="images/black.png" media-type="image/png"/>
  </manifest>
  <spine>{spine}</spine>
</package>"#).as_bytes()).unwrap();
    zip.start_file("OEBPS/nav.xhtml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="toc"><ol>
  <li><a href="text/ch1.xhtml">Chapter one</a></li>
  <li><a href="text/ch2.xhtml#target">Chapter two</a></li>
</ol></nav></body></html>"#).unwrap();
    for (name, body) in chapters {
        zip.start_file(format!("OEBPS/text/{}.xhtml", name), if stored_chapters { stored } else { deflated }).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.start_file("OEBPS/images/black.png", stored).unwrap();
    let mut png = Vec::new();
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(80, 40, Rgba([0, 0, 0, 255])))
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
    zip.write_all(&png).unwrap();
    zip.finish().unwrap();
}

/// Changes `marker` (text of a stored chapter, once in the file) so that the chapter no longer
/// matches its checksum: it's still listed, with its size, but can't be read.
fn damage(path: &Path, marker: &str) {
    let mut bytes = std::fs::read(path).unwrap();
    let at = bytes.windows(marker.len()).position(|w| w == marker.as_bytes()).expect("no marker");
    bytes[at] ^= 0x01;
    std::fs::write(path, bytes).unwrap();
}

/// A book of three chapters whose second can't be read.
fn open_damaged_book(name: &str) -> (Box<dyn Book>, [String; 3]) {
    in_assets();
    let path = std::env::temp_dir().join(format!("book-test-{}-{}.epub", name, std::process::id()));
    let chapters = [chapter_1(), xhtml("Two", "<p>Unreadable-marker here.</p>\n"),
                    xhtml("Three", "<h1>Chapter three</h1>\n<p>After the damage.</p>\n")];
    write_epub_as(&path, &[("ch1", chapters[0].clone()), ("ch2", chapters[1].clone()), ("ch3", chapters[2].clone())], true);
    damage(&path, "Unreadable-marker");
    let mut book = book::open(&path).expect("can't open the book");
    book.set_layout(&layout());
    (book, chapters)
}

fn layout() -> LayoutConfig {
    LayoutConfig { width: 600, height: 800, dpi: 167, ..Default::default() }
}

fn open_test_book(name: &str) -> Box<dyn Book> {
    in_assets();
    let path = std::env::temp_dir().join(format!("book-test-{}-{}.epub", name, std::process::id()));
    make_epub(&path);
    let mut book = book::open(&path).expect("can't open the book");
    book.set_layout(&layout());
    book
}

fn all_pages(book: &mut dyn Book) -> Vec<usize> {
    let mut pages = vec![book.page_at(0).expect("no first page")];
    while let Some(next) = book.next_page(*pages.last().unwrap()) {
        assert!(next > *pages.last().unwrap(), "pages go backwards: {:?} then {}", pages, next);
        pages.push(next);
    }
    pages
}

#[test]
fn pages_and_positions() {
    let mut book = open_test_book("pages");
    let info = book.info();
    assert_eq!(info.title, "Book test");
    assert_eq!(info.author, "Someone");

    let ch1 = chapter_1();
    let start_2 = ch1.len();
    assert_eq!(book.end(), ch1.len() + chapter_2().len());

    let pages = all_pages(book.as_mut());
    assert!(pages.len() >= 4, "{:?}", pages);
    assert_eq!(pages[0], 0);
    // The last page is in the second chapter, and going back from it ends at the first page.
    assert!(*pages.last().unwrap() >= start_2);
    let mut back = vec![*pages.last().unwrap()];
    while let Some(previous) = book.previous_page(*back.last().unwrap()) {
        back.push(previous);
    }
    back.reverse();
    assert_eq!(back, pages);
    // Any position is on the page before the next page's start.
    for w in pages.windows(2) {
        assert_eq!(book.page_at(w[1] - 1), Some(w[0]));
        assert_eq!(book.page_at(w[1]), Some(w[1]));
    }
    assert_eq!(book.page_at(book.end()), None);

    // Words carry the byte offset of their source.
    let words = book.page_words(0);
    let alpha = words.iter().find(|w| w.text == "Alpha").expect("no Alpha");
    assert_eq!(alpha.pos, ch1.find("Alpha").unwrap());
    let cafe = words.iter().find(|w| w.text.starts_with("café")).expect("no café");
    assert_eq!(cafe.pos, ch1.find("caf&eacute;").unwrap());
    let link_word = words.iter().find(|w| w.text == "link.").or_else(|| words.iter().find(|w| w.text == "link")).expect("no link");
    assert_eq!(link_word.pos, ch1.find("link</a>").unwrap());
    assert!(words.windows(2).all(|w| w[0].pos <= w[1].pos));
    assert!(words.iter().all(|w| w.rect.min.x >= 0.0 && w.rect.max.y <= 800.0 && w.rect.max.x > w.rect.min.x));

    // Changing the layout keeps positions: Alpha's page is still the first.
    let mut bigger = layout();
    bigger.font_size = 16.0;
    book.set_layout(&bigger);
    let pages_bigger = all_pages(book.as_mut());
    assert!(pages_bigger.len() > pages.len());
    assert_eq!(book.page_at(alpha.pos), Some(0));
}

#[test]
fn links_and_table_of_contents() {
    let mut book = open_test_book("links");
    let ch1 = chapter_1();
    let ch2 = chapter_2();
    let target = ch1.len() + ch2.find("<p id=\"target\"").unwrap();

    let links = book.page_links(0);
    let link = links.iter().find(|l| l.uri == "ch2.xhtml#target").expect("no link on the first page");
    assert!(link.rect.max.x > link.rect.min.x);
    assert_eq!(book.follow_link(0, &link.uri), Some(target));
    assert_eq!(book.follow_link(0, "#start"), Some(ch1.find("<h1").unwrap()));
    assert_eq!(book.follow_link(0, "https://example.com/"), None);

    let toc = book.toc();
    assert_eq!(toc.len(), 2);
    assert_eq!(toc[0].title, "Chapter one");
    assert_eq!(toc[1].target, Target::Uri("OEBPS/text/ch2.xhtml#target".to_string()));
    assert_eq!(book.resolve(&toc[1].target), Some(target));
    let (chapter, _) = book.chapter(target + 3, &toc).unwrap();
    assert_eq!(chapter.title, "Chapter two");
    let (chapter, progress) = book.chapter(10, &toc).unwrap();
    assert_eq!(chapter.title, "Chapter one");
    assert!(progress < 0.1);
    assert_eq!(book.chapter_relative(0, graphics::geom::CycleDir::Next, &toc).map(|c| c.index), Some(toc[1].index));
}

#[test]
fn rendering() {
    let mut book = open_test_book("render");
    let pixmap = book.render_page(0, 1).expect("no pixmap");
    assert_eq!((pixmap.width, pixmap.height, pixmap.samples), (600, 800, 1));
    let dark = pixmap.data.iter().filter(|&&p| p < 128).count();
    assert!(dark > 500, "nothing drawn ({} dark pixels)", dark);
    // The picture is drawn into its box: a black rectangle where `page_images` says.
    let images = book.page_images(0);
    assert_eq!(images.len(), 1);
    let r = images[0];
    let (cx, cy) = (((r.min.x + r.max.x) / 2.0) as usize, ((r.min.y + r.max.y) / 2.0) as usize);
    assert!(pixmap.data[cy * 600 + cx] < 64, "the picture isn't drawn at {:?}", r);
    let color = book.render_page(0, 3).unwrap();
    assert_eq!(color.data.len(), 600 * 800 * 3);
}

/// A cover the way Calibre writes it: an `<image>` inside an inline `<svg>` that fills the page.
#[test]
fn svg_cover() {
    in_assets();
    let cover = xhtml("Cover", "<div><svg xmlns=\"http://www.w3.org/2000/svg\" \
                                xmlns:xlink=\"http://www.w3.org/1999/xlink\" version=\"1.1\" width=\"100%\" \
                                height=\"100%\" viewBox=\"0 0 80 40\" preserveAspectRatio=\"none\">\
                                <image width=\"80\" height=\"40\" xlink:href=\"../images/black.png\"/></svg></div>\n");
    let path = std::env::temp_dir().join(format!("book-test-cover-{}.epub", std::process::id()));
    write_epub(&path, &[("cover", cover), ("ch1", chapter_1())]);
    let mut book = book::open(&path).expect("can't open the book");
    book.set_layout(&layout());
    assert_eq!(book.page_images(0).len(), 1, "the cover's picture isn't found");
    let pixmap = book.render_page(0, 1).expect("no pixmap");
    let dark = pixmap.data.iter().filter(|&&p| p < 64).count();
    assert!(dark > 10_000, "the cover isn't drawn ({} dark pixels)", dark);
}

/// Letter-spaced text isn't hyphenated: its soft hyphens would get the spacing too and show as
/// gaps ("TAKE AWAYS").
#[test]
fn letter_spaced_words_stay_whole() {
    in_assets();
    let mut book = book::from_html("<html lang=\"en\"><body><p style=\"letter-spacing: 0.3em\">Takeaways</p>\
                                    <p>Understanding</p></body></html>");
    // Narrower than either word: one with soft hyphens has to break at one.
    book.set_layout(&LayoutConfig { width: 120, height: 800, dpi: 167, margin_width: 0, ..Default::default() });
    let words: Vec<String> = book.page_words(0).into_iter().map(|w| w.text).collect();
    assert!(words.iter().any(|w| w == "Takeaways"), "{:?}", words);
    // Ordinary text breaks inside a word only with the patterns (downloaded, `apps/home/dist.sh`).
    let patterns = std::path::Path::new("hyphenation-patterns/en-us.standard.bincode").exists();
    assert!(!patterns || words.iter().any(|w| w.starts_with("Under") && w.ends_with('\u{AD}')), "{:?}", words);
}

#[test]
fn html_in_memory() {
    in_assets();
    let mut book = book::from_html("<html lang=\"vi\"><head><meta name=\"titos-article\" content=\"a&amp;1\"/>\
                                    <title>T&#237;tle</title></head><body><p><a href=\"@42\">Go</a> there</p></body></html>");
    assert_eq!(book.metadata("titos-article").as_deref(), Some("a&1"));
    assert_eq!(book.info().title, "Títle");
    assert_eq!(book.info().language, "vi");
    book.set_layout(&layout());
    assert_eq!(book.page_at(0), Some(0));
    assert_eq!(book.next_page(0), None);
    let links = book.page_links(0);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].uri, "@42");
    assert!(book.page_words(0).iter().any(|w| w.text == "there"));
}

/// Renders the first pages of a real book to PNGs: `BOOK=… OUT=… cargo test -p document --release
/// --test book -- --ignored --nocapture`.
#[test]
#[ignore]
fn render_a_book() {
    in_assets();
    let path = PathBuf::from(std::env::var("BOOK").expect("BOOK"));
    let out = PathBuf::from(std::env::var("OUT").unwrap_or_else(|_| ".".to_string()));
    let started = std::time::Instant::now();
    let mut book = book::open(&path).expect("can't open");
    let text_align = match std::env::var("ALIGN").as_deref() {
        Ok("justify") => document::config::TextAlign::Justify,
        Ok("left") => document::config::TextAlign::Left,
        _ => document::config::DEFAULT_TEXT_ALIGN,
    };
    // LINE_HEIGHT, FONT_SIZE, MARGIN, FONT: the reader's settings, to compare layouts.
    let env = |k: &str| std::env::var(k).ok();
    let mut cfg = LayoutConfig { width: 1264, height: 1680, dpi: 300, text_align, ..Default::default() };
    if let Some(v) = env("LINE_HEIGHT").and_then(|v| v.parse().ok()) { cfg.line_height = v; }
    if let Some(v) = env("FONT_SIZE").and_then(|v| v.parse().ok()) { cfg.font_size = v; }
    if let Some(v) = env("MARGIN").and_then(|v| v.parse().ok()) { cfg.margin_width = v; }
    if let Some(v) = env("FONT") { cfg.font_family = v; }
    book.set_layout(&cfg);
    let mut page = book.page_at(0).unwrap();
    println!("first page after {} ms", started.elapsed().as_millis());
    for n in 0..std::env::var("PAGES").ok().and_then(|p| p.parse().ok()).unwrap_or(6) {
        let t = std::time::Instant::now();
        let pixmap = book.render_page(page, 1).unwrap();
        let rendered = t.elapsed();
        let t = std::time::Instant::now();
        let words = book.page_words(page).len();
        println!("page {} at {}: rendered in {} ms, {} words in {} ms", n, page, rendered.as_millis(), words, t.elapsed().as_millis());
        let dump = std::env::var("DUMP").ok();
        if dump.as_deref() == Some("all") || dump.and_then(|d| d.parse::<usize>().ok()) == Some(n) {
            for w in book.page_words(page) {
                println!("  {:>6} {:7.1} {:7.1} {:7.1} {:7.1} {}", w.pos, w.rect.min.x, w.rect.min.y, w.rect.max.x, w.rect.max.y, w.text);
            }
            println!("  images {:?}", book.page_images(page));
        }
        image::GrayImage::from_raw(pixmap.width, pixmap.height, pixmap.data).unwrap()
            .save(out.join(format!("page-{}.png", n))).unwrap();
        match book.next_page(page) {
            Some(next) => page = next,
            None => break,
        }
    }
    println!("peak RSS {}", peak_rss());
    // Reading into a chapter (TURN: where it starts, else the next entry of the table of
    // contents): the last 3 pages before it, 2 s on each
    // (the time to lay out what comes next), then the turn to the new chapter.
    if let Ok(turn) = std::env::var("TURN") {
        fn flat(entries: Vec<document::book::Chapter>, out: &mut Vec<document::book::Target>) {
            for e in entries {
                out.push(e.target);
                flat(e.children, out);
            }
        }
        let mut targets = Vec::new();
        flat(book.toc(), &mut targets);
        let start = turn.parse().ok().or_else(|| targets.iter().filter_map(|t| book.resolve(t)).filter(|&p| p > page).min());
        if let Some(start) = start {
            let mut at = book.page_at(start - 1).unwrap();
            for _ in 0..2 {
                at = book.previous_page(at).unwrap_or(at);
            }
            book.render_page(at, 1).unwrap();
            while at < start {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let t = std::time::Instant::now();
                at = book.next_page(at).unwrap();
                book.render_page(at, 1).unwrap();
                println!("turn to {}{}: {} ms", at, if at >= start { " (next chapter)" } else { "" }, t.elapsed().as_millis());
            }
        }
    }
    // The last chapter, laid out by the same engine (fonts and the rest already loaded).
    if let Some(pos) = book.end().checked_sub(1) {
        let t = std::time::Instant::now();
        let page = book.page_at(pos).unwrap();
        println!("another chapter's page after {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        book.render_page(page, 1).unwrap();
        println!("  rendered in {} ms", t.elapsed().as_millis());
        println!("peak RSS {}", peak_rss());
    }
}

/// The process's peak resident memory (Linux), as `/proc` writes it.
fn peak_rss() -> String {
    std::fs::read_to_string("/proc/self/status").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).map(|l| l[6..].trim().to_string()))
        .unwrap_or_default()
}

#[test]
fn english_hyphens() {
    in_assets();
    let html = format!("<html lang=\"en\"><body><p style=\"text-align: justify\">{}</p></body></html>",
                       "internationally extraordinary comprehensiveness of the ".repeat(12));
    let mut book = book::from_html(&html);
    book.set_layout(&LayoutConfig { width: 600, height: 800, dpi: 167, ..Default::default() });
    let words = book.page_words(0);
    assert!(!words.is_empty());
    // Words keep the source's text and offsets, soft hyphens left out but the one a line broke on
    // (the reader joins the two parts)…
    for w in &words {
        let text = w.text.strip_suffix('\u{AD}').unwrap_or(&w.text);
        assert!(!text.contains('\u{AD}'), "{:?}", w.text);
        assert!(html[w.pos..].starts_with(text), "{:?} at {}", w.text, w.pos);
        if text.len() < w.text.len() {
            assert!(html[w.pos + text.len()..].starts_with(|c: char| c.is_alphabetic()), "{:?}", w.text);
        }
    }
    // …and some lines broke inside a word (patterns are downloaded, `apps/home/dist.sh`).
    let patterns = std::path::Path::new("hyphenation-patterns/en-us.standard.bincode").exists();
    assert!(!patterns || words.iter().any(|w| w.text.ends_with('\u{AD}')));
}

/// A note's call glued to its word (`north<a>1</a>`) is a link of its own; it leads to a note
/// (`Book::note`), an ordinary link doesn't; a picture of the page is read back whole.
#[test]
fn notes_and_pictures() {
    in_assets();
    let ch1 = xhtml("One", "<h1>One</h1>\n<p>The river ran north<a href=\"notes.xhtml#n1\">1</a> \
                            past <a href=\"ch2.xhtml#target\">the mill</a>.</p>\n\
                            <p><img src=\"../images/black.png\" alt=\"\"/></p>\n");
    let notes = xhtml("Notes", "<h1>Notes</h1>\n<p id=\"n1\"><a href=\"ch1.xhtml\">1.</a> Named after the Thames.</p>\n");
    let path = std::env::temp_dir().join(format!("book-test-notes-{}.epub", std::process::id()));
    write_epub(&path, &[("ch1", ch1), ("ch2", chapter_2()), ("notes", notes)]);
    let mut book = book::open(&path).expect("can't open the book");
    book.set_layout(&layout());

    let links = book.page_links(0);
    let call = links.iter().find(|l| l.uri == "notes.xhtml#n1").expect("the note's call isn't a link");
    let words = book.page_words(0);
    assert!(words.iter().any(|w| w.text == "north"), "{:?}", words.iter().map(|w| &w.text).collect::<Vec<_>>());
    // Its box is the call's, not the word's.
    let north = words.iter().find(|w| w.text == "north").unwrap();
    assert!(call.rect.min.x >= north.rect.max.x - 1.0);
    assert_eq!(book.note(0, &call.uri).as_deref(), Some("1. Named after the Thames."));
    assert!(book.follow_link(0, &call.uri).is_some());
    assert_eq!(book.note(0, "ch2.xhtml#target"), None);

    assert_eq!(book.page_images(0).len(), 1);
    let (name, bytes) = book.page_picture(0, 0).expect("no picture");
    assert!(name.ends_with("images/black.png"), "{}", name);
    assert!(bytes.starts_with(b"\x89PNG"));
    assert!(book.page_picture(0, 1).is_none());
}

/// Lays out an HTML page at the Oasis' size and saves its pages as PNGs, with timings:
/// `TITOS_PAGE=/path/index.html TITOS_OUT=/dir cargo test --release -p document --test book render_page -- --ignored --nocapture`
#[test]
#[ignore]
fn render_page() {
    let page = PathBuf::from(std::env::var("TITOS_PAGE").unwrap());
    let out = PathBuf::from(std::env::var("TITOS_OUT").unwrap());
    in_assets();
    let t = std::time::Instant::now();
    let mut doc = book::open(&page).unwrap();
    doc.set_layout(&LayoutConfig { width: 1264, height: 1680, ..Default::default() });
    let mut pos = doc.page_at(0).unwrap();
    eprintln!("first page at {} ms", t.elapsed().as_millis());
    let mut n = 0;
    loop {
        let t = std::time::Instant::now();
        let px = doc.render_page(pos, 1).unwrap();
        eprintln!("page {} rendered in {} ms", n, t.elapsed().as_millis());
        image::GrayImage::from_raw(px.width, px.height, px.data).unwrap()
            .save(out.join(format!("p{:02}.png", n))).unwrap();
        n += 1;
        match doc.next_page(pos) { Some(p) if n < 40 => pos = p, _ => break }
    }
}

#[test]
fn the_end_of_the_book_is_no_failure() {
    let mut book = open_test_book("end");
    let mut page = book.page_at(0).unwrap();
    while let Some(next) = book.next_page(page) {
        assert!(!book.failed());
        page = next;
    }
    // No next page: the end, not a chapter that couldn't be read (the reader then marks the
    // book finished).
    assert!(!book.failed());
}

#[test]
fn a_page_ends_without_the_next_chapter() {
    let mut book = open_test_book("page-end");
    let pages = all_pages(book.as_mut());
    // Where the next page starts, to the end of the book.
    for w in pages.windows(2) {
        assert_eq!(book.page_end(w[0]), Some(w[1]));
    }
    assert_eq!(book.page_end(*pages.last().unwrap()), Some(book.end()));
    assert_eq!(book.page_end(book.end()), None);

    // The last page of a chapter ends where the next chapter starts, and that one isn't laid
    // out for it (the reader asks before it draws the page): here it can't even be read.
    let (mut book, chapters) = open_damaged_book("page-end-damaged");
    let start_2 = chapters[0].len();
    let mut page = book.page_at(0).unwrap();
    while let Some(end) = book.page_end(page).filter(|end| *end < start_2) {
        page = end;
    }
    assert!(page > 0 && page < start_2);
    assert_eq!(book.page_end(page), Some(start_2));
    assert!(!book.failed());
}

#[test]
fn a_chapter_that_cannot_be_read_is_stepped_over() {
    let (mut book, chapters) = open_damaged_book("damaged");
    let start_2 = chapters[0].len();
    let start_3 = start_2 + chapters[1].len();
    let pages = all_pages(book.as_mut());
    assert!(!book.failed());
    // One page stands for the chapter, between its neighbors' pages.
    let i = pages.iter().position(|p| *p == start_2).expect("no page for the damaged chapter");
    assert!(pages[i - 1] < start_2);
    assert_eq!(pages[i + 1], start_3);
    assert_eq!(book.previous_page(start_3), Some(start_2));
    assert_eq!(book.previous_page(start_2), Some(pages[i - 1]));
    // A jump into it (the contents, a link, the scrubber) lands on that page, which says so.
    assert_eq!(book.page_at(start_2 + chapters[1].len() / 2), Some(start_2));
    assert_eq!(book.page_end(start_2), Some(start_3));
    assert_eq!(book.resolve(&Target::Uri("OEBPS/text/ch2.xhtml#target".to_string())), Some(start_2));
    let text = book.page_words(start_2).iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
    assert_eq!(text, "This chapter can't be shown.");
    let pixmap = book.render_page(start_2, 1).expect("no pixmap");
    assert!(pixmap.data.iter().any(|&v| v < 128), "nothing drawn");
    assert!(!book.failed());
    // The chapter after it is read as usual.
    let text = book.page_words(start_3).iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
    assert!(text.contains("After the damage."), "{}", text);
}

/// A chapter that couldn't be read for a moment (the storage away) isn't lost until the book
/// is laid out anew: it's read again when its page is next rendered (the reader coming to it),
/// and when a reader opens the book again (the same layout, told again).
#[test]
fn a_chapter_that_could_not_be_read_is_read_again() {
    let marker = "Unreadable-marker";
    let mut damaged = marker.as_bytes().to_vec();
    damaged[0] ^= 0x01;
    let damaged = String::from_utf8(damaged).unwrap();
    let words = |book: &mut dyn Book, page| book.page_words(page).iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
    for reopened in [false, true] {
        let name = if reopened { "unread-reopened" } else { "unread-entered" };
        let (mut book, chapters) = open_damaged_book(name);
        let path = std::env::temp_dir().join(format!("book-test-{}-{}.epub", name, std::process::id()));
        let start_2 = chapters[0].len();
        let start_3 = start_2 + chapters[1].len();
        assert_eq!(words(book.as_mut(), start_2), "This chapter can't be shown.");
        book.render_page(start_2, 1).expect("no pixmap");
        // The storage is back.
        damage(&path, &damaged);
        // The page the reader shows stays the page there is, whatever is asked about it.
        assert_eq!(words(book.as_mut(), start_2), "This chapter can't be shown.");
        assert_eq!(book.next_page(start_2), Some(start_3));
        assert_eq!(book.previous_page(start_3), Some(start_2));
        if reopened {
            // The reader closed on that page, the book kept; another reader opens it.
            book.set_layout(&layout());
        } else {
            // The page drawn again: the reader back on it from the next chapter.
            book.render_page(start_3, 1).expect("no pixmap");
            book.render_page(start_2, 1).expect("no pixmap");
        }
        assert_eq!(words(book.as_mut(), start_2), "Unreadable-marker here.");
        assert!(!book.failed());
    }
}

/// A chapter still unreadable stays one page through those tries.
#[test]
fn a_chapter_that_stays_unreadable_stays_one_page() {
    let (mut book, chapters) = open_damaged_book("unread-still");
    let start_2 = chapters[0].len();
    let start_3 = start_2 + chapters[1].len();
    for _ in 0..3 {
        book.render_page(start_3, 1).expect("no pixmap");
        assert_eq!(book.previous_page(start_3), Some(start_2));
        book.render_page(start_2, 1).expect("no pixmap");
        assert_eq!(book.next_page(start_2), Some(start_3));
        book.set_layout(&layout());
        let text = book.page_words(start_2).iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(text, "This chapter can't be shown.");
        assert!(!book.failed());
    }
}
