//! Spike for the next engine (docs/restructure.md, "Engine mới"): one EPUB chapter laid out in
//! pages by rbook + Blitz (Stylo, Taffy, Parley) and painted by vello_cpu, with the time and the
//! memory each step takes (it measured Blitz against the old engine before Titos moved to it).
//!
//!   blitz-epub-spike BOOK.epub [--chapter N] [--out DIR] [--pages N]
//!
//! Without `--chapter`, the largest chapter of the spine is used.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyrender_vello_cpu::VelloCpuScenePainter;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, NodeId, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use rbook::Epub;

// The Kindle Oasis 3 screen, portrait.
const WIDTH: u32 = 1264;
const HEIGHT: u32 = 1680;
const DPI: f32 = 300.0;
// Titos' defaults (crates/document/src/config.rs).
const FONT_SIZE_PT: f32 = 11.0;
const MARGIN_MM: f32 = 8.0;
const LINE_HEIGHT: f32 = 1.2;

struct Args {
    book: PathBuf,
    chapter: Option<usize>,
    out: PathBuf,
    pages: usize,
}

fn parse_args() -> Args {
    let mut args = std::env::args().skip(1);
    let mut parsed = Args { book: PathBuf::new(), chapter: None, out: PathBuf::from("."), pages: 3 };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--chapter" => parsed.chapter = args.next().and_then(|v| v.parse().ok()),
            "--out" => parsed.out = args.next().map(PathBuf::from).unwrap_or_default(),
            "--pages" => parsed.pages = args.next().and_then(|v| v.parse().ok()).unwrap_or(3),
            _ => parsed.book = PathBuf::from(arg),
        }
    }
    if parsed.book.as_os_str().is_empty() {
        eprintln!("usage: blitz-epub-spike BOOK.epub [--chapter N] [--out DIR] [--pages N]");
        std::process::exit(2);
    }
    parsed
}

/// Resident and peak resident memory of this process, in MB.
fn memory() -> (f32, f32) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status.lines()
              .find(|l| l.starts_with(name))
              .and_then(|l| l.split_whitespace().nth(1))
              .and_then(|kb| kb.parse::<f32>().ok())
              .map_or(0.0, |kb| kb / 1024.0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

struct Clock(Instant);

impl Clock {
    fn step(&mut self, what: &str) {
        let (rss, hwm) = memory();
        println!("{:<28} {:>8.0} ms   rss {:>6.1} MB   peak {:>6.1} MB",
                 what, self.0.elapsed().as_secs_f64() * 1000.0, rss, hwm);
        self.0 = Instant::now();
    }
}

fn main() {
    let args = parse_args();
    std::fs::create_dir_all(&args.out).ok();
    let mut clock = Clock(Instant::now());
    clock.step("start");

    let epub = Arc::new(Epub::open(&args.book).expect("can't open the book"));
    clock.step("rbook: open");

    // The chapter: its path in the archive and its size.
    let spine: Vec<(String, usize)> = epub.spine().iter()
        .filter_map(|entry| {
            let href = entry.manifest_entry()?.href().decode().into_owned();
            let size = epub.read_resource_bytes(href.as_str()).map(|b| b.len()).unwrap_or(0);
            Some((href, size))
        })
        .collect();
    let index = args.chapter.unwrap_or_else(|| {
        spine.iter().enumerate().max_by_key(|(_, (_, size))| *size).map_or(0, |(i, _)| i)
    });
    let (href, size) = spine[index].clone();
    println!("chapter {} of {}: {} ({} KB)", index, spine.len(), href, size / 1024);
    clock.step("rbook: spine");

    blitz(&args, epub, &href, &mut clock);
}

/// Serves the book's resources (CSS, images, fonts) to Blitz, from the archive.
struct EpubNet(Arc<Epub>);

impl NetProvider for EpubNet {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let path = percent_decode(request.url.path());
        // SPIKE_NO_IMAGES=1: only style sheets and fonts, to see what the images cost.
        if std::env::var_os("SPIKE_NO_IMAGES").is_some()
            && [".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp"].iter().any(|x| path.to_ascii_lowercase().ends_with(x)) {
            return;
        }
        match self.0.read_resource_bytes(path.as_str()) {
            Ok(bytes) => handler.bytes(request.url.to_string(), Bytes::from(bytes)),
            Err(e) => eprintln!("missing resource {}: {}", path, e),
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn fonts_dir() -> PathBuf {
    std::env::var_os("SPIKE_FONTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("fonts"))
}

fn font_context() -> FontContext {
    let mut ctx = FontContext::default();
    let paths: Vec<String> = std::fs::read_dir(fonts_dir()).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "otf" || x == "ttf"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    ctx.collection.load_fonts_from_paths(&paths);
    if let Some(id) = ctx.collection.family_id("Libertinus Serif") {
        ctx.collection.set_generic_families(parley::GenericFamily::Serif, std::iter::once(id));
    }
    if let Some(id) = ctx.collection.family_id("Noto Sans") {
        ctx.collection.set_generic_families(parley::GenericFamily::SansSerif, std::iter::once(id));
        ctx.collection.set_generic_families(parley::GenericFamily::SystemUi, std::iter::once(id));
    }
    ctx
}

fn settle(doc: &mut BaseDocument) {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    loop {
        doc.handle_messages();
        doc.resolve(0.0);
        if !doc.has_pending_critical_resources() || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The bottom of the lowest box, in CSS px.
fn content_height(doc: &BaseDocument) -> f32 {
    let mut bottom = 0.0f32;
    let mut stack = vec![(doc.root_element().id, 0.0f32)];
    while let Some((id, parent_y)) = stack.pop() {
        let Some(node) = doc.get_node(id) else { continue };
        if !node.is_element() {
            continue;
        }
        let layout = node.final_layout();
        let y = parent_y + layout.location.y;
        bottom = bottom.max(y + layout.size.height);
        stack.extend(node.children.iter().map(|&c| (c, y)));
    }
    bottom
}

/// Every line box as (top, bottom) in CSS px from the top of the chapter, and the number of
/// words (whitespace-separated runs of the inline roots' text): what a page cut and the text
/// for selection need.
fn lines_and_words(doc: &BaseDocument) -> (Vec<(f32, f32)>, usize) {
    let mut lines = Vec::new();
    let mut words = 0;
    let mut stack: Vec<(NodeId, f32)> = vec![(doc.root_element().id, 0.0)];
    while let Some((id, parent_y)) = stack.pop() {
        let Some(node) = doc.get_node(id) else { continue };
        if !node.is_element() && !node.flags.is_inline_root() {
            continue;
        }
        let layout = node.final_layout();
        let y = parent_y + layout.location.y;
        if node.flags.is_inline_root() {
            if let Some(text) = node.element_data().and_then(|e| e.inline_layout_data.as_ref()) {
                words += text.text.split_whitespace().count();
                let unit = text.layout.scale().max(f32::EPSILON);
                let origin = y + layout.padding.top + layout.border.top + text.block_offset;
                for line in text.layout.lines() {
                    let m = line.metrics();
                    lines.push((origin + m.block_min_coord / unit, origin + m.block_max_coord / unit));
                }
            }
        }
        let children = node.layout_children.borrow();
        let kids: Vec<NodeId> = match children.as_ref() {
            Some(c) => c.iter().copied().collect(),
            None => node.children.iter().copied().collect(),
        };
        stack.extend(kids.into_iter().map(|c| (c, y)));
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    (lines, words)
}

/// Page tops in CSS px: each page ends after the last line that fits whole.
fn page_breaks(lines: &[(f32, f32)], total: f32, page: f32) -> Vec<f32> {
    let mut tops = vec![0.0];
    let mut top = 0.0;
    while top + page < total {
        let limit = top + page;
        let cut = lines.iter()
                       .filter(|(t, b)| *t >= top && *b <= limit)
                       .map(|(_, b)| *b)
                       .fold(None, |m: Option<f32>, b| Some(m.map_or(b, |m| m.max(b))))
                       .filter(|&b| b > top + page / 2.0)
                       .unwrap_or(limit);
        // The next page starts at the next line's top, or right at the cut.
        let next = lines.iter().map(|(t, _)| *t).filter(|&t| t >= cut).fold(f32::MAX, f32::min);
        top = if next < limit + page { next.max(cut) } else { cut };
        tops.push(top);
    }
    tops
}

fn blitz(args: &Args, epub: Arc<Epub>, href: &str, clock: &mut Clock) {
    let html = epub.read_resource_str(href).expect("can't read the chapter");
    clock.step("rbook: read chapter");

    let scale = DPI / 96.0;
    let margin_px = MARGIN_MM / 25.4 * 96.0;
    let css = format!("html {{ font-size: {}pt; line-height: {}; }} \
                       body {{ margin: 0 !important; padding: 0 !important; }} \
                       img {{ max-width: 100%; height: auto; }}", FONT_SIZE_PT, LINE_HEIGHT);
    // The page's margins are left out of the viewport: the chapter is laid out at the text width.
    let text_width = WIDTH - (2.0 * margin_px * scale) as u32;
    let text_height = HEIGHT - (2.0 * margin_px * scale) as u32;
    let config = DocumentConfig {
        viewport: Some(Viewport::new(text_width, text_height, scale, ColorScheme::Light)),
        font_ctx: Some(font_context()),
        base_url: Some(format!("file:///{}", href.trim_start_matches('/'))),
        net_provider: Some(Arc::new(EpubNet(epub.clone())) as Arc<dyn NetProvider>),
        ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), UserAgentStylesheet::parse(&css)],
        style_threading: if std::env::var_os("SPIKE_PARALLEL").is_some() {
            blitz_dom::StyleThreading::Parallel
        } else {
            blitz_dom::StyleThreading::Sequential
        },
        ..Default::default()
    };
    clock.step("fonts");
    let mut doc = HtmlDocument::from_html(&html, config);
    clock.step("blitz: parse");
    settle(&mut doc);
    clock.step("blitz: style + layout");

    let total = content_height(&doc);
    let page_css = text_height as f32 / scale;
    // Painting culls against the viewport: make it as tall as the chapter, as the browser does.
    doc.set_viewport(Viewport::new(text_width, (total * scale).ceil() as u32, scale, ColorScheme::Light));
    settle(&mut doc);
    clock.step("blitz: relayout (tall)");

    let (lines, words) = lines_and_words(&doc);
    let tops = page_breaks(&lines, total, page_css);
    println!("{} lines, {} words, {:.0} CSS px tall: {} pages", lines.len(), words, total, tops.len());
    clock.step("lines + page breaks");

    for (n, &top) in tops.iter().take(args.pages).enumerate() {
        let bottom = tops.get(n + 1).copied().unwrap_or(total);
        let height = (((bottom - top) * scale).ceil() as u32).clamp(1, text_height);
        let mut painter = VelloCpuScenePainter::new(text_width as u16, height as u16);
        doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: top as f64 });
        blitz_paint::paint_scene(&mut painter, &mut doc, scale as f64, text_width, height, 0, 0);
        let pixmap = painter.finish();
        clock.step(&format!("paint page {}", n + 1));
        let gray = to_gray(pixmap.data_as_u8_slice());
        let mut page = vec![255u8; (WIDTH * HEIGHT) as usize];
        let (mx, my) = ((WIDTH - text_width) / 2, (HEIGHT - text_height) / 2);
        for y in 0..height as usize {
            let row = &gray[y * text_width as usize..(y + 1) * text_width as usize];
            let start = (my as usize + y) * WIDTH as usize + mx as usize;
            page[start..start + text_width as usize].copy_from_slice(row);
        }
        write_png(&args.out.join(format!("blitz-{}.png", n + 1)), &page);
    }
    clock.step("done");
}

fn to_gray(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4).map(|p| {
        // Premultiplied RGBA over white, then luma.
        let inv = 255 - p[3] as u32;
        let (r, g, b) = ((p[0] as u32 + inv).min(255), (p[1] as u32 + inv).min(255), (p[2] as u32 + inv).min(255));
        ((77 * r + 150 * g + 29 * b + 128) >> 8) as u8
    }).collect()
}

fn write_png(path: &Path, gray: &[u8]) {
    let file = std::fs::File::create(path).expect("can't write the PNG");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut w| w.write_image_data(gray)).expect("can't write the PNG");
    println!("wrote {}", path.display());
}

