// The reader's line height and text alignment must apply to books whose CSS sets
// `line-height` and `text-align: justify` on every paragraph (Calibre conversions).
// Run from the repository root: the fonts are looked up relatively.

use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use home::document::LayoutConfig;
use home::document::book::{self, Book};
use home::metadata::TextAlign;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const CSS: &str = ".calibre { display: block; line-height: 1.2; text-align: justify; margin: 0 0 8pt }
.center { display: block; line-height: 1.2; text-align: center }";

fn make_epub(path: &Path) {
    let para = "Tiền bạc không chỉ là chuyện con số mà là chuyện hành vi, và hành vi thì khó dạy \
                ngay cả với những người rất thông minh. Một thiên tài mất kiểm soát cảm xúc vẫn có \
                thể gây ra thảm họa tài chính. ";
    let mut body = String::from("<p class=\"center\">Chương 1</p>");
    for _ in 0..12 {
        body.push_str(&format!("<p class=\"calibre\">{}{}</p>", para, para));
    }
    make_epub_with(path, CSS, &body);
}

fn make_epub_with(path: &Path, css: &str, body: &str) {
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default();
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    zip.start_file("META-INF/container.xml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#).unwrap();
    zip.start_file("content.opf", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Settings</dc:title><dc:language>vi</dc:language></metadata>
  <manifest>
    <item id="c1" href="c1.html" media-type="application/xhtml+xml"/>
    <item id="css" href="stylesheet.css" media-type="text/css"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#).unwrap();
    zip.start_file("stylesheet.css", deflated).unwrap();
    zip.write_all(css.as_bytes()).unwrap();
    zip.start_file("c1.html", deflated).unwrap();
    zip.write_all(format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>
<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>C1</title>
<link href=\"stylesheet.css\" rel=\"stylesheet\" type=\"text/css\"/></head><body>{}</body></html>", body).as_bytes()).unwrap();
    zip.finish().unwrap();
}

// A book and its layout, changed one setting at a time as the reader does.
struct Doc {
    book: Box<dyn Book>,
    cfg: LayoutConfig,
}

impl Doc {
    fn set_line_height(&mut self, line_height: f32) {
        self.cfg.line_height = line_height;
        self.book.set_layout(&self.cfg);
    }

    fn set_text_align(&mut self, text_align: TextAlign) {
        self.cfg.text_align = text_align;
        self.book.set_layout(&self.cfg);
    }

    fn words(&mut self) -> Vec<book::Word> {
        let page = self.book.page_at(0).expect("no first page");
        self.book.page_words(page)
    }
}

fn open_book(path: &Path) -> Doc {
    let mut book = book::open(path).expect("can't open the generated EPUB");
    let cfg = LayoutConfig { width: 1264, height: 1680, font_size: 11.0, dpi: 300, ..Default::default() };
    book.set_layout(&cfg);
    Doc { book, cfg }
}

// The lines of the first page as (top, left, right), from the word boxes.
fn lines(doc: &mut Doc) -> Vec<(f32, f32, f32)> {
    let words = doc.words();
    let mut lines: Vec<(f32, f32, f32)> = Vec::new();
    for w in words {
        let r = w.rect;
        match lines.iter_mut().find(|l| (l.0 - r.min.y).abs() < 1.0) {
            Some(l) => { l.1 = l.1.min(r.min.x); l.2 = l.2.max(r.max.x); },
            None => lines.push((r.min.y, r.min.x, r.max.x)),
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

// Distance between the tops of the first two lines of the first body paragraph.
fn line_gap(doc: &mut Doc) -> f32 {
    let lines = lines(doc);
    lines[2].0 - lines[1].0
}

// How far apart the right edges of the first body lines are.
fn ragged_right(doc: &mut Doc) -> f32 {
    let rights: Vec<f32> = lines(doc).iter().skip(1).take(4).map(|l| l.2).collect();
    rights.iter().cloned().fold(f32::MIN, f32::max) - rights.iter().cloned().fold(f32::MAX, f32::min)
}

#[test]
fn reader_settings_override_document_css() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    env::set_current_dir(&root).unwrap();
    let path = env::temp_dir().join(format!("titos-settings-{}.epub", std::process::id()));
    make_epub(&path);

    // Line height: 2.0 em must space the lines out by 2.0 / 1.2.
    let mut doc = open_book(&path);
    let gap_default = line_gap(&mut doc);
    doc.set_line_height(2.0);
    let gap_wide = line_gap(&mut doc);
    let ratio = gap_wide / gap_default;
    assert!((ratio - 2.0 / 1.2).abs() < 0.05, "line gap {} -> {} (ratio {})", gap_default, gap_wide, ratio);

    // Alignment: justified lines end at the same x, left aligned ones don't.
    let mut doc = open_book(&path);
    doc.set_text_align(TextAlign::Justify);
    let justified = ragged_right(&mut doc);
    doc.set_text_align(TextAlign::Left);
    let left = ragged_right(&mut doc);
    assert!(justified <= 2.0, "justified lines should share their right edge: {}", justified);
    assert!(left > 20.0, "left aligned lines should be ragged: {}", left);

    // The centered title stays centered whatever the reader's alignment.
    let title = lines(&mut doc)[0];
    let center = (title.1 + title.2) / 2.0;
    eprintln!("gap {} -> {}, ragged justify {} left {}, title center {}", gap_default, gap_wide, justified, left, center);
    assert!((center - 632.0).abs() < 10.0, "title center: {}", center);

    fs::remove_file(&path).ok();
}

// Books exported from Word separate paragraphs with four <br> in a row: the gap between
// paragraphs must stay below two lines.
#[test]
fn br_runs_make_a_small_paragraph_gap() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    env::set_current_dir(&root).unwrap();
    let path = env::temp_dir().join(format!("titos-br-{}.epub", std::process::id()));
    let para = "Mưa gió dồn dập tạo cơn lốc xoáy. Mark Harris kéo tay áo xuống cho đỡ lạnh vừa liếc nhìn đồng hồ. \
                Giờ hẹn đã qua, vậy mà bọn chúng đòi gặp nhau tại đây dù đã nửa đêm.";
    let sep = "<br clear=\"none\" class=\"b\"/><br class=\"b\"/><br clear=\"none\" class=\"m\"/><br class=\"b\"/>";
    let body: String = (0..6).map(|_| format!("<span><span>{}</span></span>{}\n", para, sep)).collect();
    make_epub_with(&path, ".b { display: block } .m { display: block; line-height: normal; margin: 0 }
        body { display: block; line-height: 1.2; margin: 0 5pt }", &body);

    let mut doc = open_book(&path);
    let lines = lines(&mut doc);
    let gaps: Vec<f32> = lines.windows(2).map(|w| w[1].0 - w[0].0).collect();
    let line = gaps.iter().cloned().fold(f32::MAX, f32::min);
    let para_gap = gaps.iter().cloned().fold(f32::MIN, f32::max);
    eprintln!("line {} paragraph {}", line, para_gap);
    assert!(para_gap > 1.2 * line, "paragraphs should stay apart: {} vs {}", para_gap, line);
    assert!(para_gap < 2.0 * line, "too much space between paragraphs: {} vs {}", para_gap, line);

    fs::remove_file(&path).ok();
}

// Quotations (a paragraph indented on the left, Calibre style) keep the document's
// justified alignment when the reader's alignment is left, and its upright style.
#[test]
fn quotations_keep_the_document_style() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    env::set_current_dir(&root).unwrap();
    let path = env::temp_dir().join(format!("titos-quote-{}.epub", std::process::id()));
    let para = "Charlie và tôi luôn biết chúng tôi sẽ trở nên vô cùng giàu có. Chúng tôi không vội \
                trở nên giàu có; chúng tôi biết nó sẽ xảy ra. Rick cũng thông minh như chúng tôi, \
                nhưng anh ấy rất vội vàng.";
    let body = format!("<p class=\"body\">{}</p><p class=\"quote\">{}</p>", para, para);
    make_epub_with(&path, ".body { display: block; text-align: justify; margin: 0 0 8pt }
        .quote { display: block; text-align: justify; margin: 0 0 8pt 36pt }", &body);

    let mut doc = open_book(&path);
    doc.set_text_align(TextAlign::Left);
    let lines = lines(&mut doc);
    let edge = lines.iter().map(|l| l.1).fold(f32::MAX, f32::min) + 50.0;
    let quote: Vec<_> = lines.iter().filter(|l| l.1 > edge).collect();
    let body: Vec<_> = lines.iter().filter(|l| l.1 <= edge).collect();
    assert!(quote.len() >= 3 && body.len() >= 3, "{:?}", lines);
    let spread = |ls: &[&(f32, f32, f32)]| {
        let r: Vec<f32> = ls[..ls.len() - 1].iter().map(|l| l.2).collect();
        r.iter().cloned().fold(f32::MIN, f32::max) - r.iter().cloned().fold(f32::MAX, f32::min)
    };
    assert!(spread(&body) > 20.0, "the body follows the reader's left alignment");
    assert!(spread(&quote) <= 2.0, "the quotation stays justified: {}", spread(&quote));

    // No italics the book didn't ask for: the same word has the same width.
    let words = doc.words();
    let first_quote_word = words.iter().find(|w| (w.rect.min.y - quote[0].0).abs() < 1.0 && (w.rect.min.x - quote[0].1).abs() < 1.0).unwrap();
    let same_body_word = words.iter().find(|w| (w.rect.min.y - body[0].0).abs() < 1.0 && (w.rect.min.x - body[0].1).abs() < 1.0).unwrap();
    assert_eq!(first_quote_word.text, same_body_word.text);
    assert_eq!(first_quote_word.rect.width(), same_body_word.rect.width(),
               "the quotation should stay upright");

    fs::remove_file(&path).ok();
}
