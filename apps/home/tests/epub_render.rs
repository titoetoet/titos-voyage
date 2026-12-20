// End-to-end check of EPUB rendering without MuPDF: a generated EPUB with a PNG,
// an SVG and CJK text (fallback font) is laid out and rendered.
// Run from assets/: the fonts, CSS and hyphenation patterns are looked up relatively.

use std::env;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use image::{DynamicImage, ImageFormat, RgbaImage, Rgba};
use home::document::LayoutConfig;
use home::document::book;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="60"><rect width="60" height="60" fill="black"/></svg>"#;

fn black_png() -> Vec<u8> {
    let mut png = Vec::new();
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(80, 80, Rgba([0, 0, 0, 255])))
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
    png
}

fn make_epub(path: &Path) {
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
    zip.write_all(br#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Titos test</dc:title><dc:creator>Titos</dc:creator><dc:language>vi</dc:language>
    <meta name="cover" content="cover"/>
  </metadata>
  <manifest>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover" href="black.png" media-type="image/png"/>
    <item id="shape" href="shape.svg" media-type="image/svg+xml"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#).unwrap();
    zip.start_file("OEBPS/c1.xhtml", deflated).unwrap();
    zip.write_all("<?xml version=\"1.0\" encoding=\"utf-8\"?>
<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>C1</title></head><body>
<p>Tiếng Việt có dấu: Đường đến trường. 漢字かな</p>
<p><img src=\"black.png\" alt=\"png\"/></p>
<p><img src=\"shape.svg\" alt=\"svg\"/></p>
</body></html>".as_bytes()).unwrap();
    zip.start_file("OEBPS/black.png", deflated).unwrap();
    zip.write_all(&black_png()).unwrap();
    zip.start_file("OEBPS/shape.svg", deflated).unwrap();
    zip.write_all(SVG.as_bytes()).unwrap();
    zip.finish().unwrap();
}

#[test]
fn render_generated_epub() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    env::set_current_dir(&root).unwrap();

    let path = env::temp_dir().join(format!("titos-test-{}.epub", std::process::id()));
    make_epub(&path);

    let mut doc = book::open(&path).expect("can't open the generated EPUB");
    assert_eq!(doc.info().title, "Titos test");

    // Kindle Oasis 3 screen.
    doc.set_layout(&LayoutConfig { width: 1264, height: 1680, font_size: 11.0, dpi: 300, ..Default::default() });
    let pixmap = doc.render_page(0, 1).expect("can't render the first page");
    assert_eq!((pixmap.width, pixmap.height), (1264, 1680));
    if let Ok(out) = env::var("TITOS_TEST_DUMP") {
        use home::framebuffer::Framebuffer;
        pixmap.save(&out).unwrap();
    }
    let black = pixmap.data.iter().filter(|&&v| v < 32).count();
    // Text, the 80 px PNG and the 60 pt SVG, upscaled for 300 dpi.
    assert!(black > 50_000, "too few black pixels: {}", black);

    // Cover preview (PNG through the `image` crate).
    let preview = doc.thumbnail(300, 400, 1).expect("no preview");
    assert!(preview.data.iter().all(|&v| v < 32), "the cover should be black");

    fs::remove_file(&path).ok();

    // Every UI icon is an SVG rendered with resvg.
    assert!(!home::view::icon::ICONS_PIXMAPS.is_empty());
}
