//! RSS / Atom feeds for the home screen's "Feeds" tab.
//!
//! Everything lives in `feeds/` next to Titos (`/var/local/titos/feeds` on the Kindle):
//! - `feeds.toml`: the subscriptions (title, URL, category), created with a few defaults;
//! - `items.json`: the fetched articles and their read / saved state;
//! - `thumbs/`: grayscale thumbnails of the articles' lead images;
//! - `articles/`: the full text of the articles, taken from their web pages (most feeds
//!   only carry a summary), see `crate::readable`. They're downloaded after each update
//!   (`prefetch_articles`), so they can be read offline;
//! - `no-article.json`: the items whose page has no article to find, not downloaded again.
//!
//! Each feed keeps its `MAX_ITEMS_PER_FEED` most recent items (saved ones stay), and a dropped
//! item takes its thumbnail and article with it: about 13 MB for the 13 default feeds, ~1 MB
//! per feed added (measured on the Kindle, 2026-12-06), small enough for `/var/local`.
//!
//! Feeds are downloaded with the system's `curl` (the Kindle has curl 7.86 with OpenSSL),
//! which keeps TLS out of Titos. Parsing is a small, lenient XML reader that understands
//! RSS 2.0, RSS 1.0 (RDF) and Atom.

use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use anyhow::{Error, format_err};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Serialize, Deserialize};
use crate::helpers::decode_entities;
use ui::net::{Fetched, FetchError};

pub const FEEDS_DIR: &str = "feeds";
const CONFIG_FILE: &str = "feeds.toml";
const ITEMS_FILE: &str = "items.json";
const THUMBS_DIR: &str = "thumbs";
const ARTICLES_DIR: &str = "articles";
const NO_ARTICLE_FILE: &str = "no-article.json";
/// How long a page without an article is remembered (seconds): its item is gone from the feed by
/// then, most of the time.
const NO_ARTICLE_FOR: i64 = 30 * 24 * 60 * 60;
/// The same when the page may not be the site's (`authentic`).
const UNSURE_FOR: i64 = 6 * 60 * 60;
/// Bumped when `crate::readable` gets better: the articles saved before are fetched again.
const ARTICLES_VERSION: u32 = 2;
/// A feed item with this much text (plain, in characters) is read as is, without
/// downloading its page.
const FULL_CONTENT_LEN: usize = 1500;

/// A larger feed, picture or page is refused: several are downloaded at once, in memory.
/// A feed with its articles in full is a few MB, inflated (which is what counts here): refused, none
/// of its articles would show.
const MAX_FEED_SIZE: u64 = 8 << 20;
const MAX_IMAGE_SIZE: u64 = 3 << 20;
pub const MAX_PAGE_SIZE: u64 = 5 << 20;
/// A picture of more pixels isn't decoded for its thumbnail: a few MB can hold a huge one
/// (a progressive JPEG takes several bytes per pixel, in each of the threads making thumbnails).
const MAX_IMAGE_PIXELS: u64 = 16_000_000;

/// Articles kept per feed (saved articles are always kept).
const MAX_ITEMS_PER_FEED: usize = 40;
/// Length of the plain-text summary shown in the list.
const SUMMARY_LEN: usize = 280;
/// Size of the thumbnails, in pixels (the list draws them at this size on a 300 DPI screen).
pub const THUMB_WIDTH: u32 = 260;
pub const THUMB_HEIGHT: u32 = 200;

// ------------------------------------------------------------------ Model

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Feed {
    pub title: String,
    pub url: String,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "Other".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Config {
    #[serde(default, rename = "feed")]
    feeds: Vec<Feed>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Item {
    /// GUID, Atom id or link.
    pub id: String,
    /// URL of the feed it comes from.
    pub feed: String,
    pub title: String,
    /// Plain text, short.
    pub summary: String,
    /// HTML, as found in the feed.
    pub content: String,
    pub link: String,
    /// Lead image, if any.
    pub image: Option<String>,
    /// The publisher, for aggregators (Google News): shown instead of the feed's title.
    pub source: Option<String>,
    /// Unix time; the time it was first fetched when the feed gives no date.
    pub published: i64,
    pub read: bool,
    pub saved: bool,
}

impl Item {
    /// Local path of the thumbnail (it may not exist).
    pub fn thumb_path(&self) -> PathBuf {
        thumb_path(&self.id)
    }

    /// Local path of the full text (it may not exist).
    pub fn article_path(&self) -> PathBuf {
        Path::new(FEEDS_DIR).join(ARTICLES_DIR).join(format!("{}-{}.html", id_hash(&self.id), ARTICLES_VERSION))
    }

    /// The full text, downloaded earlier.
    pub fn cached_article(&self) -> Option<String> {
        fs::read_to_string(self.article_path()).ok()
    }

    /// Whether the full text is worth downloading: the feed has a summary only.
    pub fn needs_article(&self) -> bool {
        self.link.starts_with("http") && !self.has_full_text()
    }

    /// The whole article can be read offline: the feed gives it, or it was downloaded.
    pub fn has_full_text(&self) -> bool {
        plain_text(&self.content, FULL_CONTENT_LEN).chars().count() >= FULL_CONTENT_LEN
            || self.article_path().exists()
    }

    pub fn published_local(&self) -> DateTime<Local> {
        Local.timestamp_opt(self.published, 0).single().unwrap_or_else(Local::now)
    }
}

fn id_hash(id: &str) -> String {
    let mut hasher = fxhash::FxHasher64::default();
    id.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub fn thumb_path(id: &str) -> PathBuf {
    Path::new(FEEDS_DIR).join(THUMBS_DIR).join(format!("{}.png", id_hash(id)))
}

/// Result of fetching one feed, sent from the fetching thread to the home view.
#[derive(Debug, Clone)]
pub struct FetchResult {
    pub url: String,
    /// The feed's own title, to name feeds added by URL.
    pub title: Option<String>,
    pub items: Result<Vec<Item>, String>,
}

#[derive(Debug)]
pub struct FeedStore {
    pub feeds: Vec<Feed>,
    pub items: Vec<Item>,
    dir: PathBuf,
    /// The subscriptions' file is there but couldn't be read: it isn't saved over.
    config_unreadable: bool,
    /// The items' file is there but couldn't be read (not just parsed): it isn't saved over.
    items_unreadable: bool,
}

fn default_feeds() -> Vec<Feed> {
    let feed = |title: &str, url: &str, category: &str| Feed {
        title: title.to_string(), url: url.to_string(), category: category.to_string(),
    };
    let google = |topic: &str| if topic.is_empty() {
        "https://news.google.com/rss?hl=vi&gl=VN&ceid=VN:vi".to_string()
    } else {
        format!("https://news.google.com/rss/headlines/section/topic/{}?hl=vi&gl=VN&ceid=VN:vi", topic)
    };
    vec![
        feed("Google News (Tin nổi bật)", &google(""), "Tin tức"),
        feed("VnExpress", "https://vnexpress.net/rss/tin-moi-nhat.rss", "Tin tức"),
        feed("Tuổi Trẻ", "https://tuoitre.vn/rss/tin-moi-nhat.rss", "Tin tức"),
        feed("Thanh Niên", "https://thanhnien.vn/rss/home.rss", "Tin tức"),
        feed("Dân trí", "https://dantri.com.vn/rss/home.rss", "Tin tức"),
        feed("Google News (Công nghệ)", &google("TECHNOLOGY"), "Công nghệ"),
        feed("VnExpress Số hóa", "https://vnexpress.net/rss/so-hoa.rss", "Công nghệ"),
        feed("GenK", "https://genk.vn/rss/home.rss", "Công nghệ"),
        feed("Tinh tế", "https://tinhte.vn/rss", "Công nghệ"),
        feed("Google News (Kinh doanh)", &google("BUSINESS"), "Kinh doanh"),
        feed("Google News (Thế giới)", &google("WORLD"), "Thế giới"),
    ]
}

/// Categories offered by the feeds menu ("Add Category"), with their feeds:
/// (category, [(title, url)]).
pub fn feed_catalog() -> Vec<(&'static str, Vec<(String, String)>)> {
    let vne = |slug: &str| format!("https://vnexpress.net/rss/{}.rss", slug);
    let tt = |slug: &str| format!("https://tuoitre.vn/rss/{}.rss", slug);
    let tn = |slug: &str| format!("https://thanhnien.vn/rss/{}.rss", slug);
    let dt = |slug: &str| format!("https://dantri.com.vn/rss/{}.rss", slug);
    let google = |topic: &str| format!("https://news.google.com/rss/headlines/section/topic/{}?hl=vi&gl=VN&ceid=VN:vi", topic);
    let f = |title: &str, url: String| (title.to_string(), url);
    vec![
        ("Thể thao", vec![f("VnExpress Thể thao", vne("the-thao")), f("Tuổi Trẻ Thể thao", tt("the-thao")),
                          f("Dân trí Thể thao", dt("the-thao")), f("Google News (Thể thao)", google("SPORTS"))]),
        ("Văn hóa", vec![f("Tuổi Trẻ Văn hóa", tt("van-hoa")), f("Thanh Niên Văn hóa", tn("van-hoa"))]),
        ("Giải trí", vec![f("VnExpress Giải trí", vne("giai-tri")), f("Tuổi Trẻ Giải trí", tt("giai-tri")),
                          f("Dân trí Giải trí", dt("giai-tri")), f("Google News (Giải trí)", google("ENTERTAINMENT"))]),
        ("Sức khỏe", vec![f("VnExpress Sức khỏe", vne("suc-khoe")), f("Tuổi Trẻ Sức khỏe", tt("suc-khoe")),
                          f("Dân trí Sức khỏe", dt("suc-khoe")), f("Google News (Sức khỏe)", google("HEALTH"))]),
        ("Giáo dục", vec![f("VnExpress Giáo dục", vne("giao-duc")), f("Tuổi Trẻ Giáo dục", tt("giao-duc")),
                          f("Dân trí Giáo dục", dt("giao-duc"))]),
        ("Pháp luật", vec![f("VnExpress Pháp luật", vne("phap-luat")), f("Tuổi Trẻ Pháp luật", tt("phap-luat")),
                           f("Dân trí Pháp luật", dt("phap-luat"))]),
        ("Khoa học", vec![f("VnExpress Khoa học", vne("khoa-hoc")), f("Tuổi Trẻ Khoa học", tt("khoa-hoc")),
                          f("Google News (Khoa học)", google("SCIENCE"))]),
        ("Du lịch", vec![f("VnExpress Du lịch", vne("du-lich")), f("Tuổi Trẻ Du lịch", tt("du-lich")),
                         f("Thanh Niên Du lịch", tn("du-lich"))]),
        ("Đời sống", vec![f("VnExpress Đời sống", vne("doi-song")), f("Thanh Niên Đời sống", tn("doi-song")),
                          f("Dân trí Đời sống", dt("doi-song"))]),
        ("Xe", vec![f("VnExpress Xe", vne("oto-xe-may")), f("Tuổi Trẻ Xe", tt("xe")), f("Thanh Niên Xe", tn("xe"))]),
        ("Kinh doanh", vec![f("Google News (Kinh doanh)", google("BUSINESS")), f("VnExpress Kinh doanh", vne("kinh-doanh"))]),
        ("Thế giới", vec![f("Google News (Thế giới)", google("WORLD")), f("VnExpress Thế giới", vne("the-gioi"))]),
    ]
}

impl FeedStore {
    /// Loads `feeds/`, creating it with the default subscriptions the first time.
    pub fn load() -> FeedStore {
        Self::load_from(Path::new(FEEDS_DIR))
    }

    pub fn load_from(dir: &Path) -> FeedStore {
        let config_path = dir.join(CONFIG_FILE);
        let mut config_unreadable = false;
        let feeds = match fs::read_to_string(&config_path) {
            Ok(text) => toml::from_str::<Config>(&text)
                .map(|c| c.feeds)
                .unwrap_or_else(|e| {
                    eprintln!("Can't parse {}: {:#}.", config_path.display(), e);
                    config_unreadable = true;
                    Vec::new()
                }),
            // The first time: the default subscriptions.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let feeds = default_feeds();
                let store = FeedStore { feeds: feeds.clone(), items: Vec::new(), dir: dir.to_path_buf(),
                                        config_unreadable: false, items_unreadable: false };
                store.save_config().map_err(|e| eprintln!("Can't save feeds: {:#}.", e)).ok();
                feeds
            },
            Err(e) => {
                eprintln!("Can't read {}: {:#}.", config_path.display(), e);
                config_unreadable = true;
                Vec::new()
            },
        };
        let mut items_unreadable = false;
        let items = match fs::read_to_string(dir.join(ITEMS_FILE)) {
            // Unparsable: only articles fetched again at the next update, they go.
            Ok(text) => serde_json::from_str::<Vec<Item>>(&text)
                .map_err(|e| eprintln!("Can't parse feed items: {:#}.", e))
                .unwrap_or_default(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                eprintln!("Can't read feed items: {:#}.", e);
                items_unreadable = true;
                Vec::new()
            },
        };
        // Articles saved by an older version.
        let suffix = format!("-{}.html", ARTICLES_VERSION);
        if let Ok(entries) = fs::read_dir(dir.join(ARTICLES_DIR)) {
            for entry in entries.flatten() {
                if !entry.file_name().to_string_lossy().ends_with(&suffix) {
                    fs::remove_file(entry.path()).ok();
                }
            }
        }
        FeedStore { feeds, items, dir: dir.to_path_buf(), config_unreadable, items_unreadable }
    }

    pub fn save_config(&self) -> Result<(), Error> {
        if self.config_unreadable {
            return Err(format_err!("{} couldn't be read: not saving over it", CONFIG_FILE));
        }
        fs::create_dir_all(&self.dir)?;
        let text = toml::to_string(&Config { feeds: self.feeds.clone() })?;
        let header = "# Feeds shown in Titos' Feeds tab. One [[feed]] per subscription:\n\
                      # title, url (RSS or Atom) and category.\n\n";
        write_atomically(&self.dir.join(CONFIG_FILE), format!("{}{}", header, text).as_bytes())
    }

    /// Written by a thread of its own (the flash is slow to sync): the last state asked
    /// for is the one written. `flush_saves` waits for it.
    pub fn save_items(&self) {
        if self.items_unreadable {
            eprintln!("Feed items couldn't be read: not saving over them.");
            return;
        }
        match serde_json::to_vec(&self.items) {
            Ok(buf) => {
                let mut pending = SAVES.0.lock().unwrap_or_else(|e| e.into_inner());
                pending.insert(self.dir.clone(), buf);
                SAVES.1.notify_all();
                ensure_writer();
            },
            Err(e) => eprintln!("Can't save feed items: {:#}.", e),
        }
    }

    pub fn feed(&self, url: &str) -> Option<&Feed> {
        self.feeds.iter().find(|f| f.url == url)
    }

    /// Display name of the publisher of `item`: its own source, or its feed's title.
    pub fn source(&self, item: &Item) -> String {
        if let Some(source) = item.source.as_ref().filter(|s| !s.is_empty()) {
            return source.clone();
        }
        self.feed(&item.feed).map(|f| f.title.clone()).unwrap_or_else(|| host(&item.feed))
    }

    pub fn categories(&self) -> Vec<String> {
        let mut categories: Vec<String> = Vec::new();
        for feed in &self.feeds {
            if !categories.contains(&feed.category) {
                categories.push(feed.category.clone());
            }
        }
        categories
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    pub fn unread_count(&self) -> usize {
        self.items.iter().filter(|i| !i.read).count()
    }

    pub fn mark_all_read(&mut self) {
        for item in &mut self.items {
            item.read = true;
        }
        self.save_items();
    }

    pub fn add_feed(&mut self, url: &str) -> Result<(), Error> {
        let url = url.trim();
        let url = if url.contains("://") { url.to_string() } else { format!("https://{}", url) };
        if self.feed(&url).is_some() {
            return Err(format_err!("already subscribed"));
        }
        self.feeds.push(Feed { title: host(&url), url, category: default_category() });
        self.save_config()
    }

    /// Subscribes to the feeds of a category of `feed_catalog`, those not there yet.
    /// Returns their URLs.
    pub fn add_category(&mut self, name: &str) -> Vec<String> {
        let mut added = Vec::new();
        if let Some((category, feeds)) = feed_catalog().into_iter().find(|(c, _)| *c == name) {
            for (title, url) in feeds {
                if self.feed(&url).is_none() {
                    added.push(url.clone());
                    self.feeds.push(Feed { title, url, category: category.to_string() });
                }
            }
        }
        if !added.is_empty() {
            self.save_config().map_err(|e| eprintln!("Can't save feeds: {:#}.", e)).ok();
        }
        added
    }

    /// Unsubscribes from every feed of a category.
    pub fn remove_category(&mut self, name: &str) {
        let urls: Vec<String> = self.feeds.iter().filter(|f| f.category == name).map(|f| f.url.clone()).collect();
        for url in urls {
            self.remove_feed(&url);
        }
    }

    pub fn remove_feed(&mut self, url: &str) {
        self.feeds.retain(|f| f.url != url);
        let removed: Vec<PathBuf> = self.items.iter().filter(|i| i.feed == url && !i.saved)
                                        .flat_map(|i| [i.thumb_path(), i.article_path()]).collect();
        for path in removed {
            fs::remove_file(path).ok();
        }
        self.items.retain(|i| i.feed != url || i.saved);
        self.save_config().map_err(|e| eprintln!("Can't save feeds: {:#}.", e)).ok();
        self.save_items();
    }

    /// Merges freshly fetched items: new ones are added unread, known ones keep their
    /// state (their content is updated). Old items beyond the limit are dropped.
    /// Returns the number of new items.
    pub fn merge(&mut self, result: &FetchResult) -> usize {
        let fetched = match result.items {
            Ok(ref items) => items,
            Err(_) => return 0,
        };
        if let Some(title) = result.title.as_ref().filter(|t| !t.is_empty()) {
            // Feeds added by URL are named after their host until the first fetch.
            let mut changed = false;
            if let Some(feed) = self.feeds.iter_mut().find(|f| f.url == result.url) {
                if feed.title == host(&feed.url) && feed.title != *title {
                    feed.title = title.clone();
                    changed = true;
                }
            }
            if changed {
                self.save_config().ok();
            }
        }
        let index: HashMap<String, usize> = self.items.iter().enumerate()
                                                .map(|(i, item)| (item.id.clone(), i)).collect();
        let mut added = 0;
        for item in fetched {
            match index.get(&item.id) {
                Some(&i) => {
                    let old = &mut self.items[i];
                    old.title = item.title.clone();
                    old.summary = item.summary.clone();
                    old.content = item.content.clone();
                    old.link = item.link.clone();
                    if item.image.is_some() {
                        old.image = item.image.clone();
                    }
                    old.source = item.source.clone();
                    // Dates once read in the wrong time zone (see `parse_date`).
                    if old.published > Utc::now().timestamp() + 3600 {
                        old.published = item.published;
                    }
                },
                None => {
                    self.items.push(item.clone());
                    added += 1;
                },
            }
        }
        self.items.sort_by(|a, b| b.published.cmp(&a.published));
        // Trim each feed to its most recent items.
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut dropped = Vec::new();
        let soon = Utc::now().timestamp() + 3600;
        self.items.retain(|item| {
            let count = counts.entry(item.feed.clone()).or_insert(0);
            *count += 1;
            // Dated in the future: read in the wrong time zone once (see `parse_date`), and
            // gone from the feed since, so it can't be put right.
            let bogus = item.published > soon && item.feed == result.url
                        && !fetched.iter().any(|f| f.id == item.id);
            let keep = item.saved || (*count <= MAX_ITEMS_PER_FEED && !bogus);
            if !keep {
                dropped.push(item.thumb_path());
                dropped.push(item.article_path());
            }
            keep
        });
        for path in dropped {
            fs::remove_file(path).ok();
        }
        added
    }
}

/// End of the text run at the start of `rest` (which isn't empty): the next `<`, past the first character.
fn text_end(rest: &str) -> usize {
    let first = rest.chars().next().map_or(1, char::len_utf8);
    rest[first..].find('<').map_or(rest.len(), |i| i + first)
}

// The items to write, per feed folder, and whether the writer is writing.
type Saves = (Mutex<std::collections::BTreeMap<PathBuf, Vec<u8>>>, std::sync::Condvar);

static SAVES: Saves = (Mutex::new(std::collections::BTreeMap::new()), std::sync::Condvar::new());
static WRITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WRITER: std::sync::Once = std::sync::Once::new();

fn ensure_writer() {
    WRITER.call_once(|| {
        std::thread::spawn(|| loop {
            let (dir, buf) = {
                let mut pending = SAVES.0.lock().unwrap_or_else(|e| e.into_inner());
                while pending.is_empty() {
                    pending = SAVES.1.wait(pending).unwrap_or_else(|e| e.into_inner());
                }
                WRITING.store(true, std::sync::atomic::Ordering::SeqCst);
                pending.pop_first().unwrap()
            };
            let result = fs::create_dir_all(&dir).map_err(Error::from)
                .and_then(|_| write_atomically(&dir.join(ITEMS_FILE), &buf));
            if let Err(e) = result {
                eprintln!("Can't save feed items: {:#}.", e);
            }
            let _pending = SAVES.0.lock().unwrap_or_else(|e| e.into_inner());
            WRITING.store(false, std::sync::atomic::Ordering::SeqCst);
            SAVES.1.notify_all();
        });
    });
}

/// Waits until the feed items asked to be saved are written (before Titos quits).
pub fn flush_saves() {
    let mut pending = SAVES.0.lock().unwrap_or_else(|e| e.into_inner());
    while !pending.is_empty() || WRITING.load(std::sync::atomic::Ordering::SeqCst) {
        pending = SAVES.1.wait(pending).unwrap_or_else(|e| e.into_inner());
    }
}

/// Writes `buf` next to `path` and renames it over: never half a file.
pub(crate) fn write_atomically(path: &Path, buf: &[u8]) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(buf)?;
        file.sync_all().ok();
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// `https://www.theverge.com/rss` → `theverge.com`.
pub fn host(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.trim_start_matches("www.").to_string()
}

// ------------------------------------------------------------------ Fetching

/// Downloads `url` with curl, `max_size` bytes at most.
pub fn download(url: &str, max_time: u32, max_size: u64) -> Result<Vec<u8>, Error> {
    curl(url, None, max_time, max_size).map(|page| page.body)
}

/// GET `url`, or POST the form `body` to it.
fn curl(url: &str, body: Option<&str>, max_time: u32, max_size: u64) -> Result<Fetched, Error> {
    // Wi-Fi may have been turned off to save the battery (`ui::net`).
    let online = ui::net::ensure_online(ui::net::WAIT);
    // Tried all the same when it doesn't come back (`prefetch_articles` knows this error).
    request(url, body, max_time, max_size).map_err(|e| if online || e.is::<Useless>() { e } else { format_err!("no connection") })
}

fn request(url: &str, body: Option<&str>, max_time: u32, max_size: u64) -> Result<Fetched, Error> {
    let mut command = Command::new("curl");
    command.args(["--max-redirs", "5", "-m", &max_time.to_string(), "--connect-timeout", "10"])
           .args(["-A", "Mozilla/5.0 (Linux; Kindle) Titos/1.0 RSS"]);
    if let Some(body) = body {
        command.args(["-H", "Content-Type: application/x-www-form-urlencoded;charset=UTF-8"])
               .args(["--data-binary", body]);
    }
    ui::net::fetch(&mut command, url, max_size).map_err(|e| match e {
        FetchError::TooLarge => too_large(max_size),
        FetchError::Failed(message) => format_err!("{}", message),
    })
}

fn too_large(max_size: u64) -> Error {
    Useless::TooLarge(max_size).into()
}

/// Downloads and parses one feed.
pub fn fetch(feed: &Feed) -> FetchResult {
    let now = Utc::now().timestamp();
    match download(&feed.url, 40, MAX_FEED_SIZE).and_then(|buf| parse_feed(&decode_text(&buf), &feed.url, now)) {
        Ok((title, items)) => FetchResult { url: feed.url.clone(), title, items: Ok(items) },
        Err(e) => FetchResult { url: feed.url.clone(), title: None, items: Err(format!("{:#}", e)) },
    }
}

/// Downloads the lead image of `item` and saves a grayscale thumbnail. Does nothing when the
/// thumbnail already exists. Returns whether a new thumbnail was made.
pub fn make_thumb(item: &Item) -> bool {
    let url = match item.image.as_ref() {
        Some(url) => url,
        None => return false,
    };
    let path = item.thumb_path();
    if path.exists() {
        return false;
    }
    let result = download(url, 30, MAX_IMAGE_SIZE).and_then(|buf| {
        if !decodable(&buf) {
            return Err(format_err!("unsupported or oversized image"));
        }
        let thumb = crate::document::image::thumbnail_gray(&buf, THUMB_WIDTH, THUMB_HEIGHT)
            .ok_or_else(|| format_err!("unsupported or corrupt image"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Write then rename: the list may be reading thumbnails meanwhile.
        let tmp = path.with_extension("tmp");
        thumb.save_with_format(&tmp, image::ImageFormat::Png)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    });
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("Can't make the thumbnail of {}: {:#}.", url, e);
            false
        },
    }
}

/// Whether the picture's header says a size worth decoding.
fn decodable(buf: &[u8]) -> bool {
    image::ImageReader::new(io::Cursor::new(buf)).with_guessed_format().ok()
        .and_then(|reader| reader.into_dimensions().ok())
        .is_some_and(|(width, height)| width as u64 * height as u64 <= MAX_IMAGE_PIXELS)
}

/// The page itself is why it has no article: downloading it again gives the same.
#[derive(Debug)]
enum Useless {
    /// `sure`: the page is the site's own (`authentic`), not a Wi-Fi network's sign-in page.
    NoArticle { sure: bool },
    TooLarge(u64),
}

impl Useless {
    /// How long it's remembered (seconds).
    fn lasts(&self) -> i64 {
        match self {
            Useless::NoArticle { sure: false } => UNSURE_FOR,
            _ => NO_ARTICLE_FOR,
        }
    }
}

/// Whether what `link` gave comes from its site for sure: a Wi-Fi network that wants a sign-in
/// first (a hotel's) answers http links itself, or sends them to its own page, but can't pass for
/// an https site.
fn authentic(link: &str, from: &str) -> bool {
    link.starts_with("https://") && from.starts_with("https://") && host(link) == host(from)
}

impl std::fmt::Display for Useless {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Useless::NoArticle { .. } => write!(f, "no article found in the page"),
            Useless::TooLarge(max) => write!(f, "over {} MB", max >> 20),
        }
    }
}

impl std::error::Error for Useless {}

/// The items whose page is `Useless`, and until when that's taken for granted (`NO_ARTICLE_FILE`): Titos starts
/// again after every app, and would download them all again.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct NoArticle {
    /// `ARTICLES_VERSION`: a better `crate::readable` has another go at them.
    version: u32,
    items: HashMap<String, i64>,
}

impl NoArticle {
    fn load(dir: &Path, now: i64) -> NoArticle {
        let mut known: NoArticle = fs::read_to_string(dir.join(NO_ARTICLE_FILE)).ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .filter(|known: &NoArticle| known.version == ARTICLES_VERSION)
            .unwrap_or_default();
        known.version = ARTICLES_VERSION;
        known.items.retain(|_, until| (1..=NO_ARTICLE_FOR).contains(&until.saturating_sub(now)));
        known
    }

    fn contains(&self, id: &str) -> bool {
        self.items.contains_key(&id_hash(id))
    }

    fn add(&mut self, id: &str, why: &Useless, now: i64, dir: &Path) {
        self.items.insert(id_hash(id), now + why.lasts());
        let saved = serde_json::to_vec(self).map_err(Error::from)
            .and_then(|buf| write_atomically(&dir.join(NO_ARTICLE_FILE), &buf));
        if let Err(e) = saved {
            eprintln!("Can't save {}: {:#}.", NO_ARTICLE_FILE, e);
        }
    }
}

/// Downloads the web page of `item` and saves the article's text found in it
/// (see `Item::cached_article`).
pub fn fetch_article(item: &Item) -> Result<(), Error> {
    let link = resolve_link(&item.link)?;
    let page = curl(&link, None, 25, MAX_PAGE_SIZE)?;
    let body = crate::readable::article(&decode_text(&page.body), &link)
        .ok_or_else(|| Useless::NoArticle { sure: authentic(&link, &page.url) })?;
    let path = item.article_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomically(&path, sanitize_html(&body).as_bytes())
}

/// Articles fetched per site in one `prefetch_articles`: Google News refuses many
/// requests in a row (each of its articles takes two, plus the publisher's page).
const PREFETCH_PER_HOST: usize = 25;

/// Threads downloading articles at once in `prefetch_articles`, each taking whole sites.
const PREFETCH_THREADS: usize = 3;

/// Downloads the full text of `items` that need it (`Item::needs_article`), newest first,
/// one site at a time per thread (`PREFETCH_THREADS` of them), so they read in full
/// offline. Returns how many were saved. Pages without an article aren't tried again
/// (`NoArticle`), those that failed otherwise not until Titos restarts.
pub fn prefetch_articles(mut items: Vec<Item>) -> usize {
    static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let feeds_dir = Path::new(FEEDS_DIR);
    let no_article = Mutex::new(NoArticle::load(feeds_dir, Utc::now().timestamp()));
    items.sort_by(|a, b| b.published.cmp(&a.published));
    let mut by_host: Vec<(String, Vec<Item>)> = Vec::new();
    {
        let failed = FAILED.lock().unwrap();
        let no_article = no_article.lock().unwrap();
        for item in items {
            if !item.needs_article() || failed.contains(&item.id) || no_article.contains(&item.id) {
                continue;
            }
            let host = host(&item.link);
            match by_host.iter_mut().find(|(h, _)| *h == host) {
                Some((_, group)) => group.push(item),
                None => by_host.push((host, vec![item])),
            }
        }
    }
    // A few threads take the sites in turn, each site's articles one after another: a
    // thread per site would be dozens of downloads at once on a 512 MB device.
    let workers = by_host.len().min(PREFETCH_THREADS);
    let queue = Mutex::new(by_host.into_iter());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers).map(|_| scope.spawn(|| {
            // Leave the CPU to the UI first.
            unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 15) };
            let mut saved = 0;
            loop {
                let next = queue.lock().unwrap().next();
                let Some((_, mut group)) = next else { break };
                group.truncate(PREFETCH_PER_HOST);
                for item in group {
                    match fetch_article(&item) {
                        Ok(()) => saved += 1,
                        Err(e) => {
                            let message = format!("{:#}", e);
                            eprintln!("Can't prefetch the article {}: {}.", item.link, message);
                            // Offline, or the site is down: the others would fail too.
                            if ["resolve host", "onnect", "timed out"].iter().any(|m| message.contains(m)) {
                                break;
                            }
                            if let Some(why) = e.downcast_ref::<Useless>() {
                                no_article.lock().unwrap().add(&item.id, why, Utc::now().timestamp(), feeds_dir);
                            } else {
                                FAILED.lock().unwrap().push(item.id.clone());
                            }
                        },
                    }
                }
            }
            saved
        })).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).sum()
    })
}

/// Where an article `link` really is: the publisher's URL for a Google News article, `link`
/// itself otherwise.
pub fn resolve_link(link: &str) -> Result<String, Error> {
    if host(link) != "news.google.com" || !link.contains("/articles/") {
        return Ok(link.to_string());
    }
    // Google News takes two requests to say where its article is: asked once per run.
    static RESOLVED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let known = RESOLVED.lock().unwrap().iter().find(|(l, _)| l == link).map(|(_, t)| t.clone());
    if let Some(target) = known {
        return Ok(target);
    }
    let target = google_news_target(link)?;
    let mut resolved = RESOLVED.lock().unwrap();
    if resolved.len() >= 512 {
        resolved.remove(0);
    }
    resolved.push((link.to_string(), target.clone()));
    Ok(target)
}

/// The publisher's URL behind a Google News link (`news.google.com/rss/articles/<id>`).
/// The link's page only redirects with a script: its signature and timestamp are sent
/// to the endpoint that script calls, which answers with the URL.
fn google_news_target(link: &str) -> Result<String, Error> {
    let id = link.split("/articles/").nth(1).and_then(|rest| rest.split(['?', '#', '/']).next())
                 .filter(|id| !id.is_empty())
                 .ok_or_else(|| format_err!("not a Google News article link"))?;
    let page = decode_text(&download(&format!("https://news.google.com/rss/articles/{}", id), 25, MAX_PAGE_SIZE)?);
    let attr = |name: &str| {
        let start = page.find(&format!("{}=\"", name))? + name.len() + 2;
        page[start..].find('"').map(|end| page[start..start + end].to_string())
    };
    let (signature, timestamp) = attr("data-n-a-sg").zip(attr("data-n-a-ts"))
        .ok_or_else(|| format_err!("no signature in the Google News page"))?;
    let request = serde_json::json!(["garturlreq",
        [["X", "X", ["X", "X"], null, null, 1, 1, "US:en", null, 1, null, null, null, null, null, 0, 1],
         "X", "X", 1, [1, 1, 1], 1, 1, null, 0, 0, null, 0],
        id, timestamp.parse::<i64>().unwrap_or(0), signature]);
    let form = serde_json::json!([[["Fbv4je", request.to_string(), null, "generic"]]]).to_string();
    let body = format!("f.req={}", percent_encoding::utf8_percent_encode(&form, percent_encoding::NON_ALPHANUMERIC));
    let answer = decode_text(&curl("https://news.google.com/_/DotsSplashUi/data/batchexecute", Some(&body), 25, MAX_PAGE_SIZE)?.body);
    google_news_answer(&answer).ok_or_else(|| format_err!("unexpected answer from Google News"))
}

/// `)]}'\n\n[["wrb.fr","Fbv4je","[\"garturlres\",\"https://…\",1]",…],…]` → the URL.
fn google_news_answer(answer: &str) -> Option<String> {
    let json = &answer[answer.find('[')?..];
    let outer: serde_json::Value = serde_json::from_str(json).ok()?;
    let inner = outer.as_array()?.iter()
                     .find(|e| e.get(1).and_then(|v| v.as_str()) == Some("Fbv4je"))?
                     .get(2)?.as_str()?;
    let inner: serde_json::Value = serde_json::from_str(inner).ok()?;
    inner.get(1)?.as_str().filter(|url| url.starts_with("http")).map(str::to_string)
}

/// Feeds are UTF-8 nearly always; Latin-1 otherwise.
pub(crate) fn decode_text(buf: &[u8]) -> String {
    match std::str::from_utf8(buf) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
        Err(_) => {
            let head = String::from_utf8_lossy(&buf[..buf.len().min(200)]).to_lowercase();
            if head.contains("iso-8859-1") || head.contains("windows-1252") {
                buf.iter().map(|&b| b as char).collect()
            } else {
                String::from_utf8_lossy(buf).into_owned()
            }
        },
    }
}

// ------------------------------------------------------------------ XML

/// A lenient XML element tree: unknown entities, unclosed tags and the like don't stop it.
#[derive(Debug, Default, Clone)]
pub(crate) struct Element {
    /// Lowercase, with its namespace prefix (`content:encoded`).
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    children: Vec<Element>,
    /// Concatenated text and CDATA, entities decoded.
    text: String,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item=&'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    fn child_text(&self, names: &[&str]) -> Option<String> {
        names.iter().filter_map(|n| self.child(n))
             .map(|c| c.text.trim().to_string())
             .find(|t| !t.is_empty())
    }

    /// Depth-first search.
    fn find(&self, name: &str) -> Option<&Element> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }
}

fn parse_xml(input: &str) -> Element {
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").unwrap_or(after.len());
            stack.last_mut().unwrap().text.push_str(&after[..end]);
            rest = after.get(end + 3..).unwrap_or("");
        } else if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').unwrap_or(after.len());
            let name = after[..end].trim().to_lowercase();
            rest = after.get(end + 1..).unwrap_or("");
            // Close up to the matching element; ignore stray end tags.
            if let Some(pos) = stack.iter().rposition(|e| e.name == name) {
                if pos > 0 {
                    while stack.len() > pos {
                        let elem = stack.pop().unwrap();
                        stack.last_mut().unwrap().children.push(elem);
                    }
                }
            }
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
            let (elem, self_closing, len) = parse_tag(rest);
            rest = &rest[len..];
            if self_closing {
                stack.last_mut().unwrap().children.push(elem);
            } else {
                stack.push(elem);
            }
        } else {
            let end = text_end(rest);
            let text = decode_entities(&rest[..end]);
            stack.last_mut().unwrap().text.push_str(&text);
            rest = &rest[end..];
        }
    }
    while stack.len() > 1 {
        let elem = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(elem);
    }
    stack.pop().unwrap()
}

/// Parses `<name a="b" c='d'>` at the start of `input`: the element, whether it's
/// self-closing and the length of the tag.
pub(crate) fn parse_tag(input: &str) -> (Element, bool, usize) {
    let bytes = input.as_bytes();
    let mut i = 1;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    let mut elem = Element { name: input[1..i].to_lowercase(), ..Default::default() };
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return (elem, true, input.len());
        }
        match bytes[i] {
            b'>' => return (elem, false, i + 1),
            b'/' => {
                let end = input[i..].find('>').map_or(input.len(), |j| i + j + 1);
                return (elem, true, end);
            },
            _ => {
                let start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
                    i += 1;
                }
                let key = input[start..i].to_lowercase();
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let mut value = String::new();
                if i < bytes.len() && bytes[i] == b'=' {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                        let quote = bytes[i];
                        let start = i + 1;
                        let end = input[start..].find(quote as char).map_or(input.len(), |j| start + j);
                        value = decode_entities(&input[start..end]).into_owned();
                        i = (end + 1).min(input.len());
                    } else {
                        let start = i;
                        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                            i += 1;
                        }
                        value = decode_entities(&input[start..i]).into_owned();
                    }
                }
                // No name (`="x"`): dropped. `i` is past its `=` already, on a character boundary.
                if !key.is_empty() {
                    elem.attrs.push((key, value));
                }
            },
        }
    }
}

// ------------------------------------------------------------------ Feeds

/// Parses an RSS or Atom document: the feed's title and its items.
pub fn parse_feed(text: &str, feed_url: &str, now: i64) -> Result<(Option<String>, Vec<Item>), Error> {
    let root = parse_xml(text);
    if let Some(feed) = root.find("feed") {
        let title = feed.child_text(&["title"]);
        let items = feed.children_named("entry").filter_map(|e| atom_entry(e, feed_url, now)).collect();
        return Ok((title, items));
    }
    let channel = root.find("channel");
    let title = channel.and_then(|c| c.child_text(&["title"]));
    // RSS 2.0: items inside the channel. RSS 1.0: next to it.
    let mut entries: Vec<&Element> = channel.map(|c| c.children_named("item").collect()).unwrap_or_default();
    if entries.is_empty() {
        if let Some(rdf) = root.find("rdf:rdf") {
            entries = rdf.children_named("item").collect();
        }
    }
    if channel.is_none() && entries.is_empty() {
        return Err(format_err!("not an RSS or Atom feed"));
    }
    let items = entries.into_iter().filter_map(|e| rss_item(e, feed_url, now)).collect();
    Ok((title, items))
}

fn rss_item(e: &Element, feed_url: &str, now: i64) -> Option<Item> {
    let title = e.child_text(&["title"]).map(|t| plain_text(&t, usize::MAX)).unwrap_or_default();
    let link = e.child_text(&["link"]).or_else(|| {
        e.child("guid").filter(|g| g.attr("ispermalink") != Some("false")).map(|g| g.text.trim().to_string())
    }).unwrap_or_default();
    let id = e.child_text(&["guid"]).unwrap_or_else(|| link.clone());
    let description = e.child_text(&["description"]).unwrap_or_default();
    let content = e.child_text(&["content:encoded"]).unwrap_or_else(|| description.clone());
    let date = e.child_text(&["pubdate", "dc:date", "published", "updated"]);
    let image = media_image(e).or_else(|| first_img(&content)).or_else(|| first_img(&description));
    let source = e.child_text(&["source"]).map(|s| plain_text(&s, usize::MAX));
    let mut item = make_item(id, feed_url, title, &description, content, link, image, date, now)?;
    if let Some(source) = source.filter(|s| !s.is_empty()) {
        // Google News: "Headline - Báo VietNamNet".
        if let Some(title) = item.title.strip_suffix(&format!(" - {}", source)) {
            item.title = title.to_string();
        }
        if host(feed_url) == "news.google.com" {
            item.summary = google_news_summary(&description, &source);
        }
        item.source = Some(source);
    }
    Some(item)
}

/// Google News describes an item with the list of its coverage, `<li><a>Headline</a>
/// <font>Publisher</font></li>`: keep "Also: Publisher 2, Publisher 3".
fn google_news_summary(description: &str, source: &str) -> String {
    let mut others: Vec<String> = Vec::new();
    let mut rest = description;
    while let Some(start) = rest.find("<font") {
        rest = &rest[start..];
        let open_end = rest.find('>').map_or(rest.len(), |i| i + 1);
        let close = rest.find("</font>").unwrap_or(rest.len());
        let name = plain_text(&rest[open_end.min(close)..close], usize::MAX);
        if !name.is_empty() && name != source && !others.contains(&name) {
            others.push(name);
        }
        rest = &rest[close.min(rest.len())..];
        rest = rest.get(7..).unwrap_or("");
    }
    if others.is_empty() {
        String::new()
    } else {
        plain_text(&format!("Also: {}", others.join(", ")), SUMMARY_LEN)
    }
}

fn atom_entry(e: &Element, feed_url: &str, now: i64) -> Option<Item> {
    let title = e.child_text(&["title"]).map(|t| plain_text(&t, usize::MAX)).unwrap_or_default();
    let link = e.children_named("link")
                .find(|l| matches!(l.attr("rel"), None | Some("alternate")))
                .or_else(|| e.child("link"))
                .and_then(|l| l.attr("href")).unwrap_or_default().to_string();
    let id = e.child_text(&["id"]).unwrap_or_else(|| link.clone());
    let summary = e.child_text(&["summary"]).unwrap_or_default();
    let content = e.child_text(&["content"]).unwrap_or_else(|| summary.clone());
    let date = e.child_text(&["published", "updated"]);
    let image = media_image(e).or_else(|| first_img(&content));
    let description = if summary.is_empty() { content.clone() } else { summary };
    make_item(id, feed_url, title, &description, content, link, image, date, now)
}

#[allow(clippy::too_many_arguments)]
fn make_item(id: String, feed_url: &str, title: String, description: &str, content: String,
             link: String, image: Option<String>, date: Option<String>, now: i64) -> Option<Item> {
    if id.is_empty() && title.is_empty() {
        return None;
    }
    let published = date.as_deref().and_then(parse_date).unwrap_or(now);
    let summary = hnrss_summary(description).unwrap_or_else(|| plain_text(description, SUMMARY_LEN));
    let link = absolute_url(&link, feed_url);
    let image = image.map(|url| absolute_url(&url, &link));
    Some(Item {
        id: if id.is_empty() { format!("{}#{}", feed_url, title) } else { id },
        feed: feed_url.to_string(),
        title,
        summary,
        content,
        link,
        image,
        source: None,
        published,
        read: false,
        saved: false,
    })
}

/// hnrss.org describes its items with "[text] Article URL: … Comments URL: … Points: 88 # Comments: 30":
/// keep "[text or host] · 88 points · 30 comments".
fn hnrss_summary(description: &str) -> Option<String> {
    let text = plain_text(description, usize::MAX);
    let cut = ["Article URL:", "Comments URL:"].iter().filter_map(|m| text.find(m)).min()?;
    let number_after = |label: &str| text.split(label).nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse::<u32>().ok());
    let mut parts = Vec::new();
    let lead = text[..cut].trim();
    if !lead.is_empty() {
        parts.push(lead.to_string());
    } else if let Some(article) = text.split("Article URL:").nth(1).and_then(|r| r.split_whitespace().next()) {
        parts.push(host(article));
    }
    if let Some(points) = number_after("Points:") {
        parts.push(format!("{} points", points));
    }
    if let Some(comments) = number_after("# Comments:") {
        parts.push(format!("{} comments", comments));
    }
    let summary = parts.join(" · ");
    Some(plain_text(&summary, SUMMARY_LEN))
}

fn media_image(e: &Element) -> Option<String> {
    let url = |el: &Element| el.attr("url").filter(|u| !u.is_empty()).map(String::from);
    e.children_named("media:thumbnail").find_map(url)
     .or_else(|| e.children_named("media:content")
                  .filter(|m| m.attr("medium") == Some("image") ||
                              m.attr("type").is_some_and(|t| t.starts_with("image/")) ||
                              m.attr("url").is_some_and(looks_like_image))
                  .find_map(url))
     .or_else(|| e.child("media:group").and_then(media_image))
     .or_else(|| e.children_named("enclosure")
                  .filter(|m| m.attr("type").is_some_and(|t| t.starts_with("image/")))
                  .find_map(url))
}

fn looks_like_image(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif"].iter().any(|ext| path.ends_with(ext))
}

/// `src` of the first `<img>` of an HTML fragment.
fn first_img(html: &str) -> Option<String> {
    // ASCII only: the same byte offsets as `html` (to_lowercase changes some lengths, "İ").
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("<img") {
        let start = from + pos;
        let (elem, _, len) = parse_tag(&html[start..]);
        if let Some(src) = elem.attr("src").filter(|s| !s.is_empty() && !s.starts_with("data:")) {
            // Skip tracking pixels.
            let tiny = ["width", "height"].iter().any(|a| elem.attr(a).is_some_and(|v| v.trim() == "1"));
            if !tiny {
                return Some(src.to_string());
            }
        }
        from = start + len.max(4);
    }
    None
}

fn absolute_url(url: &str, base: &str) -> String {
    let url = url.trim();
    if url.is_empty() || url.contains("://") {
        return url.to_string();
    }
    let scheme = base.split("://").next().unwrap_or("https");
    if let Some(rest) = url.strip_prefix("//") {
        return format!("{}://{}", scheme, rest);
    }
    let origin = base.split("://").nth(1).and_then(|r| r.split('/').next())
                     .map(|h| format!("{}://{}", scheme, h)).unwrap_or_default();
    if url.starts_with('/') {
        format!("{}{}", origin, url)
    } else {
        let dir = base.rsplit_once('/').map_or(base, |(d, _)| d);
        format!("{}/{}", dir, url)
    }
}

fn parse_date(text: &str) -> Option<i64> {
    let mut text = text.trim().to_string();
    // "+07" (GenK): chrono wants "+0700".
    if let Some((_, zone)) = text.rsplit_once(' ') {
        if zone.len() == 3 && zone.starts_with(['+', '-']) && zone[1..].bytes().all(|b| b.is_ascii_digit()) {
            text.push_str("00");
        }
    }
    let text = text.as_str();
    DateTime::parse_from_rfc2822(text)
        .or_else(|_| DateTime::parse_from_rfc3339(text))
        // Abbreviated time zones that chrono doesn't know: retry as UTC.
        .or_else(|_| {
            let without_zone = text.rsplit_once(' ').map_or(text, |(d, _)| d);
            DateTime::parse_from_rfc2822(&format!("{} +0000", without_zone))
        })
        .map(|d| d.timestamp())
        .ok()
}

/// Strips the tags of an HTML fragment, decodes the entities and collapses the white space.
pub fn plain_text(html: &str, max_len: usize) -> String {
    let mut text = String::with_capacity(html.len().min(4 * max_len.min(4096)));
    // Bytes of text that aren't white space: indented HTML can start with a lot of it.
    let mut visible = 0;
    let mut rest = html;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(start) => {
                visible += rest[..start].bytes().filter(|b| !b.is_ascii_whitespace()).count();
                text.push_str(&rest[..start]);
                text.push(' ');
                rest = &rest[start..];
                let end = rest.find('>').map_or(rest.len(), |e| e + 1);
                rest = &rest[end..];
            },
            None => {
                text.push_str(rest);
                rest = "";
            },
        }
        if visible > 4 * max_len.min(1 << 20) {
            break;
        }
    }
    let text = decode_entities(&text).replace('\u{a0}', " ");
    let mut out = String::new();
    // Characters in `out`, kept as it grows: counting them again at every word would be
    // quadratic for search's whole-text `max_len`.
    let mut chars = 0;
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
            chars += 1;
        }
        out.push_str(word);
        chars += word.chars().count();
        if chars > max_len {
            break;
        }
    }
    if chars > max_len {
        out = out.chars().take(max_len).collect::<String>();
        out = out.rsplit_once(' ').map_or(out.clone(), |(head, _)| head.to_string());
        out.push('…');
    }
    out
}

// ------------------------------------------------------------------ Article page

const VOID_TAGS: &[&str] = &["br", "hr", "img", "wbr", "source", "input", "meta", "link", "col", "area", "embed", "track", "param"];
const DROPPED_TAGS: &[&str] = &["script", "style", "iframe", "noscript", "form", "svg", "video", "audio",
                                "object", "button", "select", "textarea", "template", "canvas", "math", "head"];
const KEPT_TAGS: &[&str] = &["p", "div", "span", "a", "em", "i", "strong", "b", "u", "s", "small", "sub", "sup",
                             "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "dl", "dt", "dd",
                             "blockquote", "q", "pre", "code", "kbd", "tt", "figure", "figcaption",
                             "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "br", "hr",
                             "section", "article", "aside", "header", "footer", "cite", "abbr", "mark", "del", "ins"];

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Turns the (tag soup) HTML of a feed into well-formed XHTML for Titos' HTML engine:
/// known tags only, void tags closed, everything balanced. Remote images are dropped
/// (the engine only reads local files).
pub fn sanitize_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut stack: Vec<String> = Vec::new();
    // Depth inside a dropped element (its content is skipped).
    let mut skipping: Option<(String, usize)> = None;
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
        } else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>").unwrap_or(after.len());
            if skipping.is_none() {
                out.push_str(&escape(&after[..end]));
            }
            rest = after.get(end + 3..).unwrap_or("");
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').unwrap_or(after.len());
            let name = after[..end].trim().to_lowercase();
            rest = after.get(end + 1..).unwrap_or("");
            if let Some((ref skipped, ref mut depth)) = skipping {
                if *skipped == name {
                    *depth -= 1;
                    if *depth == 0 {
                        skipping = None;
                    }
                }
                continue;
            }
            if let Some(pos) = stack.iter().rposition(|t| *t == name) {
                while stack.len() > pos {
                    out.push_str(&format!("</{}>", stack.pop().unwrap()));
                }
            }
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            let (elem, self_closing, len) = parse_tag(rest);
            rest = &rest[len..];
            let name = elem.name.clone();
            if let Some((ref skipped, ref mut depth)) = skipping {
                if *skipped == name && !self_closing {
                    *depth += 1;
                }
                continue;
            }
            if DROPPED_TAGS.contains(&name.as_str()) {
                if !self_closing {
                    skipping = Some((name, 1));
                }
                continue;
            }
            if !KEPT_TAGS.contains(&name.as_str()) {
                continue;
            }
            // A new paragraph closes the open one, as browsers do.
            if name == "p" && stack.last().is_some_and(|t| t == "p") {
                out.push_str("</p>");
                stack.pop();
            }
            if name == "li" {
                if let Some(pos) = stack.iter().rposition(|t| t == "li" || t == "ul" || t == "ol") {
                    if stack[pos] == "li" {
                        while stack.len() > pos {
                            out.push_str(&format!("</{}>", stack.pop().unwrap()));
                        }
                    }
                }
            }
            let attrs = match name.as_str() {
                "a" => elem.attr("href").map(|h| format!(" href=\"{}\"", escape(h))).unwrap_or_default(),
                "td" | "th" => elem.attr("colspan").map(|c| format!(" colspan=\"{}\"", escape(c))).unwrap_or_default(),
                _ => String::new(),
            };
            if VOID_TAGS.contains(&name.as_str()) {
                out.push_str(&format!("<{}{}/>", name, attrs));
            } else if self_closing {
                out.push_str(&format!("<{}{}></{}>", name, attrs, name));
            } else {
                out.push_str(&format!("<{}{}>", name, attrs));
                stack.push(name);
            }
        } else {
            let end = text_end(rest);
            if skipping.is_none() {
                // Re-escape: entities are decoded first, so that "&nbsp;" and friends survive
                // an XML parser that only knows the basic ones.
                let text = decode_entities(&rest[..end]);
                out.push_str(&escape(&text));
            }
            rest = &rest[end..];
        }
    }
    while let Some(name) = stack.pop() {
        out.push_str(&format!("</{}>", name));
    }
    out
}

/// The page shown in the reader for `item`: its full text when it was downloaded
/// (`fetch_article`), what the feed gives otherwise.
pub fn article_html(item: &Item, source: &str) -> String {
    let date = item.published_local().format("%A, %B %-d, %Y · %H:%M").to_string();
    let full = item.cached_article();
    let mut body = match full {
        Some(ref full) => {
            // The lead (sapo) often sits outside the article's body: keep the feed's.
            // Google News' summary isn't one (it lists the other publishers).
            let start: String = fold_spaces(&item.summary).chars().take(40).collect();
            if !item.summary.is_empty() && host(&item.feed) != "news.google.com"
                && !fold_spaces(&plain_text(full, usize::MAX)).contains(&start) {
                format!("<p><strong>{}</strong></p>{}", escape(&item.summary), full)
            } else {
                full.clone()
            }
        },
        None => sanitize_html(&item.content),
    };
    if plain_text(&body, 40).is_empty() {
        body = format!("<p>{}</p>", escape(&item.summary));
    }
    // Only when the article couldn't be downloaded: what's shown is the feed's summary.
    let note = if full.is_none() && plain_text(&item.content, FULL_CONTENT_LEN).chars().count() < FULL_CONTENT_LEN {
        "<hr/><p class=\"note\">This is the summary given by the feed. \
         Choose Full page in the menu to read it all.</p>"
    } else {
        ""
    };
    // No link at the end: it's long (Google News) and the menu's Full page opens the article's page.
    // `titos-article`: the reader opens the next article past the end of this one.
    // `web::URL_META`: the article's address, for Full page.
    format!("<html><head><title>{title}</title><meta name=\"titos-article\" content=\"{id}\"/>\
             <meta name=\"{url_meta}\" content=\"{link}\"/>{style}</head>\
             <body><p class=\"source\">{source} · {date}</p><h1>{title}</h1>{body}\
             {note}</body></html>",
            title = escape(&item.title), id = escape(&item.id), source = escape(source), date = escape(&date),
            url_meta = crate::web::URL_META, link = escape(&item.link), style = ARTICLE_STYLE,
            body = body, note = note)
}

/// The style of the article pages (`article_html`, `web::reader_page`).
pub(crate) const ARTICLE_STYLE: &str = "<style type=\"text/css\">\
    .source { font-size: 0.8em; text-transform: uppercase; color: #555; margin-bottom: 0 }\
    .note { font-size: 0.8em; color: #555 } h1 { margin-top: 0.3em }\
    figcaption, figcaption p { font-size: 0.8em; font-style: italic; color: #555; text-indent: 0 }\
    </style>";

fn fold_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('…').to_string()
}

/// "10 min ago", "3 hours ago", "Yesterday", "Dec 2".
pub fn relative_time(published: i64, now: i64) -> String {
    let secs = (now - published).max(0);
    let mins = secs / 60;
    if mins < 1 {
        "Just now".to_string()
    } else if mins < 60 {
        format!("{} min ago", mins)
    } else if mins < 24 * 60 {
        let hours = mins / 60;
        format!("{} hour{} ago", hours, if hours > 1 { "s" } else { "" })
    } else if mins < 48 * 60 {
        "Yesterday".to_string()
    } else {
        Local.timestamp_opt(published, 0).single()
             .map(|d| d.format("%b %-d").to_string())
             .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unparsable_subscriptions_are_not_saved_over() {
        let dir = std::env::temp_dir().join(format!("titos-feeds-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CONFIG_FILE), "[[feed]\nbroken").unwrap();
        let store = FeedStore::load_from(&dir);
        assert!(store.feeds.is_empty());
        assert!(store.save_config().is_err());
        assert_eq!(fs::read_to_string(dir.join(CONFIG_FILE)).unwrap(), "[[feed]\nbroken");
        // No file: the default subscriptions, saved.
        fs::remove_file(dir.join(CONFIG_FILE)).unwrap();
        let store = FeedStore::load_from(&dir);
        assert!(!store.feeds.is_empty());
        assert!(dir.join(CONFIG_FILE).exists());
        fs::remove_dir_all(&dir).ok();
    }

    const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:media="http://search.yahoo.com/mrss/">
<channel><title>Hacker News: Front Page</title><link>https://news.ycombinator.com/</link>
<item><title>Building software that lasts</title>
<description><![CDATA[<p>Rethinking the way we approach <b>software</b> &amp; maintenance.</p><img src="/a.jpg">]]></description>
<pubDate>Fri, 04 Dec 2026 10:14:00 +0000</pubDate>
<link>https://example.com/post</link><guid isPermaLink="false">abc-1</guid>
<media:thumbnail url="https://cdn.example.com/t.jpg"/></item>
<item><title>Caf&#233; &amp; tea</title><link>https://example.com/two</link>
<pubDate>Thu, 03 Dec 2026 09:00:00 GMT</pubDate><description>Plain &lt;i&gt;text&lt;/i&gt;</description></item>
</channel></rss>"#;

    const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom"><title type="text">The Verge</title>
<entry><title>The future of distraction-free computing</title><id>tag:verge,1</id>
<link rel="alternate" type="text/html" href="https://www.theverge.com/a"/>
<published>2026-12-04T09:49:00-05:00</published>
<summary type="html">&lt;p&gt;A different approach.&lt;/p&gt;</summary>
<content type="html">&lt;figure&gt;&lt;img alt="" src="https://img.verge.com/x.webp?w=1" /&gt;&lt;/figure&gt;&lt;p&gt;Body&lt;/p&gt;</content>
</entry></feed>"#;

    #[test]
    fn rss() {
        let (title, items) = parse_feed(RSS, "https://hnrss.org/frontpage", 0).unwrap();
        assert_eq!(title.as_deref(), Some("Hacker News: Front Page"));
        assert_eq!(items.len(), 2);
        let a = &items[0];
        assert_eq!(a.id, "abc-1");
        assert_eq!(a.title, "Building software that lasts");
        assert_eq!(a.summary, "Rethinking the way we approach software & maintenance.");
        assert_eq!(a.link, "https://example.com/post");
        assert_eq!(a.image.as_deref(), Some("https://cdn.example.com/t.jpg"));
        assert_eq!(a.published, DateTime::parse_from_rfc3339("2026-12-04T10:14:00Z").unwrap().timestamp());
        let b = &items[1];
        assert_eq!(b.title, "Café & tea");
        assert_eq!(b.id, "https://example.com/two");
        assert_eq!(b.summary, "Plain text");
        assert!(b.published > 0);
    }

    #[test]
    fn atom() {
        let (title, items) = parse_feed(ATOM, "https://www.theverge.com/rss/index.xml", 0).unwrap();
        assert_eq!(title.as_deref(), Some("The Verge"));
        assert_eq!(items.len(), 1);
        let a = &items[0];
        assert_eq!(a.link, "https://www.theverge.com/a");
        assert_eq!(a.summary, "A different approach.");
        assert_eq!(a.image.as_deref(), Some("https://img.verge.com/x.webp?w=1"));
        assert_eq!(a.published, DateTime::parse_from_rfc3339("2026-12-04T14:49:00Z").unwrap().timestamp());
    }

    #[test]
    fn google_news() {
        let xml = r##"<rss><channel><title>Tin nổi bật - Google Tin tức</title><item>
<title>Bộ GD-ĐT nêu lý do - Báo VietNamNet</title><link>https://news.google.com/rss/articles/X?oc=5</link>
<guid isPermaLink="false">X</guid><pubDate>Fri, 04 Dec 2026 08:20:00 GMT</pubDate>
<description>&lt;ol&gt;&lt;li&gt;&lt;a href="https://news.google.com/a"&gt;Bộ GD-ĐT nêu lý do&lt;/a&gt;&amp;nbsp;&amp;nbsp;&lt;font color="#6f6f6f"&gt;Báo VietNamNet&lt;/font&gt;&lt;/li&gt;&lt;li&gt;&lt;a href="https://news.google.com/b"&gt;Khác&lt;/a&gt;&amp;nbsp;&lt;font color="#6f6f6f"&gt;Tuổi Trẻ Online&lt;/font&gt;&lt;/li&gt;&lt;/ol&gt;</description>
<source url="https://vietnamnet.vn">Báo VietNamNet</source></item></channel></rss>"##;
        let url = "https://news.google.com/rss?hl=vi&gl=VN&ceid=VN:vi";
        let (_, items) = parse_feed(xml, url, 0).unwrap();
        let a = &items[0];
        assert_eq!(a.title, "Bộ GD-ĐT nêu lý do");
        assert_eq!(a.source.as_deref(), Some("Báo VietNamNet"));
        assert_eq!(a.summary, "Also: Tuổi Trẻ Online");
    }

    #[test]
    fn not_a_feed() {
        assert!(parse_feed("<html><body>Hi</body></html>", "x", 0).is_err());
    }

    #[test]
    fn sanitize() {
        let html = "<p>One<p>Two &nbsp;<br>three<img src=x><script>bad()</script><div class=a>x<span>y</div>\
                    <ul><li>a<li>b</ul><a href=\"/l?a=1&b=2\">l</a>";
        assert_eq!(sanitize_html(html),
                   "<p>One</p><p>Two \u{a0}<br/>three<div>x<span>y</span></div>\
                    <ul><li>a</li><li>b</li></ul><a href=\"/l?a=1&amp;b=2\">l</a></p>");
    }

    #[test]
    fn malformed_attributes() {
        // An attribute without a name, right before a letter of several bytes.
        let (elem, _, len) = parse_tag("<a =\"x\"é>");
        assert_eq!((elem.attrs, len), (vec![("é".to_string(), String::new())], "<a =\"x\"é>".len()));
        // Nor does it take the tag's end with it.
        assert_eq!(sanitize_html("<p =\"x\">Một</p><p =>Hai</p>"), "<p>Một</p><p>Hai</p>");
        assert_eq!(sanitize_html("<a ==\"x\"é href='/ộ'>đ</a>"), "<a href=\"/ộ\">đ</a>");
    }

    /// Any soup of these pieces: nothing panics, and the tags' lengths stay in the text.
    #[test]
    fn tag_soup() {
        const PIECES: &[&str] = &["<", ">", "/", "=", "\"", "'", " ", "a", "é", "ộ", "\u{1f600}", "<a", "<img", "src", "&", ";",
                                  "&#x1ed9;", "<!--", "-->", "<![CDATA[", "]]>", "</", "<?", "<!", "<font", "</font>", "İ"];
        let mut seed: u32 = 1;
        for _ in 0..2_000 {
            let mut soup = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                soup.push_str(PIECES[(seed >> 16) as usize % PIECES.len()]);
            }
            sanitize_html(&soup);
            parse_xml(&soup);
            first_img(&soup);
            google_news_summary(&soup, "a");
            hnrss_summary(&soup);
            crate::readable::article(&soup, "https://example.com/");
            for (i, _) in soup.match_indices('<') {
                assert!(soup[i..].is_char_boundary(parse_tag(&soup[i..]).2), "{}", soup);
            }
        }
    }

    #[test]
    fn oversized_pictures_are_not_decoded() {
        let png = |width, height| {
            let mut buf = Vec::new();
            image::DynamicImage::ImageLuma8(image::GrayImage::new(width, height))
                .write_to(&mut io::Cursor::new(&mut buf), image::ImageFormat::Png).unwrap();
            buf
        };
        assert!(decodable(&png(1200, 800)));
        // Its header is enough to refuse it.
        let mut huge = png(1, 1);
        huge[16..20].copy_from_slice(&5000u32.to_be_bytes());
        huge[20..24].copy_from_slice(&5000u32.to_be_bytes());
        let crc = png_crc(&huge[12..29]);
        huge[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(!decodable(&huge));
        assert!(!decodable(b"not a picture"));
    }

    fn png_crc(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |crc, &b| (0..8).fold(crc ^ b as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
    }

    /// curl against a server of our own: the size caps hold whatever the server says.
    #[test]
    fn downloads_are_capped() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (header, body) in [("Content-Length: 1000\r\n", 1000), ("Content-Length: 3000\r\n", 3000), ("", 3000)] {
                let mut stream = listener.accept().unwrap().0;
                stream.read(&mut [0; 4096]).ok();
                stream.write_all(format!("HTTP/1.1 200 OK\r\n{}Connection: close\r\n\r\n", header).as_bytes()).ok();
                stream.write_all(&vec![b'a'; body]).ok();
            }
        });
        assert_eq!(request(&url, None, 5, 2000).unwrap().body.len(), 1000);
        for _ in 0..2 {
            assert!(request(&url, None, 5, 2000).err().unwrap().to_string().starts_with("over"));
        }
        // Other protocols aren't followed.
        assert!(request("file:///etc/hostname", None, 5, 2000).is_err());
    }

    #[test]
    fn pages_without_an_article_are_remembered() {
        let dir = std::env::temp_dir().join(format!("titos-no-article-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let now = 1_000_000_000;
        let sure = Useless::NoArticle { sure: true };
        NoArticle::load(&dir, now).add("a", &sure, now, &dir);
        NoArticle::load(&dir, now + 10).add("b", &sure, now + 10, &dir);
        // Titos starts again.
        let known = NoArticle::load(&dir, now + 20);
        assert!(known.contains("a") && known.contains("b") && !known.contains("c"));
        // Not forever.
        let known = NoArticle::load(&dir, now + NO_ARTICLE_FOR + 5);
        assert!(!known.contains("a") && known.contains("b"));
        // Nor once the articles are found another way.
        let text = fs::read_to_string(dir.join(NO_ARTICLE_FILE)).unwrap();
        fs::write(dir.join(NO_ARTICLE_FILE), text.replace(&format!("\"version\":{}", ARTICLES_VERSION), "\"version\":0")).unwrap();
        assert!(!NoArticle::load(&dir, now + 20).contains("a"));
        // Not the site's own page, maybe: only for a few hours.
        NoArticle::load(&dir, now).add("c", &Useless::NoArticle { sure: false }, now, &dir);
        assert!(NoArticle::load(&dir, now + 60).contains("c") && !NoArticle::load(&dir, now + UNSURE_FOR).contains("c"));
        assert!(authentic("https://vnexpress.net/a", "https://www.vnexpress.net/a.html"));
        assert!(!authentic("http://vnexpress.net/a", "http://vnexpress.net/a"));
        assert!(!authentic("http://vnexpress.net/a", "https://login.hotel.com/"));
        assert!(!authentic("https://vnexpress.net/a", "https://login.hotel.com/"));
        // Nonsense in a damaged file.
        fs::write(dir.join(NO_ARTICLE_FILE), format!(r#"{{"version":{},"items":{{"x":{},"y":{}}}}}"#, ARTICLES_VERSION, i64::MIN, i64::MAX)).unwrap();
        assert!(NoArticle::load(&dir, now).items.is_empty());
        // The reasons that last, and those that don't.
        assert!(too_large(1 << 20).is::<Useless>() && Error::from(sure).is::<Useless>());
        assert!(!format_err!("The requested URL returned error: 503").is::<Useless>());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn plain() {
        let indented = format!("<div>{}<p>Mưa lớn</p></div>", "\n    ".repeat(100));
        assert_eq!(plain_text(&indented, 40), "Mưa lớn");
        assert_eq!(plain_text("<p>a</p><p>b&nbsp;c</p>", 100), "a b c");
        assert_eq!(plain_text("one two three four", 9), "one two…");
    }

    #[test]
    fn hnrss() {
        let d = "<p>Article URL: <a href=\"https://www.timdbg.com/p\">https://www.timdbg.com/p</a></p><p>Comments URL: y</p><p>Points: 88</p><p># Comments: 30</p>";
        assert_eq!(hnrss_summary(d).unwrap(), "timdbg.com · 88 points · 30 comments");
        let d = "<p>Many products.</p><hr><p>Comments URL: y</p><p>Points: 17</p><p># Comments: 12</p>";
        assert_eq!(hnrss_summary(d).unwrap(), "Many products. · 17 points · 12 comments");
        assert!(hnrss_summary("<p>Plain</p>").is_none());
    }

    #[test]
    fn merge_keeps_state() {
        let dir = std::env::temp_dir().join(format!("titos-feeds-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = FeedStore::load_from(&dir);
        assert!(!store.feeds.is_empty());
        let (_, items) = parse_feed(RSS, &store.feeds[0].url, 0).unwrap();
        let result = FetchResult { url: store.feeds[0].url.clone(), title: None, items: Ok(items.clone()) };
        assert_eq!(store.merge(&result), 2);
        store.item_mut("abc-1").unwrap().read = true;
        assert_eq!(store.merge(&result), 0);
        assert!(store.item("abc-1").unwrap().read);
        assert_eq!(store.unread_count(), 1);
        store.save_items();
        flush_saves();
        let store = FeedStore::load_from(&dir);
        assert_eq!(store.items.len(), 2);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn google_news_answer() {
        let answer = ")]}'\n\n[[\"wrb.fr\",\"Fbv4je\",\"[\\\"garturlres\\\",\\\"https://vietnamnet.vn/a-2581950.html\\\",1]\",null,null,null,\"generic\"],[\"di\",13]]";
        assert_eq!(super::google_news_answer(answer).as_deref(), Some("https://vietnamnet.vn/a-2581950.html"));
    }

    /// Resolves a live Google News link: `cargo test -- --ignored google_news_live`.
    #[test]
    #[ignore]
    fn google_news_live() {
        let feed = Feed { title: "Google".to_string(), url: default_feeds()[0].url.clone(), category: String::new() };
        let items = fetch(&feed).items.unwrap();
        for item in items.iter().take(3) {
            println!("{} → {:?}", item.link, super::google_news_target(&item.link));
        }
    }

    #[test]
    fn short_zone() {
        assert_eq!(super::parse_date("Fri, 04 Dec 2026 21:33:00 +07"),
                   super::parse_date("Fri, 04 Dec 2026 14:33:00 GMT"));
    }

    #[test]
    fn urls() {
        assert_eq!(host("https://www.theverge.com/rss/index.xml"), "theverge.com");
        assert_eq!(absolute_url("/a.jpg", "https://example.com/post/1"), "https://example.com/a.jpg");
        assert_eq!(absolute_url("//cdn.x/a.jpg", "https://example.com/"), "https://cdn.x/a.jpg");
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    // cargo test -p titos --lib feeds::live_tests -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fetch_defaults() {
        for feed in default_feeds() {
            let result = fetch(&feed);
            match result.items {
                Ok(items) => {
                    let images = items.iter().filter(|i| i.image.is_some()).count();
                    println!("{}: {:?}, {} items, {} images", feed.url, result.title, items.len(), images);
                    if let Some(item) = items.first() {
                        println!("  {} | {:?} | {} | {:?}", item.title, item.source, item.summary, item.image);
                        let html = article_html(item, &feed.title);
                        assert!(html.len() > 100);
                    }
                },
                Err(e) => println!("{}: error {}", feed.url, e),
            }
        }
    }
}
