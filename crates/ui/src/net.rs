//! Wi-Fi for a request that needs the network.
//!
//! On the Kindle, Wi-Fi is turned off behind the apps' back: `scripts/power-watch.sh` turns it
//! off after a few idle minutes and when the Kindle goes to sleep, to save the battery. A
//! request made then (Explain, a translation, a feed, an article) failed at once ("Could not
//! resolve host"). `ensure_online` turns Wi-Fi on again and waits for the connection first,
//! unless Wi-Fi was turned off on purpose (Titos' `wifi` setting).

use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// How long a request waits for Wi-Fi to connect again.
pub const WAIT: Duration = Duration::from_secs(20);

/// Connected at this moment: not asked again for a little while (prefetches ask per article).
/// By the wall clock: `Instant` stops while the Kindle is suspended, and a check made right
/// before a sleep still counted as fresh after it, with Wi-Fi off.
static CONNECTED_AT: Mutex<Option<SystemTime>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(5);
/// A wait that timed out: the requests right after it (a prefetch's next articles) don't wait
/// again for this long.
static FAILED_AT: Mutex<Option<Instant>> = Mutex::new(None);
const RETRY: Duration = Duration::from_secs(60);

/// wifid is connected to a network.
fn connected() -> bool {
    Command::new("lipc-get-prop").args(["com.lab126.wifid", "cmState"]).output().ok()
        .is_some_and(|out| out.stdout.trim_ascii() == b"CONNECTED")
}

/// Makes sure Wi-Fi is connected, turning it on and waiting up to `max` if it was turned off
/// to save the battery. Returns whether it's connected (the request may still try when not:
/// its own error then says what's wrong). Blocks: call it from the request's thread.
pub fn ensure_online(max: Duration) -> bool {
    if cfg!(feature = "emulator") {
        return true;
    }
    let mut at = CONNECTED_AT.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_some_and(|t| t.elapsed().is_ok_and(|d| d < FRESH)) {
        return true;
    }
    if connected() {
        *at = Some(SystemTime::now());
        return true;
    }
    *at = None;
    // Turned off on purpose (Quick Panel, Settings): left off.
    if crate::widgets::titos_setting(&["connections", "wifi"]).and_then(|v| v.as_bool()) == Some(false) {
        return false;
    }
    if FAILED_AT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < RETRY) {
        return false;
    }
    // Asleep (power-watch turned Wi-Fi off for the sleep, or powerd isn't active): a download
    // still going (the feeds' articles, started at the wake-up before) doesn't turn it on
    // again, for the whole night.
    if std::path::Path::new("/tmp/power-watch-wifi-slept").exists() ||
       crate::kindle::lipc::powerd_state().is_some_and(|s| s != "active") {
        return false;
    }
    eprintln!("Wi-Fi is off: turning it on for a request.");
    Command::new("lipc-set-prop").args(["com.lab126.cmd", "wirelessEnable", "1"]).status().ok();
    let start = Instant::now();
    while start.elapsed() < max {
        thread::sleep(Duration::from_millis(500));
        if connected() {
            eprintln!("Wi-Fi connected again in {} ms.", start.elapsed().as_millis());
            // A moment for DNS and the routes once wifid says connected.
            thread::sleep(Duration::from_millis(500));
            *at = Some(SystemTime::now());
            return true;
        }
    }
    eprintln!("Wi-Fi didn't connect in {} s.", max.as_secs());
    *FAILED_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    false
}

/// `command` is killed when the thread that starts it goes away: with the app (however it
/// quits), or done with it. A download left behind would go on with nobody to use it.
pub fn die_with_us(command: &mut Command) -> &mut Command {
    let parent = std::process::id() as nix::libc::pid_t;
    // Safe between fork and exec: system calls only.
    unsafe {
        command.pre_exec(move || {
            if nix::libc::prctl(nix::libc::PR_SET_PDEATHSIG, nix::libc::SIGKILL as nix::libc::c_ulong, 0, 0, 0) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The app went away before the call above: no signal would come.
            if nix::libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(nix::libc::ESRCH));
            }
            Ok(())
        })
    }
}

/// Runs `command` (a curl that writes to its standard output) as `Command::output` does, but
/// stops it past `max` bytes: `None`. curl's own `--max-filesize` isn't enough: it doesn't count
/// what `--compressed` inflates, nor (before curl 8.4, the Kindle's) a size the server doesn't say.
pub fn output_within(command: &mut Command, max: u64) -> io::Result<Option<Output>> {
    let mut child = die_with_us(command).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut stdout = Vec::new();
    let read = child.stdout.take().map_or(Ok(0), |out| out.take(max + 1).read_to_end(&mut stdout));
    if read.is_err() || stdout.len() as u64 > max {
        child.kill().ok();
        child.wait()?;
        return read.map(|_| None);
    }
    // curl's errors are a line or so: they fit in the pipe.
    let mut stderr = Vec::new();
    if let Some(mut err) = child.stderr.take() {
        err.read_to_end(&mut stderr)?;
    }
    Ok(Some(Output { status: child.wait()?, stdout, stderr }))
}

/// The files `command` writes stop at `max` bytes each: a download past that fails, whatever
/// size the server said, and the others of the same curl go on.
pub fn limit_file_size(command: &mut Command, max: u64) -> &mut Command {
    let max = max as nix::libc::rlim_t;
    // Safe between fork and exec: system calls only.
    unsafe {
        command.pre_exec(move || {
            // Ignored, the signal of a file too large leaves an error for the write (EFBIG).
            nix::libc::signal(nix::libc::SIGXFSZ, nix::libc::SIG_IGN);
            let limit = nix::libc::rlimit { rlim_cur: max, rlim_max: max };
            if nix::libc::setrlimit(nix::libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })
    }
}

/// What `fetch` got: the body, the address it came from in the end (after the redirects), and its
/// content type (lower case).
pub struct Fetched {
    pub body: Vec<u8>,
    pub url: String,
    pub kind: String,
}

pub enum FetchError {
    /// More than `max` bytes.
    TooLarge,
    Failed(String),
}

/// Runs `command`, a curl with the options of the request, for `url`: http(s) only, redirects
/// followed, `max` bytes at most once inflated (`output_within`).
pub fn fetch(command: &mut Command, url: &str, max: u64) -> Result<Fetched, FetchError> {
    const URL: &str = "titos-url: ";
    const KIND: &str = "titos-type: ";
    // Besides the errors, not after the body.
    let info = format!("%{{stderr}}\n{URL}%{{url_effective}}\n{KIND}%{{content_type}}\n");
    command.args(["-fsSL", "--compressed", "--proto", "=https,http", "--max-filesize", &max.to_string(), "-w", &info])
           .arg("--").arg(url);
    let output = output_within(command, max).map_err(|e| FetchError::Failed(format!("can't run curl: {}", e)))?
        .ok_or(FetchError::TooLarge)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = |prefix: &str| stderr.lines().find_map(|l| l.strip_prefix(prefix)).map(str::trim).filter(|l| !l.is_empty());
    if !output.status.success() {
        return Err(match output.status.code() {
            // `--max-filesize`, from the size the server says.
            Some(63) => FetchError::TooLarge,
            _ => FetchError::Failed(line("curl: ").map_or_else(|| format!("curl failed ({})", output.status), str::to_string)),
        });
    }
    let (url, kind) = (line(URL).unwrap_or(url).to_string(), line(KIND).unwrap_or("").to_ascii_lowercase());
    Ok(Fetched { body: output.stdout, url, kind })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn output_is_capped() {
        let sh = |script: &str, max| output_within(Command::new("sh").args(["-c", script]), max).unwrap();
        let out = sh("printf 12345; echo oops >&2; exit 3", 5).unwrap();
        assert_eq!((out.stdout.as_slice(), out.stderr.as_slice(), out.status.code()), (&b"12345"[..], &b"oops\n"[..], Some(3)));
        assert!(sh("printf 123456", 5).is_none());
        // Without an end: stopped.
        assert!(output_within(&mut Command::new("yes"), 1 << 16).unwrap().is_none());
    }

    #[test]
    fn children_die_with_their_thread() {
        let mut child = thread::spawn(|| die_with_us(Command::new("sleep").arg("30")).spawn().unwrap()).join().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(nix::libc::SIGKILL));
    }

    #[test]
    fn files_are_capped() {
        let path = std::env::temp_dir().join(format!("titos-net-cap-{}", std::process::id()));
        let mut dd = Command::new("dd");
        dd.args(["if=/dev/zero", "bs=1000", "count=5"]).arg(format!("of={}", path.display())).stderr(Stdio::null());
        // An error it can tell, not a signal that ends it (curl has other files to get).
        let status = limit_file_size(&mut dd, 2500).status().unwrap();
        assert!(status.code().is_some_and(|c| c != 0), "{:?}", status);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2500);
        std::fs::remove_file(&path).ok();
    }
}
