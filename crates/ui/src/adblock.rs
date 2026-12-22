//! Ad blocking for the web pages Titos downloads (`apps/home/src/web.rs`): Adblock Plus filter
//! lists (EasyList, ABPVN for Vietnamese sites), turned on and updated in Settings → Browser.
//!
//! Pages come without their scripts, so of a list only two kinds of rules matter:
//! - requests: style sheets and pictures from ad servers aren't downloaded (`||ads.com^`,
//!   `/banner/*.gif`, with `@@` exceptions);
//! - element hiding: the places of ads are left out of the page (`##.ad-box`,
//!   `vnexpress.net##.banner`, with `#@#` exceptions).
//!
//! `update` downloads the lists and keeps what Titos can use in `adblock.json` (in Titos'
//! folder, next to `adblock.toml`, the switch and the lists); the raw lists aren't kept.
//! `Engine` is that file ready to match: hosts and the simple selectors (`.class`, `#id`,
//! nearly all of a list's) in hash sets, the address patterns by a piece of their text (`Rules`),
//! the rest in short lists.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use fxhash::FxHashMap;
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "adblock.toml";
pub const DATA_FILE: &str = "adblock.json";
pub const DEFAULT_LISTS: &[&str] = &[
    "https://easylist.to/easylist/easylist.txt",
    "https://raw.githubusercontent.com/abpvn/abpvn/master/filter/abpvn.txt",
];
/// A larger list is refused.
const MAX_LIST_SIZE: u64 = 16 << 20;

/// `adblock.toml`: on or off, and the lists' addresses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub enabled: bool,
    pub lists: Vec<String>,
    /// `adblock.toml` was there but couldn't be read: `save` keeps a copy of it first.
    #[serde(skip)]
    unreadable: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { enabled: false, lists: DEFAULT_LISTS.iter().map(|s| s.to_string()).collect(), unreadable: false }
    }
}

impl Config {
    pub fn load(dir: &Path) -> Config {
        match fs::read_to_string(dir.join(CONFIG_FILE)) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                eprintln!("Can't parse {}: {}.", CONFIG_FILE, e);
                Config { unreadable: true, ..Config::default() }
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                eprintln!("Can't read {}: {}.", CONFIG_FILE, e);
                Config { unreadable: true, ..Config::default() }
            },
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let path = dir.join(CONFIG_FILE);
        if self.unreadable && path.exists() {
            crate::titos_file::keep_aside(&path)
                .map_err(|e| format!("{} couldn't be read, nor copied aside: {}", CONFIG_FILE, e))?;
        }
        let text = format!("# Ad blocking in web pages (Settings → Browser). Filter lists in Adblock Plus' format.\n{}",
                           toml::to_string(self).unwrap_or_default());
        write_atomic(&dir.join(CONFIG_FILE), text.as_bytes())
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        fs::remove_file(&tmp).ok();
        format!("Can't save {}: {}", path.display(), e)
    })
}

/// An address pattern: `||` (`domain`), `|` (`start`) anchors, `*` wildcards, `^` separators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub domain: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub start: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub end: bool,
    /// `$third-party` (true), `$~third-party` (false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub third_party: Option<bool>,
    /// `$domain=a.com|~b.com`: the pages it applies to, or not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_on: Vec<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A hiding rule of some sites (`a.com,~b.a.com##.sel`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRule {
    pub on: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_on: Vec<String>,
    pub selector: String,
}

/// What `adblock.json` keeps of the lists.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    /// When the lists were downloaded (seconds since the epoch).
    pub updated: i64,
    /// Each list: its address and the rules kept from it.
    pub lists: Vec<(String, usize)>,
    pub block_hosts: Vec<String>,
    pub block: Vec<Pattern>,
    pub allow_hosts: Vec<String>,
    pub allow: Vec<Pattern>,
    /// Pages left as they are (`@@||a.com^$document` or `$elemhide`), or without the
    /// generic hiding rules (`$generichide`).
    pub no_hiding: Vec<String>,
    pub no_generic: Vec<String>,
    pub hide_classes: Vec<String>,
    pub hide_ids: Vec<String>,
    pub hide: Vec<String>,
    pub hide_site: Vec<SiteRule>,
    pub unhide_site: Vec<SiteRule>,
    /// Generic exceptions (`#@#.x`), applied by `finish`.
    #[serde(skip)]
    unhide: Vec<String>,
}

impl Filters {
    pub fn rules(&self) -> usize {
        self.block_hosts.len() + self.block.len() + self.allow_hosts.len() + self.allow.len()
        + self.hide_classes.len() + self.hide_ids.len() + self.hide.len() + self.hide_site.len() + self.unhide_site.len()
    }

    pub fn load(dir: &Path) -> Option<Filters> {
        let bytes = fs::read(dir.join(DATA_FILE)).ok()?;
        serde_json::from_slice(&bytes).map_err(|e| eprintln!("Can't read {}: {}.", DATA_FILE, e)).ok()
    }

    /// Adds the rules of a list; returns how many were kept.
    pub fn add_list(&mut self, text: &str) -> usize {
        let before = self.rules();
        for line in text.lines() {
            self.add_rule(line.trim());
        }
        self.rules() - before
    }

    fn add_rule(&mut self, line: &str) {
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            return;
        }
        if let Some((domains, selector, unhide)) = cosmetic(line) {
            if !usable_selector(selector) {
                return;
            }
            let (on, not_on) = split_domains(domains, ',');
            let selector = selector.to_string();
            match (unhide, on.is_empty() && not_on.is_empty()) {
                // A generic exception: the selector is no rule anymore (wherever it is).
                (true, true) => self.unhide.push(selector),
                (true, false) => self.unhide_site.push(SiteRule { on, not_on, selector }),
                (false, true) => {
                    if let Some(name) = simple(&selector, '.') {
                        self.hide_classes.push(name.to_string());
                    } else if let Some(name) = simple(&selector, '#') {
                        self.hide_ids.push(name.to_string());
                    } else {
                        self.hide.push(selector);
                    }
                },
                // Some sites, or everywhere but some (`~a.com##.x`).
                (false, false) => self.hide_site.push(SiteRule { on, not_on, selector }),
            }
            return;
        }
        // Other cosmetic or scriptlet syntaxes (`#?#`, `#$#`, `#%#`, `$$`).
        if line.contains("#?#") || line.contains("#$#") || line.contains("#%#") || line.contains("#@?#")
           || line.contains("#@$#") || line.contains("$$") {
            return;
        }
        let (allow, line) = match line.strip_prefix("@@") {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        // Regular expressions: left out.
        if line.starts_with('/') && line.len() > 2 && line.ends_with('/') {
            return;
        }
        let (pattern, options) = match line.rfind('$') {
            Some(i) if !line[i + 1..].contains('/') => (&line[..i], &line[i + 1..]),
            _ => (line, ""),
        };
        let mut third_party = None;
        let (mut on, mut not_on) = (Vec::new(), Vec::new());
        // The kinds of requests named: pictures and style sheets are what pages download here.
        let (mut kinds, mut not_kinds) = (Vec::new(), Vec::new());
        let mut page = None;
        for option in options.split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let (negated, name) = match option.strip_prefix('~') {
                Some(n) => (true, n),
                None => (false, option),
            };
            let (name, value) = match name.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (name, None),
            };
            match name {
                "third-party" | "3p" => third_party = Some(!negated),
                "first-party" | "1p" => third_party = Some(negated),
                "domain" | "from" => {
                    let (a, b) = split_domains(value.unwrap_or(""), '|');
                    on = a;
                    not_on = b;
                },
                "match-case" | "important" | "all" => (),
                "image" | "stylesheet" | "script" | "xmlhttprequest" | "subdocument" | "object" | "media" | "font"
                | "ping" | "websocket" | "other" | "webrtc" | "popup" | "object-subrequest" | "xhr" | "frame" | "css" => {
                    let name = match name { "css" => "stylesheet", n => n };
                    if negated { not_kinds.push(name) } else { kinds.push(name) }
                },
                "document" | "doc" | "elemhide" | "ehide" | "generichide" | "ghide" if allow => page = Some(name),
                // Rewriting, redirecting, headers…: nothing Titos does.
                _ => return,
            }
        }
        let wanted = |k: &str| (kinds.is_empty() || kinds.contains(&k)) && !not_kinds.contains(&k);
        if !wanted("image") && !wanted("stylesheet") && page.is_none() {
            return;
        }
        let Some(mut p) = parse_pattern(pattern) else { return };
        p.third_party = third_party;
        p.on = on;
        p.not_on = not_on;
        if let Some(kind) = page {
            // Only whole sites: `@@||a.com^$document`.
            if let Some(host) = plain_host(&p) {
                match kind {
                    "generichide" | "ghide" => self.no_generic.push(host),
                    _ => self.no_hiding.push(host),
                }
            }
            return;
        }
        match (allow, plain_host(&p)) {
            (false, Some(host)) if p.on.is_empty() && p.not_on.is_empty() && p.third_party != Some(false) => self.block_hosts.push(host),
            (true, Some(host)) if p.on.is_empty() && p.not_on.is_empty() => self.allow_hosts.push(host),
            (false, _) => self.block.push(p),
            (true, _) => self.allow.push(p),
        }
    }

    fn finish(&mut self) {
        let unhide: HashSet<String> = std::mem::take(&mut self.unhide).into_iter().collect();
        self.hide.retain(|s| !unhide.contains(s));
        self.hide_classes.retain(|c| !unhide.contains(&format!(".{}", c)));
        self.hide_ids.retain(|i| !unhide.contains(&format!("#{}", i)));
        for v in [&mut self.block_hosts, &mut self.allow_hosts, &mut self.no_hiding, &mut self.no_generic,
                  &mut self.hide_classes, &mut self.hide_ids, &mut self.hide] {
            v.sort_unstable();
            v.dedup();
        }
    }
}

/// `domains##selector` or `domains#@#selector` (unhide).
fn cosmetic(line: &str) -> Option<(&str, &str, bool)> {
    if let Some(i) = line.find("#@#") {
        return Some((&line[..i], &line[i + 3..], true));
    }
    let i = line.find("##")?;
    Some((&line[..i], &line[i + 2..], false))
}

/// Selectors a CSS engine knows: no extended (`:-abp-…`, `:has-text`…) or HTML filters.
fn usable_selector(s: &str) -> bool {
    const EXTENDED: &[&str] = &[":-abp-", ":has-text(", ":contains(", ":xpath(", ":upward(", ":remove(", ":matches-css",
                                ":style(", ":watch-attr(", ":min-text-length(", ":matches-path(", ":others(",
                                ":matches-attr(", ":matches-prop(", ":if(", ":if-not(", ":nth-ancestor(", ":remove-attr(",
                                ":remove-class(", "+js(", ":matches-media("];
    !s.is_empty() && !s.starts_with('^') && !s.starts_with("+js") && !EXTENDED.iter().any(|e| s.contains(e))
}

/// `name` of `.name` or `#name` alone.
fn simple(selector: &str, mark: char) -> Option<&str> {
    let name = selector.strip_prefix(mark)?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then_some(name)
}

fn split_domains(list: &str, sep: char) -> (Vec<String>, Vec<String>) {
    let (mut on, mut not_on) = (Vec::new(), Vec::new());
    for d in list.split(sep).map(str::trim).filter(|d| !d.is_empty()) {
        let d = d.to_ascii_lowercase();
        match d.strip_prefix('~') {
            Some(d) => not_on.push(d.to_string()),
            None => on.push(d),
        }
    }
    (on, not_on)
}

fn parse_pattern(pattern: &str) -> Option<Pattern> {
    let mut text = pattern;
    let mut p = Pattern { text: String::new(), domain: false, start: false, end: false, third_party: None,
                          on: Vec::new(), not_on: Vec::new() };
    if let Some(rest) = text.strip_prefix("||") {
        p.domain = true;
        text = rest;
    } else if let Some(rest) = text.strip_prefix('|') {
        p.start = true;
        text = rest;
    }
    if let Some(rest) = text.strip_suffix('|') {
        p.end = true;
        text = rest;
    }
    let text = text.trim_matches('*');
    // Too short: it would match everything.
    if text.chars().filter(|c| c.is_ascii_alphanumeric()).count() < 3 {
        return None;
    }
    p.text = text.to_ascii_lowercase();
    Some(p)
}

/// `a.com` of `||a.com^` (or `||a.com`), a whole host and its subdomains.
fn plain_host(p: &Pattern) -> Option<String> {
    if !p.domain || p.end {
        return None;
    }
    let host = p.text.strip_suffix('^').unwrap_or(&p.text);
    (host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then(|| host.to_string())
}

/// The host of an http(s) address, lower case.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    host.split(':').next().unwrap_or(host)
}

/// `host` or one of its parent domains is in `set`.
fn in_domains<S: AsRef<str>>(host: &str, domains: impl IntoIterator<Item = S>) -> bool {
    domains.into_iter().any(|d| {
        let d = d.as_ref();
        host == d || (host.len() > d.len() && host.ends_with(d) && host.as_bytes()[host.len() - d.len() - 1] == b'.')
    })
}

fn in_set(host: &str, set: &HashSet<String>) -> bool {
    let mut h = host;
    loop {
        if set.contains(h) {
            return true;
        }
        match h.find('.') {
            Some(i) => h = &h[i + 1..],
            None => return false,
        }
    }
}

/// The registrable part of a host, roughly: its last two labels, three for `co.uk`, `com.vn`…
fn site(host: &str) -> &str {
    let labels: Vec<usize> = host.match_indices('.').map(|(i, _)| i).collect();
    let n = labels.len();
    if n == 0 {
        return host;
    }
    let second = &host[if n >= 2 { labels[n - 2] + 1 } else { 0 }..labels[n - 1]];
    let keep = if second.len() <= 3 && n >= 2 && ["co", "com", "net", "org", "gov", "edu", "ac", "vn"].contains(&second) { 3 } else { 2 };
    if n < keep {
        host
    } else {
        &host[labels[n - keep] + 1..]
    }
}

fn separator(c: u8) -> bool {
    !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'%'))
}

/// `pat` (lower case, with `*` and `^`) matches `url` from `at` (or from there on, `anywhere`);
/// `end`: up to its end. When a part doesn't match, only the last `*` takes one more character:
/// the parts before it are as far left as they can be. So at most `pat` × `url` steps, whatever
/// the number of `*`.
fn match_at(pat: &[u8], url: &[u8], mut at: usize, end: bool, anywhere: bool) -> bool {
    let mut i = 0;
    // After the last `*`: where the pattern goes on, and from where in the address.
    let mut star = anywhere.then_some((0, at));
    loop {
        let matched = match pat.get(i) {
            None if !end || at == url.len() => return true,
            None => false,
            Some(b'*') => {
                i += 1;
                star = Some((i, at));
                continue;
            },
            // `^` also matches the end of the address. Any other character left: no `*` makes
            // the address longer.
            Some(_) if at == url.len() => return pat[i..].iter().all(|&c| c == b'*' || c == b'^'),
            Some(b'^') => separator(url[at]),
            Some(&c) => url[at] == c,
        };
        if matched {
            i += 1;
            at += 1;
        } else if let Some((after, from)) = star.as_mut().filter(|(_, from)| *from < url.len()) {
            *from += 1;
            (i, at) = (*after, *from);
        } else {
            return false;
        }
    }
}

impl Pattern {
    fn matches(&self, url: &str, host_start: usize, host_end: usize) -> bool {
        let pat = self.text.as_bytes();
        let u = url.as_bytes();
        if self.domain {
            // At the start of the host or of one of its labels.
            std::iter::once(host_start)
                .chain(url[host_start..host_end].match_indices('.').map(|(i, _)| host_start + i + 1))
                .any(|i| match_at(pat, u, i, self.end, false))
        } else {
            match_at(pat, u, 0, self.end, !self.start)
        }
    }

    fn applies(&self, page_host: &str, third: bool) -> bool {
        self.third_party.is_none_or(|t| t == third)
        && (self.on.is_empty() || in_domains(page_host, &self.on))
        && !in_domains(page_host, &self.not_on)
    }
}

/// A piece of an address, `GRAM` characters.
type Gram = [u8; GRAM];
const GRAM: usize = 4;

/// The pieces of `text` without a wildcard: an address without one of them can't match.
fn grams(text: &str) -> impl Iterator<Item = Gram> + '_ {
    text.as_bytes().windows(GRAM).filter(|w| !w.contains(&b'*') && !w.contains(&b'^'))
        .map(|w| w.try_into().unwrap())
}

/// Patterns, found by a piece of their text: a list has tens of thousands of them, and each
/// picture of a page is looked up.
struct Rules {
    patterns: Vec<Pattern>,
    /// For each pattern the piece that the fewest have, sorted, and its index.
    by_gram: Vec<(Gram, u32)>,
    /// The few without a piece long enough: always tried.
    others: Vec<u32>,
}

impl Rules {
    fn new(patterns: Vec<Pattern>) -> Rules {
        let mut counts: FxHashMap<Gram, u32> = FxHashMap::default();
        for gram in patterns.iter().flat_map(|p| grams(&p.text)) {
            *counts.entry(gram).or_default() += 1;
        }
        let (mut by_gram, mut others) = (Vec::with_capacity(patterns.len()), Vec::new());
        for (i, p) in patterns.iter().enumerate() {
            match grams(&p.text).min_by_key(|g| counts[g]) {
                Some(gram) => by_gram.push((gram, i as u32)),
                None => others.push(i as u32),
            }
        }
        by_gram.sort_unstable();
        Rules { patterns, by_gram, others }
    }

    /// The patterns that may match `url` (lower case).
    fn candidates<'a>(&'a self, url: &'a str) -> impl Iterator<Item = &'a Pattern> + 'a {
        url.as_bytes().windows(GRAM).flat_map(|w| {
            let first = self.by_gram.partition_point(|(g, _)| g.as_slice() < w);
            self.by_gram[first..].iter().take_while(move |(g, _)| g.as_slice() == w).map(|(_, i)| i)
        }).chain(&self.others).map(|&i| &self.patterns[i as usize])
    }
}

/// The filters ready to match.
pub struct Engine {
    block_hosts: HashSet<String>,
    allow_hosts: HashSet<String>,
    block: Rules,
    allow: Rules,
    no_hiding: Vec<String>,
    no_generic: Vec<String>,
    hide_classes: HashSet<String>,
    hide_ids: HashSet<String>,
    hide: Vec<String>,
    hide_site: Vec<SiteRule>,
    unhide_site: Vec<SiteRule>,
}

/// What to leave out of a page.
#[derive(Debug, Default)]
pub struct Hiding<'a> {
    /// Leave the page as it is.
    pub off: bool,
    /// Generic rules: elements with these classes or ids, and these selectors (skip them all
    /// when `generic` is false).
    pub generic: bool,
    pub selectors: Vec<&'a str>,
    /// Exceptions of the site: these selectors stay.
    pub unhidden: HashSet<&'a str>,
}

impl Engine {
    pub fn new(f: Filters) -> Engine {
        Engine {
            block_hosts: f.block_hosts.into_iter().collect(),
            allow_hosts: f.allow_hosts.into_iter().collect(),
            block: Rules::new(f.block),
            allow: Rules::new(f.allow),
            no_hiding: f.no_hiding,
            no_generic: f.no_generic,
            hide_classes: f.hide_classes.into_iter().collect(),
            hide_ids: f.hide_ids.into_iter().collect(),
            hide: f.hide,
            hide_site: f.hide_site,
            unhide_site: f.unhide_site,
        }
    }

    /// The engine of Titos' folder `dir`, if ad blocking is on and the lists were downloaded.
    pub fn load(dir: &Path) -> Option<Engine> {
        if !Config::load(dir).enabled {
            return None;
        }
        Filters::load(dir).map(Engine::new)
    }

    /// Whether the picture or style sheet at `url`, on the page at `page`, is an ad's.
    pub fn blocks(&self, url: &str, page: &str) -> bool {
        let url_l = url.to_ascii_lowercase();
        let host = host_of(&url_l);
        let page_host = host_of(page).to_ascii_lowercase();
        if in_domains(&page_host, &self.no_hiding) {
            // `@@…$document`: the site is left alone.
            return false;
        }
        let third = site(host) != site(&page_host);
        let host_start = url_l.find("://").map_or(0, |i| i + 3);
        let host_end = host_start + url_l[host_start..].find(['/', '?', '#', ':']).unwrap_or(url_l.len() - host_start);
        let matching = |rules: &Rules| rules.candidates(&url_l).any(|p| {
            p.applies(&page_host, third) && p.matches(&url_l, host_start, host_end)
        });
        let blocked = in_set(host, &self.block_hosts) || matching(&self.block);
        blocked && !(in_set(host, &self.allow_hosts) || matching(&self.allow))
    }

    /// The hiding rules for the page at `page`.
    pub fn hiding(&self, page: &str) -> Hiding<'_> {
        let host = host_of(page).to_ascii_lowercase();
        if in_domains(&host, &self.no_hiding) {
            return Hiding { off: true, ..Default::default() };
        }
        let of_site = |r: &&SiteRule| (r.on.is_empty() || in_domains(&host, &r.on)) && !in_domains(&host, &r.not_on);
        let generic = !in_domains(&host, &self.no_generic);
        let mut selectors: Vec<&str> = Vec::new();
        if generic {
            selectors.extend(self.hide.iter().map(String::as_str));
        }
        selectors.extend(self.hide_site.iter().filter(of_site).map(|r| r.selector.as_str()));
        let unhidden: HashSet<&str> = self.unhide_site.iter().filter(of_site).map(|r| r.selector.as_str()).collect();
        selectors.retain(|s| !unhidden.contains(s));
        Hiding { off: false, generic, selectors, unhidden }
    }

    /// Whether an element with this `id` and `class` attribute is hidden by a generic rule.
    pub fn hides_element(&self, hiding: &Hiding, id: Option<&str>, class: Option<&str>) -> bool {
        if !hiding.generic {
            return false;
        }
        let hit_id = id.map(str::trim).filter(|i| !i.is_empty() && self.hide_ids.contains(*i))
                       .is_some_and(|i| hiding.unhidden.is_empty() || !hiding.unhidden.contains(format!("#{}", i).as_str()));
        hit_id || class.is_some_and(|c| c.split_ascii_whitespace().any(|c| {
            self.hide_classes.contains(c) && (hiding.unhidden.is_empty() || !hiding.unhidden.contains(format!(".{}", c).as_str()))
        }))
    }
}

/// Downloads `lists` and compiles them. Blocking.
pub fn download(lists: &[String]) -> Result<Filters, String> {
    let mut filters = Filters::default();
    let mut errors = Vec::new();
    for url in lists {
        let output = Command::new("curl")
            .args(["-sSL", "--fail", "-m", "120", "--connect-timeout", "15", "--compressed", "--proto", "=https,http"])
            .args(["--max-filesize", &MAX_LIST_SIZE.to_string()])
            .arg(url)
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                if !text.trim_start().starts_with("[Adblock") && !text.contains("##") {
                    errors.push(format!("{}: not a filter list", host_of(url)));
                    continue;
                }
                let n = filters.add_list(&text);
                filters.lists.push((url.clone(), n));
            },
            Ok(out) => {
                let m = String::from_utf8_lossy(&out.stderr).trim().to_string();
                errors.push(format!("{}: {}", host_of(url), m.strip_prefix("curl: ").unwrap_or(&m)));
            },
            Err(e) => errors.push(format!("can't run curl: {}", e)),
        }
    }
    if filters.lists.is_empty() {
        return Err(if errors.is_empty() { "No filter lists.".to_string() } else { errors.join("; ") });
    }
    filters.finish();
    filters.updated = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    Ok(filters)
}

/// Downloads the lists of `dir`'s `adblock.toml` and saves `adblock.json` there. Returns the
/// rules kept. Blocking.
pub fn update(dir: &Path) -> Result<Filters, String> {
    let config = Config::load(dir);
    let filters = download(&config.lists)?;
    let json = serde_json::to_vec(&filters).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(DATA_FILE), &json)?;
    Ok(filters)
}

/// The hosts of the lists by name, for Settings: `easylist.to`.
pub fn list_name(url: &str) -> String {
    let host = host_of(url);
    if host == "raw.githubusercontent.com" {
        // `…/abpvn/abpvn/master/filter/abpvn.txt`: the file's name.
        return url.rsplit('/').next().unwrap_or(host).trim_end_matches(".txt").to_string();
    }
    host.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "[Adblock Plus 2.0]\n! comment\n\
        ||ads.example.com^\n\
        ||tracker.net^$third-party\n\
        ||cdn.site.com/banners/\n\
        /ad-banner-*.gif\n\
        ||only.com^$script\n\
        ||imgs.net^$image,domain=news.vn|~ok.news.vn\n\
        @@||ads.example.com/good/\n\
        @@||clean.org^$document\n\
        @@||plain.org^$generichide\n\
        ##.ad-box\n\
        ###top_ad\n\
        ##div[id^=\"adrotate\"]\n\
        ##.x:has-text(Ad)\n\
        vnexpress.net##.banner-top\n\
        vnexpress.net#@#.ad-box\n\
        ~wiki.org##.sponsor\n\
        #@#.unwanted\n\
        ##.unwanted\n\
        ||x.com^$redirect=noop.js\n";

    fn engine() -> Engine {
        let mut f = Filters::default();
        f.add_list(LIST);
        f.add_rule("##.unwanted-later");
        f.add_rule("#@#.unwanted-later");
        f.finish();
        Engine::new(f)
    }

    #[test]
    fn compiles() {
        let mut f = Filters::default();
        f.add_list(LIST);
        f.finish();
        assert_eq!(f.block_hosts, vec!["ads.example.com", "tracker.net"]);
        assert_eq!(f.hide_classes, vec!["ad-box"]);
        assert_eq!(f.hide_ids, vec!["top_ad"]);
        assert_eq!(f.hide, vec!["div[id^=\"adrotate\"]"]);
        assert_eq!(f.no_hiding, vec!["clean.org"]);
        assert_eq!(f.no_generic, vec!["plain.org"]);
        assert!(!f.block.iter().any(|p| p.text.contains("only.com") || p.text.contains("x.com")));
    }

    #[test]
    fn blocks_requests() {
        let e = engine();
        let page = "https://news.vn/a.html";
        assert!(e.blocks("https://ads.example.com/x.png", page));
        assert!(e.blocks("https://sub.ads.example.com/x.png", page));
        assert!(!e.blocks("https://ads.example.com/good/x.png", page));
        assert!(!e.blocks("https://notads.example.com/x.png", page));
        assert!(e.blocks("https://cdn.site.com/banners/1.jpg", page));
        assert!(e.blocks("https://other.org/img/ad-banner-300.gif?x=1", page));
        assert!(!e.blocks("https://other.org/img/ad-banner-300.png", page));
        assert!(!e.blocks("https://only.com/a.png", page));
        assert!(e.blocks("https://imgs.net/a.png", page));
        assert!(!e.blocks("https://imgs.net/a.png", "https://ok.news.vn/"));
        assert!(!e.blocks("https://imgs.net/a.png", "https://other.vn/"));
        assert!(!e.blocks("https://ads.example.com/x.png", "https://clean.org/page"));
    }

    #[test]
    fn hides_elements() {
        let e = engine();
        let h = e.hiding("https://www.example.org/");
        assert!(e.hides_element(&h, None, Some("box ad-box")));
        assert!(e.hides_element(&h, Some("top_ad"), None));
        assert!(!e.hides_element(&h, None, Some("unwanted")));
        assert!(!e.hides_element(&h, None, Some("unwanted-later")));
        assert!(h.selectors.contains(&"div[id^=\"adrotate\"]") && h.selectors.contains(&".sponsor"));
        let v = e.hiding("https://vnexpress.net/x");
        assert!(v.selectors.contains(&".banner-top"));
        assert!(!e.hides_element(&v, None, Some("ad-box")));
        assert!(!e.hiding("https://en.wiki.org/").selectors.contains(&".sponsor"));
        assert!(e.hiding("https://clean.org/").off);
        let p = e.hiding("https://plain.org/");
        assert!(!p.generic && !e.hides_element(&p, None, Some("ad-box")));
    }

    #[test]
    fn matches_patterns() {
        let p = parse_pattern("||a.com^").unwrap();
        assert!(p.matches("https://a.com", 8, 13));
        assert!(match_at(b"a^b", b"a/b", 0, false, false));
        assert!(!match_at(b"a^b", b"a.b", 0, false, false));
        assert_eq!(site("www.vnexpress.net"), "vnexpress.net");
        assert_eq!(site("img.news.com.vn"), "news.com.vn");
        assert_eq!(host_of("https://User@Ex.com:8080/a?b"), "Ex.com");
        assert_eq!(list_name(DEFAULT_LISTS[1]), "abpvn");
    }

    /// What `match_at` says, by trying everything: slow, but plain to see.
    fn tries_all(pat: &[u8], url: &[u8], at: usize, end: bool) -> bool {
        match pat.first() {
            None => !end || at == url.len(),
            Some(b'*') => (at..=url.len()).any(|i| tries_all(&pat[1..], url, i, end)),
            Some(b'^') if at == url.len() => pat.iter().all(|&c| c == b'*' || c == b'^'),
            Some(&c) => at < url.len() && (if c == b'^' { separator(url[at]) } else { url[at] == c })
                        && tries_all(&pat[1..], url, at + 1, end),
        }
    }

    fn random(seed: &mut u32, max: u32) -> u32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 16) % max
    }

    #[test]
    fn wildcards_match_as_before() {
        let mut seed = 7;
        for _ in 0..50_000 {
            let mut text = |chars: &[u8], max| -> Vec<u8> {
                (0..random(&mut seed, max)).map(|_| chars[random(&mut seed, chars.len() as u32) as usize]).collect()
            };
            let (pat, url) = (text(b"ab*^", 7), text(b"ab/", 10));
            for end in [false, true] {
                assert_eq!(match_at(&pat, &url, 0, end, false), tries_all(&pat, &url, 0, end), "{:?} {:?}", pat, url);
                assert_eq!(match_at(&pat, &url, 0, end, true), (0..=url.len()).any(|i| tries_all(&pat, &url, i, end)),
                           "{:?} {:?}", pat, url);
            }
        }
    }

    #[test]
    fn many_wildcards_stay_fast() {
        let mut f = Filters::default();
        f.add_rule(&format!("/{}x.gif|", "aaa*".repeat(30)));
        f.add_rule(&format!("||e.com/{}^x", "a*".repeat(30)));
        assert_eq!(f.block.len(), 2);
        let e = Engine::new(f);
        let started = std::time::Instant::now();
        assert!(!e.blocks(&format!("https://e.com/{}.gif", "a".repeat(2000)), "https://news.vn/"));
        assert!(e.blocks(&format!("https://e.com/{}x.gif", "a".repeat(2000)), "https://news.vn/"));
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }

    #[test]
    fn a_large_list_stays_fast() {
        let mut seed = 3;
        let mut word = || (0..8).map(|_| (b'a' + random(&mut seed, 26) as u8) as char).collect::<String>();
        let mut list = String::new();
        for i in 0..50_000 {
            list.push_str(&match i % 4 {
                0 => format!("/{}/{}-\n", word(), word()),
                1 => format!("||{}.com/{}^\n", word(), word()),
                2 => format!("-{}-*.gif$domain={}.vn\n", word(), word()),
                _ => format!("@@/{}.js?{}=\n", word(), word()),
            });
        }
        list.push_str("/the-one-ad/*.png\n@@/the-one-ad/good.png\n-a1^b2-\n");
        let mut f = Filters::default();
        assert_eq!(f.add_list(&list), 50_003);
        let e = Engine::new(f);
        assert_eq!(e.block.others.len(), 1);
        // Each address meets a handful of rules, not the whole list.
        let url = "https://img.news.vn/2026/12/22/a-picture-of-the-day-1200x800.jpg?w=680&h=0&q=100&dpr=1";
        assert!(e.block.candidates(url).count() < 100, "{}", e.block.candidates(url).count());
        let started = std::time::Instant::now();
        for i in 0..200 {
            let page = "https://news.vn/";
            assert!(!e.blocks(&format!("{}&n={}", url, i), page));
            assert!(e.blocks(&format!("https://x.vn/the-one-ad/{}.png", i), page));
            assert!(!e.blocks("https://x.vn/the-one-ad/good.png", page));
            assert!(e.blocks("https://x.vn/p-a1/b2-.png", page));
        }
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }
}
