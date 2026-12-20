//! The reader's layout settings (`LayoutConfig`) as a style sheet over the book's own, and the
//! fonts to lay it out with.

use std::path::Path;
use std::sync::Mutex;
use blitz_dom::FontContext;
use parley::GenericFamily;
use crate::config::{LayoutConfig, TextAlign};

/// CSS pixels per inch: lengths in the book's CSS are scaled by `dpi / CSS_DPI`.
pub const CSS_DPI: f32 = 96.0;

/// Where the bundled fonts are, relative to the working directory (as for the rest of Titos).
const FONTS_DIR: &str = "fonts";
/// The fonts tried, in this order, for a character of Latin, Greek or Cyrillic text that the
/// chosen font doesn't have (`fonts/fallback/`).
const SYMBOL_FALLBACKS: &[&str] = &["Noto Sans", "Noto Sans Symbols2", "Noto Sans Symbols", "Noto Sans Math",
                                    "Noto Emoji", "Droid Sans Fallback"];
/// Fonts for the scripts the bundled fonts don't cover.
const FALLBACK_FONTS_DIR: &str = "fonts/fallback";

/// `<meta name="titos-layout" content="web">`: the document is a web page (`user_style_sheet`).
pub const LAYOUT_META: &str = "titos-layout";

/// How large a web page is drawn at the reader's default font size, against a book's CSS pixel
/// (`scale`): on the Oasis, 2.5 device pixels a CSS pixel, a page about 480 CSS pixels wide (a
/// large phone's), where a book's scale would leave it narrower than any phone.
const WEB_ZOOM: f32 = 0.8;
/// The narrowest page a web page is laid out at, in CSS pixels (the narrowest phones').
const WEB_MIN_WIDTH: f32 = 320.0;
/// A web page's margin at most, in millimeters: a book's is for reading comfort, a page has its
/// own.
const WEB_MAX_MARGIN: f32 = 3.0;

/// Device pixels per CSS pixel. On a `web` page the reader's font size zooms the whole page (a
/// page's sizes are its own), from `WEB_ZOOM` at the default size, the page no narrower than
/// `WEB_MIN_WIDTH`.
pub fn scale(cfg: &LayoutConfig, web: bool) -> f32 {
    let book = cfg.dpi as f32 / CSS_DPI;
    if !web {
        return book;
    }
    let zoom = book * WEB_ZOOM * cfg.font_size.max(1.0) / crate::config::DEFAULT_FONT_SIZE;
    let width = cfg.width.saturating_sub(2 * margin(cfg, true)).max(1) as f32;
    zoom.min(width / WEB_MIN_WIDTH).max(f32::EPSILON)
}

/// The page's margin in device pixels.
pub fn margin(cfg: &LayoutConfig, web: bool) -> u32 {
    let mm = cfg.margin_width.max(0) as f32;
    let mm = if web { mm.min(WEB_MAX_MARGIN) } else { mm };
    (mm / 25.4 * cfg.dpi as f32).round() as u32
}

/// The style sheet that applies the reader's settings: it comes after the book's and wins over it
/// where the reader has a say (font, size, spacing, alignment); the rest stays the book's. A
/// `web` page keeps its own typography (fonts, sizes, spacing, alignment: its menus, buttons and
/// banners are made for them); only what doesn't fit the screen is changed.
pub fn user_style_sheet(cfg: &LayoutConfig, web: bool) -> String {
    if web {
        // A user agent's defaults (the page wins over them): sans serif, as browsers' pages are.
        return "html { font-family: sans-serif; }\n\
                body { margin: 0 !important; padding: 0 !important; }\n\
                pre, code, kbd, samp, tt { font-family: monospace; }\n\
                br { display: inline !important; }\n\
                img, svg, image, video { max-width: 100% !important; max-height: 100vh !important; }\n".to_string();
    }
    let align = match cfg.text_align {
        TextAlign::Justify => "justify",
        TextAlign::Left => "left",
        TextAlign::Right => "right",
        TextAlign::Center => "center",
    };
    // Every element takes the reader's font and spacing (headings, sections, table cells, the
    // tags of EPUB 3…), except code, which stays monospace.
    format!(
        "html {{ font-size: {size}pt !important; }}\n\
         body {{ margin: 0 !important; padding: 0 !important; text-align: {align}; }}\n\
         body, body * {{ font-family: \"{family}\", serif !important; line-height: {lh} !important; }}\n\
         pre, pre *, code, code *, kbd, samp, tt {{ font-family: monospace !important; }}\n\
         br {{ display: inline !important; }}\n\
         h1, h2, h3, h4, h5, h6 {{ line-height: 1.2 !important; }}\n\
         img, svg, image, video {{ max-width: 100% !important; max-height: 100vh !important; \
         height: auto; object-fit: contain; }}\n\
         img, svg {{ float: none !important; vertical-align: top; }}\n",
        size = cfg.font_size,
        family = cfg.font_family.replace('"', ""),
        lh = cfg.line_height,
        align = align,
    )
}

/// The fonts as read, for one folder at a time ([`font_context`], [`family_names`]).
static FONTS: Mutex<Option<(String, FontContext)>> = Mutex::new(None);
static NAMES: Mutex<Option<(std::path::PathBuf, Vec<String>)>> = Mutex::new(None);

/// Fonts were added to the folder (a font downloaded in the reader): they're read again the
/// next time they're asked for.
pub fn reload_fonts() {
    *FONTS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *NAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The fonts: the bundled ones, the ones in the chosen family's folder, the fallbacks; the
/// chosen family is the serif one (what books ask for most), the bundled sans and monospace
/// fonts the others. The files are read once per folder, for all the books open (the reader's,
/// its table of contents, the home screen's): choosing another family of the same folder only
/// changes which one is the serif.
pub fn font_context(cfg: &LayoutConfig) -> FontContext {
    let mut fonts = FONTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut ctx = match fonts.as_ref() {
        Some((path, ctx)) if *path == cfg.font_path => ctx.clone(),
        _ => {
            let ctx = load_fonts(&cfg.font_path);
            *fonts = Some((cfg.font_path.clone(), ctx.clone()));
            ctx
        },
    };
    drop(fonts);
    let ids: Vec<_> = [cfg.font_family.as_str(), crate::config::DEFAULT_FONT_FAMILY].iter()
                          .filter_map(|n| ctx.collection.family_id(n)).collect();
    if !ids.is_empty() {
        ctx.collection.set_generic_families(GenericFamily::Serif, ids.into_iter());
    }
    ctx
}

fn load_fonts(font_path: &str) -> FontContext {
    let mut ctx = FontContext::default();
    let mut paths = font_files(Path::new(FONTS_DIR), false);
    if !font_path.is_empty() && Path::new(font_path) != Path::new(FONTS_DIR) {
        paths.extend(font_files(Path::new(font_path), true));
    }
    paths.extend(font_files(Path::new(FALLBACK_FONTS_DIR), false));
    ctx.collection.load_fonts_from_paths(&paths);
    let mut set = |generic: GenericFamily, names: &[&str]| {
        let ids: Vec<_> = names.iter().filter_map(|n| ctx.collection.family_id(n)).collect();
        if !ids.is_empty() {
            ctx.collection.set_generic_families(generic, ids.into_iter());
        }
    };
    set(GenericFamily::SansSerif, &["Noto Sans"]);
    set(GenericFamily::SystemUi, &["Noto Sans"]);
    set(GenericFamily::Monospace, &["Source Code Variable", "Source Code Pro"]);
    set(GenericFamily::Cursive, &["Parisienne"]);
    set(GenericFamily::Fantasy, &["Delius"]);
    // Symbols missing from the book's fonts (▸ ☑ ★ ∑…) amid Latin, Greek or Cyrillic text (and
    // the characters shared by all scripts): the Kindle has no system fonts to fall back on.
    let fallbacks: Vec<_> = SYMBOL_FALLBACKS.iter().filter_map(|n| ctx.collection.family_id(n)).collect();
    if !fallbacks.is_empty() {
        for script in [b"Latn", b"Grek", b"Cyrl", b"Zyyy", b"Zinh"] {
            ctx.collection.set_fallbacks(parley::fontique::Script::from_bytes(*script), fallbacks.iter().copied());
        }
    }
    ctx
}

/// The font files of `dir`, and with `deep` of its folders too (fonts copied to the Kindle are
/// often in a folder per family), but not the hidden ones nor the fallbacks.
fn font_files(dir: &Path, deep: bool) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if deep && name != "fallback" {
                    dirs.push(path);
                }
            } else if path.extension().and_then(|x| x.to_str())
                          .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "otf" | "ttf" | "ttc")) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The families of the fonts in `dir` and its folders, by the names the layout knows them by
/// (the typographic family, as `font-family` matches it). Read once per folder.
pub fn family_names(dir: &Path) -> Vec<String> {
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((d, n)) = names.as_ref() {
        if d == dir {
            return n.clone();
        }
    }
    let mut collection = parley::fontique::Collection::new(parley::fontique::CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    collection.load_fonts_from_paths(font_files(dir, true));
    let mut list: Vec<String> = collection.family_names().map(str::to_string).collect();
    list.sort();
    list.dedup();
    *names = Some((dir.to_path_buf(), list.clone()));
    list
}

/// The book's style sheet with the reader's alignment where the book asks for justified or
/// left aligned text: centered titles and right aligned signatures stay as they are, and so do
/// indented blocks (quotations), which keep the book's own alignment.
pub fn adjust_book_css(css: &str, align: TextAlign) -> String {
    let value = match align {
        TextAlign::Justify => "justify",
        TextAlign::Left => "left",
        TextAlign::Right => "right",
        TextAlign::Center => "center",
    };
    lazy_static::lazy_static! {
        static ref DECLARATION: regex::Regex = regex::Regex::new(r"(?i)(text-align\s*:\s*)(justify|left|start)\b").unwrap();
    }
    let declaration = &*DECLARATION;
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}').map_or(rest.len(), |i| open + i);
        let block = &rest[open..close];
        out.push_str(&rest[..open]);
        // A nested block (`@media … { p {`) is left as it is.
        if block[1..].contains('{') || indented(block) {
            out.push_str(block);
        } else {
            out.push_str(&declaration.replace_all(block, |c: &regex::Captures| format!("{}{}", &c[1], value)));
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    relative_font_sizes(&out).into_owned()
}

/// Font sizes in `px`, `pt` or keywords as `rem`s, against the 16 px (12 pt) a browser starts
/// from: the reader's size is the root's, so the text of books that set theirs in absolute units
/// grows and shrinks with it too.
fn relative_font_sizes(css: &str) -> std::borrow::Cow<'_, str> {
    lazy_static::lazy_static! {
        static ref SIZE: regex::Regex = regex::Regex::new(
            r"(?i)(font-size\s*:\s*)(?:([0-9]*\.?[0-9]+)(px|pt)|(xx-small|x-small|small|medium|large|x-large|xx-large|xxx-large))\b"
        ).unwrap();
    }
    SIZE.replace_all(css, |c: &regex::Captures| {
        let rem = if let Some(n) = c.get(2) {
            let n: f32 = n.as_str().parse().unwrap_or(16.0);
            if c[3].eq_ignore_ascii_case("pt") { n / 12.0 } else { n / 16.0 }
        } else {
            match c[4].to_ascii_lowercase().as_str() {
                "xx-small" => 0.6,
                "x-small" => 0.75,
                "small" => 0.89,
                "large" => 1.2,
                "x-large" => 1.5,
                "xx-large" => 2.0,
                "xxx-large" => 3.0,
                _ => 1.0,
            }
        };
        format!("{}{}rem", &c[1], (rem * 1000.0).round() / 1000.0)
    })
}

// Whether the declarations of a rule set a left margin.
fn indented(block: &str) -> bool {
    let nonzero = |v: &str| v.trim().trim_start_matches(['-', '+']).chars().next().is_some_and(|c| c.is_ascii_digit() && c != '0')
                            || v.trim().starts_with("0.") && v.trim().len() > 2;
    for declaration in block.trim_start_matches('{').split(';') {
        let Some((name, value)) = declaration.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        let value = value.replace("!important", "");
        let parts: Vec<&str> = value.split_whitespace().collect();
        let left = match (name.as_str(), parts.len()) {
            ("margin-left" | "padding-left" | "margin-inline-start", _) => parts.first(),
            ("margin", 4) => parts.get(3),
            ("margin", 2 | 3) => parts.get(1),
            _ => None,
        };
        if left.is_some_and(|v| nonzero(v)) {
            return true;
        }
    }
    false
}

/// Runs of line breaks (`<br/><br/>…`, Word's paragraphs) as one break and a small gap. Only
/// tags change: the text, and so the positions, stay.
pub fn collapse_breaks(html: &str) -> std::borrow::Cow<'_, str> {
    lazy_static::lazy_static! {
        static ref RUNS: regex::Regex = regex::Regex::new(r"(?i)<br\b[^>]*>(?:\s*<br\b[^>]*>)+").unwrap();
    }
    RUNS.replace_all(html, "<br/><span style=\"display: block; height: 0.6em\"></span>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn book_alignment() {
        let css = ".a { text-align: justify; margin: 0 0 8pt } .q { text-align: justify; margin: 0 0 8pt 36pt }\n\
                   .c { text-align: center } @media x { .m { text-align: left } }";
        let out = adjust_book_css(css, TextAlign::Left);
        assert!(out.contains(".a { text-align: left; margin: 0 0 8pt }"), "{}", out);
        assert!(out.contains("margin: 0 0 8pt 36pt"), "{}", out);
        assert!(out.contains(".q { text-align: justify;"), "{}", out);
        assert!(out.contains(".c { text-align: center }"), "{}", out);
    }

    #[test]
    fn absolute_sizes() {
        let css = "body { font-size: 14px } p { font-size:12pt; } .s { font-size: small } h1 { font-size: 1.5em }";
        let out = adjust_book_css(css, TextAlign::Justify);
        assert!(out.contains("body { font-size: 0.875rem }"), "{}", out);
        assert!(out.contains("p { font-size:1rem; }"), "{}", out);
        assert!(out.contains(".s { font-size: 0.89rem }"), "{}", out);
        assert!(out.contains("font-size: 1.5em"), "{}", out);
    }

    #[test]
    fn breaks() {
        let html = "a<br/>b<br class=\"x\"/>\n <br>c";
        assert_eq!(collapse_breaks(html), "a<br/>b<br/><span style=\"display: block; height: 0.6em\"></span>c");
    }
}
