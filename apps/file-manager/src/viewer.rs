//! What "Open" shows for the files the file manager opens itself: text in pages (the
//! page-turn buttons, a swipe or a tap on either side turn them), an image fitted to
//! the screen.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use ui::color::{BLACK, WHITE, GRAY08, GRAY12};
use ui::device::CURRENT_DEVICE;
use ui::image::Image;
use ui::font::{Family, Fonts, Style, Variant};
use ui::framebuffer::{Framebuffer, Pixmap};
use ui::geom::{Dir, Point, Rectangle};
use ui::input::ButtonCode;
use ui::rect;
use crate::fs::{extension, Kind};
use ui::widgets::*;

// Text files are read up to this size.
const MAX_TEXT: u64 = 256 * 1024;
const HEADER_H: f32 = 132.0;
const MARGIN: f32 = 56.0;

enum Content {
    Text { lines: Vec<String>, style: Style, truncated: bool },
    Image(Option<Pixmap>),
}

pub struct Viewer {
    pub path: PathBuf,
    title: String,
    content: Content,
    page: usize,
    rect: Rectangle,
    pub pressed_back: bool,
}

pub enum Out {
    None,
    Close,
    /// A page turn: the body is drawn again.
    Turned,
}

impl Viewer {
    /// `rect`: the screen below the status bar.
    pub fn open(path: &Path, kind: Kind, rect: Rectangle, fonts: &mut Fonts) -> Result<Viewer, String> {
        let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut viewer = Viewer { path: path.to_path_buf(), title, content: Content::Image(None), page: 0, rect, pressed_back: false };
        let body = viewer.body();
        viewer.content = match kind {
            Kind::Image => {
                let img = Image::open(path).ok_or("Can't read this image")?;
                let (w, h) = img.dims();
                let scale = (body.width() as f32 / w).min(body.height() as f32 / h);
                Content::Image(img.pixmap(scale, CURRENT_DEVICE.color_samples()))
            },
            _ => {
                let mut buf = Vec::new();
                let file = File::open(path).map_err(|e| format!("Can't open it: {}", e))?;
                let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                file.take(MAX_TEXT).read_to_end(&mut buf).map_err(|e| format!("Can't read it: {}", e))?;
                let text = String::from_utf8_lossy(&buf).replace('\t', "    ").replace('\r', "");
                let prose = matches!(extension(path).as_str(), "txt" | "md" | "markdown" | "");
                let style = if prose {
                    sans(80)
                } else {
                    Style { family: Family::Monospace, variant: Variant::REGULAR, size: 66 * 64 / 10 }
                };
                let width = body.width() as i32;
                let mut lines = Vec::new();
                for line in text.lines() {
                    wrap_line(fonts, &style, line, width, &mut lines);
                }
                Content::Text { lines, style, truncated: len > MAX_TEXT }
            },
        };
        Ok(viewer)
    }

    fn header(&self) -> Rectangle {
        rect![self.rect.min.x, self.rect.min.y, self.rect.max.x, self.rect.min.y + px(HEADER_H)]
    }

    pub fn back_rect(&self) -> Rectangle {
        let h = self.header();
        let b = px(100.0);
        let y = h.min.y + (h.height() as i32 - b) / 2;
        rect![h.min.x + px(24.0), y, h.min.x + px(24.0) + b, y + b]
    }

    pub fn body(&self) -> Rectangle {
        let h = self.header();
        rect![self.rect.min.x + px(MARGIN), h.max.y + px(36.0), self.rect.max.x - px(MARGIN), self.rect.max.y - px(48.0)]
    }

    fn per_page(&self, fonts: &mut Fonts) -> usize {
        match &self.content {
            Content::Text { style, .. } => (self.body().height() as i32 / metrics(fonts, style).line_height).max(1) as usize,
            Content::Image(_) => 1,
        }
    }

    fn pages(&self, fonts: &mut Fonts) -> usize {
        match &self.content {
            Content::Text { lines, .. } => lines.len().div_ceil(self.per_page(fonts)).max(1),
            Content::Image(_) => 1,
        }
    }

    fn turn(&mut self, forward: bool, fonts: &mut Fonts) -> Out {
        let pages = self.pages(fonts);
        let page = if forward { (self.page + 1).min(pages - 1) } else { self.page.saturating_sub(1) };
        if page == self.page {
            return Out::None;
        }
        self.page = page;
        Out::Turned
    }

    pub fn tap(&mut self, p: Point, fonts: &mut Fonts) -> Out {
        if self.back_rect().includes(p) {
            return Out::Close;
        }
        if p.y < self.header().max.y {
            return Out::None;
        }
        let forward = p.x > self.rect.min.x + self.rect.width() as i32 / 3;
        self.turn(forward, fonts)
    }

    pub fn swipe(&mut self, dir: Dir, fonts: &mut Fonts) -> Out {
        self.turn(matches!(dir, Dir::West | Dir::North), fonts)
    }

    pub fn button(&mut self, code: ButtonCode, fonts: &mut Fonts) -> Out {
        match code {
            ButtonCode::Forward => self.turn(true, fonts),
            ButtonCode::Backward => self.turn(false, fonts),
            _ => Out::None,
        }
    }

    pub fn render(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts) {
        fb.draw_rectangle(&self.rect, WHITE);
        let h = self.header();
        let back = self.back_rect();
        if self.pressed_back {
            rounded(fb, &back, back.height() as i32 / 2, BLACK, None);
        }
        draw_icon(fb, "arrow-left", px(54.0), back.center(), if self.pressed_back { WHITE } else { BLACK });
        let title = bold(88);
        let baseline = centered_baseline(fonts, &title, &h);
        let pages = self.pages(fonts);
        let page_label = if pages > 1 { format!("{} / {}", self.page + 1, pages) } else { String::new() };
        let small = sans(68);
        let label_w = if page_label.is_empty() { 0 } else {
            draw_text_right(fb, fonts, &small, &page_label, h.max.x - px(MARGIN), baseline, GRAY08)
        };
        let x = back.max.x + px(20.0);
        draw_text(fb, fonts, &title, &self.title, x, baseline, Some(h.max.x - px(MARGIN) - label_w - px(30.0) - x), BLACK);
        hline(fb, h.min.x, h.max.x, h.max.y - px(3.0), px(3.0), BLACK);

        let body = self.body();
        match &self.content {
            Content::Text { lines, style, truncated } => {
                let m = metrics(fonts, style);
                let per_page = self.per_page(fonts);
                let start = self.page * per_page;
                for (k, line) in lines.iter().skip(start).take(per_page).enumerate() {
                    let baseline = body.min.y + m.ascender + k as i32 * m.line_height;
                    draw_text(fb, fonts, style, line, body.min.x, baseline, Some(body.width() as i32), BLACK);
                }
                if lines.is_empty() {
                    draw_centered(fb, fonts, &sans(76), "This file is empty", &body, GRAY08);
                }
                if *truncated && self.page + 1 == pages {
                    let y = (body.min.y + m.line_height * (lines.len() - start).min(per_page) as i32 + px(40.0)).min(body.max.y - px(20.0));
                    hline(fb, body.min.x, body.max.x, y - px(50.0), px(2.0), GRAY12);
                    draw_text(fb, fonts, &sans(64), "Only the first 256 KB are shown.", body.min.x, y, None, GRAY08);
                }
            },
            Content::Image(Some(pixmap)) => {
                let pt = body.min + ui::pt!((body.width() as i32 - pixmap.width as i32) / 2,
                                                   (body.height() as i32 - pixmap.height as i32) / 2);
                fb.draw_pixmap(pixmap, pt);
                // Dark mode inverts the whole screen: the picture is inverted back.
                if fb.inverted() {
                    fb.invert_region(&ui::rect![pt.x, pt.y, pt.x + pixmap.width as i32, pt.y + pixmap.height as i32]);
                }
            },
            Content::Image(None) => draw_centered(fb, fonts, &sans(76), "Can't show this image", &body, GRAY08),
        }
    }

    pub fn rect(&self) -> Rectangle {
        self.rect
    }

    pub fn back_area(&self) -> Rectangle {
        self.back_rect()
    }
}

/// Splits `line` into lines no wider than `width`, at spaces when it can.
///
/// Each line is looked for in a window of the text ahead, not in all of it: the window
/// starts at twice the last line's length and doubles while it fits, so a long line
/// (minified JSON, a log) costs about its length in shaping, not its length squared.
fn wrap_line(fonts: &mut Fonts, style: &Style, line: &str, width: i32, out: &mut Vec<String>) {
    if line.is_empty() {
        out.push(String::new());
        return;
    }
    let font = font(fonts, style);
    let mut rest = line;
    // Characters in the window; the next line's starts at twice this line's.
    let mut span = WRAP_WINDOW;
    while !rest.is_empty() {
        let window = &rest[..char_boundary(rest, span)];
        if font.plan(window, None, None).width <= width {
            if window.len() == rest.len() {
                out.push(rest.to_string());
                break;
            }
            span *= 2;
            continue;
        }
        // The longest prefix that fits, by bisection on characters. The window doesn't
        // fit, so neither does any longer prefix: it bounds the search.
        let chars: Vec<usize> = window.char_indices().map(|(i, _)| i).collect();
        let (mut lo, mut hi) = (1, chars.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if font.plan(&window[..chars[mid]], None, None).width <= width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut cut = chars.get(lo).copied().unwrap_or(window.len());
        // Back to the last space, unless the word alone is too long.
        if let Some(space) = rest[..cut].rfind(' ') {
            if space > 0 && cut < rest.len() {
                cut = space + 1;
            }
        }
        out.push(rest[..cut].trim_end().to_string());
        rest = &rest[cut..];
        span = (2 * lo).max(WRAP_WINDOW);
    }
}

// Characters in the first window `wrap_line` shapes.
const WRAP_WINDOW: usize = 64;

/// The byte offset of the `n`th character of `s`, or its length if it is shorter.
fn char_boundary(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fonts, from the repository's assets (`Fonts::load` reads `fonts/` where it runs, and
    /// `cargo test` runs in the crate's folder).
    fn fonts() -> Fonts {
        static CD: std::sync::Once = std::sync::Once::new();
        CD.call_once(|| {
            if !std::path::Path::new("fonts").is_dir() {
                let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
                std::env::set_current_dir(assets).unwrap();
            }
        });
        Fonts::load().expect("fonts")
    }

    /// `wrap_line` as it was: bisects over the whole rest of the line, for each line.
    fn wrap_line_reference(fonts: &mut Fonts, style: &Style, line: &str, width: i32, out: &mut Vec<String>) {
        if line.is_empty() {
            out.push(String::new());
            return;
        }
        let font = font(fonts, style);
        if font.plan(line, None, None).width <= width {
            out.push(line.to_string());
            return;
        }
        let mut rest = line;
        while !rest.is_empty() {
            let plan = font.plan(rest, None, None);
            if plan.width <= width {
                out.push(rest.to_string());
                break;
            }
            // The longest prefix that fits, by bisection on characters.
            let chars: Vec<(usize, char)> = rest.char_indices().collect();
            let (mut lo, mut hi) = (1, chars.len());
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                let end = chars.get(mid).map_or(rest.len(), |c| c.0);
                if font.plan(&rest[..end], None, None).width <= width {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            let mut cut = chars.get(lo).map_or(rest.len(), |c| c.0);
            // Back to the last space, unless the word alone is too long.
            if let Some(space) = rest[..cut].rfind(' ') {
                if space > 0 && cut < rest.len() {
                    cut = space + 1;
                }
            }
            out.push(rest[..cut].trim_end().to_string());
            rest = &rest[cut..];
        }
    }

    fn styles() -> [Style; 2] {
        [sans(80), Style { family: Family::Monospace, variant: Variant::REGULAR, size: 66 * 64 / 10 }]
    }

    fn wrapped(f: fn(&mut Fonts, &Style, &str, i32, &mut Vec<String>), fonts: &mut Fonts, style: &Style,
               line: &str, width: i32) -> Vec<String> {
        let mut out = Vec::new();
        f(fonts, style, line, width, &mut out);
        out
    }

    #[test]
    fn wraps_as_before() {
        let mut fonts = fonts();
        let prose = "The quick brown fox jumps over the lazy dog, and then it naps under the old oak tree. ".repeat(12);
        let json = r#"{"id":12345,"name":"Ünïcödé — 漢字 テスト","tags":["a","bb","ccc"],"nested":{"x":1.5,"y":-2}}"#.repeat(20);
        let words = format!("short {} tail", "x".repeat(700));
        let lines = [
            "", " ", "a", "hello world", "    indented by a tab", "trailing spaces      ",
            prose.as_str(), json.as_str(), words.as_str(), "漢字テスト漢字テスト漢字テスト漢字テスト漢字テスト漢字テスト",
            "W", "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW",
            " leading space then words that run on and on and on past the edge of the page",
        ];
        for style in styles() {
            for width in [1, 20, 150, 600, 1300] {
                for line in lines {
                    assert_eq!(wrapped(wrap_line, &mut fonts, &style, line, width),
                               wrapped(wrap_line_reference, &mut fonts, &style, line, width),
                               "width {} line {:?}", width, line);
                }
            }
        }
    }

    #[test]
    fn long_line_is_fast() {
        let mut fonts = fonts();
        let line = r#"{"key":"value","n":[1,2,3],"s":"some words here"},"#.repeat(200 * 1024 / 50);
        for style in styles() {
            let start = std::time::Instant::now();
            let out = wrapped(wrap_line, &mut fonts, &style, &line, 1300);
            let took = start.elapsed();
            eprintln!("{} bytes -> {} lines in {:?}", line.len(), out.len(), took);
            assert!(out.len() > 100);
            assert!(out.iter().all(|l| font(&mut fonts, &style).plan(l, None, None).width <= 1300));
            assert!(took.as_secs() < 10, "took {:?}", took);
        }
    }
}
