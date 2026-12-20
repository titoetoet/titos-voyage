//! Finds the main text of an article page, so that a feed item whose feed only carries a
//! summary can be read in full (a small "readability").
//!
//! The page is parsed into a lenient tree, then the article's body is looked for:
//! 1. an element known to hold it (`itemprop="articleBody"`, VnExpress' `fck_detail`, …);
//! 2. otherwise the element whose paragraphs hold the most text.
//!
//! `article` tries Mozilla's Readability (`dom_smoothie`) between the two.
//!
//! Boilerplate (navigation, comments, related articles, sharing buttons…) is left out.
//! The result is tag soup HTML, to be cleaned by `feeds::sanitize_html`.

use std::collections::HashMap;
use crate::feeds::{parse_tag, plain_text};
use crate::helpers::fold;

/// Elements holding the article's body on common sites, matched on a class token.
const BODY_CLASSES: &[&str] = &[
    "fck_detail",          // VnExpress
    "singular-content",    // Dân trí
    "e-magazine__body",    // Dân trí, long reads
    "knc-content",         // GenK, Kênh 14
    "detail-content",      // Tuổi Trẻ, Thanh Niên
    "detail__content",
    "xfBody",              // Tinh tế (the first post)
    "article-content", "article-body", "article__body", "article__content",
    "entry-content", "post-content", "post-body", "story-body", "content-detail",
    "cms-body", "td-post-content",
];

/// Elements that are never part of the article.
const SKIPPED_TAGS: &[&str] = &["script", "style", "noscript", "template", "iframe", "svg", "canvas", "form",
                                "button", "select", "textarea", "nav", "header", "footer", "aside", "head",
                                "video", "audio", "object", "embed", "dialog", "menu"];
/// Elements whose content is raw text (not parsed).
const RAW_TAGS: &[&str] = &["script", "style", "noscript", "template", "textarea", "svg"];
const VOID_TAGS: &[&str] = &["br", "hr", "img", "wbr", "source", "input", "meta", "link", "col", "area",
                             "embed", "track", "param", "base"];
/// Opening one of these closes an open paragraph.
const BLOCK_TAGS: &[&str] = &["p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "table", "figure",
                              "blockquote", "section", "article", "pre", "dl", "hr"];
/// Class or id words of boilerplate blocks.
const BOILERPLATE: &[&str] = &["comment", "related", "relate-", "share", "social", "sidebar", "footer",
                               "breadcrumb", "banner", "advert", "ads-", "-ads", "_ads", "popup", "modal",
                               "newsletter", "subscribe", "recommend", "readmore", "read-more", "login",
                               "register", "author-list", "box-category", "tags", "tag-list", "keyword",
                               "print", "rating", "vote", "toolbar", "menu", "masthead", "promo", "sponsor",
                               "detail-author", "author-box", "author-info", "author-wrapper",
                               // "Original link" boxes, inline "read also" boxes.
                               "link-source", "sourcelink", "copy-link", "link-callout", "xemthem",
                               "tinlienquan", "tin-lien-quan", "onenews", "box-tin", "box_tin"];
/// Openings of the lines that lead elsewhere (folded: lowercase, no accents).
const JUNK_PREFIXES: &[&str] = &["xem them", "doc them", "xem tiep", "tin lien quan", "bai lien quan",
                                 "tin cung chuyen muc", "co the ban quan tam", "ban co the quan tam",
                                 "copy link", "link bai goc", "lay link", "nguon bai viet", "link goc",
                                 "read more", "related", "see also", "also read"];
/// Elements that hold blocks of text: dropped when they only hold a link.
const BLOCKS: &[&str] = &["p", "div", "li", "ul", "ol", "h2", "h3", "h4", "h5", "h6", "section", "figure",
                          "table", "tr", "td", "blockquote", "dl", "dd", "dt"];

/// The least text, in characters, that counts as an article.
const MIN_ARTICLE_LEN: usize = 200;

#[derive(Debug)]
enum Node {
    Text(String),
    Elem(Elem),
}

#[derive(Debug, Default)]
struct Elem {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
    /// Measures of the subtree, filled once by `measure` after parsing: computing them
    /// again at each level of nesting made pages with deep trees quadratic.
    stats: Stats,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Stats {
    boilerplate: bool,
    text_len: usize,
    link_text_len: usize,
    own_text_len: usize,
    commas: usize,
}

/// Inline elements: their text is part of the paragraph holding them.
const INLINE_TAGS: &[&str] = &["a", "b", "strong", "i", "em", "span", "u", "font", "small", "sup", "sub", "mark"];

impl Elem {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|c| c.split_ascii_whitespace().any(|t| t == class))
    }

    /// Fills `stats` in the whole subtree, children first.
    fn measure(&mut self) {
        let mut stats = Stats { boilerplate: self.compute_boilerplate(), ..Stats::default() };
        for child in &mut self.children {
            match child {
                Node::Text(text) => {
                    let len = text_len(text);
                    stats.text_len += len;
                    stats.own_text_len += len;
                    stats.commas += text.matches(',').count();
                },
                Node::Elem(e) => {
                    e.measure();
                    let s = e.stats;
                    stats.commas += s.commas;
                    if INLINE_TAGS.contains(&e.name.as_str()) {
                        stats.own_text_len += s.own_text_len;
                    }
                    if e.name == "a" {
                        stats.link_text_len += s.text_len;
                    }
                    if !s.boilerplate {
                        stats.text_len += s.text_len;
                        if e.name != "a" {
                            stats.link_text_len += s.link_text_len;
                        }
                    }
                },
            }
        }
        self.stats = stats;
    }

    fn is_boilerplate(&self) -> bool {
        self.stats.boilerplate
    }

    fn compute_boilerplate(&self) -> bool {
        if SKIPPED_TAGS.contains(&self.name.as_str()) {
            return true;
        }
        if self.attr("hidden").is_some() || self.attr("aria-hidden") == Some("true") {
            return true;
        }
        // `type="RelatedOneNews"`: Tuổi Trẻ, Thanh Niên and other sites on the same CMS.
        let words = ["class", "id", "type", "data-component-type"].iter()
                        .filter_map(|a| self.attr(a)).collect::<Vec<_>>().join(" ").to_ascii_lowercase();
        // The body itself may carry such a word ("detail-content share-…"): the known
        // body classes win.
        if BODY_CLASSES.iter().any(|c| self.has_class(c)) {
            return false;
        }
        BOILERPLATE.iter().any(|w| words.contains(w))
    }

    /// Visible text length, in characters, boilerplate left out.
    fn text_len(&self) -> usize {
        self.stats.text_len
    }

    /// Text length of the links, to tell link lists from prose.
    fn link_text_len(&self) -> usize {
        self.stats.link_text_len
    }

    /// The visible text, raw (entities not decoded), boilerplate left out.
    fn raw_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Elem(e) if e.is_boilerplate() => (),
                Node::Elem(e) => {
                    out.push(' ');
                    e.raw_text(out);
                },
            }
        }
    }

    /// Not part of the article although inside it: a block that's only a link (to another
    /// article), "Read more: …", "Original link", a bare URL.
    fn is_junk(&self) -> bool {
        let len = self.text_len();
        if len == 0 || len > 300 {
            return false;
        }
        if BLOCKS.contains(&self.name.as_str()) && self.link_text_len() * 10 >= len * 8 {
            return true;
        }
        let mut raw = String::new();
        self.raw_text(&mut raw);
        let text = plain_text(&raw, 60);
        if text.starts_with("http") && !text.contains(' ') {
            return true;
        }
        let folded = fold(&text);
        let folded = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
        JUNK_PREFIXES.iter().any(|p| folded.starts_with(p))
    }

    /// Text directly inside, or inside inline children: what a paragraph holds.
    fn own_text_len(&self) -> usize {
        self.stats.own_text_len
    }
}

fn text_len(raw: &str) -> usize {
    if raw.contains('&') {
        plain_text(raw, usize::MAX).chars().count()
    } else {
        raw.split_whitespace().map(|w| w.chars().count() + 1).sum::<usize>().saturating_sub(1)
    }
}

// ------------------------------------------------------------------ Parsing

fn parse(html: &str) -> Elem {
    // Same byte offsets: only ASCII letters change.
    let lower = html.to_ascii_lowercase();
    let mut stack: Vec<Elem> = vec![Elem::default()];
    let mut i = 0;
    let close = |stack: &mut Vec<Elem>| {
        let elem = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(Node::Elem(elem));
    };
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            i = lower[i + 4..].find("-->").map_or(html.len(), |e| i + 4 + e + 3);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            i = rest.find('>').map_or(html.len(), |e| i + e + 1);
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').unwrap_or(after.len());
            let name = after[..end].trim().to_ascii_lowercase();
            i += 2 + (end + 1).min(after.len());
            if let Some(pos) = stack.iter().rposition(|e| e.name == name) {
                if pos > 0 {
                    while stack.len() > pos {
                        close(&mut stack);
                    }
                }
            }
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            let (tag, self_closing, len) = parse_tag(rest);
            i += len;
            let name = tag.name;
            if RAW_TAGS.contains(&name.as_str()) {
                if !self_closing {
                    let end_tag = format!("</{}", name);
                    i = lower[i..].find(&end_tag)
                                  .map_or(html.len(), |e| lower[i + e..].find('>').map_or(html.len(), |g| i + e + g + 1));
                }
                continue;
            }
            if BLOCK_TAGS.contains(&name.as_str()) && stack.last().is_some_and(|e| e.name == "p") {
                close(&mut stack);
            }
            if name == "li" {
                if let Some(pos) = stack.iter().rposition(|e| matches!(e.name.as_str(), "li" | "ul" | "ol")) {
                    if stack[pos].name == "li" {
                        while stack.len() > pos {
                            close(&mut stack);
                        }
                    }
                }
            }
            let elem = Elem { name, attrs: tag.attrs, ..Elem::default() };
            if self_closing || VOID_TAGS.contains(&elem.name.as_str()) {
                stack.last_mut().unwrap().children.push(Node::Elem(elem));
            } else {
                stack.push(elem);
            }
        } else {
            let first = rest.chars().next().map_or(1, char::len_utf8);
            let end = rest[first..].find('<').map_or(rest.len(), |e| e + first);
            stack.last_mut().unwrap().children.push(Node::Text(rest[..end].to_string()));
            i += end;
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    let mut root = stack.pop().unwrap();
    root.measure();
    root
}

// ------------------------------------------------------------------ Finding the body

/// The first element, in document order, known to hold an article's body.
fn known_body(elem: &Elem) -> Option<&Elem> {
    for child in &elem.children {
        if let Node::Elem(e) = child {
            if SKIPPED_TAGS.contains(&e.name.as_str()) {
                continue;
            }
            let known = e.attr("itemprop") == Some("articleBody") || BODY_CLASSES.iter().any(|c| e.has_class(c));
            if known && e.text_len() >= MIN_ARTICLE_LEN {
                return Some(e);
            }
            if let Some(found) = known_body(e) {
                return Some(found);
            }
        }
    }
    None
}

/// Scores the elements by the paragraphs they hold: each paragraph gives its parent
/// points for its length and commas, and half of them to its grandparent.
fn scored_body(root: &Elem) -> Option<&Elem> {
    type Scores<'a> = HashMap<*const Elem, (&'a Elem, f32)>;
    fn walk<'a>(elem: &'a Elem, ancestors: &mut Vec<&'a Elem>, scores: &mut Scores<'a>) {
        if elem.is_boilerplate() {
            return;
        }
        let paragraph = match elem.name.as_str() {
            "p" | "pre" | "blockquote" | "li" | "td" => true,
            "div" | "span" | "section" => elem.own_text_len() >= 80,
            _ => false,
        };
        if paragraph {
            let len = elem.text_len();
            if len >= 25 {
                let commas = elem.stats.commas;
                let score = 1.0 + commas as f32 + (len as f32 / 100.0).min(3.0);
                for (depth, ancestor) in ancestors.iter().rev().take(2).enumerate() {
                    let share = if depth == 0 { score } else { score / 2.0 };
                    scores.entry(*ancestor as *const Elem).or_insert((ancestor, 0.0)).1 += share;
                }
            }
        }
        ancestors.push(elem);
        for child in &elem.children {
            if let Node::Elem(e) = child {
                walk(e, ancestors, scores);
            }
        }
        ancestors.pop();
    }

    let mut scores = Scores::new();
    walk(root, &mut Vec::new(), &mut scores);
    scores.into_values()
          .filter(|(e, _)| !std::ptr::eq(*e, root))
          .map(|(e, score)| {
              // Link lists (menus, "read also") score little.
              let len = e.text_len().max(1);
              let density = e.link_text_len() as f32 / len as f32;
              (e, score * (1.0 - density))
          })
          .filter(|(e, _)| e.text_len() >= MIN_ARTICLE_LEN)
          .max_by(|a, b| a.1.total_cmp(&b.1))
          .map(|(e, _)| e)
}

// ------------------------------------------------------------------ Output

fn escape_attr(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

fn serialize(elem: &Elem, out: &mut String) {
    for child in &elem.children {
        match child {
            // Runs of white space (indentation) as one space: the reader's engine keeps them.
            Node::Text(text) => {
                let text = text.replace("&nbsp;", " ").replace("&#160;", " ").replace("&#xa0;", " ");
                let mut space = false;
                for c in text.chars() {
                    if c.is_whitespace() {
                        space = true;
                    } else {
                        if space {
                            out.push(' ');
                            space = false;
                        }
                        out.push(c);
                    }
                }
                if space {
                    out.push(' ');
                }
            },
            // The title: the article page shows its own.
            Node::Elem(e) if e.is_boilerplate() || e.name == "h1" || e.is_junk() => (),
            Node::Elem(e) => {
                out.push('<');
                out.push_str(&e.name);
                for (key, value) in &e.attrs {
                    if matches!(key.as_str(), "href" | "colspan") {
                        out.push_str(&format!(" {}=\"{}\"", key, escape_attr(value)));
                    }
                }
                if VOID_TAGS.contains(&e.name.as_str()) {
                    out.push_str("/>");
                } else {
                    out.push('>');
                    serialize(e, out);
                    out.push_str(&format!("</{}>", e.name));
                }
            },
        }
    }
}

/// The HTML of the article's body in `page`, or `None` when no article was found.
pub fn extract(page: &str) -> Option<String> {
    let root = parse(page);
    known_body(&root).or_else(|| scored_body(&root)).and_then(|body| serialized(body, page.len()))
}

/// The HTML of the article's body in `page` (found at `url`, which makes its links absolute when
/// Readability finds it): a known body first, then Mozilla's Readability (`dom_smoothie`), then
/// the scored body.
pub fn article(page: &str, url: &str) -> Option<String> {
    let root = parse(page);
    if let Some(body) = known_body(&root).and_then(|body| serialized(body, page.len())) {
        return Some(body);
    }
    readability(page, url).or_else(|| scored_body(&root).and_then(|body| serialized(body, page.len())))
}

/// The article's body by Mozilla's Readability.
fn readability(page: &str, url: &str) -> Option<String> {
    let mut reader = dom_smoothie::Readability::new(page, Some(url), None).ok()?;
    let content = reader.parse().ok()?.content.to_string();
    (plain_text(&content, 2 * MIN_ARTICLE_LEN).chars().count() >= MIN_ARTICLE_LEN).then_some(content)
}

fn serialized(body: &Elem, capacity: usize) -> Option<String> {
    let mut out = String::with_capacity(capacity / 4);
    serialize(body, &mut out);
    if plain_text(&out, 2 * MIN_ARTICLE_LEN).chars().count() < MIN_ARTICLE_LEN {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::extract;
    use crate::feeds::plain_text;

    const FILLER: &str = "Mưa lớn kéo dài, nhiều tuyến đường ngập sâu, người dân phải dắt xe, \
                          lực lượng chức năng có mặt để phân luồng giao thông.";

    #[test]
    fn known_class() {
        let page = format!("<html><head><script>var x = '<p>no</p>';</script></head><body>\
            <nav><a href='/'>Trang chủ</a></nav>\
            <article class=\"fck_detail \"><p class=\"Normal\">{0}</p><p>{0}</p>\
            <div class=\"box-related\"><p>Đọc thêm: {0}</p></div></article>\
            <div class=\"comment\"><p>{0}</p></div></body></html>", FILLER);
        let body = extract(&page).unwrap();
        assert_eq!(body.matches("<p").count(), 2, "{}", body);
        assert!(!body.contains("Đọc thêm"));
        assert!(!body.contains("no</p>"));
    }

    #[test]
    fn junk_inside() {
        let page = format!("<body><div itemprop=\"articleBody\"><p>{0}</p><p>{0} <a href=x>liên kết</a>.</p>\
            <div type=\"RelatedOneNews\"><a href=y class=\"OneNewsTitle\">Bài khác</a><p>Tóm tắt bài khác</p></div>\
            <p><a href=z>Công an triệu tập 14 thanh thiếu niên</a></p>\
            <p>Xem thêm: <a href=w>Một bài</a> và lời dẫn</p>\
            <div>Theo Phụ Nữ Mới <a href=c><i>Copy link</i></a></div>\
            <div><span>Link bài gốc</span> <span>Lấy link</span></div>\
            <p>https://phunumoi.net.vn/bai-viet-123.html</p></div></body>", FILLER);
        let body = extract(&page).unwrap();
        let text = plain_text(&body, usize::MAX);
        assert!(text.contains("liên kết"), "{}", text);
        assert!(text.ends_with("Theo Phụ Nữ Mới"), "{}", text);
    }

    #[test]
    fn scored() {
        let page = format!("<body><div class=\"menu\"><ul><li><a href=a>{0}</a></li></ul></div>\
            <div id=\"main\"><div class=\"x\"><h1>Tiêu đề</h1><p>{0}<p>{0}<p>{0}</div></div>\
            <div class=\"other\"><p>Ngắn.</p></div></body>", FILLER);
        let body = extract(&page).unwrap();
        assert_eq!(body.matches("<p>").count(), 3, "{}", body);
        assert!(!body.contains("Tiêu đề"), "the page shows its own title");
    }

    /// The measures kept on each element are those of a walk over its subtree.
    #[test]
    fn measures() {
        use super::{parse, text_len, Elem, Node, INLINE_TAGS};
        fn naive_text(e: &Elem) -> usize {
            e.children.iter().map(|c| match c {
                Node::Text(t) => text_len(t),
                Node::Elem(e) if e.compute_boilerplate() => 0,
                Node::Elem(e) => naive_text(e),
            }).sum()
        }
        fn naive_links(e: &Elem) -> usize {
            e.children.iter().map(|c| match c {
                Node::Text(_) => 0,
                Node::Elem(e) if e.name == "a" => naive_text(e),
                Node::Elem(e) if e.compute_boilerplate() => 0,
                Node::Elem(e) => naive_links(e),
            }).sum()
        }
        fn naive_own(e: &Elem) -> usize {
            e.children.iter().map(|c| match c {
                Node::Text(t) => text_len(t),
                Node::Elem(e) if INLINE_TAGS.contains(&e.name.as_str()) => naive_own(e),
                _ => 0,
            }).sum()
        }
        fn naive_commas(e: &Elem) -> usize {
            e.children.iter().map(|c| match c {
                Node::Text(t) => t.matches(',').count(),
                Node::Elem(e) => naive_commas(e),
            }).sum()
        }
        fn check(e: &Elem, count: &mut usize) {
            *count += 1;
            assert_eq!(e.is_boilerplate(), e.compute_boilerplate(), "{}", e.name);
            assert_eq!(e.text_len(), naive_text(e), "{}", e.name);
            assert_eq!(e.link_text_len(), naive_links(e), "{}", e.name);
            assert_eq!(e.own_text_len(), naive_own(e), "{}", e.name);
            assert_eq!(e.stats.commas, naive_commas(e), "{}", e.name);
            for c in &e.children {
                if let Node::Elem(e) = c {
                    check(e, count);
                }
            }
        }
        let page = format!("<body><div class=\"menu\"><ul><li><a href=a>{0}</a></li></ul></div>\
            <div id=\"main\"><p>{0} <a class=\"share\" href=s>Chia sẻ, <b>ngay</b></a> &amp; \
            <span>một, <i>hai</i></span></p><div class=\"related\"><a href=r>{0}</a></div>\
            <section><div><span><a href=q>Đọc <em>tiếp</em></a>, rồi</span> {0}</div></section></div>\
            <aside><p>{0}</p></aside></body>", FILLER);
        let root = parse(&page);
        let mut count = 0;
        check(&root, &mut count);
        assert!(count > 15 && root.text_len() > 0 && root.link_text_len() > 0);
    }

    #[test]
    fn too_short() {
        assert!(extract("<body><p>Một câu.</p></body>").is_none());
    }

    /// Pages saved from the sites, when present: `TITOS_ARTICLE_PAGES=dir cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn saved_pages() {
        let dir = std::env::var("TITOS_ARTICLE_PAGES").expect("TITOS_ARTICLE_PAGES");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "html") {
                continue;
            }
            let page = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let start = std::time::Instant::now();
            let body = extract(&page);
            let text = body.as_deref().map(|b| plain_text(b, usize::MAX)).unwrap_or_default();
            println!("== {} ({} ms, {} chars)\n{}\n…\n{}\n", path.display(), start.elapsed().as_millis(),
                     text.chars().count(), text.chars().take(300).collect::<String>(),
                     text.chars().rev().take(450).collect::<Vec<_>>().into_iter().rev().collect::<String>());
        }
    }
}

