//! Footnotes and endnotes: whether a link leads to one, and its text, read from the chapters'
//! sources (no layout). The reader shows the text in a popup instead of jumping to it.
//!
//! A link leads to a note when the book says so (`epub:type="noteref"` on the link, or
//! `footnote`, `endnote`, `rearnote`, `note`, an `<aside>`, a `doc-footnote` role or a
//! `footnote` class on the target or a near ancestor), or when it looks like one: its text is a
//! marker (`3`, `[12]`, `*`, `†`, or a short text in `<sup>`), the target is a short block (or
//! an anchor at the start of one) that isn't a heading, and something more says it's a note:
//! the call is small (`<sup>`), the target is named like a note (`fn3`, `note-3`), or the note
//! links back (to the call, or by its own number at its start). Links of contents, indexes and
//! page lists, and links to page breaks, are not notes by their looks: index entries are numbers
//! too (`23`, to `<span id="page23"/>` in the middle of a paragraph). A link back from a note to
//! its call (`↩`, or the note's own number at the start of its paragraph) is not a note: it jumps.

use super::source::decode_all;

/// Past this, a note found by its looks only isn't one (a whole section, a long paragraph).
const SHORT_NOTE: usize = 1200;
/// A note is cut here.
const MAX_NOTE: usize = 4000;
/// Ancestors of the target looked at for a note's markup (`<li>` in `<ol class="footnotes">`).
const NOTE_ANCESTORS: usize = 4;

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
                        "param", "source", "track", "wbr"];
const INLINE: &[&str] = &["a", "abbr", "b", "bdi", "bdo", "cite", "code", "em", "font", "i", "kbd",
                          "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "u", "var"];
const BLOCK: &[&str] = &["p", "div", "li", "aside", "section", "dd", "dt", "blockquote", "td", "th",
                         "footer", "article", "h1", "h2", "h3", "h4", "h5", "h6", "table", "tr", "ol", "ul", "dl"];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
/// Where a note's text goes to a new line.
const BREAKS: &[&str] = &["p", "div", "li", "br", "blockquote", "dd", "dt", "tr", "h1", "h2", "h3",
                          "h4", "h5", "h6", "aside", "section"];

/// What the link says about itself, in the source of the chapter it's in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkHint {
    /// `epub:type="noteref"` or `role="doc-noteref"`.
    pub noteref: bool,
    /// Its text, or in a `<sup>`, looks like a note's call.
    pub marker: bool,
    /// A link from a note back to its call.
    pub backlink: bool,
    /// The call is small: in `<sup>`, `<sub>` or `<small>`.
    pub small: bool,
    /// The fragment or the link's class is a note's (`#fn3`, `#note-3`, `class="footnote-ref"`).
    pub named: bool,
    /// In contents, an index or a page list.
    pub nav: bool,
    /// The ids of the call (the link and the inline elements around it), for a note's link back.
    pub call_ids: Vec<String>,
}

#[derive(Debug, Clone)]
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    start: usize,
    end: usize,
    closing: bool,
    self_closing: bool,
}

impl Tag {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn is_void(&self) -> bool {
        self.self_closing || VOID.contains(&self.name.as_str())
    }

    fn is(&self, names: &[&str]) -> bool {
        names.contains(&self.name.as_str())
    }

    /// The words of `epub:type` (any prefix) and `role`, lowercase.
    fn types(&self) -> Vec<String> {
        self.attrs.iter()
            .filter(|(k, _)| k == "role" || k == "type" || k.ends_with(":type"))
            .flat_map(|(_, v)| v.split_whitespace().map(str::to_ascii_lowercase).collect::<Vec<_>>())
            .collect()
    }

    /// The book marks it as a note (or a list of notes).
    fn note_like(&self) -> bool {
        if self.name == "aside" {
            return true;
        }
        let typed = self.types().iter().any(|t| {
            let t = t.trim_start_matches("doc-");
            matches!(t, "footnote" | "footnotes" | "endnote" | "endnotes" | "rearnote" | "rearnotes" | "note" | "notes")
        });
        let class = self.attr("class").unwrap_or_default().to_ascii_lowercase();
        typed || class.contains("footnote") || class.contains("endnote")
    }

    /// Contents, an index, a page list or landmarks.
    fn nav_like(&self) -> bool {
        if self.name == "nav" {
            return true;
        }
        let typed = self.types().iter().any(|t| {
            matches!(t.trim_start_matches("doc-"), "toc" | "index" | "page-list" | "landmarks" | "pagelist")
        });
        let named = [self.attr("class"), self.attr("id")].into_iter().flatten().any(|v| {
            words(v).any(|w| w.starts_with("toc") || w.starts_with("index") || w == "contents"
                             || w == "tableofcontents" || w == "pagelist")
        });
        typed || named
    }

    /// A page break or a page's anchor (`<span epub:type="pagebreak" id="page23"/>`).
    fn page_anchor(&self) -> bool {
        let typed = self.types().iter().any(|t| matches!(t.trim_start_matches("doc-"), "pagebreak" | "page-break"));
        let class = self.attr("class").is_some_and(|c| words(c).any(|w| w.starts_with("page") || w == "pb"));
        let id = self.attr("id").is_some_and(|id| {
            matches!(stem(id).as_str(), "page" | "p" | "pg" | "pb" | "pagebreak" | "pagenum" | "pageno")
        });
        typed || class || id
    }
}

/// The words of an attribute, lowercase (`toc-entry_1` → `toc`, `entry`, `1`).
fn words(value: &str) -> impl Iterator<Item = String> + '_ {
    value.split(|c: char| c.is_whitespace() || c == '-' || c == '_')
         .filter(|w| !w.is_empty())
         .map(str::to_ascii_lowercase)
}

/// An id without its number (`note-12` → `note`, `page_23` → `page`), lowercase.
fn stem(id: &str) -> String {
    id.trim_end_matches(|c: char| c.is_ascii_digit() || "-_.".contains(c)).to_ascii_lowercase()
}

/// An id a note would have (`fn3`, `ftn3`, `n3`, `note-3`, `endnote_3`, `ch2note5`).
fn note_id(id: &str) -> bool {
    let stem = stem(id);
    matches!(stem.as_str(), "fn" | "ftn" | "n" | "en" | "nt" | "fnote") || stem.contains("note")
}

/// A piece of the source.
enum Token {
    Tag(Tag),
    Text(usize, usize),
}

/// The tags and text of `src` from `from` on (comments and the like skipped, the text of
/// `<script>` and `<style>` too).
struct Tokens<'a> {
    src: &'a str,
    i: usize,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        let src = self.src;
        let bytes = src.as_bytes();
        loop {
            if self.i >= bytes.len() {
                return None;
            }
            let i = self.i;
            if bytes[i] != b'<' {
                let end = src[i..].find('<').map_or(src.len(), |j| i + j);
                self.i = end;
                return Some(Token::Text(i, end));
            }
            let rest = &src[i..];
            let skip_to = |pat: &str, from: usize| src[from..].find(pat).map_or(src.len(), |j| from + j + pat.len());
            if rest.starts_with("<!--") {
                self.i = skip_to("-->", i + 4);
            } else if rest.starts_with("<![CDATA[") {
                let end = src[i + 9..].find("]]>").map_or(src.len(), |j| i + 9 + j);
                self.i = (end + 3).min(src.len());
                return Some(Token::Text(i + 9, end));
            } else if rest.starts_with("<?") || rest.starts_with("<!") {
                self.i = skip_to(">", i + 1);
            } else if let Some(tag) = parse_tag(src, i) {
                self.i = tag.end;
                if !tag.closing && !tag.self_closing && tag.is(&["script", "style"]) {
                    let close = format!("</{}", tag.name);
                    let lower = src[tag.end..].to_ascii_lowercase();
                    self.i = lower.find(&close).map_or(src.len(), |j| tag.end + j);
                }
                return Some(Token::Tag(tag));
            } else {
                // A lone `<`: text.
                let end = src[i + 1..].find('<').map_or(src.len(), |j| i + 1 + j);
                self.i = end;
                return Some(Token::Text(i, end));
            }
        }
    }
}

fn tokens(src: &str, from: usize) -> Tokens<'_> {
    Tokens { src, i: from }
}

/// The tag at `start` (a `<`).
fn parse_tag(src: &str, start: usize) -> Option<Tag> {
    let bytes = src.as_bytes();
    let mut i = start + 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    if i == name_start || !bytes[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = src[name_start..i].to_ascii_lowercase();
    // `epub:switch`, `svg:image`: the local name.
    let name = name.rsplit(':').next().unwrap_or_default().to_string();
    let mut attrs = Vec::new();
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
                        let quote = bytes[i] as char;
                        let end = src[i + 1..].find(quote).map_or(src.len(), |j| i + 1 + j);
                        value = decode_all(&src[i + 1..end]);
                        i = (end + 1).min(bytes.len());
                    } else {
                        let value_start = i;
                        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' { i += 1; }
                        value = decode_all(&src[value_start..i]);
                    }
                }
                self_closing = false;
                attrs.push((key, value));
            },
        }
    }
    Some(Tag { name, attrs, start, end: (i + 1).min(bytes.len()), closing, self_closing })
}

/// The elements open at `offset`, outermost first.
fn open_elements(src: &str, offset: usize) -> Vec<Tag> {
    let mut stack: Vec<Tag> = Vec::new();
    for token in tokens(src, 0) {
        let Token::Tag(tag) = token else { continue };
        if tag.start >= offset {
            break;
        }
        if tag.closing {
            if let Some(at) = stack.iter().rposition(|t| t.name == tag.name) {
                stack.truncate(at);
            }
        } else if !tag.is_void() {
            stack.push(tag);
        }
    }
    stack
}

/// Where the content of the element opened by `tag` ends (its closing tag).
fn element_end(src: &str, tag: &Tag) -> usize {
    if tag.is_void() {
        return tag.end;
    }
    let mut stack = vec![tag.name.clone()];
    for token in tokens(src, tag.end) {
        let Token::Tag(t) = token else { continue };
        if t.closing {
            if let Some(at) = stack.iter().rposition(|n| *n == t.name) {
                stack.truncate(at);
                if stack.is_empty() {
                    return t.start;
                }
            }
        } else if !t.is_void() {
            stack.push(t.name);
        }
    }
    src.len()
}

/// The text between `start` and `end`, a line per paragraph, spaces collapsed.
fn text_of(src: &str, start: usize, end: usize) -> String {
    let mut raw = String::new();
    for token in tokens(&src[..end], start) {
        match token {
            Token::Text(a, b) => raw.push_str(&decode_all(&src[a..b])),
            Token::Tag(tag) if tag.is(BREAKS) => raw.push('\n'),
            Token::Tag(_) => (),
        }
    }
    raw.lines()
       .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
       .filter(|line| !line.is_empty())
       .collect::<Vec<_>>()
       .join("\n")
}

/// A note's call: `3`, `[12]`, `*`, `†`, `iv`, `12a`.
fn is_marker(text: &str) -> bool {
    let t = text.trim().trim_matches(|c: char| "[](){}.,".contains(c) || c.is_whitespace());
    let count = t.chars().count();
    if count == 0 || t.chars().any(char::is_whitespace) {
        return false;
    }
    let letters = t.chars().filter(|c| c.is_alphabetic()).count();
    let digits = t.chars().filter(|c| c.is_numeric()).count();
    match letters {
        0 => count <= 6,
        1..=2 => count <= 4,
        _ => digits > 0 && count <= 4,
    }
}

fn is_return_mark(text: &str) -> bool {
    let t = text.trim().trim_matches(|c: char| "[]()".contains(c) || c == '\u{FE0E}' || c == '\u{FE0F}');
    matches!(t, "↩" | "↑" | "^" | "⤴" | "↵") || t.eq_ignore_ascii_case("back") || t.eq_ignore_ascii_case("return")
}

/// What the first `<a>` of `src` linking to `href` says about itself (nothing when there's none).
pub fn link_hint(src: &str, href: &str) -> LinkHint {
    let found = tokens(src, 0).find_map(|token| match token {
        Token::Tag(tag) if !tag.closing && tag.name == "a" && tag.attr("href") == Some(href) => Some(tag),
        _ => None,
    });
    let Some(anchor) = found else { return LinkHint::default() };
    let types = anchor.types();
    let noteref = types.iter().any(|t| t == "noteref" || t == "doc-noteref");
    let end = element_end(src, &anchor);
    let text = text_of(src, anchor.end, end);
    let ancestors = open_elements(src, anchor.start);
    let in_sup = ancestors.iter().any(|t| t.name == "sup")
                 || tokens(&src[..end], anchor.end).any(|t| matches!(t, Token::Tag(t) if t.name == "sup"));
    let small = in_sup || ancestors.iter().rev().take(NOTE_ANCESTORS).any(|t| t.is(&["sub", "small"]));
    let marker = is_marker(&text) || (in_sup && !text.is_empty() && text.chars().count() <= 8);
    let fragment = href.rsplit_once('#').map_or("", |(_, f)| f);
    let named = note_id(fragment)
                || anchor.attr("class").is_some_and(|c| words(c).any(|w| w.contains("note") || w.starts_with("fn")));
    let nav = ancestors.iter().any(Tag::nav_like);
    // The call's ids: the link's, and those of the inline elements around it (`<sup id="r2">`).
    let call_ids = std::iter::once(&anchor)
        .chain(ancestors.iter().rev().take_while(|t| t.is(INLINE)))
        .filter_map(|t| t.attr("id"))
        .map(str::to_string)
        .collect();
    // The note's own number at the start of the note, back to its call.
    let block = ancestors.iter().rev().find(|t| t.is(BLOCK));
    let leads_block = block.is_some_and(|b| {
        let before = text_of(src, b.end, anchor.start);
        let all = text_of(src, b.end, element_end(src, b));
        before.is_empty() && all.chars().count() > text.chars().count() + 1
    });
    let backlink = types.iter().any(|t| t == "doc-backlink" || t == "backlink")
                   || is_return_mark(&text)
                   || (!noteref && ancestors.iter().rev().take(NOTE_ANCESTORS).any(Tag::note_like))
                   || (!noteref && leads_block);
    LinkHint { noteref, marker, backlink, small, named, nav, call_ids }
}

/// The note (`block`) links back to its call: to one of `call_ids`, or by a marker at its start
/// (`<p id="n3"><a href="ch1.xhtml#r3">3.</a> The note.</p>`).
fn links_back(src: &str, block: &Tag, call_ids: &[String]) -> bool {
    let end = element_end(src, block);
    let mut text_before = false;
    let mut first = true;
    for token in tokens(&src[..end], block.end) {
        match token {
            Token::Text(a, b) => text_before |= !decode_all(&src[a..b]).trim().is_empty(),
            Token::Tag(tag) if !tag.closing && tag.name == "a" => {
                let Some(href) = tag.attr("href") else { continue };
                let fragment = href.rsplit_once('#').map(|(_, f)| f);
                if fragment.is_some_and(|f| call_ids.iter().any(|id| id == f)) {
                    return true;
                }
                if first && !text_before && is_marker(&text_of(src, tag.end, element_end(src, &tag))) {
                    return true;
                }
                first = false;
            },
            Token::Tag(_) => (),
        }
    }
    false
}

/// The text of the note whose element starts at `offset` in `src` (the `<` of the element with
/// the link's fragment as id), if the link (`hint`) leads to a note.
pub fn note_text(src: &str, offset: usize, hint: &LinkHint) -> Option<String> {
    if hint.backlink {
        return None;
    }
    let target = parse_tag(src, offset).filter(|t| !t.closing)?;
    let ancestors = open_elements(src, offset);
    // An anchor (`<a id="fn3"/>`) in the note: the note is the block around it.
    let inline = target.is(INLINE) || target.is_void();
    let block = if inline {
        ancestors.iter().rev().find(|t| t.is(BLOCK))?.clone()
    } else {
        target.clone()
    };
    // An anchor in the middle of a paragraph is a place in it (a page, an index's entry), not a note.
    let leads_block = !inline || text_of(src, block.end, target.start).is_empty();
    if block.is(HEADINGS) || target.is(HEADINGS) || block.is(&["body", "html"]) {
        return None;
    }
    let explicit = target.note_like() || block.note_like()
                   || ancestors.iter().rev().take(NOTE_ANCESTORS).any(Tag::note_like);
    let mut text = text_of(src, block.end, element_end(src, &block));
    text = text.trim_end_matches(|c: char| is_return_mark(&c.to_string()) || c.is_whitespace()).to_string();
    // A link back at the start (`[←1]`, `↑ 3`): the arrow is for the page, not the popup.
    let back = |c: char| matches!(c, '←' | '↑' | '↩' | '⤴');
    if let Some(first) = text.split_whitespace().next().filter(|w| w.chars().any(back)) {
        let rest = text[text.find(first).unwrap_or(0) + first.len()..].trim_start();
        // `↑ 3`: the number goes too.
        let rest = match rest.split_whitespace().next() {
            Some(n) if first.chars().all(back) && is_marker(n) && rest.len() > n.len() => rest[n.len()..].trim_start(),
            _ => rest,
        };
        text = rest.to_string();
    }
    let length = text.chars().count();
    if length == 0 {
        return None;
    }
    let looks = hint.marker && length <= SHORT_NOTE && leads_block && !hint.nav && !target.page_anchor()
                && (hint.small || hint.named || links_back(src, &block, &hint.call_ids));
    let is_note = hint.noteref || explicit || looks;
    if !is_note {
        return None;
    }
    if length > MAX_NOTE {
        text = text.chars().take(MAX_NOTE).collect::<String>() + "…";
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(src: &str, href: &str, id: &str) -> Option<String> {
        let hint = link_hint(src, href);
        let offset = *super::super::source::Source::scan(src).ids.get(id)?;
        note_text(src, offset, &hint)
    }

    #[test]
    fn epub3_footnotes() {
        let src = r##"<p>Text<a epub:type="noteref" href="#n1">1</a> and more.</p>
            <aside epub:type="footnote" id="n1"><p>The <i>first</i> note.</p></aside>"##;
        assert_eq!(note(src, "#n1", "n1").as_deref(), Some("The first note."));
    }

    #[test]
    fn noteref_to_another_file() {
        // The link is in one chapter, the note in another.
        let chapter = r##"<p>Word<a href="notes.xhtml#en4" epub:type="noteref">4</a>.</p>"##;
        let notes = r##"<section epub:type="endnotes"><ol>
            <li id="en4"><p>Ibid., p. 12 &amp; 13.</p><p>Second paragraph.</p></li></ol></section>"##;
        let hint = link_hint(chapter, "notes.xhtml#en4");
        assert!(hint.noteref);
        let offset = notes.find("<li").unwrap();
        assert_eq!(note_text(notes, offset, &hint).as_deref(), Some("Ibid., p. 12 & 13.\nSecond paragraph."));
    }

    #[test]
    fn calibre_style_anchor_in_a_paragraph() {
        // No markup but a number in <sup> and an anchor at the start of a short paragraph.
        let src = r##"<p>Said so<sup><a href="#fn2" id="r2">[2]</a></sup>.</p>
            <p class="x"><a id="fn2"></a><a href="#r2">2.</a> A short note. <a href="#r2">↩</a></p>"##;
        assert_eq!(note(src, "#fn2", "fn2").as_deref(), Some("2. A short note."));
    }

    #[test]
    fn links_back_from_a_note_jump() {
        let src = r##"<p>Said so<sup><a href="#fn2" id="r2">2</a></sup>, a long paragraph.</p>
            <p id="fn2"><a href="#r2">2</a> The note.</p>
            <div class="footnotes"><p id="fn3">Three <a href="#r3">back</a></p></div>"##;
        // The note's own number, at the start of its paragraph.
        assert!(link_hint(src, "#r2").backlink);
        assert_eq!(note(src, "#r2", "r2"), None);
        assert!(link_hint(src, "#r3").backlink);
        assert!(!link_hint(src, "#fn2").backlink);
    }

    #[test]
    fn marked_notes_with_a_plain_link() {
        let src = r##"<p>Text<a href="#d">*</a>.</p><div class="footnote" id="d">Asterisk note.</div>
            <ol class="endnotes"><li id="e">Listed note.</li></ol><p>See <a href="#e">this</a>.</p>"##;
        assert_eq!(note(src, "#d", "d").as_deref(), Some("Asterisk note."));
        // The target is marked as a note: whatever the link's text.
        assert_eq!(note(src, "#e", "e").as_deref(), Some("Listed note."));
    }

    #[test]
    fn ordinary_links_jump() {
        let src = r##"<p><a href="#c2">Chapter Two</a></p><p><a href="#c3">3</a></p>
            <h2 id="c2">Chapter Two</h2><p>Its text.</p>
            <h2 id="c3">Three</h2>
            <p>See <a href="#sec">the next section</a>.</p><p id="sec">A short paragraph.</p>"##;
        // Not a marker.
        assert_eq!(note(src, "#c2", "c2"), None);
        // A marker, but to a heading.
        assert_eq!(note(src, "#c3", "c3"), None);
        // A short target, but the link's text isn't a note's call.
        assert_eq!(note(src, "#sec", "sec"), None);
    }

    #[test]
    fn long_targets_are_not_notes() {
        let long = "word ".repeat(400);
        let src = format!(r##"<p>x<a href="#t">7</a></p><p id="t">{}</p>"##, long);
        assert_eq!(note(&src, "#t", "t"), None);
        // Unless the book says it's a note.
        let src = format!(r##"<p>x<a epub:type="noteref" href="#t">7</a></p><p id="t">{}</p>"##, long);
        assert!(note(&src, "#t", "t").is_some());
    }

    #[test]
    fn arrows_back_at_the_start_are_left_out() {
        let src = r##"<p>Text<sup><a href="#note_1">1</a></sup>.</p>
            <div class="calibre"><p id="note_1"><a href="#ref_1">[←1]</a></p><p>The note itself.</p></div>"##;
        // A paragraph holding only the arrow back is no note.
        let src2 = r##"<p>Text<sup><a href="#n2">2</a></sup>.</p><p id="n2"><a href="#r2">↑</a> 2 Second note.</p>"##;
        assert_eq!(note(src2, "#n2", "n2").as_deref(), Some("Second note."));
        let src3 = r##"<p>Text<sup><a href="#n3">3</a></sup>.</p><div id="n3"><p><a href="#r3">[←3]</a></p><p>Third note.</p></div>"##;
        assert_eq!(note(src3, "#n3", "n3").as_deref(), Some("Third note."));
        // Only an arrow: not a note.
        assert_eq!(note(src, "#note_1", "note_1"), None);
    }

    #[test]
    fn index_entries_jump() {
        // A book's index: page numbers to anchors in the middle of paragraphs.
        let index = r##"<section epub:type="index"><p>Money, <a href="ch3.xhtml#page23">23</a>,
            <a href="ch3.xhtml#p45">45</a></p></section>"##;
        let unmarked = r##"<p class="ind">Money, <a href="ch3.xhtml#page23">23</a>, <a href="ch3.xhtml#x9">9</a></p>"##;
        let chapter = r##"<p>Saving is hard,<span id="page23"/> they say, and <a id="x9"></a>spending easy.</p>
            <p><span epub:type="pagebreak" id="p45" title="45"/>Next page.</p>"##;
        for (src, href, id) in [(index, "ch3.xhtml#page23", "page23"), (index, "ch3.xhtml#p45", "p45"),
                                (unmarked, "ch3.xhtml#page23", "page23"), (unmarked, "ch3.xhtml#x9", "x9")] {
            let hint = link_hint(src, href);
            assert!(hint.marker);
            let offset = *super::super::source::Source::scan(chapter).ids.get(id).unwrap();
            assert_eq!(note_text(chapter, offset, &hint), None, "{}", href);
        }
    }

    #[test]
    fn contents_jump() {
        let toc = r##"<nav epub:type="toc"><ol><li><a href="#c4">IV</a></li></ol></nav>
            <p class="toc-entry"><a href="#c5">V</a></p><p><a href="#c6">VI</a></p>
            <p id="c4">IV. The Return</p><p id="c5">V</p><div id="c6"><p>VI. Home again.</p></div>"##;
        for id in ["c4", "c5", "c6"] {
            assert_eq!(note(toc, &format!("#{}", id), id), None, "{}", id);
        }
    }

    #[test]
    fn plain_numbers_need_more() {
        // A plain number to a short paragraph: a note when it's named like one or links back.
        let src = r##"<p>Text<a href="#x1" id="c1">1</a>, more<a href="#x2">2</a> and<a href="#fn3">3</a>.</p>
            <p id="x1">The first note. <a href="#c1">↩</a></p><p id="x2">Just a paragraph.</p>
            <p id="fn3">The third note.</p>"##;
        assert_eq!(note(src, "#x1", "x1").as_deref(), Some("The first note."));
        assert_eq!(note(src, "#x2", "x2"), None);
        assert_eq!(note(src, "#fn3", "fn3").as_deref(), Some("The third note."));
    }

    #[test]
    fn markers() {
        for m in ["1", "[12]", "(3)", "*", "†", "‡", "a", "iv", "12a", "§4"] {
            assert!(is_marker(m), "{}", m);
        }
        for m in ["Next", "Chapter 1", "", "the", "notes"] {
            assert!(!is_marker(m), "{}", m);
        }
    }

    #[test]
    fn scripts_comments_and_void_elements() {
        let src = r##"<p>a<a href="#n">1</a></p><!-- <p id="n">fake</p> -->
            <div id="n"><img src="x.png"/><br>Real<script>var s = "</p>";</script> note</div>"##;
        assert_eq!(note(src, "#n", "n").as_deref(), Some("Real note"));
    }
}
