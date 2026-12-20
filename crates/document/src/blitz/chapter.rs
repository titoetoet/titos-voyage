//! One chapter laid out by Blitz at the page's width, cut into pages: its words (with their
//! boxes and positions), links and pictures, and the painting of a page.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};
use blitz_dom::{BaseDocument, DocumentConfig, Node, NodeId, StyleThreading, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_traits::net::NetProvider;
use blitz_traits::shell::{ColorScheme, Viewport};
use fxhash::FxHashMap;
use parley::{Affinity, Cursor, Selection};
use crate::book::{Pos, Word, Link};
use crate::config::{LayoutConfig, TextAlign};
use crate::framebuffer::Pixmap;
use crate::geom::Boundary;
use crate::image::Image;
use super::resources::{BookFiles, Files, Placeholders, percent_decode};
use super::source::{Source, TextMap, Located};
use super::hyphens;
use super::paint::{self, Clip, Decoded, Glyphs, GrayScene};
use super::style;

/// A box in CSS pixels, from the top left corner of the chapter.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Box2 {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

/// An inline formatting context (a paragraph) and the extent of its lines, in CSS pixels.
#[derive(Debug, Clone, Copy)]
struct Block {
    node: NodeId,
    y0: f32,
    y1: f32,
}

/// A word of a block's layout matched with the DOM's text (`Chapter::align`).
struct Aligned<'d> {
    /// Byte range in the layout's text.
    start: usize,
    end: usize,
    pos: Pos,
    link: Option<Arc<str>>,
    /// The DOM's text for a whole word (soft hyphens kept).
    dom_text: Option<&'d str>,
}

#[derive(Debug, Clone)]
struct ChapterWord {
    text: String,
    rect: Box2,
    pos: Pos,
    link: Option<Arc<str>>,
}

#[derive(Debug, Clone)]
struct Picture {
    /// Its path in the book.
    path: String,
    rect: Box2,
    /// An SVG's `<image>`, which Blitz doesn't draw: drawn over the page, fit inside `rect`
    /// keeping its proportions. Blitz draws the others (`<img>`), as placeholders
    /// (`resources::Placeholders`).
    fit: bool,
    /// Where its tag is in the book, for a page that starts with it.
    pos: Option<Pos>,
}

/// Decoded pictures kept, in bytes at most: those of a few pages (a web page has many small
/// ones), redrawn or turned back to without decoding again.
const MAX_DECODED_BYTES: usize = 12 << 20;

/// The chapter's pictures, decoded at the sizes drawn (`paint::Pictures`).
struct PictureCache {
    files: Files,
    placeholders: Arc<Placeholders>,
    /// Path, width, height, picture; the most recent last.
    decoded: Vec<(String, u32, u32, Arc<Decoded>)>,
}

impl PictureCache {
    // The picture at `path` at `width`×`height` (or, with `fit`, fitting in it).
    fn get(&mut self, path: &str, width: u32, height: u32, fit: bool, samples: usize) -> Option<Arc<Decoded>> {
        if let Some(i) = self.decoded.iter().position(|(p, w, h, _)| p == path && *w == width && *h == height) {
            let entry = self.decoded.remove(i);
            let picture = entry.3.clone();
            self.decoded.push(entry);
            return Some(picture);
        }
        // Read again from the book: kept only decoded, at the size drawn.
        let bytes = self.files.read(path)?;
        let image = if samples < 3 {
            Image::gray_from_memory(path, &bytes)?
        } else {
            Image::from_memory(path, &bytes)?
        };
        let picture = Arc::new(if fit {
            let (iw, ih) = image.dims();
            image.pixmap_alpha((width as f32 / iw).min(height as f32 / ih), samples)?
        } else {
            image.pixmap_alpha_sized(width, height, samples)?
        });
        let size = |d: &Decoded| d.0.data.len() + d.1.as_ref().map_or(0, Vec::len);
        let mut total = size(&picture) + self.decoded.iter().map(|e| size(&e.3)).sum::<usize>();
        while total > MAX_DECODED_BYTES && !self.decoded.is_empty() {
            total -= size(&self.decoded.remove(0).3);
        }
        self.decoded.push((path.to_string(), width, height, picture.clone()));
        Some(picture)
    }
}

impl paint::Pictures for PictureCache {
    fn is_picture(&self, color: [u8; 4]) -> bool {
        self.placeholders.path(color).is_some()
    }

    fn picture(&mut self, color: [u8; 4], width: u32, height: u32, samples: usize) -> Option<Arc<Decoded>> {
        let path = self.placeholders.path(color)?;
        self.get(&path, width, height, false, samples)
    }
}

/// A page: the part of the chapter between `top` and `bottom` (CSS pixels), named by `pos`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    pub top: f32,
    pub bottom: f32,
    pub pos: Pos,
}

pub struct Chapter {
    pub index: usize,
    pub start: Pos,
    pub pages: Vec<Page>,
    doc: HtmlDocument,
    /// The chapter's source and where each text node is in it: words get their positions from
    /// here when a page asks for them.
    source: Source,
    located: FxHashMap<NodeId, Located>,
    /// The soft hyphens put in text nodes (`hyphens::hyphenate`).
    hyphenated: FxHashMap<NodeId, Vec<u32>>,
    blocks: Vec<Block>,
    /// The words of the page asked last (`words`, `links`), by page index.
    page_words: Option<(usize, Vec<ChapterWord>)>,
    pictures: Vec<Picture>,
    cache: PictureCache,
    scale: f32,
    margin: u32,
    width: u32,
    height: u32,
    text_width: u32,
    text_height: u32,
}

pub struct ChapterSource<'a> {
    pub index: usize,
    pub start: Pos,
    pub text: &'a str,
    /// Where the chapter is in the book (`/` separated, no leading `/`), for its URL.
    pub path: Option<&'a str>,
    pub xml: bool,
    /// The book's language, for a chapter that doesn't say.
    pub language: &'a str,
}

impl Chapter {
    pub fn lay_out(src: ChapterSource, cfg: &LayoutConfig, fonts: &blitz_dom::FontContext,
                   files: &Files) -> Chapter {
        let started = Instant::now();
        let source = Source::scan(src.text);
        // A web page (`titos-layout: web`) keeps its own typography and gets more of the screen
        // (`style::scale`, `style::user_style_sheet`): forced on its every element, the book's
        // would push the text out of its buttons, menus and banners.
        let web = source.metas.get(style::LAYOUT_META).is_some_and(|v| v == "web");
        let scale = style::scale(cfg, web);
        let margin = style::margin(cfg, web).min(cfg.width / 3).min(cfg.height / 3);
        let text_width = cfg.width.saturating_sub(2 * margin).max(1);
        let text_height = cfg.height.saturating_sub(2 * margin).max(1);
        let placeholders = Arc::new(Placeholders::default());
        let net = Arc::new(BookFiles { files: files.clone(),
                                       placeholders: placeholders.clone(),
                                       ignore_css: cfg.ignore_document_css,
                                       align: (!web).then_some(cfg.text_align) });
        let config = DocumentConfig {
            viewport: Some(Viewport::new(text_width, text_height, scale, ColorScheme::Light)),
            base_url: src.path.map(|p| format!("file:///{}", p)),
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(),
                                 UserAgentStylesheet::parse(&style::user_style_sheet(cfg, web))],
            net_provider: Some(net as Arc<dyn NetProvider>),
            font_ctx: Some(fonts.clone()),
            style_threading: StyleThreading::Sequential,
            ..Default::default()
        };
        // The book's own style elements go when its style sheets do: as templates, never shown.
        let text = if cfg.ignore_document_css {
            hide_style_elements(src.text)
        } else if web {
            Cow::Borrowed(src.text)
        } else {
            adjust_style_elements(src.text, cfg.text_align)
        };
        let text = match style::collapse_breaks(&text) {
            Cow::Borrowed(_) => text,
            Cow::Owned(t) => Cow::Owned(t),
        };
        let mut doc = if src.xml {
            HtmlDocument::from_xml(&text, config)
        } else {
            HtmlDocument::from_html(&text, config)
        };
        // Where the text nodes are in the source, before soft hyphens change them.
        let language = document_language(&doc).unwrap_or_else(|| src.language.to_string());
        // A web page's lines break as a browser's do: between words.
        let dictionary = if cfg.text_align == TextAlign::Center || web { None } else { hyphens::dictionary(&language) };
        if dictionary.is_some() {
            // Styles first: letter-spaced text is left whole (see `locate_and_hyphenate`).
            style(&mut doc);
        }
        let (located, hyphenated) = locate_and_hyphenate(&mut doc, &source, dictionary.as_deref());
        settle(&mut doc);
        let laid_out = started.elapsed();

        let base = src.path.map(|p| format!("file:///{}", p));
        let mut chapter = Chapter {
            index: src.index,
            start: src.start,
            pages: Vec::new(),
            doc,
            source,
            located,
            hyphenated,
            blocks: Vec::new(),
            page_words: None,
            pictures: Vec::new(),
            cache: PictureCache { files: files.clone(), placeholders, decoded: Vec::new() },
            scale,
            margin,
            width: cfg.width,
            height: cfg.height,
            text_width,
            text_height,
        };
        let mut lines = Vec::new();
        chapter.collect(base.as_deref(), &mut lines);
        let total = content_height(&chapter.doc);
        chapter.paginate(lines, total, src.text.len());
        eprintln!("Chapter {}: laid out in {} ms, {} blocks, {} pages in {} ms.",
                  src.index, laid_out.as_millis(), chapter.blocks.len(), chapter.pages.len(),
                  started.elapsed().as_millis());
        chapter
    }

    // The blocks, pictures and line boxes of the chapter, and where its text nodes are in the
    // source. The words are found when a page asks for them (`page_words`).
    fn collect(&mut self, base: Option<&str>, lines: &mut Vec<(f32, f32)>) {
        let doc: &BaseDocument = &self.doc;
        let mut blocks = Vec::new();
        let mut pictures = Vec::new();
        let mut picture_offsets = self.source.pictures.clone();
        let mut stack: Vec<NodeId> = vec![doc.root_element().id];
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get_node(id) else { continue };
            if let Some(element) = node.element_data() {
                let name: &str = &element.name.local;
                let src = match name {
                    "img" => node.attr(blitz_dom::local_name!("src")).map(str::to_string),
                    "image" => element.attrs().iter()
                                      .find(|a| &*a.name.local == "href")
                                      .map(|a| a.value.clone()),
                    _ => None,
                };
                let pos = src.as_ref()
                             .and_then(|src| picture_offsets.get_mut(src.as_str()))
                             .and_then(|offsets| offsets.pop_front())
                             .map(|offset| self.start + offset);
                if let (Some(src), Some(base)) = (src, base) {
                    // An SVG's <image> has no box of its own: it fills the <svg>'s.
                    let boxed = if name == "image" {
                        ancestor(doc, node, "svg")
                    } else {
                        Some(node)
                    };
                    if let (Some(boxed), Ok(url)) = (boxed, blitz_traits::net::Url::parse(base).and_then(|b| b.join(&src))) {
                        let rect = transformed(doc, boxed, content_box(boxed), self.scale);
                        if rect.y1 > rect.y0 && rect.x1 > rect.x0 {
                            lines.push((rect.y0, rect.y1));
                            pictures.push(Picture { path: percent_decode(url.path()), rect, fit: name == "image", pos });
                        }
                    }
                }
                if node.flags.is_inline_root() {
                    if let Some(layout) = element.inline_layout_data.as_ref() {
                        let (_, oy, unit) = origin(node, layout);
                        let (mut y0, mut y1) = (f32::MAX, f32::MIN);
                        for line in layout.layout.lines() {
                            let m = line.metrics();
                            let (t, b) = (oy + m.block_min_coord / unit, oy + m.block_max_coord / unit);
                            lines.push((t, b));
                            y0 = y0.min(t);
                            y1 = y1.max(b);
                        }
                        if y1 > y0 {
                            blocks.push(Block { node: id, y0, y1 });
                        }
                    }
                }
            }
            // An inline <svg> is one replaced box for the layout, without layout children: its
            // <image>s are found in the DOM.
            let is_svg = node.element_data().is_some_and(|e| &*e.name.local == "svg");
            let children = node.layout_children.borrow();
            match children.as_ref() {
                Some(c) if !is_svg => stack.extend(c.iter().rev().copied()),
                _ => stack.extend(node.children.iter().rev().copied()),
            }
        }
        self.blocks = blocks;
        self.pictures = pictures;
    }

    // The node and text layout of a block.
    fn block_layout(&self, block: &Block) -> Option<(&Node, &blitz_dom::node::TextLayout)> {
        let node = self.doc.get_node(block.node)?;
        let layout = node.element_data()?.inline_layout_data.as_deref()?;
        Some((node, layout))
    }

    // The words of an inline formatting context (a paragraph) in its layout's text, matched with
    // the DOM's text nodes for their positions.
    fn align<'d>(&'d self, root: &'d Node, layout: &'d blitz_dom::node::TextLayout) -> Vec<Aligned<'d>> {
        let doc: &BaseDocument = &self.doc;
        // The DOM's words, in the order the layout's text was built.
        struct DomWord<'d> { key: String, text: &'d str, pos: Pos, link: Option<Arc<str>> }
        let no_hyphens: Vec<u32> = Vec::new();
        let mut dom_words: Vec<DomWord> = Vec::new();
        let mut stack: Vec<NodeId> = root.children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get_node(id) else { continue };
            if let Some(text) = node.text_data() {
                let Some(at) = self.located.get(&id) else { continue };
                let link = link_of(doc, node);
                let inserted = self.hyphenated.get(&id).unwrap_or(&no_hyphens);
                for (start, word) in split_words(&text.content) {
                    let start = hyphens::unhyphenated(inserted, start);
                    dom_words.push(DomWord { key: key(word), text: word,
                                             pos: self.start + at.source_offset(&self.source, start), link: link.clone() });
                }
            } else if node.element_data().is_some_and(|e| e.inline_layout_data.is_none()) {
                stack.extend(node.children.iter().rev().copied());
            }
        }

        let text = layout.text.as_str();
        let mut aligned = Vec::new();
        let mut j = 0;
        let mut last_pos = dom_words.first().map_or(self.start, |w| w.pos);
        for (start, word) in split_words(text) {
            let k = key(word);
            let window = j..dom_words.len().min(j + 8);
            let found = window.clone().find(|&i| dom_words[i].key == k).map(|i| (i, i + 1))
                // A word made of several text nodes (`<a>link</a>.`): its first part, then the rest.
                .or_else(|| window.clone().find(|&i| !dom_words[i].key.is_empty() && k.starts_with(&dom_words[i].key)).map(|i| {
                    let mut covered = dom_words[i].key.len();
                    let mut end = i + 1;
                    while end < dom_words.len() && covered < k.len() && k[covered..].starts_with(&dom_words[end].key) && !dom_words[end].key.is_empty() {
                        covered += dom_words[end].key.len();
                        end += 1;
                    }
                    (i, end)
                }));
            // Parts that aren't all in the same link (`north<a>1</a>`, a note's call glued to its
            // word): a word each, so that the link has a box of its own.
            if let Some((i, next)) = found.filter(|&(i, next)| next > i + 1 && dom_words[i + 1..next].iter().any(|w| w.link != dom_words[i].link)) {
                let mut chars = word.char_indices().peekable();
                for part in &dom_words[i..next] {
                    let part_start = chars.peek().map_or(word.len(), |&(at, _)| at);
                    let mut want = part.key.chars().count();
                    while want > 0 {
                        let Some((_, c)) = chars.next() else { break };
                        want = want.saturating_sub(if c == '\u{AD}' { 0 } else { c.to_lowercase().count() });
                    }
                    let part_end = chars.peek().map_or(word.len(), |&(at, _)| at);
                    if part_end > part_start {
                        aligned.push(Aligned { start: start + part_start, end: start + part_end, pos: part.pos,
                                               link: part.link.clone(), dom_text: None });
                    }
                }
                j = next;
                last_pos = dom_words[i].pos;
                continue;
            }
            let (pos, link, dom_text) = match found {
                Some((i, next)) => {
                    let exact = next == i + 1 && dom_words[i].key == k;
                    j = next;
                    last_pos = dom_words[i].pos;
                    (dom_words[i].pos, dom_words[i].link.clone(), exact.then_some(dom_words[i].text))
                },
                // Generated text (list markers, ::before): no position of its own.
                None => (last_pos, None, None),
            };
            aligned.push(Aligned { start, end: start + word.len(), pos, link, dom_text });
        }
        aligned
    }

    // The position of the first word of the page between `top` and `bottom`.
    fn first_word(&self, top: f32, bottom: f32) -> Option<Pos> {
        // Blocks are in document order, which follows the page's order (mostly: not floats).
        for block in self.blocks.iter().filter(|b| b.y1 > top + 0.5 && b.y0 < bottom - 0.5) {
            let Some((node, layout)) = self.block_layout(block) else { continue };
            let (_, oy, unit) = origin(node, layout);
            let Some(start) = layout.layout.lines().find(|line| {
                let m = line.metrics();
                oy + m.block_max_coord / unit > top + 0.5 && oy + m.block_min_coord / unit < bottom - 0.5
            }).map(|line| line.text_range().start) else { continue };
            if let Some(word) = self.align(node, layout).into_iter().find(|w| w.end > start) {
                return Some(word.pos);
            }
        }
        None
    }

    // The words of the page `page` (their boxes from the layout).
    fn page_words(&mut self, index: usize) -> &[ChapterWord] {
        if self.page_words.as_ref().is_none_or(|(i, _)| *i != index) {
            let page = self.pages[index];
            let mut words = Vec::new();
            for block in self.blocks.iter().filter(|b| b.y1 > page.top && b.y0 < page.bottom) {
                if let Some((node, layout)) = self.block_layout(block) {
                    self.paragraph(node, layout, &page, &mut words);
                }
            }
            words.sort_by_key(|w| w.pos);
            self.page_words = Some((index, words));
        }
        &self.page_words.as_ref().unwrap().1
    }

    // The words of a paragraph on `page`, with their boxes.
    fn paragraph(&self, root: &Node, layout: &blitz_dom::node::TextLayout, page: &Page, words: &mut Vec<ChapterWord>) {
        let (ox, oy, unit) = origin(root, layout);
        // The layout's text on the page: its lines whose middle is on it.
        let mut range: Option<(usize, usize)> = None;
        for line in layout.layout.lines() {
            let m = line.metrics();
            let mid = oy + (m.block_min_coord + m.block_max_coord) / 2.0 / unit;
            if mid >= page.top && mid < page.bottom {
                let r = line.text_range();
                range = Some(range.map_or((r.start, r.end), |(s, e)| (s.min(r.start), e.max(r.end))));
            }
        }
        let Some((first, last)) = range else { return };
        let text = layout.text.as_str();
        for word in self.align(root, layout) {
            if word.end <= first || word.start >= last {
                continue;
            }
            let (start, end) = (word.start, word.end);
            let selection = Selection::new(Cursor::from_byte_index(&layout.layout, start, Affinity::Downstream),
                                           Cursor::from_byte_index(&layout.layout, end, Affinity::Upstream));
            let boxes = selection.geometry(&layout.layout);
            let whole = boxes.len() == 1;
            for (bb, line_index) in boxes {
                let rect = Box2 { x0: ox + bb.x0 as f32 / unit, y0: oy + bb.y0 as f32 / unit,
                                  x1: ox + bb.x1 as f32 / unit, y1: oy + bb.y1 as f32 / unit };
                if rect.x1 <= rect.x0 || !self.on_page(page, &rect) {
                    continue;
                }
                let (seg_start, seg_text) = match (whole, word.dom_text) {
                    (true, Some(t)) => (start, t),
                    (true, None) => (start, &text[start..end]),
                    _ => {
                        let range = layout.layout.lines().nth(line_index).map(|l| l.text_range()).unwrap_or(start..end);
                        let s = range.start.max(start);
                        let e = range.end.min(end);
                        (s, text.get(s..e).unwrap_or(&text[start..end]))
                    },
                };
                // Soft hyphens are no part of the word (and of the source, when put here), but the
                // one a line broke on ends its first part: the reader joins the parts.
                let before = text[start..seg_start].matches('\u{AD}').count() * hyphens::SOFT_HYPHEN_LEN;
                let mut seg_word = seg_text.replace('\u{AD}', "");
                if seg_text.ends_with('\u{AD}') && seg_start + seg_text.len() < end {
                    seg_word.push('\u{AD}');
                }
                words.push(ChapterWord { text: seg_word, rect,
                                         pos: word.pos + (seg_start - start - before), link: word.link.clone() });
            }
        }
    }

    fn paginate(&mut self, mut items: Vec<(f32, f32)>, total: f32, source_len: usize) {
        let page = self.text_height as f32 / self.scale;
        items.retain(|(t, b)| b > t);
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total = total.max(items.iter().map(|(_, b)| *b).fold(0.0, f32::max));
        let mut tops = vec![0.0f32];
        let mut top = 0.0f32;
        while top + page < total - 0.5 {
            let limit = top + page;
            // Move the cut up above anything that would be cut through and fits on a page.
            let mut cut = limit;
            loop {
                let above = items.iter()
                                 .filter(|(t, b)| *t < cut - 0.01 && *b > cut + 0.01 && *t > top + 0.01 && b - t <= page)
                                 .map(|(t, _)| *t)
                                 .fold(cut, f32::min);
                if above >= cut {
                    break;
                }
                cut = above;
            }
            if cut <= top + 1.0 {
                cut = limit;
            }
            // The next page starts with the next thing after the cut, if it's close.
            let next = items.iter().map(|(t, _)| *t).filter(|t| *t >= cut).fold(f32::MAX, f32::min);
            top = if next < cut + page / 4.0 { next } else { cut };
            tops.push(top);
        }

        let mut pages: Vec<Page> = Vec::with_capacity(tops.len());
        for (i, &top) in tops.iter().enumerate() {
            let bottom = tops.get(i + 1).copied().unwrap_or(total.max(top + 1.0));
            // A picture that starts on the page counts as much as a word.
            let first = self.first_word(top, bottom).into_iter()
                                       .chain(self.pictures.iter()
                                                  .filter(|p| p.rect.y0 >= top - 0.5 && p.rect.y0 < bottom - 0.5)
                                                  .filter_map(|p| p.pos))
                                       .min();
            let previous = pages.last().map(|p| p.pos);
            let pos = match (i, first, previous) {
                (0, _, _) => self.start,
                (_, Some(pos), Some(prev)) if pos > prev => pos,
                (_, _, Some(prev)) => prev + 1,
                _ => self.start,
            };
            pages.push(Page { top, bottom, pos: pos.min(self.start + source_len.max(1) - 1).max(previous.map_or(0, |p| p + 1)) });
        }
        self.pages = pages;
    }

    /// The page whose `pos` is the greatest at or before `pos`.
    pub fn page_index(&self, pos: Pos) -> usize {
        self.pages.partition_point(|p| p.pos <= pos).saturating_sub(1)
    }

    fn to_page(&self, page: &Page, r: Box2) -> Boundary {
        let m = self.margin as f32;
        Boundary {
            min: vec2!(r.x0 * self.scale + m, (r.y0 - page.top) * self.scale + m),
            max: vec2!(r.x1 * self.scale + m, (r.y1 - page.top) * self.scale + m),
        }
    }

    fn on_page(&self, page: &Page, r: &Box2) -> bool {
        let mid = (r.y0 + r.y1) / 2.0;
        mid >= page.top && mid < page.bottom
    }

    pub fn words(&mut self, index: usize) -> Vec<Word> {
        let page = self.pages[index];
        self.page_words(index);
        let words = &self.page_words.as_ref().unwrap().1;
        words.iter().map(|w| Word { text: w.text.clone(), rect: self.to_page(&page, w.rect), pos: w.pos }).collect()
    }

    pub fn links(&mut self, index: usize) -> Vec<Link> {
        let page = self.pages[index];
        self.page_words(index);
        let words = &self.page_words.as_ref().unwrap().1;
        let mut links: Vec<Link> = Vec::new();
        for w in words.iter().filter(|w| w.link.is_some()) {
            let uri = w.link.as_deref().unwrap();
            let rect = self.to_page(&page, w.rect);
            // Words of one link on one line make one box.
            match links.last_mut() {
                Some(l) if l.uri == uri && (l.rect.min.y - rect.min.y).abs() < 1.0 => {
                    l.rect.min.x = l.rect.min.x.min(rect.min.x);
                    l.rect.max.x = l.rect.max.x.max(rect.max.x);
                    l.rect.max.y = l.rect.max.y.max(rect.max.y);
                },
                _ => links.push(Link { uri: uri.to_string(), rect }),
            }
        }
        links
    }

    pub fn images(&self, index: usize) -> Vec<Boundary> {
        let page = self.pages[index];
        self.pictures.iter()
            .filter(|p| p.rect.y1 > page.top && p.rect.y0 < page.bottom)
            .map(|p| self.to_page(&page, p.rect))
            .collect()
    }

    /// The path in the book of the picture `n` of page `index` (in `images`' order).
    pub fn picture_path(&self, index: usize, n: usize) -> Option<String> {
        let page = self.pages[index];
        self.pictures.iter()
            .filter(|p| p.rect.y1 > page.top && p.rect.y0 < page.bottom)
            .nth(n)
            .map(|p| p.path.clone())
    }

    pub fn render(&mut self, index: usize, samples: usize, glyphs: &mut Glyphs) -> Pixmap {
        let page = self.pages[index];
        let clip = (((page.bottom - page.top) * self.scale).ceil() as u32).clamp(1, self.text_height);
        self.doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: page.top as f64 });
        let (width, scale, m) = (self.text_width, self.scale as f64, self.margin);
        let mut pixmap = Pixmap::new(self.width, self.height, samples);
        pixmap.data.fill(255);
        let hyphens = self.hyphens(&page);
        {
            // Blitz draws the text area, at the margin, and the pictures where it paints their
            // placeholders.
            let mut scene = GrayScene::new(&mut pixmap, glyphs, (m, m, m + width, m + clip))
                                .with_pictures(&mut self.cache);
            blitz_paint::paint_scene(&mut scene, &mut self.doc, scale, width, clip, m, m);
            // In the margin: the line was broken without room for it.
            for (font, size, coords, x, y) in hyphens {
                scene.draw_hyphen(&font, size, &coords, x, y);
            }
        }

        // SVGs' `<image>`s, over the page.
        let text_area = Clip { x0: 0, y0: m as i32, x1: self.width as i32, y1: (m + clip) as i32 };
        let pictures: Vec<Picture> = self.pictures.iter()
            .filter(|p| p.fit && p.rect.y1 > page.top && p.rect.y0 < page.bottom)
            .cloned().collect();
        for picture in pictures {
            let dest = self.to_page(&page, picture.rect);
            let (dw, dh) = (dest.max.x - dest.min.x, dest.max.y - dest.min.y);
            let (w, h) = (dw.round().max(1.0) as u32, dh.round().max(1.0) as u32);
            let Some(decoded) = self.cache.get(&picture.path, w, h, true, samples) else { continue };
            let (image, alpha) = &*decoded;
            let x0 = dest.min.x as i32 + ((dw - image.width as f32) / 2.0).max(0.0) as i32;
            let y0 = dest.min.y as i32 + ((dh - image.height as f32) / 2.0).max(0.0) as i32;
            paint::blit(&mut pixmap, image, alpha.as_deref(), x0, y0, text_area, 255);
        }
        pixmap
    }

    // The hyphens of the lines of `page` broken on a soft hyphen: font, size, variation, and where
    // the hyphen goes on the page (device pixels, on the baseline).
    fn hyphens(&self, page: &Page) -> Vec<(peniko::FontData, f32, Vec<i16>, f64, f64)> {
        let mut hyphens = Vec::new();
        for block in self.blocks.iter().filter(|b| b.y1 > page.top && b.y0 < page.bottom) {
            let Some((node, layout)) = self.block_layout(block) else { continue };
            let text = layout.text.as_str();
            if !text.contains('\u{AD}') {
                continue;
            }
            let (ox, oy, unit) = origin(node, layout);
            for line in layout.layout.lines() {
                let end = line.text_range().end;
                let m = line.metrics();
                let mid = oy + (m.block_min_coord + m.block_max_coord) / 2.0 / unit;
                if !text[..end].ends_with('\u{AD}') || end == text.len() || mid < page.top || mid >= page.bottom {
                    continue;
                }
                let Some(run) = line.items().filter_map(|item| match item {
                    parley::PositionedLayoutItem::GlyphRun(run) => Some(run),
                    _ => None,
                }).last() else { continue };
                let x = (ox + (run.offset() + run.advance()) / unit) * self.scale + self.margin as f32;
                let y = (oy + run.baseline() / unit - page.top) * self.scale + self.margin as f32;
                let coords = run.run().normalized_coords().iter().map(|c| c.to_bits()).collect();
                hyphens.push((run.run().font().clone(), run.run().font_size() / unit * self.scale, coords, x as f64, y as f64));
            }
        }
        hyphens
    }

}

/// The language the chapter says it's in (`<html lang>`, `xml:lang`).
fn document_language(doc: &BaseDocument) -> Option<String> {
    let root = doc.root_element();
    let element = root.element_data()?;
    element.attrs().iter().find(|a| &*a.name.local == "lang")
           .map(|a| a.value.trim().to_string()).filter(|l| !l.is_empty())
}

/// Where each text node is in the source (matched in document order), and soft hyphens put in
/// the words of those outside headings and code, if there's a dictionary.
fn locate_and_hyphenate(doc: &mut BaseDocument, source: &Source, dictionary: Option<&kl_hyphenate::Standard>)
                        -> (FxHashMap<NodeId, Located>, FxHashMap<NodeId, Vec<u32>>) {
    let mut located = FxHashMap::default();
    let mut changes = Vec::new();
    let mut map = TextMap::new(source);
    // Whether an element's text is letter-spaced: a soft hyphen there gets the spacing too, and
    // shows as a gap in the word ("TAKE AWAYS").
    let mut spaced: FxHashMap<NodeId, bool> = FxHashMap::default();
    let mut stack = vec![(doc.root_node().id, false)];
    while let Some((id, whole)) = stack.pop() {
        let Some(node) = doc.get_node(id) else { continue };
        if let Some(text) = node.text_data() {
            located.insert(id, map.locate(&text.content));
            let letter_spaced = node.parent.is_some_and(|p| *spaced.entry(p).or_insert_with(|| {
                doc.get_node(p).and_then(|n| n.primary_styles())
                   .is_some_and(|s| s.get_inherited_text().letter_spacing.0.to_length().is_none_or(|l| l.px() != 0.0))
            }));
            if let (Some(dictionary), false) = (dictionary, whole || letter_spaced) {
                if let Some(change) = hyphens::hyphenate(dictionary, &text.content) {
                    changes.push((id, change));
                }
            }
        }
        let whole = whole || node.element_data().is_some_and(|e| matches!(&*e.name.local,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "code" | "kbd" | "samp" | "tt" | "title" | "style" | "script"));
        stack.extend(node.children.iter().rev().map(|&c| (c, whole)));
    }
    let mut hyphenated = FxHashMap::default();
    for (id, (text, inserted)) in changes {
        if let Some(data) = doc.get_node_mut(id).and_then(|n| n.text_data_mut()) {
            data.content = text;
            hyphenated.insert(id, inserted);
        }
    }
    (located, hyphenated)
}

/// Where a block's text layout starts (CSS pixels) and the layout's units per CSS pixel.
fn origin(node: &Node, layout: &blitz_dom::node::TextLayout) -> (f32, f32, f32) {
    let unit = layout.layout.scale().max(f32::EPSILON);
    let box_layout = node.final_layout();
    let abs = node.absolute_position(0.0, 0.0);
    (abs.x + box_layout.padding.left + box_layout.border.left,
     abs.y + box_layout.padding.top + box_layout.border.top + layout.block_offset,
     unit)
}

/// The `href` of the link a node is in.
fn link_of(doc: &BaseDocument, node: &Node) -> Option<Arc<str>> {
    let mut current = node.parent.and_then(|p| doc.get_node(p));
    while let Some(n) = current {
        if n.element_data().is_some_and(|e| &*e.name.local == "a") {
            if let Some(href) = n.attr(blitz_dom::local_name!("href")) {
                return Some(Arc::from(href));
            }
        }
        current = n.parent.and_then(|p| doc.get_node(p));
    }
    None
}

/// Computes the styles, once the style sheets are in, without laying out.
fn style(doc: &mut BaseDocument) {
    let deadline = Instant::now() + Duration::from_secs(10);
    doc.handle_messages();
    while doc.has_pending_critical_resources() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
        doc.handle_messages();
    }
    doc.resolve_stylist(0.0);
}

fn settle(doc: &mut BaseDocument) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        doc.handle_messages();
        doc.resolve(0.0);
        if !doc.has_pending_critical_resources() || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The bottom of the lowest box, in CSS pixels.
fn content_height(doc: &BaseDocument) -> f32 {
    let mut bottom = 0.0f32;
    let mut stack = vec![doc.root_element().id];
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get_node(id) else { continue };
        if !node.is_element() {
            continue;
        }
        let abs = node.absolute_position(0.0, 0.0);
        bottom = bottom.max(abs.y + node.final_layout().size.height);
        stack.extend(node.children.iter().copied());
    }
    bottom
}

fn content_box(node: &Node) -> Box2 {
    let l = node.final_layout();
    let abs = node.absolute_position(0.0, 0.0);
    let x0 = abs.x + l.padding.left + l.border.left;
    let y0 = abs.y + l.padding.top + l.border.top;
    Box2 { x0, y0,
           x1: abs.x + l.size.width - l.padding.right - l.border.right,
           y1: abs.y + l.size.height - l.padding.bottom - l.border.bottom }
}

/// `rect` (of `node`, in CSS pixels) moved, scaled, turned as the CSS transforms of `node` and
/// the boxes it's placed in say (`left: 50%; transform: translateX(-50%)` centers a picture),
/// as Blitz paints them: its bounding box. `scale` is device pixels per CSS pixel (the
/// transforms' translations are in device pixels).
fn transformed(doc: &BaseDocument, node: &Node, rect: Box2, scale: f32) -> Box2 {
    let mut rect = kurbo::Rect::new(rect.x0 as f64, rect.y0 as f64, rect.x1 as f64, rect.y1 as f64);
    let mut current = Some(node);
    while let Some(n) = current {
        if let Some(t) = n.transform().as_deref() {
            let [a, b, c, d, e, f] = t.as_coeffs();
            let s = scale.max(f32::EPSILON) as f64;
            let at = n.absolute_position(0.0, 0.0);
            let origin = kurbo::Vec2::new(at.x as f64, at.y as f64);
            let t = kurbo::Affine::translate(origin) * kurbo::Affine::new([a, b, c, d, e / s, f / s])
                    * kurbo::Affine::translate(-origin);
            rect = t.transform_rect_bbox(rect);
        }
        current = n.containing_block().and_then(|id| doc.get_node(id));
    }
    Box2 { x0: rect.x0 as f32, y0: rect.y0 as f32, x1: rect.x1 as f32, y1: rect.y1 as f32 }
}

fn ancestor<'a>(doc: &'a BaseDocument, node: &Node, name: &str) -> Option<&'a Node> {
    let mut current = node.parent.and_then(|p| doc.get_node(p));
    while let Some(n) = current {
        if n.element_data().is_some_and(|e| &*e.name.local == name) {
            return Some(n);
        }
        current = n.parent.and_then(|p| doc.get_node(p));
    }
    None
}

/// The words of `text` (runs between white space) with their byte offsets.
fn split_words(text: &str) -> Vec<(usize, &str)> {
    let mut words = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                words.push((s, &text[s..i]));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        words.push((s, &text[s..]));
    }
    words
}

/// What two spellings of a word have in common (case, soft hyphens).
fn key(word: &str) -> String {
    word.chars().filter(|&c| c != '\u{AD}').flat_map(char::to_lowercase).collect()
}

lazy_static::lazy_static! {
    static ref STYLE_ELEMENT: regex::Regex = regex::Regex::new(r"(?is)(<style\b[^>]*>)(.*?)(</style\s*>)").unwrap();
    static ref STYLE_TEMPLATE: regex::Regex = regex::Regex::new(r"(?is)<style(\s[^>]*)?>(.*?)</style\s*>").unwrap();
}

/// Whether `html` has a `<style` tag (any case), before running a regex over all of it.
fn has_style_element(html: &str) -> bool {
    html.as_bytes().windows(6).any(|w| w.eq_ignore_ascii_case(b"<style"))
}

// The book's style elements with the reader's alignment (`style::adjust_book_css`).
fn adjust_style_elements(html: &str, align: TextAlign) -> Cow<'_, str> {
    if !has_style_element(html) {
        return Cow::Borrowed(html);
    }
    STYLE_ELEMENT.replace_all(html, |c: &regex::Captures| {
        format!("{}{}{}", &c[1], style::adjust_book_css(&c[2], align), &c[3])
    })
}

/// `<style>` elements as `<template>`s: their CSS stays out of the page.
fn hide_style_elements(text: &str) -> Cow<'_, str> {
    if !has_style_element(text) {
        return Cow::Borrowed(text);
    }
    STYLE_TEMPLATE.replace_all(text, "<template$1>$2</template>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_offsets() {
        let words = split_words(" one\u{a0}two  three\n");
        assert_eq!(words, [(1, "one"), (6, "two"), (11, "three")]);
        assert_eq!(key("Ex\u{AD}AMple"), "example");
    }

    #[test]
    fn style_elements_hidden() {
        assert_eq!(hide_style_elements("a<style>p{}</style><STYLE type=\"x\">q</STYLE>b"),
                   "a<template>p{}</template><template type=\"x\">q</template>b");
    }
}
