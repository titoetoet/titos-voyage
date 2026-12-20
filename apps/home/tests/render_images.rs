// Manual check of the image layout on a real book (not part of the test suite):
//   TITOS_RENDER_EPUB=book.epub TITOS_RENDER_OUT=/tmp/pages cargo test -p titos \
//       --test render_images -- --ignored
// Renders every page that holds an image as <out>/page-<n>.png, at the Kindle
// Oasis 3 resolution, with the default font size and margins of the reader.

use std::env;
use std::path::PathBuf;
use home::document::LayoutConfig;
use home::document::book;
use home::framebuffer::Framebuffer;

#[test]
#[ignore]
fn render_pages_with_images() {
    let (Ok(epub), Ok(out)) = (env::var("TITOS_RENDER_EPUB"), env::var("TITOS_RENDER_OUT")) else {
        panic!("set TITOS_RENDER_EPUB and TITOS_RENDER_OUT");
    };
    let epub = PathBuf::from(epub).canonicalize().unwrap();
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    env::set_current_dir(&root).unwrap();

    let mut doc = book::open(&epub).expect("can't open the EPUB");
    doc.set_layout(&LayoutConfig { width: 1264, height: 1680, font_size: 11.0, dpi: 300, margin_width: 8, ..Default::default() });
    let mut loc = doc.page_at(0).unwrap();
    let mut count = 0;
    for n in 0..2000 {
        if !doc.page_images(loc).is_empty() {
            let pixmap = doc.render_page(loc, 1).unwrap();
            pixmap.save(out.join(format!("page-{:04}.png", n)).to_str().unwrap()).unwrap();
            count += 1;
        }
        match doc.next_page(loc) {
            Some(next) if next != loc => loc = next,
            _ => break,
        }
    }
    println!("{} pages with images", count);
}
