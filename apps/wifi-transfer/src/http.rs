//! A small HTTP/1.1 server, just what the page needs: one request per connection
//! (`Connection: close`), bodies sized by `Content-Length`.
//!
//! It replaces tiny_http, which can't put a timeout on its connections and gives each one a
//! thread of its own, however many there are: on a shared Wi-Fi one client that opens
//! connections and sends nothing would keep them, and their threads, forever. Here:
//! - at most [`MAX_CONNECTIONS`] at a time (more get `503` and are closed);
//! - the request line and headers must arrive within [`HEAD_TIMEOUT`], in [`MAX_HEAD`] bytes;
//! - a body that stops moving for [`BODY_TIMEOUT`] fails, and so does an answer the client
//!   doesn't take for [`WRITE_TIMEOUT`].

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Connections handled at once: the page uses two (the state it polls, the file it sends);
/// a few more for a second browser.
pub const MAX_CONNECTIONS: usize = 8;
/// For the request line and the headers, all together.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// For each read of a body: the page itself gives up on a file that doesn't move for 20 s.
pub const BODY_TIMEOUT: Duration = Duration::from_secs(30);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// The request line and the headers, all together.
pub const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;

/// The connection, reads limited by `deadline` while the head arrives.
struct Conn {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "headers too slow"));
            }
            self.stream.set_read_timeout(Some(left))?;
        }
        self.stream.read(buf)
    }
}

pub struct Request {
    client: IpAddr,
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body_length: Option<u64>,
    expect_continue: bool,
    reader: BufReader<Conn>,
}

impl Request {
    /// The address it comes from.
    pub fn client(&self) -> IpAddr {
        self.client
    }

    /// The path as sent, without the query: for logs (the query may hold a PIN, a file's name).
    pub fn raw_path(&self) -> &str {
        self.url.split('?').next().unwrap_or("")
    }

    pub fn method(&self) -> &str {
        &self.method
    }

    /// The request target, as sent (`/api/upload?dir=…`).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The first header called `name` (without regard to case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn body_length(&self) -> Option<u64> {
        self.body_length
    }

    /// The body (empty without `Content-Length`). Answers `Expect: 100-continue` first.
    pub fn body(&mut self) -> io::Result<impl Read + '_> {
        if std::mem::take(&mut self.expect_continue) {
            let stream = &mut self.reader.get_mut().stream;
            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            stream.flush()?;
        }
        let length = self.body_length.unwrap_or(0);
        Ok((&mut self.reader).take(length))
    }

    /// Sends the answer and closes the connection.
    pub fn respond(self, status: u16, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
        let mut stream = self.reader.into_inner().stream;
        write_response(&mut stream, status, headers, body)?;
        stream.shutdown(Shutdown::Write).ok();
        Ok(())
    }

    /// Sends `len` bytes of `body` (a file) as the answer, a chunk at a time, and closes the
    /// connection. A client that stops taking it fails after [`WRITE_TIMEOUT`].
    pub fn respond_reader(self, status: u16, headers: &[(&str, &str)], body: &mut dyn Read, len: u64) -> io::Result<()> {
        let mut stream = self.reader.into_inner().stream;
        stream.write_all(head(status, headers, len).as_bytes())?;
        let copied = io::copy(&mut body.take(len), &mut stream)?;
        stream.flush()?;
        stream.shutdown(Shutdown::Write).ok();
        if copied < len {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file got shorter"));
        }
        Ok(())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        507 => "Insufficient Storage",
        _ => "",
    }
}

fn head(status: u16, headers: &[(&str, &str)], len: u64) -> String {
    let mut head = format!("HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
                           status, reason(status), len);
    for (name, value) in headers {
        head.push_str(&format!("{}: {}\r\n", name, value));
    }
    head.push_str("\r\n");
    head
}

fn write_response(stream: &mut impl Write, status: u16, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    stream.write_all(head(status, headers, body.len() as u64).as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// An answer to a request that couldn't be read, before closing.
fn refuse(stream: &mut TcpStream, status: u16, message: &str) {
    let body = format!("{{\"error\":\"{}\"}}", message);
    write_response(stream, status, &[("Content-Type", "application/json; charset=utf-8")], body.as_bytes()).ok();
    stream.shutdown(Shutdown::Write).ok();
}

/// What went wrong reading a request's head: an answer to send, or nothing (the client left).
#[derive(Debug, PartialEq)]
enum HeadError {
    Answer(u16, &'static str),
    Gone,
}

/// A request's method, target and headers.
type Head = (String, String, Vec<(String, String)>);

/// Reads the request line and the headers.
fn read_head(reader: &mut impl BufRead) -> Result<Head, HeadError> {
    let mut left = MAX_HEAD;
    let mut read_line = |reader: &mut dyn BufRead| -> Result<String, HeadError> {
        let mut line = Vec::new();
        let n = reader.take(left as u64).read_until(b'\n', &mut line).map_err(|e| match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => HeadError::Answer(408, "Too slow."),
            _ => HeadError::Gone,
        })?;
        if n == 0 {
            return Err(HeadError::Gone);
        }
        if line.last() != Some(&b'\n') {
            return Err(if n >= left { HeadError::Answer(431, "Headers too large.") } else { HeadError::Gone });
        }
        left -= n;
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        String::from_utf8(line).map_err(|_| HeadError::Answer(400, "Bad request."))
    };
    let bad = HeadError::Answer(400, "Bad request.");
    let mut line = read_line(reader)?;
    // A stray empty line before the request line is allowed (RFC 9112 §2.2).
    if line.is_empty() {
        line = read_line(reader)?;
    }
    let mut parts = line.split(' ');
    let (Some(method), Some(url), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(bad);
    };
    if method.is_empty() || !url.starts_with('/') {
        return Err(bad);
    }
    if !version.starts_with("HTTP/1.") {
        return Err(HeadError::Answer(505, "HTTP/1.1 only."));
    }
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader)?;
        if line.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(HeadError::Answer(431, "Too many headers."));
        }
        let (name, value) = line.split_once(':').ok_or(HeadError::Answer(400, "Bad request."))?;
        if name.is_empty() || name.contains([' ', '\t']) {
            return Err(HeadError::Answer(400, "Bad request."));
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    Ok((method.to_string(), url.to_string(), headers))
}

/// A request read from `stream`, or `None` (an answer was sent if one was due).
fn read_request(stream: TcpStream) -> Option<Request> {
    let client = stream.peer_addr().ok()?.ip();
    let mut reader = BufReader::new(Conn {
        stream,
        deadline: Some(Instant::now() + HEAD_TIMEOUT),
    });
    let (method, url, headers) = match read_head(&mut reader) {
        Ok(head) => head,
        Err(HeadError::Answer(status, message)) => {
            refuse(&mut reader.get_mut().stream, status, message);
            return None;
        },
        Err(HeadError::Gone) => return None,
    };
    let mut request = Request { client, method, url, headers, body_length: None, expect_continue: false, reader };
    if request.header("Transfer-Encoding").is_some() {
        refuse(&mut request.reader.get_mut().stream, 411, "Content-Length required.");
        return None;
    }
    if let Some(length) = request.header("Content-Length") {
        match length.parse() {
            Ok(n) => request.body_length = Some(n),
            Err(_) => {
                refuse(&mut request.reader.get_mut().stream, 400, "Bad Content-Length.");
                return None;
            },
        }
    }
    request.expect_continue = request.header("Expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue"));
    let conn = request.reader.get_mut();
    conn.deadline = None;
    conn.stream.set_read_timeout(Some(BODY_TIMEOUT)).ok()?;
    Some(request)
}

/// Frees a connection's place when its thread ends, whichever way.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Accepts connections until `stop` is set (and one more connection arrives to see it),
/// each request handed to `handler` on a thread of its own.
pub fn serve(listener: TcpListener, stop: Arc<AtomicBool>, handler: Arc<dyn Fn(Request) + Send + Sync>) {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                // Out of file descriptors, say: don't spin.
                eprintln!("Can't accept a connection: {}.", e);
                thread::sleep(Duration::from_millis(100));
                continue;
            },
        };
        if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
            continue;
        }
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            refuse(&mut stream, 503, "Busy, try again.");
            continue;
        }
        let slot = Slot(active.clone());
        let handler = handler.clone();
        let spawned = thread::Builder::new().name("http".into()).spawn(move || {
            let _slot = slot;
            if let Some(request) = read_request(stream) {
                handler(request);
            }
        });
        if let Err(e) = spawned {
            eprintln!("Can't start a thread: {}.", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Result<Head, HeadError> {
        read_head(&mut io::Cursor::new(text.as_bytes()))
    }

    #[test]
    fn heads() {
        let (method, url, headers) = head("PUT /api/upload?name=a HTTP/1.1\r\nHost: 1.2.3.4:8080\r\nContent-Length:  5 \r\n\r\nhello").unwrap();
        assert_eq!((method.as_str(), url.as_str()), ("PUT", "/api/upload?name=a"));
        assert_eq!(headers, vec![("Host".into(), "1.2.3.4:8080".into()), ("Content-Length".into(), "5".into())]);
        assert!(head("\r\nGET / HTTP/1.0\n\n").is_ok());
        assert_eq!(head("GET / HTTP/1.1\r\nHost: x\r\n"), Err(HeadError::Gone));
        assert_eq!(head(""), Err(HeadError::Gone));
        assert_eq!(head("GET /\r\n\r\n"), Err(HeadError::Answer(400, "Bad request.")));
        assert_eq!(head("GET http://x/ HTTP/1.1\r\n\r\n"), Err(HeadError::Answer(400, "Bad request.")));
        assert_eq!(head("GET / HTTP/2\r\n\r\n"), Err(HeadError::Answer(505, "HTTP/1.1 only.")));
        assert_eq!(head("GET / HTTP/1.1\r\n folded\r\n\r\n"), Err(HeadError::Answer(400, "Bad request.")));
        let big = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD));
        assert_eq!(head(&big), Err(HeadError::Answer(431, "Headers too large.")));
        let many = format!("GET / HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(MAX_HEADERS + 1));
        assert_eq!(head(&many), Err(HeadError::Answer(431, "Too many headers.")));
    }
}
