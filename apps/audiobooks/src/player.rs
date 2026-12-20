//! Playback on its own thread: symphonia decodes, a linear resampler applies the speed
//! (the pitch changes with it, as in shellbooks), and 16-bit stereo PCM at 44.1 kHz goes
//! to the output.
//!
//! The Kindle Oasis 3 has no speaker and no ALSA card at all: sound only goes out to
//! Bluetooth headphones, through Amazon's mixer (`audiomgrd`) via GStreamer's `mixersink`
//! (docs/bluetooth.md). Bluetooth itself is turned on and off in Titos' quick settings, not
//! here; paired headphones reconnect by themselves. While none is connected (`audiomgrd
//! audioOutputConnected` is 0) playback carries on silently at the right pace, so the
//! position still moves and the app stays usable, and the output is tried again every few
//! seconds.
//!
//! Elsewhere (the emulator on a PC) the PCM goes to `aplay`.
//!
//! `AUDIOBOOKS_SINK`: `null` for no output at all, or the command PCM is piped to.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};

const OUT_RATE: u32 = 44_100;
/// How often the UI is told the position moved.
const TICK: Duration = Duration::from_secs(1);

enum Request {
    Load { path: PathBuf, position: f64, play: bool },
    Play,
    Pause,
    Seek(f64),
    Speed(f32),
}

/// What the UI reads.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub file: Option<PathBuf>,
    /// Seconds into `file`.
    pub position: f64,
    pub playing: bool,
    /// The end of `file` was reached (cleared by the next `load`).
    pub ended: bool,
    /// Set once when there's no audio output, or a file can't be decoded.
    pub error: Option<String>,
    /// Bumped by `load` and `seek`: a packet of before, still being written, doesn't put
    /// its old position over the new one (saved against the new file).
    generation: u64,
}

pub struct Player {
    /// `None` once dropped: the thread sees the channel closed and ends.
    tx: Option<Sender<Request>>,
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

/// How long quitting waits for the player thread: it may be letting the end of a file play
/// out (`Sink::drain`, up to `LINGER`).
const JOIN_TIMEOUT: Duration = Duration::from_secs(LINGER.as_secs() + 2);

impl Drop for Player {
    /// Waits for the thread to stop its output, so no `gst-launch` is left playing on its
    /// own and the end of the book isn't cut off by the process exiting.
    fn drop(&mut self) {
        self.tx = None;
        let Some(thread) = self.thread.take() else { return };
        let deadline = Instant::now() + JOIN_TIMEOUT;
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        if thread.is_finished() {
            thread.join().ok();
        } else {
            eprintln!("The player thread didn't stop in time.");
        }
    }
}

impl Player {
    /// `notify` is called (from the player thread) when the state changed.
    pub fn new<F: Fn() + Send + 'static>(speed: f32, notify: F) -> Player {
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        let thread = thread::Builder::new().name("player".into()).spawn(move || {
            Engine::new(rx, shared, speed, Box::new(notify)).run();
        }).expect("can't start the player thread");
        Player { tx: Some(tx), state, thread: Some(thread) }
    }

    fn send(&self, request: Request) {
        if let Some(tx) = self.tx.as_ref() {
            tx.send(request).ok();
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn take_error(&self) -> Option<String> {
        self.state.lock().unwrap().error.take()
    }

    /// Opens `path` at `position` seconds; starts playing if `play`.
    pub fn load(&self, path: &Path, position: f64, play: bool) {
        {
            let mut s = self.state.lock().unwrap();
            s.file = Some(path.to_path_buf());
            s.position = position;
            s.generation += 1;
            s.playing = play;
            s.ended = false;
        }
        self.send(Request::Load { path: path.to_path_buf(), position, play });
    }

    pub fn play(&self) {
        self.state.lock().unwrap().playing = true;
        self.send(Request::Play);
    }

    pub fn pause(&self) {
        self.state.lock().unwrap().playing = false;
        self.send(Request::Pause);
    }

    pub fn seek(&self, position: f64) {
        {
            let mut s = self.state.lock().unwrap();
            s.position = position.max(0.0);
            s.generation += 1;
        }
        self.send(Request::Seek(position.max(0.0)));
    }

    pub fn set_speed(&self, speed: f32) {
        self.send(Request::Speed(speed));
    }
}

// ------------------------------------------------------------------ Decoding

struct Source {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track: u32,
    time_base: Option<TimeBase>,
}

fn seconds(tb: Option<TimeBase>, ts: u64, rate: u32) -> f64 {
    match tb {
        Some(tb) => {
            let t = tb.calc_time(ts);
            t.seconds as f64 + t.frac
        },
        None => ts as f64 / rate.max(1) as f64,
    }
}

impl Source {
    fn open(path: &Path) -> Result<Source, String> {
        let file = File::open(path).map_err(|e| format!("Can't open {}: {}.", path.display(), e))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
            .map_err(|e| format!("Can't read {}: {}.", name(path), e))?;
        let format = probed.format;
        let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
                          .ok_or_else(|| format!("No audio in {}.", name(path)))?;
        let decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
                                                       .map_err(|e| format!("Can't decode {}: {}.", name(path), e))?;
        Ok(Source { track: track.id, time_base: track.codec_params.time_base, format, decoder })
    }

    /// Returns where it actually landed; `None` if it couldn't (past the end): the reader is
    /// still where it was. (It said "there" all the same, and the slider jumped back.)
    fn seek(&mut self, position: f64) -> Option<f64> {
        let to = SeekTo::Time { time: Time::from(position.max(0.0)), track_id: Some(self.track) };
        match self.format.seek(SeekMode::Coarse, to) {
            Ok(seeked) => {
                self.decoder.reset();
                Some(seconds(self.time_base, seeked.actual_ts, OUT_RATE))
            },
            Err(_) => None,
        }
    }
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

enum Packet {
    /// Interleaved stereo frames, their rate, and the position after them.
    Audio(Vec<f32>, u32, f64),
    End,
}

fn next_packet(src: &mut Source) -> Result<Packet, String> {
    loop {
        let packet = match src.format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(Packet::End),
            Err(SymError::ResetRequired) => {
                src.decoder.reset();
                continue;
            },
            Err(e) => return Err(format!("Read error: {}.", e)),
        };
        if packet.track_id() != src.track {
            continue;
        }
        let decoded = match src.decoder.decode(&packet) {
            Ok(d) => d,
            // A damaged packet: skip it.
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Decode error: {}.", e)),
        };
        let spec = *decoded.spec();
        if spec.rate == 0 {
            return Err("Broken file: no sample rate.".into());
        }
        let channels = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        let samples = buf.samples();
        let mut stereo = Vec::with_capacity(samples.len() / channels * 2);
        for frame in samples.chunks_exact(channels) {
            let (l, r) = if channels == 1 { (frame[0], frame[0]) } else { (frame[0], frame[1]) };
            stereo.push(l);
            stereo.push(r);
        }
        let end = seconds(src.time_base, packet.ts() + packet.dur(), spec.rate);
        return Ok(Packet::Audio(stereo, spec.rate, end));
    }
}

/// Linear interpolation from the source rate (times the speed) to `OUT_RATE`.
struct Resampler {
    /// Position in source frames, from the start of `pending`.
    pos: f64,
    pending: Vec<f32>,
}

impl Resampler {
    fn new() -> Resampler {
        Resampler { pos: 0.0, pending: Vec::new() }
    }

    fn clear(&mut self) {
        self.pos = 0.0;
        self.pending.clear();
    }

    fn process(&mut self, input: &[f32], rate: u32, speed: f32, out: &mut Vec<i16>) {
        let step = rate as f64 * speed as f64 / OUT_RATE as f64;
        // A zero rate or speed would never advance: an endless loop filling `out`.
        if !(step.is_finite() && step > 0.0) {
            self.clear();
            return;
        }
        self.pending.extend_from_slice(input);
        let frames = self.pending.len() / 2;
        while (self.pos as usize) + 1 < frames {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..2 {
                let a = self.pending[2 * i + c];
                let b = self.pending[2 * (i + 1) + c];
                let v = (a + (b - a) * t).clamp(-1.0, 1.0);
                out.push((v * i16::MAX as f32) as i16);
            }
            self.pos += step;
        }
        let used = (self.pos as usize).min(frames.saturating_sub(1));
        self.pending.drain(..2 * used);
        self.pos -= used as f64;
    }
}

// ------------------------------------------------------------------ Output

/// Amazon's GStreamer 0.10 and its mixer sink, only on the Kindle.
const GST_LAUNCH: &str = "/usr/bin/gst-launch-0.10";
const MIXERSINK: &str = "/usr/lib/gstreamer-0.10/libgstmixersink.so";

/// What the PCM is piped to.
#[derive(Clone)]
enum Output {
    /// Nowhere: paced silence.
    Null,
    /// The Kindle's mixer: only while Bluetooth headphones are connected.
    Mixer,
    /// A command reading raw S16LE stereo at `OUT_RATE` on stdin (`aplay` by default).
    Command(Vec<String>),
}

impl Output {
    fn from_env() -> Output {
        let spec = std::env::var("AUDIOBOOKS_SINK").unwrap_or_default();
        match spec.as_str() {
            "null" => Output::Null,
            "mixer" => Output::Mixer,
            "" if Path::new(GST_LAUNCH).exists() && Path::new(MIXERSINK).exists() => Output::Mixer,
            // A short buffer: pausing and seeking feel immediate.
            "" => Output::Command("aplay -q -t raw -f S16_LE -c 2 -r 44100 -B 250000 -".split(' ').map(String::from).collect()),
            _ => Output::Command(spec.split_whitespace().map(String::from).collect()),
        }
    }
}

fn lipc_get(publisher: &str, prop: &str) -> Option<String> {
    let out = Command::new("lipc-get-prop").args([publisher, prop]).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn lipc_set_str(publisher: &str, prop: &str, value: &str) {
    Command::new("lipc-set-prop").args(["-s", publisher, prop, value])
                                 .stdout(Stdio::null()).stderr(Stdio::null()).status().ok();
}

/// The A2DP route is really up, not just the Bluetooth link.
fn headphones_connected() -> bool {
    lipc_get("com.lab126.audiomgrd", "audioOutputConnected").as_deref() == Some("1")
}

fn spawn(output: &Output) -> Option<Child> {
    let mut cmd = match output {
        Output::Null => return None,
        Output::Mixer => {
            if !headphones_connected() {
                return None;
            }
            // audiomgrd plays the stream that holds the focus.
            lipc_set_str("com.lab126.audiomgrd", "setFocus", "Music");
            let mut c = Command::new(GST_LAUNCH);
            // stream-type=Music: the only playback stream audiomgrd takes; sync=true: paced
            // by the mixer's clock (both as audiobook.koplugin, see docs/bluetooth.md).
            c.args(["-q", "fdsrc", "fd=0", "!",
                    &format!("audio/x-raw-int,rate={},channels=2,width=16,depth=16,signed=true,endianness=1234", OUT_RATE),
                    "!", "mixersink", "stream-type=Music", "sync=true"]);
            c
        },
        Output::Command(argv) => {
            let mut c = Command::new(argv.first()?);
            c.args(&argv[1..]);
            c
        },
    };
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// Where the PCM goes. Either way the writes are paced to real time (a sink may block
/// once its buffer is full, but not all do), so the position follows what's heard.
struct Sink {
    output: Output,
    child: Option<Child>,
    since: Instant,
    frames: u64,
    /// When to look for the output again while there's none.
    retry: Instant,
}

/// How far a pipe may run ahead of real time (its own buffer).
const PIPE_LEAD: Duration = Duration::from_millis(300);

impl Sink {
    /// Seconds written but not heard yet: the pipe's lead, and the output's own buffer
    /// (audiomgrd and A2DP about 0.8 s, aplay's 0.25 s). No more than was written.
    fn buffered(&self) -> f64 {
        if self.child.is_none() {
            return 0.0;
        }
        let output = match self.output {
            Output::Mixer => 0.8,
            Output::Command(_) => 0.25,
            Output::Null => 0.0,
        };
        (PIPE_LEAD.as_secs_f64() + output).min(self.frames as f64 / OUT_RATE as f64)
    }
}
/// How often to look for headphones while playing silently.
const RETRY: Duration = Duration::from_secs(5);
/// audiomgrd's ring and the A2DP chain still hold about a second when a file ends: the
/// output is kept that long (and more) so the end isn't cut off, and so the next file of
/// the book follows on without restarting the pipeline.
const LINGER: Duration = Duration::from_secs(3);
/// Silence sent to the mixer before the end of the stream, so audiomgrd's ring (~0.8 s,
/// flushed at the end) holds silence and not the end of the book: 1 s, in frames.
const MIXER_TAIL_FRAMES: usize = OUT_RATE as usize;

impl Sink {
    fn open(warned: &mut bool, state: &Arc<Mutex<State>>) -> Sink {
        let output = Output::from_env();
        let child = spawn(&output);
        if child.is_none() && !matches!(output, Output::Null) {
            Sink::no_output(warned, state);
        }
        Sink { output, child, since: Instant::now(), frames: 0, retry: Instant::now() + RETRY }
    }

    fn no_output(warned: &mut bool, state: &Arc<Mutex<State>>) {
        if !*warned {
            *warned = true;
            state.lock().unwrap().error = Some("No sound: turn Bluetooth on in Titos' quick settings and connect headphones.".into());
        }
    }

    /// Blocks about as long as the frames take to play.
    fn write(&mut self, pcm: &[i16], warned: &mut bool, state: &Arc<Mutex<State>>) {
        if self.child.is_none() && !matches!(self.output, Output::Null) && Instant::now() >= self.retry {
            self.retry = Instant::now() + RETRY;
            self.child = spawn(&self.output);
            if self.child.is_some() {
                // Heard from here on: pace from now.
                self.since = Instant::now();
                self.frames = 0;
                *warned = false;
            }
        }
        if let Some(child) = self.child.as_mut() {
            let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            let ok = child.stdin.as_mut().is_some_and(|stdin| stdin.write_all(&bytes).is_ok());
            if !ok {
                // The output quit (headphones gone, no sound card): carry on silently.
                Sink::no_output(warned, state);
                child.kill().ok();
                child.wait().ok();
                self.child = None;
                self.retry = Instant::now() + RETRY;
            }
        }
        let due = Duration::from_secs_f64(self.frames as f64 / OUT_RATE as f64);
        if self.since.elapsed() > due + Duration::from_secs(1) {
            // Fell behind (a gap between two files, a slow start): pace from here.
            self.since = Instant::now();
            self.frames = 0;
        }
        self.frames += pcm.len() as u64 / 2;
        let lead = if self.child.is_some() { PIPE_LEAD } else { Duration::ZERO };
        let due = Duration::from_secs_f64(self.frames as f64 / OUT_RATE as f64);
        if let Some(wait) = due.checked_sub(self.since.elapsed() + lead) {
            thread::sleep(wait);
        }
    }

    /// Stop now, not after the buffer drained (pause, seek).
    fn close(self) {
        if let Some(mut child) = self.child {
            child.kill().ok();
            child.wait().ok();
        }
    }

    /// Let what's buffered play out (the end of a file): closes the pipe, so the output
    /// sees the end of the stream and quits once it played it; killed after `timeout`.
    ///
    /// mixersink reports the end of the stream, and gst-launch quits, as soon as
    /// audiomgrd has taken the last samples, about 0.8 s before they're heard; audiomgrd
    /// then flushes what it still holds (checked on the Kindle, 2026-12-06: a beep at the
    /// very end was cut, the same beep followed by 1 s of silence was heard whole). So the
    /// mixer gets `MIXER_TAIL` of silence first. It's written from another thread: a
    /// stuck output would block the write, and killing it unblocks the writer.
    fn drain(self, timeout: Duration) {
        let Some(mut child) = self.child else { return };
        let stdin = child.stdin.take();
        let writer = match (&self.output, stdin) {
            (Output::Mixer, Some(mut stdin)) => Some(thread::spawn(move || {
                let silence = vec![0u8; MIXER_TAIL_FRAMES * 4];
                stdin.write_all(&silence).ok();
            })),
            _ => None,
        };
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => thread::sleep(Duration::from_millis(50)),
            }
        }
        child.kill().ok();
        child.wait().ok();
        if let Some(writer) = writer {
            writer.join().ok();
        }
    }
}

// ------------------------------------------------------------------ Thread

struct Engine {
    rx: Receiver<Request>,
    state: Arc<Mutex<State>>,
    notify: Box<dyn Fn() + Send>,
    speed: f32,
    source: Option<Source>,
    sink: Option<Sink>,
    resampler: Resampler,
    playing: bool,
    warned: bool,
    last_tick: Instant,
}

impl Engine {
    fn new(rx: Receiver<Request>, state: Arc<Mutex<State>>, speed: f32, notify: Box<dyn Fn() + Send>) -> Engine {
        Engine {
            rx, state, notify, speed,
            source: None,
            sink: None,
            resampler: Resampler::new(),
            playing: false,
            warned: false,
            last_tick: Instant::now(),
        }
    }

    fn run(mut self) {
        loop {
            let cmd = if self.playing {
                match self.rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => break,
                }
            } else if self.sink.is_some() {
                // A file ended with the output still open: close it if nothing follows.
                match self.rx.recv_timeout(LINGER) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(sink) = self.sink.take() {
                            sink.drain(LINGER);
                        }
                        continue;
                    },
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match self.rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => break,
                }
            };
            if let Some(cmd) = cmd {
                self.handle(cmd);
                continue;
            }
            self.step();
        }
        // Quitting: still playing means it was stopped (close at once); a file that ended
        // still has its last second or so in the output's buffers.
        if let Some(sink) = self.sink.take() {
            if self.playing { sink.close() } else { sink.drain(LINGER) }
        }
    }

    fn set_playing(&mut self, playing: bool) {
        let was = self.playing;
        self.playing = playing;
        if !playing {
            if let Some(sink) = self.sink.take() {
                // Paused: what the output still held is thrown away, unheard. Back that far,
                // or each pause skipped a second of the book.
                let unheard = if was { sink.buffered() } else { 0.0 };
                sink.close();
                if unheard > 0.0 {
                    let back = (self.state.lock().unwrap().position - unheard * self.speed as f64).max(0.0);
                    if let Some(at) = self.source.as_mut().and_then(|src| src.seek(back)) {
                        self.resampler.clear();
                        self.state.lock().unwrap().position = at;
                    }
                }
            }
        }
        self.state.lock().unwrap().playing = playing;
    }

    fn handle(&mut self, cmd: Request) {
        match cmd {
            Request::Load { path, position, play } => {
                // Another chapter, picked while this one plays: what's still in the output's
                // buffers (about a second) isn't heard after the tap. A file that ended isn't
                // playing any more: its sink is kept, for the next to follow on.
                if self.playing {
                    if let Some(sink) = self.sink.take() {
                        sink.close();
                    }
                }
                // The book ended and goes back to its start, paused: its last seconds are
                // still in the output's buffers, don't cut them off.
                if !play && !self.playing {
                    if let Some(sink) = self.sink.take() {
                        sink.drain(LINGER);
                    }
                }
                self.resampler.clear();
                match Source::open(&path) {
                    Ok(mut src) => {
                        // Couldn't get there (a position saved past the end): the start.
                        let at = if position > 0.0 { src.seek(position).unwrap_or(0.0) } else { 0.0 };
                        self.source = Some(src);
                        {
                            let mut s = self.state.lock().unwrap();
                            s.position = at;
                            s.ended = false;
                        }
                        self.set_playing(play);
                    },
                    Err(e) => {
                        self.source = None;
                        self.state.lock().unwrap().error = Some(e);
                        self.set_playing(false);
                    },
                }
                (self.notify)();
            },
            Request::Play => {
                let can = self.source.is_some();
                self.set_playing(can);
            },
            Request::Pause => self.set_playing(false),
            Request::Seek(position) => {
                if let Some(src) = self.source.as_mut() {
                    let Some(at) = src.seek(position) else {
                        eprintln!("Can't seek to {:.1} s.", position);
                        (self.notify)();
                        return;
                    };
                    self.resampler.clear();
                    // Drop what the output buffered from before the seek.
                    if let Some(sink) = self.sink.take() {
                        sink.close();
                    }
                    let mut s = self.state.lock().unwrap();
                    s.position = at;
                    s.ended = false;
                }
            },
            Request::Speed(speed) => self.speed = speed,
        }
    }

    fn step(&mut self) {
        let Some(src) = self.source.as_mut() else {
            self.set_playing(false);
            return;
        };
        match next_packet(src) {
            Ok(Packet::Audio(samples, rate, end)) => {
                let generation = self.state.lock().unwrap().generation;
                let mut pcm = Vec::with_capacity(samples.len() + 4);
                self.resampler.process(&samples, rate, self.speed, &mut pcm);
                if self.sink.is_none() {
                    self.sink = Some(Sink::open(&mut self.warned, &self.state));
                }
                if let Some(sink) = self.sink.as_mut() {
                    sink.write(&pcm, &mut self.warned, &self.state);
                }
                {
                    let mut s = self.state.lock().unwrap();
                    if s.generation == generation {
                        s.position = end;
                    }
                }
                if self.last_tick.elapsed() >= TICK {
                    self.last_tick = Instant::now();
                    (self.notify)();
                }
            },
            Ok(Packet::End) => {
                // Keep the output: the end is still in its buffers, and the next file may
                // follow (closed in `run` if nothing comes).
                let sink = self.sink.take();
                self.state.lock().unwrap().ended = true;
                self.set_playing(false);
                self.sink = sink;
                (self.notify)();
            },
            Err(e) => {
                self.state.lock().unwrap().error = Some(e);
                self.set_playing(false);
                (self.notify)();
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_the_rate_at_normal_speed() {
        let mut r = Resampler::new();
        let input: Vec<f32> = (0..2 * 4410).map(|i| (i / 2) as f32 / 10_000.0).collect();
        let mut out = Vec::new();
        r.process(&input, 44_100, 1.0, &mut out);
        // One frame is kept back to interpolate with the next packet.
        assert_eq!(out.len() / 2, 4409);
    }

    fn sink(argv: &[&str]) -> Sink {
        let output = Output::Command(argv.iter().map(|a| a.to_string()).collect());
        let child = spawn(&output);
        assert!(child.is_some());
        Sink { output, child, since: Instant::now(), frames: 0, retry: Instant::now() }
    }

    #[test]
    fn drain_lets_the_output_finish() {
        let path = std::env::temp_dir().join(format!("audiobooks-drain-{}", std::process::id()));
        // A slow output: everything written must still reach it.
        let script = format!("sleep 0.3; cat > {}", path.display());
        let mut s = sink(&["sh", "-c", &script]);
        let pcm = vec![7i16; 2 * 1000];
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        s.child.as_mut().unwrap().stdin.as_mut().unwrap().write_all(&bytes).unwrap();
        s.drain(Duration::from_secs(5));
        assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes.len() as u64);
        std::fs::remove_file(&path).ok();
    }

    /// A mixer sink whose process is `argv`, not gst-launch.
    fn mixer(argv: &[&str]) -> Sink {
        let mut s = sink(argv);
        s.output = Output::Mixer;
        s
    }

    #[test]
    fn drain_pads_the_mixer_with_silence() {
        let path = std::env::temp_dir().join(format!("audiobooks-tail-{}", std::process::id()));
        let mut s = mixer(&["sh", "-c", &format!("cat > {}", path.display())]);
        s.child.as_mut().unwrap().stdin.as_mut().unwrap().write_all(&[1u8; 400]).unwrap();
        s.drain(Duration::from_secs(5));
        let data = std::fs::read(&path).unwrap();
        assert_eq!(data.len(), 400 + MIXER_TAIL_FRAMES * 4);
        assert!(data[400..].iter().all(|&b| b == 0));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn drain_gives_up_on_a_stuck_mixer() {
        // Never reads: the silence fills the pipe and the write blocks until the kill.
        let started = Instant::now();
        mixer(&["sleep", "10"]).drain(Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn drain_gives_up_after_the_timeout() {
        let started = Instant::now();
        sink(&["sleep", "10"]).drain(Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn dropping_the_player_ends_its_thread() {
        let player = Player::new(1.0, || ());
        let state = Arc::clone(&player.state);
        let started = Instant::now();
        drop(player);
        assert!(started.elapsed() < JOIN_TIMEOUT);
        // The thread's own reference to the state went with it.
        assert_eq!(Arc::strong_count(&state), 1);
    }

    #[test]
    fn resampler_ignores_a_zero_rate_or_speed() {
        let input = vec![0.5f32; 2 * 100];
        for (rate, speed) in [(0, 1.0), (44_100, 0.0), (44_100, f32::NAN)] {
            let mut r = Resampler::new();
            let mut out = Vec::new();
            r.process(&input, rate, speed, &mut out);
            assert!(out.is_empty());
        }
    }

    #[test]
    fn resampler_speeds_up() {
        let mut r = Resampler::new();
        let input = vec![0.0f32; 2 * 44_100];
        let mut out = Vec::new();
        r.process(&input, 44_100, 2.0, &mut out);
        assert!((out.len() / 2).abs_diff(22_050) <= 1);
        // 22.05 kHz at 1x: twice as many frames out.
        let mut r = Resampler::new();
        let mut out = Vec::new();
        r.process(&input[..2 * 22_050], 22_050, 1.0, &mut out);
        assert!((out.len() / 2).abs_diff(44_100) <= 2);
    }
}
