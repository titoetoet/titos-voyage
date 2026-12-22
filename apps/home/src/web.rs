//! Web pages for the reader: an article's original page ("Full page") and the pages its links
//! lead to, or their readable text ("Reader view").
//!
//! A page is downloaded with the system's `curl` (as feeds are), with its style sheets and
//! pictures, into a folder of its own under `cache_dir()`; scripts, frames and media are left
//! out, links made absolute. The reader opens its `index.html` (`document::blitz::open`), which
//! finds the other files next to it. `/var/local` is small on the Kindle: the pages go to
//! `/var/tmp`, the `MAX_PAGES` most recent ones kept.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use anyhow::{Error, Context, format_err};
use dom_query::{Document, NodeRef};
use url::Url;
use crate::feeds::{self, decode_text, escape, MAX_PAGE_SIZE};
use ui::adblock::Engine;
use ui::net::{Fetched, FetchError};

/// `<meta name="titos-url" content="…">`: the original address of a page made here.
pub const URL_META: &str = "titos-url";

/// Pictures of the style sheets (backgrounds, icons) downloaded per page, at most.
const MAX_CSS_PICTURES: usize = 30;

/// Style sheets and pictures downloaded per page, at most.
const MAX_ASSETS: usize = 40;
/// A larger file is skipped.
const MAX_ASSET_SIZE: u64 = 2 << 20;
/// The files of a page, at most (the page itself apart).
const MAX_ASSETS_SIZE: u64 = 8 << 20;
/// The files being downloaded, at most: past that the rest is left out, before they fill
/// `/var/tmp` (some are kept out of `MAX_ASSETS_SIZE`, so more than that is downloaded).
const MAX_DOWNLOADS_SIZE: u64 = 2 * MAX_ASSETS_SIZE;
/// Downloads at once.
const THREADS: usize = 6;
/// Pages kept in the cache, and their size: `/var/tmp` is in memory on the Kindle (64 MB for all
/// of `/var`, which a deploy stages Titos in).
const MAX_PAGES: usize = 10;
const MAX_CACHE_SIZE: u64 = 16 << 20;
/// A page downloaded since is opened again as it is (going back, say).
const FRESH: Duration = Duration::from_secs(30 * 60);
/// The widest picture worth getting: the Oasis' screen is 1264 pixels wide upright, the
/// Voyage's 1072 (a little more on their side: pictures are scaled up a little there).
const SCREEN_WIDTH: u32 = 1280;
/// Phones get pages that fit a small screen: Chrome on Android, as it says it is (a word
/// sites don't know, `Kindle`, gets the pages of computers from many of them).
const USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
/// What Chrome on a phone also says, for sites that ask (client hints).
const MOBILE_HINT: &str = "Sec-CH-UA-Mobile: ?1";

/// The folder of the downloaded pages.
fn cache_dir() -> PathBuf {
    #[cfg(target_arch = "arm")]
    return PathBuf::from("/var/tmp/titos-web");
    #[cfg(not(target_arch = "arm"))]
    return std::env::temp_dir().join("titos-web");
}

/// Resolves `href` against `base`; only http/https results, fragments kept. None for mailto:,
/// javascript:, etc.
pub fn resolve(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    let url = match Url::parse(base) {
        Ok(base) => base.join(href).ok()?,
        Err(_) => Url::parse(href).ok()?,
    };
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// Downloads the page at `url` (Google News links resolved) with its style sheets and pictures
/// into a folder of its own, and returns the path of its `index.html`. Blocking.
pub fn fetch_page(url: &str) -> Result<PathBuf, Error> {
    let root = cache_dir();
    let dir = root.join(hash(url));
    let index = dir.join("index.html");
    let age = fs::metadata(&index).and_then(|m| m.modified()).ok()
                                   .and_then(|t| SystemTime::now().duration_since(t).ok());
    if age.is_some_and(|age| age < FRESH) {
        return Ok(index);
    }
    prune(&root, &dir);
    let link = feeds::resolve_link(url)?;
    if dir.exists() {
        fs::remove_dir_all(&dir).ok();
    }
    fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
    let result = save_page(&link, &dir);
    if result.is_err() {
        fs::remove_dir_all(&dir).ok();
    }
    result
}

fn save_page(link: &str, dir: &Path) -> Result<PathBuf, Error> {
    let started = Instant::now();
    let Fetched { body: bytes, url, kind } = curl(link, 30, MAX_PAGE_SIZE)?;
    let fetched = started.elapsed();
    let html = if kind.starts_with("image/") {
        // A picture: shown in a page of its own.
        let name = format!("picture.{}", picture_extension(&bytes).ok_or_else(|| format_err!("unsupported picture"))?);
        fs::write(dir.join(&name), &bytes)?;
        format!("<html><head><meta charset=\"utf-8\"><meta name=\"{}\" content=\"{}\"></head>\
                 <body><img src=\"{}\"></body></html>", URL_META, escape(&url), name)
    } else if kind.is_empty() || kind.contains("html") || kind.contains("xml") || kind.starts_with("text/") {
        let doc = Document::from(decode_text(&bytes));
        let assets = clean(&doc, &url);
        let used = names_used(&doc);
        let cleaned = started.elapsed();
        let mut local = download_assets(&assets, dir, 0, MAX_ASSETS_SIZE, &used);
        let downloaded = started.elapsed();
        let mut pictures = css_pictures(&doc, &url, &local, dir);
        if let Some(engine) = adblock() {
            pictures.retain(|p| !engine.blocks(p, &url));
        }
        // What's left of the size limit.
        let size: u64 = local.values().filter_map(|name| fs::metadata(dir.join(name)).ok()).map(|m| m.len()).sum();
        local.extend(download_assets(&pictures, dir, assets.len(), MAX_ASSETS_SIZE.saturating_sub(size), &used));
        localize(&doc, &url, &|url| local.get(url).cloned());
        localize_css(&doc, &url, &local, dir);
        let html = doc.html().to_string();
        eprintln!("Web page: {} KB in {} ms, made fit by {} ms, files by {} ms; {} of {} files ({} KB), {} ms in all.",
                  bytes.len() >> 10, fetched.as_millis(), cleaned.as_millis(), downloaded.as_millis(),
                  local.len(), assets.len() + pictures.len(),
                  local.values().filter_map(|name| fs::metadata(dir.join(name)).ok()).map(|m| m.len()).sum::<u64>() >> 10,
                  started.elapsed().as_millis());
        html
    } else {
        return Err(format_err!("not a web page ({})", kind.split(';').next().unwrap_or(&kind)));
    };
    let index = dir.join("index.html");
    // Written last: a complete page is one with an index.
    feeds::write_atomically(&index, html.as_bytes())?;
    Ok(index)
}

/// The readable article of `url` (as `feeds::fetch_article` finds it), as a full HTML page
/// styled like `feeds::article_html`'s, with the `URL_META` meta. Blocking.
pub fn reader_page(url: &str) -> Result<String, Error> {
    let link = feeds::resolve_link(url)?;
    let html = decode_text(&feeds::download(&link, 25, MAX_PAGE_SIZE)?);
    let body = crate::readable::article(&html, &link).ok_or_else(|| format_err!("no article found in the page"))?;
    let doc = Document::from(html.as_str());
    let title = doc.select("meta[property=\"og:title\"]").attr("content")
                   .map(|t| t.to_string())
                   .filter(|t| !t.trim().is_empty())
                   .unwrap_or_else(|| doc.select("title").text().to_string());
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    // Links absolute, for the reader to follow.
    let body = Document::from(body.as_str());
    absolute_links(&body, &link, &link);
    let body = body.select("body").inner_html().to_string();
    let body = feeds::sanitize_html(&body);
    Ok(format!("<html><head><title>{title}</title><meta name=\"{meta}\" content=\"{url}\"/>{style}</head>\
                <body><p class=\"source\">{source}</p><h1>{title}</h1>{body}</body></html>",
               title = escape(&title), meta = URL_META, url = escape(&link), style = feeds::ARTICLE_STYLE,
               source = escape(&feeds::host(&link)), body = body))
}

// ------------------------------------------------------------------ Rewriting

/// Rewrites a downloaded page for the reader: what `fetch_page` does, with `local` giving the
/// file name of a downloaded style sheet or picture (by its absolute URL).
pub fn rewrite(html: &str, url: &str, local: &dyn Fn(&str) -> Option<String>) -> String {
    let doc = Document::from(html);
    clean(&doc, url);
    localize(&doc, url, local);
    doc.html().to_string()
}

/// The page's `<base href>`, or where it was downloaded from.
fn page_base(doc: &Document, url: &str) -> String {
    doc.select("base[href]").attr("href").and_then(|href| resolve(url, &href)).unwrap_or_else(|| url.to_string())
}

/// Leaves out what the reader can't show (scripts, frames, media), unwraps `<noscript>`, picks
/// the pictures' sources and makes the URLs absolute (the page is at `url`). Returns the files
/// to download: style sheets first, then pictures, at most `MAX_ASSETS`.
fn clean(doc: &Document, url: &str) -> Vec<String> {
    let base = &page_base(doc, url);
    doc.select("script, iframe, frame, frameset, video, audio, object, embed, template, canvas, portal, dialog")
       .remove();
    // Refreshes, other links (icons, preloads…), and our own metas (`titos-article`…).
    doc.select("meta[http-equiv], meta[charset], meta[name^=\"titos-\"], base, picture source").remove();
    for link in doc.select("link").nodes() {
        let rel = link.attr("rel").map(|r| r.to_ascii_lowercase()).unwrap_or_default();
        let media = link.attr("media").map(|m| m.to_ascii_lowercase()).unwrap_or_default();
        if !rel.split_whitespace().any(|r| r == "stylesheet") || rel.contains("alternate")
           || (media.contains("print") && !media.contains("screen")) {
            link.remove_from_parent();
        }
    }
    // Lazy pictures: the real one is often a placeholder's sibling, in a `<noscript>`.
    for noscript in doc.select("noscript").nodes() {
        if !noscript.inner_html().contains("<img") {
            continue;
        }
        if let Some(prev) = noscript.prev_element_sibling().filter(|p| p.has_name("img")) {
            prev.remove_from_parent();
        }
    }
    // `<picture>`s, their `<source>`s gone, as the `<img>` in them: a picture placed over its
    // box (`position: absolute`) inside one would be laid out where the `<picture>` is in the
    // line, not where the box is.
    doc.root().strip_elements(&["noscript", "picture"]);
    // What needs scripts or a form to do anything (buttons, fields), and what the page hides.
    doc.select("button, input, select, textarea, [role=\"button\"]:not([href]), [hidden]").remove();
    remove_ads(doc);
    let adblock = adblock();
    if let Some(engine) = &adblock {
        hide_ads(doc, engine, url);
    }
    // Pictures and style sheets of ad servers aren't downloaded.
    let blocked = |asset: &str| adblock.as_ref().is_some_and(|e| e.blocks(asset, url));
    // Boxes over the page (headers, buttons, banners) stay where they are in it.
    for node in doc.select("[style]").nodes() {
        let style = node.attr("style").unwrap_or_default();
        node.set_attr("style", &fit_css(&unfix(&style)));
    }
    for node in doc.select("style").nodes() {
        let css = node.text();
        node.set_text(unfix(&css).as_str());
    }

    let mut sheets = Vec::new();
    for link in doc.select("link").nodes() {
        match link.attr("href").and_then(|href| resolve(base, &href)).filter(|u| !blocked(u)) {
            Some(url) => {
                link.set_attr("href", &url);
                sheets.push(url);
            },
            None => link.remove_from_parent(),
        }
    }
    let mut pictures = Vec::new();
    for img in doc.select("img").nodes() {
        match picture_source(img).and_then(|src| resolve(base, &src)).filter(|u| !blocked(u)) {
            Some(url) => {
                img.set_attr("src", &url);
                pictures.push(url);
            },
            None => img.remove_from_parent(),
        }
        img.remove_attrs(&["srcset", "sizes", "loading", "data-src", "data-srcset", "data-lazy-src",
                           "data-lazy-srcset", "data-original", "data-url"]);
    }
    absolute_links(doc, base, url);
    remove_empty(doc);
    // Of the page's own style, the rules for what's left of it.
    let used = names_used(doc);
    for node in doc.select("style").nodes() {
        let css = node.text();
        node.set_text(fit_css(&prune_css(&css, &used)).as_str());
    }

    let mut assets: Vec<String> = Vec::new();
    for url in sheets.into_iter().chain(pictures) {
        if assets.len() < MAX_ASSETS && !assets.contains(&url) {
            assets.push(url);
        }
    }
    assets
}

/// Absolute `<a href>`s (from `base`): the reader follows http(s) ones. Fragments within the
/// page (at `url`) stay.
fn absolute_links(doc: &Document, base: &str, url: &str) {
    let page = url.split('#').next().unwrap_or(url);
    for a in doc.select("a[href]").nodes() {
        let href = a.attr("href").unwrap_or_default();
        if href.starts_with('#') {
            continue;
        }
        match resolve(base, &href) {
            Some(url) => match url.split_once('#') {
                Some((at, fragment)) if at == page => a.set_attr("href", &format!("#{}", fragment)),
                _ => a.set_attr("href", &url),
            },
            None => a.remove_attr("href"),
        }
    }
}

/// The source of `img` worth downloading: a lazy loader's, the widest of `srcset` that the
/// screen needs, `src` last. Not `data:` URLs (placeholders, mostly).
fn picture_source(img: &NodeRef) -> Option<String> {
    let attr = |name: &str| img.attr(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && !v.starts_with("data:"));
    attr("data-src").or_else(|| attr("data-lazy-src")).or_else(|| attr("data-original"))
        .or_else(|| attr("data-srcset").or_else(|| attr("data-lazy-srcset")).or_else(|| attr("srcset"))
                     .and_then(|set| best_candidate(&set)))
        .or_else(|| attr("src"))
}

/// `a.jpg 480w, b.jpg 1024w, c.jpg 2048w` → `b.jpg`: the widest up to the screen's width
/// (the narrowest when all are wider); `1x` (or the first) for density descriptors.
fn best_candidate(srcset: &str) -> Option<String> {
    let candidates: Vec<(&str, &str)> = srcset.split(',')
        .filter_map(|c| {
            let mut parts = c.split_whitespace();
            let url = parts.next()?;
            Some((url, parts.next().unwrap_or("")))
        })
        .filter(|(url, _)| !url.starts_with("data:"))
        .collect();
    let widths: Vec<(&str, u32)> = candidates.iter()
        .filter_map(|(url, d)| d.strip_suffix('w').and_then(|w| w.parse().ok()).map(|w| (*url, w)))
        .collect();
    if !widths.is_empty() {
        return widths.iter().filter(|(_, w)| *w <= SCREEN_WIDTH).max_by_key(|(_, w)| *w)
                     .or_else(|| widths.iter().min_by_key(|(_, w)| *w))
                     .map(|(url, _)| url.to_string());
    }
    candidates.iter().find(|(_, d)| *d == "1x").or(candidates.first()).map(|(url, _)| url.to_string())
}

/// Points the style sheets and pictures at their downloaded files (`local`), leaving out those
/// that weren't, and adds the charset and `URL_META`.
fn localize(doc: &Document, url: &str, local: &dyn Fn(&str) -> Option<String>) {
    for (selector, attr) in [("link[href]", "href"), ("img[src]", "src")] {
        for node in doc.select(selector).nodes() {
            match node.attr(attr).and_then(|v| local(&v)) {
                Some(name) => node.set_attr(attr, &name),
                None => node.remove_from_parent(),
            }
        }
    }
    remove_empty(doc);
    let head = doc.select("head");
    head.prepend_html("<meta charset=\"utf-8\">");
    head.append_html(format!("<meta name=\"{}\" content=\"{}\">", URL_META, escape(url)));
    // The reader keeps the page's own spacing (`document::blitz`).
    head.append_html("<meta name=\"titos-layout\" content=\"web\">");
    head.append_html(FIT_STYLE);
}

/// Pages, even phones', may be made for wider screens than the reader's: nothing wider than its
/// parent, so text isn't cut at the right edge, and pictures keep their proportions when made
/// narrower. Rows (`display: flex`) stay as a phone shows them: a menu that scrolls sideways
/// shows what fits, its items as wide as their words (a `min-width` of 0 would let them shrink
/// and their words overlap; the wide ones of computers' pages are `fit_css`'s). Made to wrap,
/// rows of a set height would lose their second line. An SVG keeps the size the page gives it
/// (icons).
const FIT_STYLE: &str = "<style>\
    html, body { width: auto !important; min-width: 0 !important }\
    body * { max-width: 100% !important; box-sizing: border-box }\
    img, picture { height: auto !important }\
    pre { white-space: pre-wrap !important }\
    </style>";

/// Words of an `id` or `class` that name an advertisement, and words containing one.
const AD_WORDS: &[&str] = &["ad", "ads", "adv", "advert", "adm", "qc", "dfp", "gpt"];
const AD_PARTS: &[&str] = &["leaderboard", "adsbygoogle", "advertisement", "quangcao", "sponsor", "taboola",
                            "outbrain"];

/// Leaves out the places of advertisements (filled by scripts, they'd stay empty boxes): the
/// elements named so (`id`, `class`) with next to no text in them.
fn remove_ads(doc: &Document) {
    for node in doc.select("[id], [class], ins, zone").nodes() {
        let names = format!("{} {}", node.attr("id").unwrap_or_default(), node.attr("class").unwrap_or_default());
        let lower = names.to_ascii_lowercase();
        // Words split at punctuation and at camelCase: `admWrap` → `adm`, `Wrap`.
        let mut words = Vec::new();
        for part in names.split(|c: char| !c.is_ascii_alphanumeric()) {
            let mut word = String::new();
            for c in part.chars() {
                if c.is_ascii_uppercase() && !word.is_empty() && !word.ends_with(|w: char| w.is_ascii_uppercase()) {
                    words.push(std::mem::take(&mut word));
                }
                word.push(c.to_ascii_lowercase());
            }
            words.push(word);
        }
        let named = node.has_name("ins") || node.has_name("zone")
                    || words.iter().any(|w| AD_WORDS.contains(&w.as_str()))
                    || AD_PARTS.iter().any(|p| lower.contains(p));
        if named && node.text().split_whitespace().map(str::len).sum::<usize>() < 40 {
            node.remove_from_parent();
        }
    }
}

/// The ad blocker, when it's on in Settings and its lists were downloaded (`ui::adblock`,
/// files in Titos' folder). Read once: Settings runs while Titos is stopped.
fn adblock() -> Option<Arc<Engine>> {
    static ENGINE: OnceLock<Option<Arc<Engine>>> = OnceLock::new();
    ENGINE.get_or_init(|| Engine::load(Path::new(".")).map(Arc::new)).clone()
}

/// A generic rule that would take this much text away is wrong about this page: kept.
const MAX_HIDDEN_TEXT: usize = 1500;

/// Leaves out what the filter lists hide on the page at `url`.
fn hide_ads(doc: &Document, engine: &Engine, url: &str) {
    let hiding = engine.hiding(url);
    if hiding.off {
        return;
    }
    let keep = |node: &NodeRef| node.has_name("html") || node.has_name("body") || node.has_name("head")
                                || node.text().len() > MAX_HIDDEN_TEXT;
    for node in doc.select("[id], [class]").nodes() {
        let (id, class) = (node.attr("id"), node.attr("class"));
        if engine.hides_element(&hiding, id.as_deref(), class.as_deref()) && !keep(node) {
            node.remove_from_parent();
        }
    }
    // Those that may match (the page has the classes and ids they ask for: most of a list's
    // are for other sites) and that the CSS engine reads, all at once: one walk of the page.
    let used = names_used(doc);
    let selectors: Vec<&str> = hiding.selectors.iter().copied()
        .filter(|s| selectors_may_match(s, &used) && dom_query::Matcher::new(s).is_ok())
        .collect();
    if selectors.is_empty() {
        return;
    }
    let Ok(matcher) = dom_query::Matcher::new(&selectors.join(", ")) else { return };
    for node in doc.select_matcher(&matcher).nodes().iter().filter(|n| !keep(n)) {
        node.remove_from_parent();
    }
}

/// `position: fixed` and `sticky` as `static`: on paper, nothing floats over the page.
fn unfix(css: &str) -> String {
    lazy_static::lazy_static! {
        static ref FLOATING: regex::Regex = regex::Regex::new(r"(?i)position\s*:\s*(fixed|sticky)").unwrap();
    }
    FLOATING.replace_all(css, "position: static").into_owned()
}

/// Style sheets' pictures to download (backgrounds, icons…): those of the downloaded style
/// sheets (`local` by URL, in `dir`) and of the page's `<style>`s (the page is at `url`),
/// at most `MAX_CSS_PICTURES`.
fn css_pictures(doc: &Document, url: &str, local: &HashMap<String, String>, dir: &Path) -> Vec<String> {
    let base = page_base(doc, url);
    let mut sources: Vec<(String, String)> = local.iter().filter(|(_, name)| name.ends_with(".css"))
        .filter_map(|(url, name)| fs::read_to_string(dir.join(name)).ok().map(|css| (url.clone(), css)))
        .collect();
    sources.sort();
    sources.extend(doc.select("style").nodes().iter().map(|n| (base.clone(), n.text().to_string())));
    let mut pictures = Vec::new();
    for (sheet, css) in &sources {
        for href in css_urls(css) {
            match resolve(sheet, &href) {
                Some(u) if pictures.len() < MAX_CSS_PICTURES && !pictures.contains(&u) && !local.contains_key(&u) =>
                    pictures.push(u),
                _ => (),
            }
        }
    }
    pictures
}

/// The `url(…)`s of `css`, `data:` ones left out.
fn css_urls(css: &str) -> Vec<String> {
    CSS_URL.captures_iter(css).map(|c| c[1].trim().to_string())
           .filter(|u| !u.is_empty() && !u.starts_with("data:") && !u.starts_with('#')).collect()
}

lazy_static::lazy_static! {
    static ref CSS_URL: regex::Regex = regex::Regex::new(r#"url\(\s*['"]?([^'")]*)['"]?\s*\)"#).unwrap();
}

/// Points the `url(…)`s of `css` (at `sheet`) at the downloaded files (`local` by URL), the
/// others at nothing.
fn localize_urls(css: &str, sheet: &str, local: &HashMap<String, String>) -> String {
    CSS_URL.replace_all(css, |c: &regex::Captures| {
        let href = c[1].trim();
        if href.starts_with("data:") || href.starts_with('#') {
            return c[0].to_string();
        }
        match resolve(sheet, href).and_then(|u| local.get(&u)) {
            Some(name) => format!("url(\"{}\")", name),
            None => "none".to_string(),
        }
    }).into_owned()
}

/// `localize_urls` for the downloaded style sheets (in `dir`) and the page's `<style>`s.
fn localize_css(doc: &Document, url: &str, local: &HashMap<String, String>, dir: &Path) {
    let base = page_base(doc, url);
    for (sheet, name) in local.iter().filter(|(_, name)| name.ends_with(".css")) {
        if let Ok(css) = fs::read_to_string(dir.join(name)) {
            fs::write(dir.join(name), localize_urls(&css, sheet, local)).ok();
        }
    }
    for node in doc.select("style").nodes() {
        let css = node.text();
        node.set_text(localize_urls(&css, &base, local).as_str());
    }
}

/// The class names and ids of a page, for `prune_css`.
pub struct Names {
    classes: HashSet<String>,
    ids: HashSet<String>,
}

fn names_used(doc: &Document) -> Names {
    let mut names = Names { classes: HashSet::new(), ids: HashSet::new() };
    for node in doc.select("[class]").nodes() {
        names.classes.extend(node.attr("class").unwrap_or_default().split_whitespace().map(str::to_string));
    }
    for node in doc.select("[id]").nodes() {
        names.ids.insert(node.attr("id").unwrap_or_default().to_string());
    }
    names
}

/// Leaves out of `css` the rules no element of the page can match (a class or id it doesn't
/// have: big sites ship one style sheet for all their pages, and the reader's engine reads all
/// of it, slowly on the Kindle), print styles, animations and fonts.
fn prune_css(css: &str, used: &Names) -> String {
    let mut out = String::with_capacity(css.len() / 4);
    let mut rest = css;
    loop {
        rest = skip_blank(rest);
        if rest.is_empty() {
            break;
        }
        let Some(open) = find_outside(rest, &['{', ';']) else {
            // A broken end: kept as it is.
            out.push_str(rest);
            break;
        };
        let prelude = &rest[..open];
        if rest.as_bytes()[open] == b';' {
            // `@charset`, `@namespace`… (or a stray `;`).
            out.push_str(&rest[..=open]);
            rest = &rest[open + 1..];
            continue;
        }
        let close = block_end(rest, open);
        let body = &rest[open + 1..close.min(rest.len())];
        let next = &rest[(close + 1).min(rest.len())..];
        if let Some(at) = prelude.trim_start().strip_prefix('@') {
            let name = at.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or("").to_ascii_lowercase();
            let media = at.to_ascii_lowercase();
            match name.as_str() {
                "media" if media.contains("print") && !media.contains("screen") && !media.contains("all") => (),
                "media" | "supports" | "layer" | "container" | "document" | "-moz-document" => {
                    let inner = prune_css(body, used);
                    if !inner.trim().is_empty() {
                        out.push_str(prelude);
                        out.push('{');
                        out.push_str(&inner);
                        out.push_str("}\n");
                    }
                },
                n if n.ends_with("keyframes") || n == "font-face" || n == "page" => (),
                _ => {
                    out.push_str(&rest[..(close + 1).min(rest.len())]);
                    out.push('\n');
                },
            }
        } else if selectors_may_match(prelude, used) {
            out.push_str(prelude.trim());
            out.push('{');
            out.push_str(body);
            out.push_str("}\n");
        }
        rest = next;
    }
    out
}

/// Whitespace and comments at the start of `css`, skipped.
fn skip_blank(mut css: &str) -> &str {
    loop {
        css = css.trim_start();
        match css.strip_prefix("/*") {
            Some(comment) => css = comment.find("*/").map_or("", |end| &comment[end + 2..]),
            None => match css.strip_prefix("<!--").or_else(|| css.strip_prefix("-->")) {
                Some(rest) => css = rest,
                None => return css,
            },
        }
    }
}

/// The first of `chars` in `css` outside strings, comments and parentheses.
fn find_outside(css: &str, chars: &[char]) -> Option<usize> {
    let bytes = css.as_bytes();
    let (mut i, mut depth) = (0, 0usize);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'"' | b'\'' => i = string_end(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(bytes.len(), |e| i + 2 + e + 1);
            },
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            c if depth == 0 && chars.contains(&(c as char)) => return Some(i),
            _ => (),
        }
        i += 1;
    }
    None
}

/// Where the string starting at `bytes[start]` ends (its closing quote).
fn string_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != quote && bytes[i] != b'\n' {
        if bytes[i] == b'\\' {
            i += 1;
        }
        i += 1;
    }
    i
}

/// The `}` closing the block opened at `css[open]` (`css.len()` when there's none).
fn block_end(css: &str, open: usize) -> usize {
    let bytes = css.as_bytes();
    let (mut i, mut depth) = (open + 1, 1usize);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'"' | b'\'' => i = string_end(bytes, i),
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(bytes.len(), |e| i + 2 + e + 1);
            },
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            },
            _ => (),
        }
        i += 1;
    }
    bytes.len()
}

/// Whether one of the selectors of `list` may match an element of the page: all the classes
/// and ids it asks for are in the page. What's in parentheses (`:not(.a)`, `:is(…)`) and
/// brackets doesn't count; neither do tags or attributes (kept whatever they are).
fn selectors_may_match(list: &str, used: &Names) -> bool {
    let mut selectors = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in list.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth <= 0 => {
                selectors.push(&list[start..i]);
                start = i + 1;
            },
            _ => (),
        }
    }
    selectors.push(&list[start..]);
    selectors.iter().any(|selector| {
        let mut chars = selector.chars().peekable();
        let mut depth = 0i32;
        while let Some(c) = chars.next() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                '\\' => { chars.next(); },
                '"' | '\'' => {
                    while let Some(d) = chars.next() {
                        if d == '\\' {
                            chars.next();
                        } else if d == c {
                            break;
                        }
                    }
                },
                '.' | '#' if depth <= 0 => {
                    let mut name = String::new();
                    while let Some(&d) = chars.peek() {
                        if d == '\\' {
                            chars.next();
                            if let Some(e) = chars.next() {
                                name.push(e);
                            }
                        } else if d.is_alphanumeric() || d == '-' || d == '_' || !d.is_ascii() {
                            name.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    // `.5em` in a broken selector, say: not a name.
                    if name.is_empty() || name.starts_with(|d: char| d.is_ascii_digit()) {
                        continue;
                    }
                    let found = if c == '.' { used.classes.contains(&name) } else { used.ids.contains(&name) };
                    if !found {
                        return false;
                    }
                },
                _ => (),
            }
        }
        true
    })
}

/// A `min-width` wider than this (CSS pixels) is a computer screen's, not the reader's (`fit_css`).
const WIDE_PX: f32 = 360.0;

/// Grids and columns made for wide screens, one column on the Kindle's: their items one under
/// the other (and columns of a fraction of the width as wide as they need, a line of their own
/// when that's wider than the screen). Heights of the screen's (`100vh`: sidebars, banners) are a whole page on paper:
/// as high as what's in them. Widths at least a computer screen's (`min-width`, over `WIDE_PX`) go.
fn fit_css(css: &str) -> String {
    lazy_static::lazy_static! {
        static ref GRID: regex::Regex = regex::Regex::new(r"(?i)display\s*:\s*(inline-)?grid\b").unwrap();
        static ref COLUMNS: regex::Regex = regex::Regex::new(r"(?i)(^|[;{\s])(column-count|columns)\s*:[^;}]*").unwrap();
        static ref SCREEN_HEIGHT: regex::Regex = regex::Regex::new(r"(?i)(^|[;{\s])(min-)?height\s*:[^;}]*\d(d|s|l)?vh\b[^;}]*").unwrap();
        // `min-width: 980px`: a computer's screen (it would win over `max-width`).
        static ref WIDE: regex::Regex = regex::Regex::new(r"(?i)(^|[;{\s])min-width\s*:\s*(\d+(\.\d+)?)px[^;}]*").unwrap();
        // `width: 33%`, `width: calc(25% - 16px)`, `width: calc(100% - 294px)` (beside a sidebar)…
        static ref NARROW: regex::Regex = regex::Regex::new(r"(?i)(^|[;{\s])width\s*:\s*(calc\(\s*)?(\d+(\.\d+)?)%[^;}]*").unwrap();
    }
    let css = GRID.replace_all(css, |c: &regex::Captures| if c.get(1).is_some() { "display: inline-block" } else { "display: block" });
    let css = COLUMNS.replace_all(&css, "${1}column-count: auto");
    let css = SCREEN_HEIGHT.replace_all(&css, "${1}${2}height: auto");
    let css = WIDE.replace_all(&css, |c: &regex::Captures| match c[2].parse::<f32>() {
        Ok(px) if px > WIDE_PX => format!("{}min-width: 0", &c[1]),
        _ => c[0].to_string(),
    });
    // Columns side by side, too narrow on the Kindle for a line of text: each on lines of its own.
    NARROW.replace_all(&css, |c: &regex::Captures| {
        let beside = c.get(2).is_some() && c[0].contains('-');
        match c[3].parse::<f32>() {
            Ok(percent) if percent < 50.0 || beside => format!("{}width: auto", &c[1]),
            _ => c[0].to_string(),
        }
    }).into_owned()
}

/// Boxes of the page with nothing in them to show (no text, no picture): left by scripts that
/// didn't run, or held for advertisements, they would leave blank space, whole blank pages.
fn remove_empty(doc: &Document) {
    for node in doc.select("div, section, aside, article, figure, header, footer, nav, ul, ol, li, p, center, main, zone").nodes() {
        if node.parent().is_none() || node.text().chars().any(|c| !c.is_whitespace()) {
            continue;
        }
        let shown = |n: &NodeRef| ["img", "svg", "picture", "hr", "table", "math", "object"].iter().any(|t| n.has_name(t));
        if node.descendants_it().any(|n| shown(&n)) {
            continue;
        }
        node.remove_from_parent();
    }
}

// ------------------------------------------------------------------ Downloading

/// Downloads `assets` into `dir`, `THREADS` at once, within the size limits, naming them from
/// `first` on, `budget` bytes in all (the first ones first). Returns their file names by URL.
/// One curl for all: it keeps its connections to a host open from one file to the next, where
/// a curl per file would start each with a TLS handshake (most of the time it takes on the
/// Kindle).
fn download_assets(assets: &[String], dir: &Path, first: usize, budget: u64, used: &Names) -> HashMap<String, String> {
    if assets.is_empty() {
        return HashMap::new();
    }
    let jobs: Vec<(String, PathBuf)> = assets.iter().enumerate()
        .map(|(i, url)| (url.clone(), dir.join(format!("{}.tmp", first + i))))
        .collect();
    ui::net::ensure_online(ui::net::WAIT);
    let kinds = match curl_all(&jobs, 30, MAX_ASSET_SIZE, MAX_DOWNLOADS_SIZE) {
        Ok(kinds) => kinds,
        Err(e) => {
            eprintln!("Can't download the files of the page: {:#}.", e);
            return HashMap::new();
        },
    };
    let mut total = 0;
    let mut found = HashMap::new();
    for (i, (url, tmp)) in jobs.iter().enumerate() {
        let result = (|| {
            let kind = kinds.get(&i).ok_or_else(|| format_err!("not downloaded"))?;
            let bytes = fs::read(tmp)?;
            let size = bytes.len() as u64;
            if size > MAX_ASSET_SIZE || total + size > budget {
                return Err(format_err!("too large"));
            }
            total += size;
            let name = save_asset(url, kind, &bytes, dir, first + i, used)?;
            Ok::<_, Error>(name)
        })();
        fs::remove_file(tmp).ok();
        match result {
            Ok(name) => { found.insert(url.clone(), name); },
            Err(e) => eprintln!("Can't download {}: {:#}.", url, e),
        }
    }
    found
}

/// Saves a downloaded style sheet (made smaller: `prune_css`) or picture as file number `i`
/// of `dir`. Returns its name.
fn save_asset(url: &str, kind: &str, bytes: &[u8], dir: &Path, i: usize, used: &Names) -> Result<String, Error> {
    let (name, bytes) = if kind.contains("css") || (kind.is_empty() && url.split(['?', '#']).next().unwrap_or(url).ends_with(".css")) {
        (format!("{}.css", i), fit_css(&prune_css(&adjust_css(&decode_text(bytes)), used)).into_bytes())
    } else {
        let ext = picture_extension(bytes).ok_or_else(|| format_err!("not a supported picture ({})", kind))?;
        (format!("{}.{}", i, ext), bytes.to_vec())
    };
    fs::write(dir.join(&name), bytes)?;
    Ok(name)
}

/// Leaves the fonts out (the reader has its own) and the imports (not downloaded); nothing
/// floats (`unfix`).
fn adjust_css(css: &str) -> String {
    lazy_static::lazy_static! {
        static ref FONT_FACE: regex::Regex = regex::Regex::new(r"(?is)@font-face\s*\{[^}]*\}").unwrap();
        static ref IMPORT: regex::Regex = regex::Regex::new(r#"(?i)@import\s+[^;]*;"#).unwrap();
    }
    unfix(&IMPORT.replace_all(&FONT_FACE.replace_all(css, ""), ""))
}

/// The extension of a picture the reader can show, from its first bytes.
fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG") {
        Some("png")
    } else if bytes.starts_with(b"\xFF\xD8") {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
        head.contains("<svg").then_some("svg")
    }
}

/// Downloads the page at `url` with curl, following redirects.
fn curl(url: &str, max_time: u32, max_size: u64) -> Result<Fetched, Error> {
    // Wi-Fi may have been turned off to save the battery (`ui::net`). Tried all the same when it
    // doesn't come back: the error is then that there's no connection.
    let online = ui::net::ensure_online(ui::net::WAIT);
    let mut command = Command::new("curl");
    command.args(["--max-redirs", "8", "-m", &max_time.to_string(), "--connect-timeout", "10"])
           .args(["-A", USER_AGENT, "-H", MOBILE_HINT]);
    ui::net::fetch(&mut command, url, max_size).map_err(|e| match e {
        FetchError::TooLarge => format_err!("over {} MB", max_size >> 20),
        FetchError::Failed(_) if !online => format_err!("no connection"),
        FetchError::Failed(message) => format_err!("{}", message),
    })
}

/// Downloads each URL of `jobs` into its path with one curl, `THREADS` at once, following
/// redirects; a file that fails is left out, one over `max_size` too, and those
/// not done when they are over `max_total` together are given up. Returns the content types of those downloaded,
/// by their index in `jobs`.
fn curl_all(jobs: &[(String, PathBuf)], max_time: u32, max_size: u64, max_total: u64) -> Result<HashMap<usize, String>, Error> {
    use std::io::Write;
    // The URLs and paths as a config read from stdin: no limit on the command line's length,
    // no quoting of what's in them.
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let mut config = String::new();
    for (url, path) in jobs {
        config.push_str(&format!("url = {}\noutput = {}\n", quote(url), quote(&path.to_string_lossy())));
    }
    // `--max-filesize` alone knows neither a size the server doesn't say, nor the inflated one.
    let mut child = ui::net::die_with_us(ui::net::limit_file_size(&mut Command::new("curl"), max_size + 1))
        .args(["-fsSL", "--compressed", "--max-redirs", "8", "--proto", "=https,http", "--parallel", "--parallel-max", &THREADS.to_string()])
        .args(["-m", &max_time.to_string(), "--connect-timeout", "10"])
        .args(["--max-filesize", &max_size.to_string(), "-A", USER_AGENT, "-H", MOBILE_HINT])
        .args(["-w", "%{http_code}\t%{exitcode}\t%{content_type}\t%{filename_effective}\n", "-K", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn().context("can't run curl")?;
    child.stdin.take().map(|mut stdin| stdin.write_all(config.as_bytes()));
    // A line per file, 150 or so in all: they fit in the pipe.
    while child.try_wait().context("can't run curl")?.is_none() {
        let total: u64 = jobs.iter().filter_map(|(_, path)| fs::metadata(path).ok()).map(|m| m.len()).sum();
        if total > max_total {
            eprintln!("The files of the page are over {} MB: the rest is left out.", max_total >> 20);
            child.kill().ok();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let output = child.wait_with_output().context("can't run curl")?;
    let index: HashMap<String, usize> = jobs.iter().enumerate()
        .map(|(i, (_, path))| (path.to_string_lossy().into_owned(), i)).collect();
    let mut kinds = HashMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.splitn(4, '\t');
        let (Some(code), Some(exit), Some(kind), Some(file)) = (fields.next(), fields.next(), fields.next(), fields.next())
            else { continue };
        // Too large, by what curl counted (63) or by the limit on its files (23): cut short.
        if exit == "63" || exit == "23" {
            continue;
        }
        let Some(&i) = index.get(file) else { continue };
        if code.starts_with('2') && jobs[i].1.exists() {
            kinds.insert(i, kind.trim().to_ascii_lowercase());
        }
    }
    Ok(kinds)
}

// ------------------------------------------------------------------ Cache

fn hash(url: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Removes the oldest pages of `root` past `MAX_PAGES - 1` or `MAX_CACHE_SIZE`, making room
/// for `keep`'s.
fn prune(root: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(root) else { return };
    let mut pages: Vec<(SystemTime, u64, PathBuf)> = entries.filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p != keep)
        .map(|p| {
            let modified = fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let size = walkdir::WalkDir::new(&p).into_iter().filter_map(|e| e.ok())
                                .filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
            (modified, size, p)
        })
        .collect();
    pages.sort_by(|a, b| b.0.cmp(&a.0));
    let mut count = 0;
    let mut size = 0;
    for (_, len, path) in pages {
        count += 1;
        size += len;
        if count >= MAX_PAGES || size > MAX_CACHE_SIZE {
            fs::remove_dir_all(&path).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolving() {
        let base = "https://example.com/news/a.html?x=1#top";
        assert_eq!(resolve(base, "b.html").as_deref(), Some("https://example.com/news/b.html"));
        assert_eq!(resolve(base, "/c#sec").as_deref(), Some("https://example.com/c#sec"));
        assert_eq!(resolve(base, "//cdn.example.org/i.png").as_deref(), Some("https://cdn.example.org/i.png"));
        assert_eq!(resolve(base, " http://other.org/ ").as_deref(), Some("http://other.org/"));
        assert_eq!(resolve(base, "#frag").as_deref(), Some("https://example.com/news/a.html?x=1#frag"));
        assert_eq!(resolve(base, "mailto:a@b.c"), None);
        assert_eq!(resolve(base, "javascript:void(0)"), None);
        assert_eq!(resolve(base, "ftp://x.org/f"), None);
        assert_eq!(resolve("not a url", "https://x.org/").as_deref(), Some("https://x.org/"));
        assert_eq!(resolve("not a url", "rel.html"), None);
    }

    /// curl against a server that never says a size: the caps hold.
    #[test]
    fn downloads_are_capped() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || for stream in listener.incoming() {
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                // `/1000`: that many bytes; `/endless`: as many as are taken.
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let size = request.split(['/', ' ']).nth(2).and_then(|s| s.parse().ok()).unwrap_or(u64::MAX);
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: Text/HTML\r\nConnection: close\r\n\r\n").ok();
                std::io::copy(&mut std::io::repeat(b'a').take(size), &mut stream).ok();
            });
        });
        let get = |path: &str| ui::net::fetch(Command::new("curl").args(["-m", "10"]), &format!("{}/{}", base, path), 2000);
        let page = get("1000").ok().unwrap();
        assert_eq!((page.body.len(), page.url, page.kind.as_str()), (1000, format!("{}/1000", base), "text/html"));
        assert!(matches!(get("endless"), Err(FetchError::TooLarge)));

        let dir = std::env::temp_dir().join(format!("titos-web-caps-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let jobs = |paths: &[&str]| -> Vec<(String, PathBuf)> {
            paths.iter().enumerate().map(|(i, p)| (format!("{}/{}", base, p), dir.join(format!("{}.tmp", i)))).collect()
        };
        let size = |i: usize| fs::metadata(dir.join(format!("{}.tmp", i))).map_or(0, |m| m.len());
        // One too large is left out, cut at the limit; the others are whole.
        let kinds = curl_all(&jobs(&["1000", "endless", "1500"]), 10, 2000, 1 << 20).unwrap();
        assert!(kinds.contains_key(&0) && kinds.contains_key(&2));
        assert_eq!((size(0), size(2)), (1000, 1500));
        assert!(size(1) <= 2001 && !kinds.contains_key(&1));
        // Too much together: given up long before the time is out.
        let started = Instant::now();
        curl_all(&jobs(&["endless", "endless"]), 30, 1 << 40, 1 << 20).unwrap();
        assert!(started.elapsed().as_secs() < 15);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn srcset() {
        assert_eq!(best_candidate("a.jpg 480w, b.jpg 1024w, c.jpg 2048w").as_deref(), Some("b.jpg"));
        assert_eq!(best_candidate("c.jpg 2048w, d.jpg 1600w").as_deref(), Some("d.jpg"));
        assert_eq!(best_candidate("a.jpg 2x, b.jpg 1x").as_deref(), Some("b.jpg"));
        assert_eq!(best_candidate("a.jpg").as_deref(), Some("a.jpg"));
        assert_eq!(best_candidate(""), None);
    }

    #[test]
    fn rewriting() {
        let html = r##"<!DOCTYPE html><html><head><title>T</title>
            <meta http-equiv="refresh" content="0;url=x"><meta name="titos-article" content="evil">
            <base href="https://example.com/news/">
            <link rel="stylesheet" href="/s.css"><link rel="stylesheet" href="print.css" media="print">
            <link rel="icon" href="/favicon.ico"><link rel="stylesheet" href="missing.css">
            <script>alert(1)</script><style>p { color: red }</style></head>
            <body><p>Hi <a href="b.html">next</a> <a href="mailto:a@b.c">mail</a> <a href="#top">top</a>
            <a href="https://example.com/news/a.html#s2">s2</a></p>
            <img src="data:image/gif;base64,R0lG" data-src="lazy.jpg" alt="lazy">
            <img src="placeholder.gif"><noscript><img src="real.jpg"></noscript>
            <img srcset="small.jpg 300w, big.jpg 1000w, huge.jpg 3000w">
            <img src="gone.png"><iframe src="https://ads.example.com"></iframe>
            <video src="v.mp4"></video></body></html>"##;
        let local = |url: &str| match url {
            "https://example.com/s.css" => Some("0.css".to_string()),
            "https://example.com/news/lazy.jpg" => Some("1.jpg".to_string()),
            "https://example.com/news/real.jpg" => Some("2.jpg".to_string()),
            "https://example.com/news/big.jpg" => Some("3.jpg".to_string()),
            _ => None,
        };
        let out = rewrite(html, "https://example.com/news/a.html", &local);
        for gone in ["<script", "alert", "refresh", "evil", "<base", "print.css", "favicon", "missing.css",
                     "placeholder", "gone.png", "<iframe", "<video", "<noscript", "mailto", "data:", "srcset"] {
            assert!(!out.contains(gone), "{} in {}", gone, out);
        }
        for kept in ["<style>p{ color: red }\n</style>", "href=\"0.css\"", "src=\"1.jpg\"", "src=\"2.jpg\"",
                     "src=\"3.jpg\"", "href=\"https://example.com/news/b.html\"", "href=\"#top\"", "href=\"#s2\"",
                     "<meta charset=\"utf-8\">",
                     "<meta name=\"titos-url\" content=\"https://example.com/news/a.html\">"] {
            assert!(out.contains(kept), "no {} in {}", kept, out);
        }
        assert_eq!(out.matches("<img").count(), 3, "{}", out);
    }

    #[test]
    fn assets_listed() {
        let doc = Document::from(r#"<head><link rel="stylesheet" href="a.css"></head>
            <body><img src="x.png"><img src="x.png"><img data-lazy-src="y.webp" src="z.gif"></body>"#);
        let assets = clean(&doc, "http://h.org/p/");
        assert_eq!(assets, ["http://h.org/p/a.css", "http://h.org/p/x.png", "http://h.org/p/y.webp"]);
    }

    #[test]
    fn css() {
        let css = "@import url(\"x.css\");\n@font-face { font-family: F; src: url(f.woff2) }\nbody { margin: 0 }";
        assert_eq!(adjust_css(css).trim(), "body { margin: 0 }");
    }

    /// `TITOS_WEB_URL=https://… cargo test -p titos --lib web::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live() {
        let url = std::env::var("TITOS_WEB_URL").unwrap_or_else(|_| "https://en.wikipedia.org/wiki/E-reader".to_string());
        let index = fetch_page(&url).unwrap();
        println!("{}", index.display());
        for entry in fs::read_dir(index.parent().unwrap()).unwrap().flatten() {
            println!("{:>9} {}", entry.metadata().unwrap().len(), entry.file_name().to_string_lossy());
        }
        let page = reader_page(&url).unwrap();
        println!("reader page: {} bytes, {}", page.len(), &page[..page.len().min(600)]);
    }

    #[test]
    fn ads_and_floating() {
        let out = rewrite(r#"<html><head><style>.top { position:fixed; top: 0 }</style></head><body>
            <div id="admWrap"><div id="LeaderBoardTop"><zone id="x"></zone></div>
            <div class="ad-slot"> </div><ins class="adsbygoogle"></ins>
            <p class="header" style="position: sticky">Kept: this paragraph has enough words in it to stay.</p></div>
            </body></html>"#, "https://example.com/a", &|_| None);
        for gone in ["LeaderBoardTop", "ad-slot", "adsbygoogle", "fixed", "sticky"] {
            assert!(!out.contains(gone), "{} in {}", gone, out);
        }
        assert!(out.contains("admWrap") && out.contains("Kept:"), "{}", out);
    }

    #[test]
    fn unused_css() {
        let doc = Document::from(r#"<div id="main" class="a b"><p class="md:flex">x</p></div>"#);
        let used = names_used(&doc);
        let css = "/* c */ @charset \"utf-8\";\n.a .b, .gone { color: red }\n.gone, .other { x: 1 }\n\
                   p:not(.gone) > span { y: 2 }\n#main.a { z: 3 }\n#nope { z: 4 }\n.md\\:flex { display: flex }\n\
                   @media (min-width: 600px) { .gone { a: 1 } }\n@media screen { .a { b: 2 } .gone { c: 3 } }\n\
                   @media print { .a { d: 4 } }\n@keyframes spin { from { e: 5 } }\n\
                   a[href=\"{.x}\"] { f: 6 }\n";
        let out = prune_css(css, &used);
        for kept in ["@charset \"utf-8\";", ".a .b, .gone{ color: red }", "p:not(.gone) > span{ y: 2 }",
                     "#main.a{ z: 3 }", ".md\\:flex{ display: flex }", "@media screen {.a{ b: 2 }",
                     "a[href=\"{.x}\"]{ f: 6 }"] {
            assert!(out.contains(kept), "no {} in {}", kept, out);
        }
        for gone in ["x: 1", "z: 4", "a: 1", "c: 3", "d: 4", "e: 5", "keyframes"] {
            assert!(!out.contains(gone), "{} in {}", gone, out);
        }
    }

    #[test]
    fn narrow_screen() {
        let out = fit_css(".g { display: grid } .i{display:inline-grid} .c { columns: 3; width: 33.3% }\
                           .s { width: calc(100% - 294px) } .w { width: 80% } .h { height: calc(100vh - 35px); min-height: 100dvh }\
                           .m { min-width: 1200px } .b { min-width: 120px }");
        for kept in [".g { display: block }", ".i{display: inline-block}", "column-count: auto", ".c { column-count: auto; width: auto}",
                     ".s { width: auto}", ".w { width: 80% }", ".h { height: auto; min-height: auto}",
                     ".m { min-width: 0}", ".b { min-width: 120px }"] {
            assert!(out.contains(kept), "no {} in {}", kept, out);
        }
        let doc = Document::from(r#"<div id="x"><div class="slot"> </div><p>Text</p><div><img src="a.png"></div>
                                    <aside><div></div></aside><span class="icon"></span></div>"#);
        remove_empty(&doc);
        let html = doc.html().to_string();
        assert!(!html.contains("slot") && !html.contains("aside"), "{}", html);
        assert!(html.contains("<p>Text</p>") && html.contains("a.png") && html.contains("icon"), "{}", html);
    }

    #[test]
    fn css_urls_localized() {
        let css = ".a { background: url('/i/a.png') no-repeat } .b { background-image: url(b.svg) }\
                   .c { background: url(data:image/png;base64,xx) }";
        assert_eq!(css_urls(css), ["/i/a.png", "b.svg"]);
        let local: HashMap<String, String> = [("https://h.org/i/a.png".to_string(), "7.png".to_string())].into();
        let out = localize_urls(css, "https://h.org/css/s.css", &local);
        assert!(out.contains("url(\"7.png\") no-repeat") && out.contains("background-image: none")
                && out.contains("data:image"), "{}", out);
    }

    #[test]
    fn pictures() {
        assert_eq!(picture_extension(b"\x89PNG\r\n"), Some("png"));
        assert_eq!(picture_extension(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(picture_extension(b"<?xml version=\"1.0\"?><svg xmlns=\"\">"), Some("svg"));
        assert_eq!(picture_extension(b"\0\0\0 ftypavif"), None);
    }
}
