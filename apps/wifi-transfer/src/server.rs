//! The HTTP server ([`http`], at most [`http::MAX_CONNECTIONS`] at a time, each on a thread
//! of its own so that the page keeps answering while a file arrives). What the screen shows is in [`Shared`]; every change sends
//! `Event::WakeUp` to the main loop (at most every [`PROGRESS_EVERY`] while a file arrives).
//!
//! - `GET /`: the page (`page.html`).
//! - `POST /api/pin?pin=PIN`: the PIN the Kindle shows; right, it sets the session cookie
//!   that every other `/api/` route needs.
//! - `GET /api/state`: the destination, this session's files and the backups to download.
//! - `GET /api/backup?name=NAME`: a backup made by Settings (`titos-backup-YYYYMMDD.tar.gz` in
//!   the root, nothing else), as a download.
//! - `GET /api/dirs?path=REL`: the folders in `REL`.
//! - `POST /api/destination?path=REL`: the destination, kept for the next time.
//! - `POST /api/mkdir?path=REL&name=NAME`: a new folder in `REL`.
//! - `PUT /api/upload?dir=REL&name=NAME`: a file, its bytes as the body. Written to
//!   `N.part` in [`store::PARTS_DIR`] (a short name, whatever `NAME` is), moved to `NAME`
//!   (or `NAME (1)`…) in `REL` once complete, removed if it fails. Refused
//!   without `Content-Length` (411) or when there's no room for it (507).
//!
//! The Wi-Fi may be shared (a café): every request must name the Kindle itself in `Host`
//! (its address, or localhost), which a DNS rebinding attack can't do, and every request
//! that changes something must come from the page itself (`Origin`, else `Referer`), which
//! a form or a script on another site can't fake. See [`refusal`].
//!
//! Neither stops someone else on the same Wi-Fi who opens the page too. So the Kindle shows
//! a PIN, new each time the server starts ([`Gate`]); the page asks for it once, and the
//! server answers with a cookie holding a random token. Every `/api/` route but the PIN's
//! own refuses requests without that cookie (403); after [`MAX_TRIES`]
//! wrong PINs in a row an address is locked out for a while, and so is everyone after
//! [`MAX_TRIES_ALL`] from any address, so that it can't be guessed.
//!
//! A page left open in a browser asks for the state forever: that alone neither keeps the
//! Kindle awake nor the server open. Only use does ([`Activity`]): a file on its way, a change
//! made on the page, a tap on the Kindle. After [`CLOSE_AFTER`] without any, the server closes.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use ui::serde_json::{json, Value};
use ui::view::Event;
use crate::http::{self, Request};
use crate::net::Network;
use crate::store::{self, Store};

pub const PORT: u16 = 8080;
const PAGE: &str = include_str!("page.html");
/// How often the screen follows a file that arrives.
const PROGRESS_EVERY: Duration = Duration::from_millis(1500);
/// How often the Kindle is kept awake while it's in use ([`Activity`]).
const KEEP_AWAKE_EVERY: Duration = Duration::from_secs(30);
/// How long after the last use an open page still keeps the Kindle awake.
const AWAKE_FOR: Duration = Duration::from_secs(5 * 60);
/// How long after the last use the server closes.
pub const CLOSE_AFTER: Duration = Duration::from_secs(15 * 60);
/// The answer to a file that comes while the server closes.
const CLOSED: &str = "Wi-Fi Transfer has just closed on the Kindle.";
/// Left free on the Kindle: the books' index and reading states, notes, the Amazon UI's own
/// files are written there too.
const KEEP_FREE: u64 = 16 << 20;
const CHUNK: usize = 64 * 1024;
/// Digits in the PIN.
const PIN_DIGITS: usize = 6;
/// Wrong PINs in a row before an address is locked out for [`LOCKOUT`].
const MAX_TRIES: u32 = 5;
/// Wrong PINs from all addresses together in any [`LOCKOUT`]: past that, everyone waits.
/// So at most 10 guesses a minute for a million PINs, however many addresses they come from (as
/// when any 5 wrong PINs locked everyone out for 30 s). Twice [`MAX_TRIES`], and an address gets
/// no more than that in a [`LOCKOUT`]: one device can't lock out the others.
const MAX_TRIES_ALL: usize = 2 * MAX_TRIES as usize;
const LOCKOUT: Duration = Duration::from_secs(60);
/// The cookie that holds [`Gate::token`].
const COOKIE: &str = "wifi_transfer";

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Receiving,
    Done,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Transfer {
    pub id: u64,
    /// The name it was saved under (the name sent until it's complete).
    pub name: String,
    /// Its folder, relative to the root.
    pub dir: String,
    pub size: Option<u64>,
    pub received: u64,
    pub state: State,
    part: Option<PathBuf>,
}

impl Transfer {
    /// Received, in percent (`None` when the size isn't known).
    pub fn percent(&self) -> Option<u32> {
        self.size.filter(|&s| s > 0).map(|s| (self.received.min(s) * 100 / s) as u32)
    }
}

/// When Wi-Fi Transfer was last used: what keeps the Kindle awake and the server open.
#[derive(Debug, Clone, Copy)]
struct Activity {
    last: Instant,
    /// Files on their way, in or out.
    busy: u32,
}

impl Activity {
    fn since(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last)
    }

    fn keeps_awake(&self, now: Instant) -> bool {
        self.busy > 0 || self.since(now) < AWAKE_FOR
    }

    fn unused_for(&self, limit: Duration, now: Instant) -> bool {
        self.busy == 0 && self.since(now) >= limit
    }
}

pub struct Shared {
    pub destination: String,
    /// This session's files, oldest first.
    pub transfers: Vec<Transfer>,
    /// When the page last asked for the state.
    pub page_seen: Option<Instant>,
    keep_awake: Option<Instant>,
    activity: Activity,
    /// The server is closing: no new transfer starts.
    closed: bool,
}

pub struct Server {
    stop: Arc<AtomicBool>,
    pub shared: Arc<Mutex<Shared>>,
    /// What the page asks for, shown on the Kindle.
    pub pin: String,
}

/// `n` random bytes from the kernel, else (no `/dev/urandom`) from the standard library's
/// randomly keyed hasher.
fn random_bytes(n: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; n];
    if File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_err() {
        use std::hash::{BuildHasher, Hasher};
        for (i, chunk) in bytes.chunks_mut(8).enumerate() {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(i);
            chunk.copy_from_slice(&h.finish().to_le_bytes()[..chunk.len()]);
        }
    }
    bytes
}

/// The PIN shown on the Kindle and the token the page gets for it.
struct Gate {
    pin: String,
    /// 128 random bits, in hex: what the cookie holds.
    token: String,
    /// Each address's wrong PINs in a row and when the last came, forgotten after [`LOCKOUT`].
    wrong: HashMap<IpAddr, (u32, Instant)>,
    /// When the wrong PINs of the last [`LOCKOUT`] came, from everyone, oldest first.
    all: VecDeque<Instant>,
}

#[derive(Debug, PartialEq)]
enum PinError {
    Wrong,
    /// Locked out for this many seconds more.
    Locked(u64),
}

impl Gate {
    fn new() -> Gate {
        let r = random_bytes(4 + 16);
        let n = u32::from_le_bytes([r[0], r[1], r[2], r[3]]) % 10u32.pow(PIN_DIGITS as u32);
        let token = r[4..].iter().map(|b| format!("{:02x}", b)).collect();
        Gate::with(format!("{:0width$}", n, width = PIN_DIGITS), token)
    }

    fn with(pin: String, token: String) -> Gate {
        Gate { pin, token, wrong: HashMap::new(), all: VecDeque::new() }
    }

    /// Checks a PIN typed on the page (spaces ignored) by `client` at `now`.
    fn try_pin(&mut self, client: IpAddr, typed: &str, now: Instant) -> Result<(), PinError> {
        let left = |since: Instant| LOCKOUT.saturating_sub(now.saturating_duration_since(since));
        // Never many: only wrong PINs add one, and those are counted in `all`.
        self.wrong.retain(|_, (_, last)| !left(*last).is_zero());
        self.all.retain(|&at| !left(at).is_zero());
        let own = self.wrong.get(&client).filter(|(n, _)| *n >= MAX_TRIES).map(|(_, last)| left(*last));
        let all = self.all.front().filter(|_| self.all.len() >= MAX_TRIES_ALL).map(|&first| left(first));
        if let Some(left) = own.max(all) {
            return Err(PinError::Locked(left.as_secs().max(1)));
        }
        let typed: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
        if same(&typed, &self.pin) {
            self.wrong.remove(&client);
            Ok(())
        } else {
            let tries = self.wrong.entry(client).or_insert((0, now));
            *tries = (tries.0 + 1, now);
            self.all.push_back(now);
            Err(PinError::Wrong)
        }
    }

    /// Whether a request's `Cookie` header holds the token.
    fn admits(&self, cookies: Option<&str>) -> bool {
        cookies.and_then(|c| cookie(c, COOKIE)).is_some_and(|t| same(t, &self.token))
    }
}

/// Compares in a time that depends only on the lengths.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// The value of the cookie `name` in a `Cookie` header (`a=1; b=2`).
fn cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').filter_map(|c| c.trim().split_once('=')).find(|(n, _)| *n == name).map(|(_, v)| v)
}

/// `123 456`: the PIN as the Kindle shows it.
pub fn spaced_pin(pin: &str) -> String {
    let half = pin.len() / 2;
    format!("{} {}", &pin[..half], &pin[half..])
}

struct Ctx {
    store: Store,
    /// Where files are written while they arrive (`Err`: uploads fail with it).
    parts: Result<PathBuf, String>,
    prefs: PathBuf,
    shared: Arc<Mutex<Shared>>,
    /// The Kindle's address, the only one (with localhost) that `Host` may name.
    network: Arc<Mutex<Network>>,
    hub: Mutex<Sender<Event>>,
    gate: Mutex<Gate>,
    next_id: AtomicU64,
    // Choosing the final name and renaming is done by one upload at a time.
    naming: Mutex<()>,
    /// Titos' folder, where `ai.toml` is.
    titos_dir: PathBuf,
}

impl Ctx {
    fn wake(&self) {
        if let Ok(hub) = self.hub.lock() {
            hub.send(Event::WakeUp).ok();
        }
    }

    /// Someone uses the page: a file sent, a folder chosen. Not the state it asks for by itself.
    fn touch(&self) {
        self.shared.lock().unwrap().activity.last = Instant::now();
    }

    /// A file starts its way, in or out, until the returned guard is dropped. `None` when the
    /// server is closing.
    fn begin(&self) -> Option<Busy<'_>> {
        let mut shared = self.shared.lock().unwrap();
        if shared.closed {
            return None;
        }
        shared.activity.busy += 1;
        Some(Busy(self))
    }

    /// Keeps powerd's screen saver away, but only while Wi-Fi Transfer is in use.
    fn keep_awake(&self) {
        let mut shared = self.shared.lock().unwrap();
        if !shared.activity.keeps_awake(Instant::now()) {
            return;
        }
        if shared.keep_awake.is_none_or(|t| t.elapsed() >= KEEP_AWAKE_EVERY) {
            shared.keep_awake = Some(Instant::now());
            ui::kindle::reset_screensaver_timer();
        }
    }

    fn update(&self, id: u64, f: impl FnOnce(&mut Transfer)) {
        let mut shared = self.shared.lock().unwrap();
        if let Some(t) = shared.transfers.iter_mut().find(|t| t.id == id) {
            f(t);
        }
    }
}

/// A file on its way ([`Ctx::begin`]).
struct Busy<'a>(&'a Ctx);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut shared = self.0.shared.lock().unwrap_or_else(|e| e.into_inner());
        shared.activity.busy = shared.activity.busy.saturating_sub(1);
        shared.activity.last = Instant::now();
    }
}

/// A file being sent, which keeps the Kindle awake as it goes.
struct Sending<'a> {
    file: File,
    ctx: &'a Ctx,
}

impl Read for Sending<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.ctx.keep_awake();
        self.file.read(buf)
    }
}

impl Server {
    /// Listens on [`PORT`], all interfaces, files going below `root`. `network` is the
    /// Kindle's current address, kept up to date by the caller.
    pub fn start(root: &Path, prefs: &Path, network: Arc<Mutex<Network>>, hub: Sender<Event>) -> Result<Server, String> {
        let listener = TcpListener::bind(("0.0.0.0", PORT)).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let store = Store::new(root);
        let destination = store.load_destination(prefs);
        let parts = store.parts_dir().map_err(|e| format!("can't create {}: {}", store::PARTS_DIR, e));
        let shared = Arc::new(Mutex::new(Shared {
            destination,
            transfers: Vec::new(),
            page_seen: None,
            keep_awake: None,
            activity: Activity { last: Instant::now(), busy: 0 },
            closed: false,
        }));
        let gate = Gate::new();
        let pin = gate.pin.clone();
        let ctx = Arc::new(Ctx {
            store,
            parts,
            prefs: prefs.to_path_buf(),
            shared: shared.clone(),
            network,
            hub: Mutex::new(hub),
            gate: Mutex::new(gate),
            next_id: AtomicU64::new(1),
            naming: Mutex::new(()),
            titos_dir: std::env::var_os("TITOS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/local/titos")),
        });
        let stopped = stop.clone();
        thread::spawn(move || http::serve(listener, stopped, Arc::new(move |request| handle(&ctx, request))));
        Ok(Server { stop, shared, pin })
    }

    /// The Kindle itself is used (a tap, a wake-up).
    pub fn touch(&self) {
        self.shared.lock().unwrap().activity.last = Instant::now();
    }

    /// Closes the server if it wasn't used for `limit`. Returns whether it did.
    pub fn close_if_unused(&self, limit: Duration) -> bool {
        {
            // Decided under the lock that `Ctx::begin` takes: no file starts in between.
            let mut shared = self.shared.lock().unwrap();
            if shared.closed || !shared.activity.unused_for(limit, Instant::now()) {
                return false;
            }
            shared.closed = true;
        }
        self.stop();
        true
    }

    /// Stops listening and removes the files left half received.
    pub fn stop(&self) {
        // The listener sees it with the next connection: this one.
        self.stop.store(true, Ordering::SeqCst);
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, PORT).into(), Duration::from_secs(1)).ok();
        let mut shared = self.shared.lock().unwrap();
        shared.closed = true;
        for part in shared.transfers.iter().filter_map(|t| t.part.as_ref()) {
            fs::remove_file(part).ok();
        }
    }
}

/// `%XX` and `+` decoded.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                               .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
                match hex {
                    Some(b) => { out.push(b); i += 2; },
                    None => out.push(b'%'),
                }
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path and the query's parameters of a request's URL.
fn split_url(url: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let params = query.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (percent_decode(k), percent_decode(v))
    }).collect();
    (percent_decode(path), params)
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> &'a str {
    params.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str())
}

fn respond_json(request: Request, status: u16, value: Value) {
    let headers = [("Content-Type", "application/json; charset=utf-8"), ("Cache-Control", "no-store")];
    request.respond(status, &headers, value.to_string().as_bytes()).ok();
}

fn error(request: Request, status: u16, message: &str) {
    respond_json(request, status, json!({ "error": message }));
}

/// The room for one more file: what's `free`, less [`KEEP_FREE`] and what the files on their
/// way still have to write.
fn room(free: u64, transfers: &[Transfer]) -> u64 {
    let coming: u64 = transfers.iter().filter(|t| t.state == State::Receiving)
        .map(|t| t.size.unwrap_or(0).saturating_sub(t.received)).sum();
    free.saturating_sub(KEEP_FREE).saturating_sub(coming)
}

fn state_json(ctx: &Ctx) -> Value {
    let free = ctx.store.free();
    let shared = ctx.shared.lock().unwrap();
    let files: Vec<Value> = shared.transfers.iter().map(|t| json!({
        "name": t.name,
        "dir": t.dir,
        "size": t.size,
        "received": t.received,
        "state": match &t.state {
            State::Receiving => "receiving",
            State::Done => "done",
            State::Failed(_) => "failed",
        },
        "error": match &t.state { State::Failed(e) => Some(e.as_str()), _ => None },
    })).collect();
    let backups: Vec<Value> = ctx.store.backups().into_iter().map(|(name, size)| json!({ "name": name, "size": size })).collect();
    json!({ "destination": shared.destination, "files": files, "backups": backups,
            "room": free.map(|f| room(f, &shared.transfers)) })
}

/// `host[:port]` (`[v6]:port` too) split, the port `None` when missing or not a number.
fn split_host(host: &str) -> (&str, Option<u16>) {
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((name, port)) => (name, port.strip_prefix(':')),
            None => return (host, None),
        }
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        }
    };
    (name, port.and_then(|p| p.parse().ok()))
}

/// Whether `Host` names this server: [`PORT`] on the Kindle's address (`device`), or on
/// localhost (the emulator). A host name other than localhost is what DNS rebinding uses.
fn host_allowed(host: &str, device: Option<Ipv4Addr>) -> bool {
    let (name, port) = split_host(host);
    if port != Some(PORT) {
        return false;
    }
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match name.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() => true,
        Ok(IpAddr::V4(ip)) => device == Some(ip),
        _ => false,
    }
}

/// Whether a request that changes something comes from the page this server sent:
/// `Origin` is `http://HOST`, or, without `Origin`, `Referer` is a page of `http://HOST`.
fn same_origin(host: &str, origin: Option<&str>, referer: Option<&str>) -> bool {
    let own = format!("http://{}", host);
    match (origin, referer) {
        (Some(origin), _) => origin.eq_ignore_ascii_case(&own),
        (None, Some(referer)) => referer.get(..own.len()).is_some_and(|r| r.eq_ignore_ascii_case(&own))
                                 && referer[own.len()..].starts_with('/'),
        (None, None) => false,
    }
}

/// Why a request is refused (403), `None` if it may go on. `GET`s only read, so only
/// `Host` matters to them; anything else must also be [`same_origin`].
fn refusal(method: &str, host: Option<&str>, origin: Option<&str>, referer: Option<&str>,
           device: Option<Ipv4Addr>) -> Option<&'static str> {
    let host = match host {
        Some(host) if host_allowed(host, device) => host,
        _ => return Some("Open this page with the Kindle's address."),
    };
    let reads = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    if !reads && !same_origin(host, origin, referer) {
        return Some("Not sent from this page.");
    }
    None
}

fn handle(ctx: &Ctx, request: Request) {
    let device = match *ctx.network.lock().unwrap() {
        Network::Online(ip) => Some(ip),
        Network::Offline => None,
    };
    let refused = refusal(request.method(), request.header("Host"),
                          request.header("Origin"), request.header("Referer"), device);
    if let Some(message) = refused {
        eprintln!("Refused {} {}: {}", request.method(), request.raw_path(), message);
        return error(request, 403, message);
    }
    let (path, params) = split_url(request.url());
    if path == "/api/pin" {
        return pin(ctx, request, &params);
    }
    if path.starts_with("/api/") && !ctx.gate.lock().unwrap().admits(request.header("Cookie")) {
        eprintln!("Refused {} {}: no PIN.", request.method(), request.raw_path());
        return respond_json(request, 403, json!({ "error": "Type the PIN shown on the Kindle.", "pin": true }));
    }
    match (request.method(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            let headers = [("Content-Type", "text/html; charset=utf-8"), ("Cache-Control", "no-store")];
            request.respond(200, &headers, PAGE.as_bytes()).ok();
        },
        ("GET", "/api/state") => {
            let first = {
                let mut shared = ctx.shared.lock().unwrap();
                shared.page_seen.replace(Instant::now()).is_none()
            };
            ctx.keep_awake();
            if first {
                ctx.wake();
            }
            respond_json(request, 200, state_json(ctx));
        },
        ("GET", "/api/dirs") => {
            let rel = store::normalize(param(&params, "path"));
            match rel.ok_or_else(|| "no such folder".to_string())
                     .and_then(|rel| ctx.store.list_dirs(&rel).map(|d| (rel, d)).map_err(|e| e.to_string())) {
                Ok((rel, dirs)) => respond_json(request, 200, json!({ "path": rel, "dirs": dirs })),
                Err(e) => error(request, 404, &e),
            }
        },
        ("POST", "/api/destination") => {
            let rel = store::normalize(param(&params, "path"));
            match rel.filter(|r| ctx.store.dir(r).is_some()) {
                Some(rel) => {
                    ctx.touch();
                    ctx.store.save_destination(&ctx.prefs, &rel);
                    ctx.shared.lock().unwrap().destination = rel;
                    ctx.wake();
                    respond_json(request, 200, state_json(ctx));
                },
                None => error(request, 404, "No such folder."),
            }
        },
        ("POST", "/api/mkdir") => {
            let Some(rel) = store::normalize(param(&params, "path")) else {
                return error(request, 404, "No such folder.");
            };
            ctx.touch();
            match ctx.store.mkdir(&rel, param(&params, "name")) {
                Ok(path) => respond_json(request, 200, json!({ "path": path })),
                Err(e) => error(request, 400, &e.to_string()),
            }
        },
        ("PUT", "/api/upload") | ("POST", "/api/upload") => upload(ctx, request, &params),
        ("GET", "/api/backup") => download_backup(ctx, request, param(&params, "name")),
        ("GET", "/api/ai") => respond_json(request, 200, ai_json(ctx)),
        ("POST", "/api/ai") => set_ai_key(ctx, request),
        _ => error(request, 404, "Not found."),
    }
}

/// The AI providers for Explain (`ui::ai`): which is used, which have a key. Keys are
/// never sent back, only their ends.
fn ai_json(ctx: &Ctx) -> Value {
    let config = ui::ai::Config::load(&ctx.titos_dir);
    let providers: Vec<Value> = ui::ai::PROVIDERS.iter().map(|p| {
        let key = config.get(p.id).api_key;
        json!({ "id": p.id, "name": p.name, "keysAt": p.keys_at,
                "key": (!key.is_empty()).then(|| ui::ai::mask(&key)) })
    }).collect();
    json!({ "provider": config.current().id, "providers": providers })
}

/// `POST /api/ai`, a JSON body `{"provider": "openai", "key": "sk-…"}`: the provider's key,
/// that provider then used. In the body, not the address: it would stay in logs and history.
fn set_ai_key(ctx: &Ctx, mut request: Request) {
    const MAX_BODY: u64 = 8 << 10;
    if request.body_length().is_none_or(|n| n > MAX_BODY) {
        return error(request, 413, "Too long.");
    }
    let mut body = Vec::new();
    let read = request.body().and_then(|mut b| b.read_to_end(&mut body));
    if read.is_err() {
        return error(request, 400, "Can't read the request.");
    }
    let Ok(value) = ui::serde_json::from_slice::<Value>(&body) else {
        return error(request, 400, "Not JSON.");
    };
    let id = value.get("provider").and_then(Value::as_str).unwrap_or("");
    let key = value.get("key").and_then(Value::as_str).unwrap_or("").trim();
    let Some(provider) = ui::ai::provider(id) else {
        return error(request, 400, "No such provider.");
    };
    if key.is_empty() || key.len() > 1024 || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return error(request, 400, "That doesn't look like an API key.");
    }
    ctx.touch();
    let mut config = ui::ai::Config::load(&ctx.titos_dir);
    let mut conf = config.get(provider.id);
    conf.api_key = key.to_string();
    config.set(provider.id, conf);
    config.provider = provider.id.to_string();
    match config.save(&ctx.titos_dir) {
        Ok(()) => {
            println!("Saved an API key for {}.", provider.name);
            if let Ok(hub) = ctx.hub.lock() {
                hub.send(Event::Notify(format!("Key for {} saved. It came unencrypted over this Wi-Fi", provider.name))).ok();
            }
            respond_json(request, 200, ai_json(ctx));
        },
        Err(e) => error(request, 500, &e),
    }
}

/// `GET /api/backup?name=NAME`: the backup, as an attachment.
fn download_backup(ctx: &Ctx, request: Request, name: &str) {
    let Some(path) = ctx.store.backup(name) else {
        return error(request, 404, "No such backup.");
    };
    let Some(_busy) = ctx.begin() else {
        return error(request, 503, CLOSED);
    };
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) => return error(request, 500, &e.to_string()),
    };
    let len = file.metadata().map_or(0, |m| m.len());
    let mut file = Sending { file, ctx };
    // The name is only digits and ASCII (`is_backup`): nothing to escape.
    let disposition = format!("attachment; filename=\"{}\"", name);
    let headers = [("Content-Type", "application/gzip"), ("Cache-Control", "no-store"),
                   ("Content-Disposition", disposition.as_str()), ("X-Content-Type-Options", "nosniff")];
    match request.respond_reader(200, &headers, &mut file, len) {
        Ok(()) => println!("Sent {}.", path.display()),
        Err(e) => eprintln!("Can't send {}: {}.", path.display(), e),
    }
}

/// `POST /api/pin?pin=PIN`: the session cookie if the PIN is right.
fn pin(ctx: &Ctx, request: Request, params: &[(String, String)]) {
    if request.method() != "POST" {
        return error(request, 405, "Use POST.");
    }
    let mut gate = ctx.gate.lock().unwrap();
    match gate.try_pin(request.client(), param(params, "pin"), Instant::now()) {
        Ok(()) => {
            let set = format!("{}={}; Path=/; HttpOnly; SameSite=Strict", COOKIE, gate.token);
            drop(gate);
            ctx.touch();
            let headers = [("Content-Type", "application/json; charset=utf-8"), ("Cache-Control", "no-store"),
                           ("Set-Cookie", set.as_str())];
            request.respond(200, &headers, b"{}").ok();
        },
        Err(PinError::Wrong) => {
            drop(gate);
            eprintln!("Wrong PIN from {}.", request.client());
            respond_json(request, 403, json!({ "error": "Wrong PIN.", "pin": true }));
        },
        Err(PinError::Locked(s)) => {
            drop(gate);
            respond_json(request, 429, json!({ "error": format!("Too many wrong PINs: try again in {} s.", s), "pin": true }));
        },
    }
}

fn upload(ctx: &Ctx, mut request: Request, params: &[(String, String)]) {
    let Some(name) = store::clean_name(param(params, "name")) else {
        return error(request, 400, "Invalid file name.");
    };
    let Some((rel, dir)) = store::normalize(param(params, "dir")).and_then(|rel| ctx.store.dir(&rel).map(|d| (rel, d))) else {
        return error(request, 404, "No such folder.");
    };
    let parts = match &ctx.parts {
        Ok(parts) => parts,
        Err(e) => return error(request, 500, e),
    };
    // Without it, an empty file would be saved and called done.
    let Some(size) = request.body_length() else {
        return error(request, 411, "The file's size is missing (Content-Length).");
    };
    let Some(_busy) = ctx.begin() else {
        return error(request, 503, CLOSED);
    };
    let id = ctx.next_id.fetch_add(1, Ordering::Relaxed);
    let part = PartFile(parts.join(format!("{}.part", id)));
    let part_path = part.0.clone();
    let free = ctx.store.free();
    {
        // Looked at and taken under one lock: two files sent at once don't share the same room.
        let mut shared = ctx.shared.lock().unwrap();
        let room = free.map(|f| room(f, &shared.transfers));
        if let Some(room) = room.filter(|&room| size > room) {
            drop(shared);
            eprintln!("Refused {} ({} bytes): room for {}.", name, size, room);
            return respond_json(request, 507, json!({ "error": "Not enough space on the Kindle.", "room": room }));
        }
        shared.transfers.push(Transfer {
            id,
            name: name.clone(),
            dir: rel.clone(),
            size: Some(size),
            received: 0,
            state: State::Receiving,
            part: Some(part_path.clone()),
        });
    }
    ctx.wake();

    let result = request.body().and_then(|mut body| receive(ctx, id, &mut body, &part.0, size)).and_then(|_| {
        let _naming = ctx.naming.lock().unwrap();
        let target = store::unique_path(&dir, &name);
        fs::rename(&part.0, &target)?;
        Ok(target)
    });
    drop(part);
    match result {
        Ok(target) => {
            let saved = target.file_name().and_then(|n| n.to_str()).unwrap_or(&name).to_string();
            println!("Received {}.", target.display());
            ctx.update(id, |t| {
                t.name = saved.clone();
                t.state = State::Done;
                t.part = None;
            });
            ctx.wake();
            let room = ctx.store.free().map(|f| room(f, &ctx.shared.lock().unwrap().transfers));
            respond_json(request, 200, json!({ "name": saved, "dir": rel, "room": room }));
        },
        Err(e) => {
            eprintln!("Can't receive {}: {}.", name, e);
            let message = e.to_string();
            ctx.update(id, |t| {
                t.state = State::Failed(message.clone());
                t.part = None;
            });
            ctx.wake();
            error(request, 500, &message);
        },
    }
}

/// A `.part` file, removed when dropped unless it was moved to its name: whichever way the
/// upload ends (an error, a panic).
struct PartFile(PathBuf);

impl Drop for PartFile {
    fn drop(&mut self) {
        fs::remove_file(&self.0).ok();
    }
}

/// Copies the body to `part`, following the progress.
fn receive(ctx: &Ctx, id: u64, body: &mut dyn Read, part: &Path, size: u64) -> io::Result<()> {
    let mut file = File::create(part)?;
    let mut buf = vec![0u8; CHUNK];
    let mut received = 0u64;
    let mut shown = Instant::now();
    loop {
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            // http::BODY_TIMEOUT without a byte.
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the transfer stalled"));
            },
            Err(e) => return Err(e),
        };
        file.write_all(&buf[..n])?;
        received += n as u64;
        if shown.elapsed() >= PROGRESS_EVERY {
            shown = Instant::now();
            ctx.update(id, |t| t.received = received);
            ctx.keep_awake();
            ctx.wake();
        }
    }
    if received < size {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the transfer was interrupted"));
    }
    file.sync_all()?;
    ctx.update(id, |t| t.received = received);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let (path, params) = split_url("/api/upload?dir=documents%2Fbooks&name=Big+Java%20(2).pdf&x");
        assert_eq!(path, "/api/upload");
        assert_eq!(param(&params, "dir"), "documents/books");
        assert_eq!(param(&params, "name"), "Big Java (2).pdf");
        assert_eq!(param(&params, "x"), "");
        assert_eq!(param(&params, "missing"), "");
        assert_eq!(percent_decode("S%C3%A1ch"), "Sách");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn hosts() {
        let device = Some(Ipv4Addr::new(192, 168, 1, 25));
        assert!(host_allowed("192.168.1.25:8080", device));
        assert!(host_allowed("localhost:8080", device));
        assert!(host_allowed("LocalHost:8080", None));
        assert!(host_allowed("127.0.0.1:8080", None));
        assert!(host_allowed("[::1]:8080", None));
        // Another address, another port, no port, a name (DNS rebinding).
        assert!(!host_allowed("192.168.1.26:8080", device));
        assert!(!host_allowed("192.168.1.25:80", device));
        assert!(!host_allowed("192.168.1.25", device));
        assert!(!host_allowed("192.168.1.25:8080", None));
        assert!(!host_allowed("evil.example:8080", device));
        assert!(!host_allowed("kindle.local:8080", device));
        assert!(!host_allowed("[fe80::1]:8080", device));
        assert!(!host_allowed("", device));
        assert!(!host_allowed(":8080", device));
    }

    #[test]
    fn origins() {
        let device = Some(Ipv4Addr::new(192, 168, 1, 25));
        let host = Some("192.168.1.25:8080");
        let own = Some("http://192.168.1.25:8080");
        // Reads only need the right Host.
        assert_eq!(refusal("GET", host, None, None, device), None);
        assert!(refusal("GET", Some("evil.example:8080"), None, None, device).is_some());
        assert!(refusal("GET", None, None, None, device).is_some());
        // Changes come from the page.
        assert_eq!(refusal("PUT", host, own, None, device), None);
        assert_eq!(refusal("POST", host, None, Some("http://192.168.1.25:8080/"), device), None);
        assert_eq!(refusal("POST", Some("localhost:8080"), Some("http://localhost:8080"), None, None), None);
        assert!(refusal("POST", host, None, None, device).is_some());
        assert!(refusal("POST", host, Some("http://evil.example"), None, device).is_some());
        assert!(refusal("POST", host, Some("null"), None, device).is_some());
        assert!(refusal("POST", host, Some("http://192.168.1.25:8080.evil.example"), None, device).is_some());
        assert!(refusal("POST", host, Some("https://192.168.1.25:8080"), None, device).is_some());
        assert!(refusal("DELETE", host, Some("http://192.168.1.25"), None, device).is_some());
        // Origin wins over Referer.
        assert!(refusal("PUT", host, Some("http://evil.example"), Some("http://192.168.1.25:8080/"), device).is_some());
        assert!(refusal("POST", host, None, Some("http://192.168.1.25:8080.evil.example/"), device).is_some());
        assert!(refusal("POST", host, None, Some("http://evil.example/?http://192.168.1.25:8080/"), device).is_some());
        // The right Origin with a rebound Host is still refused.
        assert!(refusal("POST", Some("evil.example:8080"), Some("http://evil.example:8080"), None, device).is_some());
    }

    #[test]
    fn pins() {
        let gate = Gate::new();
        assert_eq!(gate.pin.len(), PIN_DIGITS);
        assert!(gate.pin.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(gate.token.len(), 32);
        assert_ne!(gate.token, Gate::new().token);
        assert_eq!(spaced_pin("042917"), "042 917");

        let t0 = Instant::now();
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let one = ip(1);
        let mut gate = Gate::with("042917".into(), "t0k3n".into());
        assert_eq!(gate.try_pin(one, "042917", t0), Ok(()));
        assert_eq!(gate.try_pin(one, " 042 917 ", t0), Ok(()));
        assert_eq!(gate.try_pin(one, "42917", t0), Err(PinError::Wrong));
        assert_eq!(gate.try_pin(one, "", t0), Err(PinError::Wrong));
        assert_eq!(gate.try_pin(one, "0429170", t0), Err(PinError::Wrong));
        // A right PIN starts the count again.
        assert_eq!(gate.try_pin(one, "042917", t0), Ok(()));
        for _ in 0..MAX_TRIES - 1 {
            assert_eq!(gate.try_pin(one, "000000", t0), Err(PinError::Wrong));
        }
        // The last wrong one locks it out, the right PIN too, until LOCKOUT has passed.
        assert_eq!(gate.try_pin(one, "000000", t0), Err(PinError::Wrong));
        assert_eq!(gate.try_pin(one, "042917", t0), Err(PinError::Locked(LOCKOUT.as_secs())));
        assert_eq!(gate.try_pin(one, "042917", t0 + LOCKOUT - Duration::from_millis(1)), Err(PinError::Locked(1)));
        assert_eq!(gate.try_pin(one, "042917", t0 + LOCKOUT), Ok(()));
    }

    #[test]
    fn pin_lockouts() {
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let t0 = Instant::now();
        let mut gate = Gate::with("042917".into(), "t0k3n".into());
        // One device locked out, trying on: the others still get in.
        for _ in 0..MAX_TRIES {
            assert_eq!(gate.try_pin(ip(1), "000000", t0), Err(PinError::Wrong));
        }
        for _ in 0..1000 {
            assert!(matches!(gate.try_pin(ip(1), "000000", t0), Err(PinError::Locked(_))));
        }
        assert_eq!(gate.try_pin(ip(2), "000000", t0), Err(PinError::Wrong));
        assert_eq!(gate.try_pin(ip(2), "042917", t0), Ok(()));
        assert!(matches!(gate.try_pin(ip(1), "042917", t0), Err(PinError::Locked(_))));
        // Many addresses: everyone waits once there were MAX_TRIES_ALL wrong PINs.
        let mut wrong = 0;
        for n in 10..1000 {
            if gate.try_pin(ip(n), "000000", t0) == Err(PinError::Wrong) {
                wrong += 1;
            }
        }
        assert_eq!(wrong, MAX_TRIES_ALL - MAX_TRIES as usize - 1);
        assert!(gate.wrong.len() <= MAX_TRIES_ALL);
        assert!(matches!(gate.try_pin(ip(2), "042917", t0), Err(PinError::Locked(_))));
        assert_eq!(gate.try_pin(ip(2), "042917", t0 + LOCKOUT), Ok(()));
        assert!(gate.wrong.is_empty() && gate.all.is_empty());
    }

    /// Two hours of guessing as fast as allowed, one try a second from each address.
    #[test]
    fn pin_guess_rate() {
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let t0 = Instant::now();
        let guess = |addresses: u32| {
            let mut gate = Gate::with("042917".into(), "t0k3n".into());
            let mut wrong: Vec<u64> = Vec::new();
            for s in 0..7200 {
                let now = t0 + Duration::from_secs(s);
                for n in 0..addresses {
                    // A new address each time when there are many.
                    let from = if addresses == 1 { ip(1) } else { ip(10 + s as u32 * addresses + n) };
                    if gate.try_pin(from, "000000", now) == Err(PinError::Wrong) {
                        wrong.push(s);
                    }
                }
                // One device alone never locks out another.
                if addresses == 1 {
                    assert_eq!(gate.try_pin(ip(2), "042917", now), Ok(()));
                }
            }
            // The most in any minute.
            wrong.iter().map(|&s| wrong.iter().filter(|&&t| t >= s && t < s + 60).count()).max().unwrap()
        };
        assert_eq!(guess(1), MAX_TRIES as usize);
        assert_eq!(guess(20), 10);
    }

    /// A server's context on a folder of its own, for requests sent through `http::serve`.
    fn test_server(name: &str) -> (Arc<Ctx>, std::net::SocketAddr, PathBuf) {
        let root = std::env::temp_dir().join(format!("wifi-transfer-server-{}-{}", name, std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("documents")).unwrap();
        let store = Store::new(&root);
        let ctx = Arc::new(Ctx {
            parts: store.parts_dir().map_err(|e| e.to_string()),
            store,
            prefs: root.join("prefs"),
            shared: Arc::new(Mutex::new(Shared {
                destination: "documents".into(), transfers: Vec::new(), page_seen: None, keep_awake: Some(Instant::now()),
                activity: Activity { last: Instant::now(), busy: 0 }, closed: false,
            })),
            network: Arc::new(Mutex::new(Network::Offline)),
            hub: Mutex::new(std::sync::mpsc::channel().0),
            gate: Mutex::new(Gate::with("042917".into(), "t0k3n".into())),
            next_id: AtomicU64::new(1),
            naming: Mutex::new(()),
            titos_dir: root.clone(),
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let served = ctx.clone();
        thread::spawn(move || http::serve(listener, Arc::new(AtomicBool::new(false)), Arc::new(move |r| handle(&served, r))));
        (ctx, address, root)
    }

    /// Sends an upload with these extra header lines, returns the whole answer.
    fn put(address: std::net::SocketAddr, name: &str, headers: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "PUT /api/upload?dir=documents&name={} HTTP/1.1\r\nHost: localhost:8080\r\nOrigin: http://localhost:8080\r\n\
                        Cookie: wifi_transfer=t0k3n\r\n{}\r\n{}", name, headers, body).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok();
        answer
    }

    #[test]
    fn uploads() {
        let (ctx, address, root) = test_server("uploads");
        let saved = |name: &str| fs::read_to_string(root.join("documents").join(name)).ok();
        assert!(put(address, "a.txt", "Content-Length: 5\r\n", "hello").starts_with("HTTP/1.1 200"));
        assert_eq!(saved("a.txt").as_deref(), Some("hello"));
        // An empty file is one that says so.
        assert!(put(address, "empty.txt", "Content-Length: 0\r\n", "").starts_with("HTTP/1.1 200"));
        assert_eq!(saved("empty.txt").as_deref(), Some(""));
        // No length: refused, no 0-byte file.
        assert!(put(address, "b.txt", "", "").starts_with("HTTP/1.1 411"));
        assert!(put(address, "b.txt", "Transfer-Encoding: chunked\r\n", "").starts_with("HTTP/1.1 411"));
        assert_eq!(saved("b.txt"), None);
        // Bigger than the disk.
        let huge = put(address, "c.txt", &format!("Content-Length: {}\r\n", u64::MAX / 2), "");
        assert!(huge.starts_with("HTTP/1.1 507") && huge.contains("Not enough space"), "{}", huge);
        assert_eq!(saved("c.txt"), None);
        assert_eq!(ctx.shared.lock().unwrap().transfers.len(), 2);
        assert_eq!(fs::read_dir(root.join(store::PARTS_DIR)).unwrap().count(), 0);
        // Closing: nothing new starts.
        ctx.shared.lock().unwrap().closed = true;
        assert!(put(address, "d.txt", "Content-Length: 1\r\n", "x").starts_with("HTTP/1.1 503"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn asking_for_the_state_is_not_use() {
        let (ctx, address, root) = test_server("state");
        let old = Instant::now() - Duration::from_millis(50);
        ctx.shared.lock().unwrap().activity.last = old;
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "GET /api/state HTTP/1.1\r\nHost: localhost:8080\r\nCookie: wifi_transfer=t0k3n\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("\"room\":"), "{}", answer);
        assert_eq!(ctx.shared.lock().unwrap().activity.last, old);
        put(address, "a.txt", "Content-Length: 1\r\n", "x");
        // The answer arrives before the server's thread is done with the upload.
        let used = || {
            let activity = ctx.shared.lock().unwrap().activity;
            activity.last > old && activity.busy == 0
        };
        let start = Instant::now();
        while !used() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(used());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn free_room() {
        let transfer = |size, received, state| Transfer {
            id: 1, name: String::new(), dir: String::new(), size: Some(size), received, state, part: None,
        };
        assert_eq!(room(KEEP_FREE + 100, &[]), 100);
        assert_eq!(room(KEEP_FREE - 1, &[]), 0);
        // What the files on their way have yet to write; not those that ended.
        let transfers = [transfer(50, 20, State::Receiving), transfer(70, 70, State::Done), transfer(60, 10, State::Failed(String::new()))];
        assert_eq!(room(KEEP_FREE + 100, &transfers), 70);
        assert_eq!(room(KEEP_FREE + 20, &transfers), 0);
    }

    #[test]
    fn activity() {
        let t0 = Instant::now();
        let used = Activity { last: t0, busy: 0 };
        assert!(used.keeps_awake(t0));
        assert!(used.keeps_awake(t0 + AWAKE_FOR - Duration::from_secs(1)));
        // A page that only asks for the state doesn't move `last`: the Kindle may sleep.
        assert!(!used.keeps_awake(t0 + AWAKE_FOR));
        assert!(!used.unused_for(CLOSE_AFTER, t0 + CLOSE_AFTER - Duration::from_secs(1)));
        assert!(used.unused_for(CLOSE_AFTER, t0 + CLOSE_AFTER));
        // A file on its way, however long it takes.
        let busy = Activity { last: t0, busy: 1 };
        assert!(busy.keeps_awake(t0 + CLOSE_AFTER * 4));
        assert!(!busy.unused_for(CLOSE_AFTER, t0 + CLOSE_AFTER * 4));
    }

    #[test]
    fn cookies() {
        let gate = Gate::with("042917".into(), "t0k3n".into());
        assert!(gate.admits(Some("wifi_transfer=t0k3n")));
        assert!(gate.admits(Some("theme=dark; wifi_transfer=t0k3n; x=1")));
        assert!(!gate.admits(None));
        assert!(!gate.admits(Some("")));
        assert!(!gate.admits(Some("wifi_transfer=")));
        assert!(!gate.admits(Some("wifi_transfer=t0k3")));
        assert!(!gate.admits(Some("wifi_transfer=t0k3n0")));
        assert!(!gate.admits(Some("other_wifi_transfer=t0k3n")));
        // The PIN itself isn't the token.
        assert!(!gate.admits(Some("wifi_transfer=042917")));
        assert_eq!(cookie("a=1; b=2", "b"), Some("2"));
        assert_eq!(cookie("a=1;b=2", "a"), Some("1"));
        assert_eq!(cookie("a", "a"), None);
    }
}
