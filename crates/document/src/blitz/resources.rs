//! The book's files for Blitz: style sheets and fonts as they are; pictures as SVGs of the same
//! size, so that laying a chapter out reads only their headers. Such an SVG is one rectangle of a
//! color that names the picture (`Placeholders`): Blitz paints it where the picture goes, in the
//! order, clip and opacity of the page, and the painter draws the picture there instead
//! (`paint::GrayScene`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use rbook::Epub;
use crate::image::Image;
use crate::config::TextAlign;
use super::style;

/// Where a book's files come from.
#[derive(Clone)]
pub enum Files {
    Epub(Arc<Epub>),
    /// An HTML file's folder.
    Dir(PathBuf),
    /// A document in memory, with no other file.
    None,
}

impl Files {
    /// The file at `path` (`/` separated, from the book's root; percent-decoded).
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self {
            Files::Epub(epub) => epub.read_resource_bytes(path.trim_start_matches('/')).ok()
                                     .or_else(|| epub.read_resource_bytes(format!("/{}", path.trim_start_matches('/'))).ok()),
            Files::Dir(dir) => std::fs::read(dir.join(path.trim_start_matches('/'))).ok(),
            Files::None => None,
        }
    }
}


/// The opacity of a placeholder's color (254/255): with its color, what tells it from a
/// rectangle of the book's own SVGs.
pub const PLACEHOLDER_ALPHA: u8 = 254;

/// The pictures given to Blitz as placeholders, by number: the number is the color of the
/// placeholder's rectangle (`placeholder`, `Placeholders::path`).
#[derive(Default)]
pub struct Placeholders {
    paths: Mutex<Vec<String>>,
}

impl Placeholders {
    /// The number of the picture at `path` (the same for every placeholder of it).
    fn number(&self, path: &str) -> usize {
        let mut paths = self.paths.lock().unwrap_or_else(|e| e.into_inner());
        match paths.iter().position(|p| p == path) {
            Some(i) => i,
            None => {
                paths.push(path.to_string());
                paths.len() - 1
            },
        }
    }

    /// The path of the picture whose placeholder has `color` (straight RGBA), if it is one.
    pub fn path(&self, color: [u8; 4]) -> Option<String> {
        if color[3] != PLACEHOLDER_ALPHA {
            return None;
        }
        let n = u32::from_be_bytes([0, color[0], color[1], color[2]]).checked_sub(1)?;
        self.paths.lock().unwrap_or_else(|e| e.into_inner()).get(n as usize).cloned()
    }
}

/// An SVG of `w`×`h` filled with the color of picture `n` (`Placeholders::path`).
fn placeholder(n: usize, w: f32, h: f32) -> String {
    let [_, r, g, b] = (n as u32 + 1).min(0xFF_FFFF).to_be_bytes();
    let (w, h) = (w.max(1.0).round(), h.max(1.0).round());
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">\
             <rect width=\"{w}\" height=\"{h}\" fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{a}\"/></svg>",
            a = PLACEHOLDER_ALPHA as f32 / 255.0)
}

pub struct BookFiles {
    pub files: Files,
    /// The pictures of the chapter, as placeholders.
    pub placeholders: Arc<Placeholders>,
    /// Leave the book's style sheets out (the reader's "publisher styles" off).
    pub ignore_css: bool,
    /// The reader's alignment, for the book's style sheets (`style::adjust_book_css`); None for
    /// a web page's, which stay as they are.
    pub align: Option<TextAlign>,
}

impl NetProvider for BookFiles {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let path = percent_decode(request.url.path());
        let lower = path.to_ascii_lowercase();
        if self.ignore_css && lower.ends_with(".css") {
            handler.bytes(url, Bytes::new());
            return;
        }
        let Some(bytes) = self.files.read(&path) else {
            eprintln!("Missing file in book: {}.", path);
            handler.bytes(url, Bytes::new());
            return;
        };
        if let (true, Some(align)) = (lower.ends_with(".css"), self.align) {
            let css = style::adjust_book_css(&String::from_utf8_lossy(&bytes), align);
            handler.bytes(url, Bytes::from(css.into_bytes()));
        } else if is_picture(&lower, &bytes) {
            let svg = match Image::dims_from_memory(&path, &bytes) {
                Some((w, h)) => placeholder(self.placeholders.number(&path), w, h),
                None => "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>".to_string(),
            };
            handler.bytes(url, Bytes::from(svg.into_bytes()));
        } else {
            handler.bytes(url, Bytes::from(bytes));
        }
    }
}

/// A raster picture (SVGs are drawn by Blitz itself).
fn is_picture(path: &str, bytes: &[u8]) -> bool {
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"].iter().any(|x| path.ends_with(x))
        || bytes.starts_with(b"\x89PNG") || bytes.starts_with(b"\xFF\xD8") || bytes.starts_with(b"GIF8")
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 3 <= bytes.len()
           && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'%'));
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `base`'s folder joined with `rel`, `.` and `..` resolved (paths inside the book).
pub fn join(base: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    parts.pop();
    for part in rel.split('/') {
        match part {
            "" | "." => (),
            ".." => { parts.pop(); },
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders() {
        let p = Placeholders::default();
        assert_eq!((p.number("a.png"), p.number("b.jpg"), p.number("a.png")), (0, 1, 0));
        let svg = placeholder(1, 120.4, 80.0);
        assert!(svg.contains("width=\"120\" height=\"80\"") && svg.contains("fill=\"#000002\""), "{}", svg);
        // As usvg reads it: 0.99607843 → 254.
        assert!(svg.contains("fill-opacity=\"0.99607843\""), "{}", svg);
        assert_eq!(p.path([0, 0, 2, PLACEHOLDER_ALPHA]).as_deref(), Some("b.jpg"));
        assert_eq!(p.path([0, 0, 2, 255]), None);
        assert_eq!(p.path([0, 0, 9, PLACEHOLDER_ALPHA]), None);
    }

    #[test]
    fn paths() {
        assert_eq!(join("OEBPS/text/ch1.xhtml", "../images/a.png"), "OEBPS/images/a.png");
        assert_eq!(join("/ch1.xhtml", "ch2.xhtml"), "ch2.xhtml");
        assert_eq!(percent_decode("/a%20b.css"), "/a b.css");
        assert_eq!(percent_decode("/100%"), "/100%");
    }
}
