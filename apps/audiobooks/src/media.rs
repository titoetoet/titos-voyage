//! What an audio file says about itself: tags (title, author, narrator), duration, cover
//! and, for `.m4b`, chapters. Ported from shellbooks' `metadata.rs` and `chapters.rs`
//! (id3 for mp3, mp4ameta for m4b/m4a); durations of other formats come from symphonia.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use mp4ameta::ReadConfig;
use symphonia::core::codecs::CODEC_TYPE_NULL;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Audio extensions we recognize. m4b is the audiobook native, m4a its cousin.
pub const AUDIO_EXTENSIONS: &[&str] = &["m4b", "m4a", "mp3", "flac", "ogg", "wav"];

fn extension(path: &Path) -> Option<String> {
    path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
}

pub fn is_audio_file(path: &Path) -> bool {
    let hidden = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
    !hidden && extension(path).is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
}

/// A whole book in one file, chapters inside (as opposed to one file per chapter).
pub fn is_single_file_book(path: &Path) -> bool {
    matches!(extension(path).as_deref(), Some("m4b") | Some("m4a"))
}

/// Tags read out of an audio file. All best-effort: missing tags are `None`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tags {
    pub title: Option<String>,
    pub author: Option<String>,
    pub narrator: Option<String>,
    /// The album tag: the book's title for books made of several files.
    pub album: Option<String>,
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawChapter {
    pub title: String,
    pub start: f64,
    pub duration: f64,
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Tags and, for m4b/m4a, chapters. Never fails: an unreadable file gives empty tags. The
/// cover is read apart ([`cover`]): it's only wanted from a book's first file.
pub fn read(path: &Path) -> (Tags, Vec<RawChapter>) {
    let (mut tags, chapters) = match extension(path).as_deref() {
        Some("m4b") | Some("m4a") => read_mp4(path).unwrap_or_default(),
        Some("mp3") => (read_mp3(path), Vec::new()),
        _ => (Tags::default(), Vec::new()),
    };
    if tags.duration.is_none_or(|d| d <= 0.0) {
        tags.duration = probe_duration(path);
    }
    (tags, chapters)
}

/// The picture in the tags of an mp3 or an m4b/m4a.
pub fn cover(path: &Path) -> Option<Vec<u8>> {
    match extension(path).as_deref() {
        Some("m4b") | Some("m4a") => {
            let config = ReadConfig { read_meta_items: true, read_image_data: true, ..ReadConfig::NONE };
            let tag = mp4ameta::Tag::read_with_path(path, &config).ok()?;
            tag.artwork().map(|a| a.data.to_vec())
        },
        Some("mp3") => id3::Tag::read_from_path(path).ok()?.pictures().next().map(|p| p.data.clone()),
        _ => None,
    }
}

fn read_mp3(path: &Path) -> Tags {
    use id3::TagLike;
    let tag = match id3::Tag::read_from_path(path) {
        Ok(tag) => tag,
        Err(_) => return Tags::default(),
    };
    // Audiobook convention: artist = author, composer = narrator, album = book.
    let tags = Tags {
        title: non_empty(tag.title()),
        author: non_empty(tag.artist()).or_else(|| non_empty(tag.album_artist())),
        narrator: tag.get("TCOM").and_then(|f| non_empty(f.content().text())),
        album: non_empty(tag.album()),
        // id3's TLEN is in milliseconds, often missing or wrong: symphonia's
        // duration is preferred (`probe_duration`).
        duration: None,
    };
    tags
}

fn read_mp4(path: &Path) -> Option<(Tags, Vec<RawChapter>)> {
    let config = ReadConfig { read_image_data: false, ..ReadConfig::DEFAULT };
    let tag = mp4ameta::Tag::read_with_path(path, &config).ok()?;
    let total = tag.duration().as_secs_f64();
    let tags = Tags {
        title: non_empty(tag.title()),
        author: non_empty(tag.artist()).or_else(|| non_empty(tag.album_artist())),
        narrator: non_empty(tag.composer()),
        album: non_empty(tag.album()),
        duration: (total > 0.0).then_some(total),
    };
    // Each chapter runs until the next one starts, the last one to the end of the file.
    let raw = tag.chapters();
    let chapters = raw.iter().enumerate().map(|(i, c)| {
        let start = c.start.as_secs_f64();
        let end = raw.get(i + 1).map_or(total, |n| n.start.as_secs_f64());
        RawChapter {
            title: if c.title.trim().is_empty() { format!("Chapter {}", i + 1) } else { c.title.trim().to_string() },
            start,
            duration: (end - start).max(0.0),
        }
    }).collect();
    Some((tags, chapters))
}

/// The duration from the container (symphonia), or for mp3s without a Xing/VBRI header,
/// estimated from the first frame's bitrate.
pub fn probe_duration(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = extension(path) {
        hint.with_extension(&ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()).ok()?;
    let track = probed.format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL)?;
    let params = &track.codec_params;
    let from_frames = match (params.n_frames, params.time_base, params.sample_rate) {
        (Some(n), Some(tb), _) => {
            let t = tb.calc_time(n);
            Some(t.seconds as f64 + t.frac)
        },
        (Some(n), None, Some(rate)) if rate > 0 => Some(n as f64 / rate as f64),
        _ => None,
    };
    // Not infinite either: JSON stores it as null, and the library wouldn't load again.
    from_frames.filter(|d| d.is_finite() && *d > 0.0).or_else(|| {
        (extension(path).as_deref() == Some("mp3")).then(|| mp3_cbr_duration(path)).flatten()
    })
}

/// Skips an ID3v2 tag, reads the first MPEG audio frame header, assumes a constant bitrate.
fn mp3_cbr_duration(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; 10];
    file.read_exact(&mut head).ok()?;
    let mut offset = 0u64;
    if &head[..3] == b"ID3" {
        let len = head[6..10].iter().fold(0u64, |acc, b| (acc << 7) | (*b as u64 & 0x7f));
        offset = 10 + len;
    }
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = file.read(&mut buf).ok()?;
    let buf = &buf[..n];
    let i = (0..n.saturating_sub(4)).find(|&i| buf[i] == 0xff && buf[i + 1] & 0xe0 == 0xe0
                                               && frame_bitrate(&buf[i..i + 4]).is_some())?;
    let kbps = frame_bitrate(&buf[i..i + 4])?;
    Some((size - offset - i as u64) as f64 * 8.0 / (kbps as f64 * 1000.0))
}

fn frame_bitrate(h: &[u8]) -> Option<u32> {
    const V1_L3: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const V2_L3: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let version = (h[1] >> 3) & 0b11; // 3: MPEG 1, 2: MPEG 2, 0: MPEG 2.5.
    let layer = (h[1] >> 1) & 0b11; // 1: layer III.
    let index = (h[2] >> 4) as usize;
    if version == 1 || layer != 1 || index == 0 || index == 15 {
        return None;
    }
    Some(if version == 3 { V1_L3[index] } else { V2_L3[index] })
}

/// A chapter title from a file name: extension and leading track number dropped
/// ("01 - The Way of Kings.mp3" → "The Way of Kings").
pub fn clean_filename_title(name: &str) -> String {
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let trimmed = stem.trim_start();
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return stem.to_string();
    }
    let rest = trimmed[digits..].trim_start();
    let rest = rest.strip_prefix(['-', '.', '_']).unwrap_or(rest).trim_start();
    if rest.is_empty() { stem.to_string() } else { rest.to_string() }
}

/// "jpg" or "png" from the magic bytes.
pub fn sniff_image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else {
        None
    }
}

/// `cover.jpg`, `folder.jpg`… next to the book.
pub fn sidecar_cover(dir: &Path) -> Option<std::path::PathBuf> {
    ["cover.jpg", "cover.jpeg", "cover.png", "folder.jpg", "folder.png"].iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_audio_files() {
        for name in ["a.m4b", "a.M4B", "a.mp3", "a.flac", "a.ogg", "a.wav", "a.m4a"] {
            assert!(is_audio_file(Path::new(name)), "{}", name);
        }
        for name in ["a.txt", "a", "cover.jpg", "._a.mp3", ".a.mp3"] {
            assert!(!is_audio_file(Path::new(name)), "{}", name);
        }
    }

    #[test]
    fn cleans_track_numbers() {
        assert_eq!(clean_filename_title("01 - Foo.mp3"), "Foo");
        assert_eq!(clean_filename_title("12_Bar.flac"), "Bar");
        assert_eq!(clean_filename_title("003. Baz Quux.m4a"), "Baz Quux");
        assert_eq!(clean_filename_title("07 The Title.mp3"), "The Title");
        assert_eq!(clean_filename_title("Chapter 03.mp3"), "Chapter 03");
        assert_eq!(clean_filename_title("001.mp3"), "001");
    }

    #[test]
    fn sniffs_images() {
        assert_eq!(sniff_image_ext(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(sniff_image_ext(&[0x89, b'P', b'N', b'G', 13, 10]), Some("png"));
        assert_eq!(sniff_image_ext(b"nope"), None);
    }

    #[test]
    fn reads_mp3_frame_bitrates() {
        // MPEG 1 layer III, 128 kbps, 44.1 kHz.
        assert_eq!(frame_bitrate(&[0xff, 0xfb, 0x90, 0x00]), Some(128));
        // MPEG 2 layer III, 64 kbps.
        assert_eq!(frame_bitrate(&[0xff, 0xf3, 0x80, 0x00]), Some(64));
        // Layer II: not ours.
        assert_eq!(frame_bitrate(&[0xff, 0xfd, 0x90, 0x00]), None);
    }
}
