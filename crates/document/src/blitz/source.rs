//! Byte offsets in a chapter's source: the text between its tags (entities decoded) and the
//! elements with an id, without building a tree. Positions are taken from here (see `crate::book`),
//! and the DOM's text nodes are matched against these runs (`TextMap`).

use std::collections::VecDeque;
use fxhash::FxHashMap;
use crate::helpers::CHARACTER_ENTITIES;

/// Text between two tags, as the DOM has it (entities decoded), and where it is in the source.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    /// (offset in `text`, offset in the source) at the start and after each entity.
    marks: Vec<(usize, usize)>,
}

impl Run {
    /// The source offset of the byte `index` of `text`.
    pub fn source_offset(&self, index: usize) -> usize {
        let i = self.marks.partition_point(|(t, _)| *t <= index).saturating_sub(1);
        let (t, s) = self.marks[i];
        s + index.saturating_sub(t)
    }
}

#[derive(Debug, Default)]
pub struct Source {
    pub runs: Vec<Run>,
    /// Offset of the `<` of each element with an `id` (or an `<a name>`).
    pub ids: FxHashMap<String, usize>,
    /// `<meta name content>` of the document.
    pub metas: FxHashMap<String, String>,
    /// Offsets of the `<` of each `<img>` and SVG `<image>`, by their `src`/`href` as written.
    pub pictures: FxHashMap<String, VecDeque<usize>>,
}

impl Source {
    pub fn scan(src: &str) -> Source {
        let mut source = Source::default();
        let bytes = src.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'<' {
                let end = memchr(b'<', bytes, i);
                source.push_text(src, i, end);
                i = end;
            } else if src[i..].starts_with("<!--") {
                i = find(src, i + 4, "-->").map_or(bytes.len(), |j| j + 3);
            } else if src[i..].starts_with("<![CDATA[") {
                let end = find(src, i + 9, "]]>").unwrap_or(bytes.len());
                source.runs.push(Run { text: src[i + 9..end].to_string(), marks: vec![(0, i + 9)] });
                i = (end + 3).min(bytes.len());
            } else if src[i..].starts_with("<?") {
                i = find(src, i + 2, "?>").map_or(bytes.len(), |j| j + 2);
            } else if src[i..].starts_with("<!") || src[i..].starts_with("</") {
                i = memchr(b'>', bytes, i) + 1;
            } else {
                i = source.scan_tag(src, i);
            }
        }
        source
    }

    fn push_text(&mut self, src: &str, start: usize, end: usize) {
        let raw = &src[start..end];
        let mut run = Run { text: String::with_capacity(raw.len()), marks: vec![(0, start)] };
        let mut i = 0;
        while let Some(amp) = raw[i..].find('&').map(|j| i + j) {
            run.text.push_str(&raw[i..amp]);
            let decoded = raw[amp..].find(';')
                                    .filter(|&semi| semi <= 32)
                                    .and_then(|semi| decode_entity(&raw[amp..=amp + semi]).map(|c| (c, semi)));
            match decoded {
                Some((chars, semi)) => {
                    run.text.push_str(&chars);
                    i = amp + semi + 1;
                    run.marks.push((run.text.len(), start + i));
                },
                None => {
                    run.text.push('&');
                    i = amp + 1;
                },
            }
        }
        run.text.push_str(&raw[i..]);
        self.runs.push(run);
    }

    // A start tag at `start`: its id, its meta, and the raw text of `<script>`/`<style>` skipped.
    fn scan_tag(&mut self, src: &str, start: usize) -> usize {
        let bytes = src.as_bytes();
        let mut i = start + 1;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
            i += 1;
        }
        let name = src[start + 1..i].to_ascii_lowercase();
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        while i < bytes.len() && bytes[i] != b'>' {
            match bytes[i] {
                b'/' => { self_closing = true; i += 1; },
                c if c.is_ascii_whitespace() => i += 1,
                _ => {
                    let key_start = i;
                    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !b"=>/".contains(&bytes[i]) {
                        i += 1;
                    }
                    let key = src[key_start..i].to_ascii_lowercase();
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() { i += 1; }
                    let mut value = String::new();
                    if i < bytes.len() && bytes[i] == b'=' {
                        i += 1;
                        while i < bytes.len() && bytes[i].is_ascii_whitespace() { i += 1; }
                        if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                            let quote = bytes[i];
                            let end = memchr(quote, bytes, i + 1);
                            value = src[i + 1..end].to_string();
                            i = (end + 1).min(bytes.len());
                        } else {
                            let value_start = i;
                            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' { i += 1; }
                            value = src[value_start..i].to_string();
                        }
                    }
                    self_closing = false;
                    attrs.push((key, value));
                },
            }
        }
        let end = (i + 1).min(bytes.len());
        for (key, value) in &attrs {
            if key == "id" || (key == "name" && name == "a") {
                self.ids.entry(value.clone()).or_insert(start);
            }
        }
        if name == "img" || name == "image" {
            let src = attrs.iter().find(|(k, _)| k == "src" || k == "href" || k == "xlink:href");
            if let Some((_, src)) = src {
                self.pictures.entry(decode_all(src)).or_default().push_back(start);
            }
        }
        if name == "meta" {
            let get = |k: &str| attrs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            if let (Some(key), Some(content)) = (get("name"), get("content")) {
                self.metas.insert(key, decode_all(&content));
            }
        }
        if !self_closing && (name == "script" || name == "style") {
            let close = format!("</{}", name);
            return find_ascii_ci(bytes, end, close.as_bytes()).unwrap_or(bytes.len());
        }
        end
    }
}

fn memchr(byte: u8, bytes: &[u8], from: usize) -> usize {
    bytes[from.min(bytes.len())..].iter().position(|&b| b == byte).map_or(bytes.len(), |j| from + j)
}

/// Where `needle` (lowercase ASCII) is in `bytes` from `from` on, in any case.
fn find_ascii_ci(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes.get(from..)?.windows(needle.len()).position(|w| w.eq_ignore_ascii_case(needle)).map(|j| from + j)
}

fn find(src: &str, from: usize, pat: &str) -> Option<usize> {
    src.get(from..).and_then(|s| s.find(pat)).map(|j| from + j)
}

/// `&amp;`, `&#233;`, `&#xE9;`… as text.
fn decode_entity(entity: &str) -> Option<String> {
    if let Some(chars) = CHARACTER_ENTITIES.get(entity) {
        return Some(chars.to_string());
    }
    let body = entity.strip_prefix("&#")?.strip_suffix(';')?;
    let code = match body.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => body.parse().ok()?,
    };
    char::from_u32(code).map(String::from)
}

pub fn decode_all(s: &str) -> String {
    let mut source = Source::default();
    source.push_text(s, 0, s.len());
    source.runs.pop().map(|r| r.text).unwrap_or_default()
}

/// Source offsets for the DOM's text nodes, matched in document order against the source's runs.
pub struct TextMap<'a> {
    runs: &'a [Run],
    next: usize,
    last: usize,
}

impl<'a> TextMap<'a> {
    pub fn new(source: &'a Source) -> TextMap<'a> {
        TextMap { runs: &source.runs, next: 0, last: 0 }
    }

    /// The run of the next text node with `text`. Text nodes of the tree are given in document
    /// order; a node that matches no run (a parser fix-up) gets the offset of the last match.
    pub fn locate(&mut self, text: &str) -> Located {
        let window = self.runs.len().min(self.next + 64);
        let found = (self.next..window).find(|&i| self.runs[i].text == text)
            .map(|i| (i, 0))
            .or_else(|| (self.next..window).find_map(|i| self.runs[i].text.find(text).map(|at| (i, at))))
            // Past many runs the DOM doesn't have (hidden, dropped): further on, if it's distinctive.
            .or_else(|| (text.trim().len() >= 8).then(|| (window..self.runs.len()).find(|&i| self.runs[i].text == text).map(|i| (i, 0))).flatten());
        match found {
            Some((i, at)) => {
                self.next = if at + text.len() >= self.runs[i].text.len() { i + 1 } else { i };
                self.last = self.runs[i].source_offset(at + text.len());
                Located::Run(i as u32, at as u32)
            },
            None => Located::Near(self.last),
        }
    }
}

/// Where a text node is in the source (`TextMap::locate`), by the index of its run.
#[derive(Debug, Clone, Copy)]
pub enum Located {
    /// In the run of this index, from the byte `at` of its text.
    Run(u32, u32),
    /// Somewhere after this offset.
    Near(usize),
}

impl Located {
    /// The source offset of the byte `index` of the text node.
    pub fn source_offset(&self, source: &Source, index: usize) -> usize {
        match *self {
            Located::Run(run, at) => source.runs[run as usize].source_offset(at as usize + index),
            Located::Near(offset) => offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_keep_their_source_offsets() {
        let src = "<p id=\"a\">Caf&eacute; &amp; tea</p><!-- x --><p>b</p>";
        let source = Source::scan(src);
        assert_eq!(source.ids["a"], 0);
        let texts: Vec<&str> = source.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["Café & tea", "b"]);
        let run = &source.runs[0];
        // "tea" is after "Café & ", in the source after "Caf&eacute; &amp; ".
        assert_eq!(run.source_offset("Café & ".len()), src.find("tea").unwrap());
        assert_eq!(run.source_offset(0), src.find("Caf").unwrap());
        assert_eq!(source.runs[1].source_offset(0), src.rfind('b').unwrap());
    }

    #[test]
    fn scripts_styles_and_metas() {
        let src = "<head><meta name=\"titos-article\" content=\"x&amp;y\"/><style>p<b>{}</style></head><a name=n />t";
        let source = Source::scan(src);
        assert_eq!(source.metas["titos-article"], "x&y");
        assert_eq!(source.ids["n"], src.find("<a").unwrap());
        let texts: Vec<&str> = source.runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["t"]);
    }

    #[test]
    fn text_nodes_are_matched_in_order() {
        let src = "<p>one</p>\n<p>two <i>three</i></p>";
        let source = Source::scan(src);
        let mut map = TextMap::new(&source);
        assert_eq!(map.locate("one").source_offset(&source, 0), src.find("one").unwrap());
        assert_eq!(map.locate("\n").source_offset(&source, 0), src.find('\n').unwrap());
        assert_eq!(map.locate("two ").source_offset(&source, 0), src.find("two").unwrap());
        assert_eq!(map.locate("three").source_offset(&source, 2), src.find("three").unwrap() + 2);
    }

    #[test]
    fn far_text_is_found() {
        let mut src = String::new();
        for i in 0..100 {
            src.push_str(&format!("<p hidden=\"\">{}</p>", i));
        }
        src.push_str("<p>The end of it</p>");
        let source = Source::scan(&src);
        let mut map = TextMap::new(&source);
        assert_eq!(map.locate("The end of it").source_offset(&source, 0), src.find("The end").unwrap());
    }
}
