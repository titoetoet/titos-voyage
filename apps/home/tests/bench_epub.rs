// Manual timing of the EPUB engine (not part of the test suite), meant to run on
// the Kindle itself:
//   TITOS_BENCH_EPUB=book.epub cargo test --release -p titos --test bench_epub -- --ignored --nocapture
// Run from the Titos directory (fonts, hyphenation patterns, css).

use std::env;
use std::path::PathBuf;
use std::time::Instant;
use home::document::LayoutConfig;
use home::document::book;

#[test]
#[ignore]
fn bench_epub() {
    let Ok(epub) = env::var("TITOS_BENCH_EPUB") else {
        panic!("set TITOS_BENCH_EPUB");
    };
    let epub = PathBuf::from(epub).canonicalize().unwrap();
    if let Ok(dir) = env::var("TITOS_BENCH_DIR") {
        env::set_current_dir(dir).unwrap();
    } else {
        env::set_current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")).unwrap();
    }

    let t = Instant::now();
    let mut doc = book::open(&epub).expect("can't open the EPUB");
    println!("open: {:?}", t.elapsed());
    doc.set_layout(&LayoutConfig { width: 1264, height: 1680, font_size: 11.0, dpi: 300, margin_width: 8, ..Default::default() });

    let t = Instant::now();
    let mut loc = doc.page_at(0).unwrap();
    println!("first location: {:?}", t.elapsed());

    let pages: usize = env::var("TITOS_BENCH_PAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
    let start = Instant::now();
    let mut worst = (0u128, 0usize);
    for _ in 0..pages {
        let t = Instant::now();
        let next = doc.next_page(loc);
        let t_next = t.elapsed();
        let t = Instant::now();
        doc.render_page(loc, 1).unwrap();
        let t_pix = t.elapsed();
        println!("page {:>7}: next {:>6.1} ms, pixmap {:>6.1} ms", loc,
                 t_next.as_secs_f64() * 1e3, t_pix.as_secs_f64() * 1e3);
        if t_pix.as_millis() > worst.0 {
            worst = (t_pix.as_millis(), loc);
        }
        match next {
            Some(n) if n != loc => loc = n,
            _ => break,
        }
    }
    println!("{} pages in {:?}, worst pixmap {} ms at {}", pages, start.elapsed(), worst.0, worst.1);
}

// TITOS_BENCH_IMAGES="a.jpeg b.png": decoding vs. scaling time of single images.
#[test]
#[ignore]
fn bench_images() {
    use home::document::image::Image;
    let Ok(paths) = env::var("TITOS_BENCH_IMAGES") else {
        panic!("set TITOS_BENCH_IMAGES");
    };
    for path in paths.split_whitespace() {
        let buf = std::fs::read(path).unwrap();
        let t = Instant::now();
        let dims = Image::dims_from_memory(path, &buf);
        let t_dims = t.elapsed();
        let t = Instant::now();
        let img = Image::from_memory(path, &buf).unwrap();
        let t_decode = t.elapsed();
        let t = Instant::now();
        let (w, _) = img.dims();
        let pixmap = img.pixmap(1100.0 / w, 1).unwrap();
        let t_pixmap = t.elapsed();
        println!("{}: {:?}, dims {:.1} ms, decode {:.1} ms, gray+scale to {}x{} {:.1} ms", path, dims,
                 t_dims.as_secs_f64() * 1e3, t_decode.as_secs_f64() * 1e3,
                 pixmap.width, pixmap.height, t_pixmap.as_secs_f64() * 1e3);
    }
}
