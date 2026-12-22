//! Offline dictionaries, in the StarDict format, for the reader's word lookups.
//!
//! A dictionary is the files `<name>.ifo`, `<name>.idx` (or `.idx.gz`), `<name>.dict` (or
//! `.dict.dz`, dictzip) and optionally `<name>.syn`, anywhere under the dictionaries
//! directory: `/mnt/us/dictionaries` on the Kindle (the USB drive's `dictionaries` folder,
//! next to `documents`), `dictionaries/` in the emulator's run directory, or `TITOS_DICTIONARIES`.
//! Every dictionary is searched, in the order of their paths; a word not found as written is
//! looked up again in lower case and without its inflection ("running" → "run").
//!
//! The indexes are read once (`warm` does it in a thread when the reader opens a book); an
//! entry is read from its `.dict` file when it's looked up, only the dictzip chunks it's in
//! being inflated.

use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use anyhow::{bail, format_err, Context as ResultExt, Error};
use flate2::{Decompress, FlushDecompress};
use lazy_static::lazy_static;

/// The longest definition kept (the popup pages through it).
const MAX_DEFINITION_BYTES: usize = 64 * 1024;

/// The largest `.dict.gz` without dictzip's chunk table that's read: it's kept inflated, whole,
/// in memory. A bigger one needs recompressing with `dictzip`.
const MAX_WHOLE_BYTES: u64 = 8 * 1024 * 1024;

/// The largest index (`.idx.gz`, `.syn.gz`) read, inflated: it's kept in memory, whole. A million
/// words take about 25 MB.
const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;

pub fn dictionaries_dir() -> PathBuf {
    std::env::var_os("TITOS_DICTIONARIES").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(if cfg!(feature = "emulator") { "dictionaries" } else { "/mnt/us/dictionaries" })
    })
}

/// A dictionary's answer for a word.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The headword found ("run" for "running").
    pub word: String,
    /// Its pronunciation, if the dictionary gives one: `/rʌn/`.
    pub ipa: Option<String>,
    /// The definition, as plain text (line breaks kept).
    pub definition: String,
    /// The dictionary's name (`bookname` of its `.ifo`).
    pub dictionary: String,
}

enum DictData {
    Plain(PathBuf),
    /// dictzip: the chunks' length once inflated, and where each chunk starts in the file.
    Chunked { path: PathBuf, chunk_len: usize, offsets: Vec<u64> },
    /// A gzip file without dictzip's chunk table: inflated whole.
    Whole(Vec<u8>),
}

pub struct Dictionary {
    pub name: String,
    same_type_sequence: Option<String>,
    /// The `.idx`, whole, and where each of its entries starts.
    idx: Vec<u8>,
    entries: Vec<u32>,
    offset_bits_64: bool,
    /// The `.syn`: other words for the entries (word, then the entry's number).
    syn: Vec<u8>,
    syn_entries: Vec<u32>,
    data: DictData,
}

/// StarDict sorts its index with `g_ascii_strcasecmp`, then `strcmp` between words equal
/// that way.
fn ascii_casecmp(a: &[u8], b: &[u8]) -> Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// Where each NUL-terminated word followed by `trailer` bytes starts.
fn word_starts(data: &[u8], trailer: usize) -> Vec<u32> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let Some(len) = data[i..].iter().position(|&b| b == 0) else { break };
        if i + len + 1 + trailer > data.len() {
            break;
        }
        starts.push(i as u32);
        i += len + 1 + trailer;
    }
    starts
}

fn word_at(data: &[u8], start: u32) -> &[u8] {
    let start = start as usize;
    let len = data[start..].iter().position(|&b| b == 0).unwrap_or(data.len() - start);
    &data[start..start + len]
}

fn be_u32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// The positions (in `starts`) of the words equal to `key` ignoring ASCII case, the ones
/// equal as written first.
fn matches(data: &[u8], starts: &[u32], key: &[u8]) -> Vec<usize> {
    let first = starts.partition_point(|&s| ascii_casecmp(word_at(data, s), key) == Ordering::Less);
    let mut found: Vec<usize> = (first..starts.len())
        .take_while(|&i| ascii_casecmp(word_at(data, starts[i]), key) == Ordering::Equal)
        .collect();
    found.sort_by_key(|&i| word_at(data, starts[i]) != key);
    found
}

fn read_maybe_gz(path: &Path) -> Result<Vec<u8>, Error> {
    let bytes = fs::read(path).with_context(|| format!("can't read {}", path.display()))?;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        inflate_within(&bytes, MAX_INDEX_BYTES)
            .with_context(|| format!("can't inflate {}", path.display()))
    } else {
        Ok(bytes)
    }
}

/// `gz` inflated, if it's no bigger than `max` once inflated.
fn inflate_within(gz: &[u8], max: u64) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(gz).take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        bail!("over {} MB once inflated", max / (1024 * 1024));
    }
    Ok(out)
}

/// A gzipped `.dict` without dictzip's chunk table, inflated, if it's no bigger than
/// `MAX_WHOLE_BYTES` once inflated.
fn read_whole_gz(path: &Path) -> Result<Vec<u8>, Error> {
    let too_big = || format_err!("{} is over {} MB once inflated and not dictzipped: run `dictzip` on its .dict, \
                                  or unzip it", path.display(), MAX_WHOLE_BYTES / (1024 * 1024));
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    if file.metadata()?.len() > MAX_WHOLE_BYTES {
        return Err(too_big());
    }
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(std::io::BufReader::new(file)).take(MAX_WHOLE_BYTES + 1)
        .read_to_end(&mut out).with_context(|| format!("can't inflate {}", path.display()))?;
    if out.len() as u64 > MAX_WHOLE_BYTES {
        return Err(too_big());
    }
    Ok(out)
}

/// The first of `<base><ext>` that exists.
fn with_ext(base: &Path, exts: &[&str]) -> Option<PathBuf> {
    exts.iter().map(|ext| {
        let mut name = base.as_os_str().to_os_string();
        name.push(ext);
        PathBuf::from(name)
    }).find(|p| p.is_file())
}

/// dictzip's chunk table, from the `RA` field of the gzip header: the chunks' inflated
/// length and where each starts.
fn dictzip_chunks(header: &[u8]) -> Option<(usize, Vec<u64>)> {
    const FEXTRA: u8 = 4;
    const FNAME: u8 = 8;
    const FCOMMENT: u8 = 16;
    const FHCRC: u8 = 2;
    if header.len() < 12 || header[0] != 0x1f || header[1] != 0x8b || header[3] & FEXTRA == 0 {
        return None;
    }
    let flags = header[3];
    let xlen = u16::from_le_bytes([header[10], header[11]]) as usize;
    let extra = header.get(12..12 + xlen)?;
    let mut end = 12 + xlen;
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            end += header.get(end..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & FHCRC != 0 {
        end += 2;
    }
    let mut i = 0;
    while i + 4 <= extra.len() {
        let (id, len) = (&extra[i..i + 2], u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize);
        let field = extra.get(i + 4..i + 4 + len)?;
        if id == b"RA" && field.len() >= 6 {
            let chunk_len = u16::from_le_bytes([field[2], field[3]]) as usize;
            let count = u16::from_le_bytes([field[4], field[5]]) as usize;
            let sizes = field.get(6..6 + 2 * count)?;
            let mut offsets = Vec::with_capacity(count + 1);
            let mut offset = end as u64;
            offsets.push(offset);
            for size in sizes.chunks_exact(2) {
                offset += u16::from_le_bytes([size[0], size[1]]) as u64;
                offsets.push(offset);
            }
            return Some((chunk_len, offsets));
        }
        i += 4 + len;
    }
    None
}

/// The dictzip chunks (first, last) holding `size` bytes at `offset`, if they're among the
/// `chunks`. In u64, checked: on the 32-bit Kindle a corrupt index's offset near 4 GB (or a
/// 64-bit one) would otherwise wrap around.
fn chunk_span(offset: u64, size: usize, chunk_len: usize, chunks: usize) -> Option<(usize, usize)> {
    if chunk_len == 0 {
        return None;
    }
    let chunk_len = chunk_len as u64;
    let end = offset.checked_add(size.max(1) as u64 - 1)?;
    let (first, last) = (offset / chunk_len, end / chunk_len);
    if last >= chunks as u64 {
        return None;
    }
    Some((usize::try_from(first).ok()?, usize::try_from(last).ok()?))
}

impl Dictionary {
    /// Opens the dictionary of `ifo` (its other files next to it).
    pub fn open(ifo: &Path) -> Result<Dictionary, Error> {
        let info = fs::read_to_string(ifo).with_context(|| format!("can't read {}", ifo.display()))?;
        if !info.starts_with("StarDict's dict ifo file") {
            bail!("{} isn't a StarDict .ifo", ifo.display());
        }
        let field = |key: &str| info.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_string())
        });
        let base = ifo.with_extension("");
        let name = field("bookname").filter(|n| !n.is_empty())
            .unwrap_or_else(|| base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let offset_bits_64 = field("idxoffsetbits").as_deref() == Some("64");
        let idx_path = with_ext(&base, &[".idx", ".idx.gz", ".idx.dz"])
            .ok_or_else(|| format_err!("no .idx for {}", ifo.display()))?;
        let idx = read_maybe_gz(&idx_path)?;
        let entries = word_starts(&idx, if offset_bits_64 { 12 } else { 8 });
        let (syn, syn_entries) = match with_ext(&base, &[".syn", ".syn.gz", ".syn.dz"]) {
            Some(path) => {
                let syn = read_maybe_gz(&path)?;
                let starts = word_starts(&syn, 4);
                (syn, starts)
            },
            None => (Vec::new(), Vec::new()),
        };
        let data = if let Some(path) = with_ext(&base, &[".dict"]) {
            DictData::Plain(path)
        } else if let Some(path) = with_ext(&base, &[".dict.dz", ".dict.gz"]) {
            let mut header = vec![0; 64 * 1024];
            let mut file = File::open(&path).with_context(|| format!("can't open {}", path.display()))?;
            let n = file.read(&mut header)?;
            header.truncate(n);
            match dictzip_chunks(&header) {
                Some((chunk_len, offsets)) => DictData::Chunked { path, chunk_len, offsets },
                None => DictData::Whole(read_whole_gz(&path)?),
            }
        } else {
            bail!("no .dict for {}", ifo.display());
        };
        Ok(Dictionary {
            name,
            same_type_sequence: field("sametypesequence").filter(|s| !s.is_empty()),
            idx,
            entries,
            offset_bits_64,
            syn,
            syn_entries,
            data,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The headword, data offset and size of the entry `i`.
    fn entry(&self, i: usize) -> (String, u64, usize) {
        let start = self.entries[i];
        let word = word_at(&self.idx, start);
        let at = start as usize + word.len() + 1;
        let (offset, at) = if self.offset_bits_64 {
            ((be_u32(&self.idx, at) as u64) << 32 | be_u32(&self.idx, at + 4) as u64, at + 8)
        } else {
            (be_u32(&self.idx, at) as u64, at + 4)
        };
        (String::from_utf8_lossy(word).into_owned(), offset, be_u32(&self.idx, at) as usize)
    }

    /// The entries for `word` exactly as written (ASCII case aside), and through the `.syn`.
    fn find(&self, word: &str) -> Vec<usize> {
        let mut found = matches(&self.idx, &self.entries, word.as_bytes());
        for i in matches(&self.syn, &self.syn_entries, word.as_bytes()) {
            let start = self.syn_entries[i] as usize;
            let at = start + word_at(&self.syn, start as u32).len() + 1;
            let n = be_u32(&self.syn, at) as usize;
            if n < self.entries.len() && !found.contains(&n) {
                found.push(n);
            }
        }
        found
    }

    fn read_data(&self, offset: u64, size: usize) -> Result<Vec<u8>, Error> {
        let size = size.min(MAX_DEFINITION_BYTES);
        match &self.data {
            DictData::Plain(path) => {
                let mut file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
                file.seek(SeekFrom::Start(offset))?;
                let mut buf = vec![0; size];
                file.read_exact(&mut buf).with_context(|| format!("can't read {}", path.display()))?;
                Ok(buf)
            },
            DictData::Whole(data) => {
                let start = usize::try_from(offset).ok().filter(|&s| s <= data.len())
                    .ok_or_else(|| format_err!("entry past the end of the data"))?;
                Ok(data[start..start.saturating_add(size).min(data.len())].to_vec())
            },
            DictData::Chunked { path, chunk_len, offsets } => {
                let (first, last) = chunk_span(offset, size, *chunk_len, offsets.len().saturating_sub(1))
                    .ok_or_else(|| format_err!("entry past the end of {}", path.display()))?;
                let mut file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
                let mut out = Vec::with_capacity((last - first + 1) * chunk_len);
                for chunk in first..=last {
                    let (start, end) = (offsets[chunk], offsets[chunk + 1]);
                    file.seek(SeekFrom::Start(start))?;
                    let mut compressed = vec![0; (end - start) as usize];
                    file.read_exact(&mut compressed)?;
                    // Every chunk ends with a full flush: it inflates on its own.
                    let mut inflater = Decompress::new(false);
                    let mut inflated = Vec::with_capacity(*chunk_len);
                    inflater.decompress_vec(&compressed, &mut inflated, FlushDecompress::Sync)
                        .with_context(|| format!("can't inflate {}", path.display()))?;
                    out.extend_from_slice(&inflated);
                }
                // `first * chunk_len <= offset`, so this fits.
                let skip = (offset - first as u64 * *chunk_len as u64) as usize;
                let start = skip.min(out.len());
                Ok(out[start..(start + size).min(out.len())].to_vec())
            },
        }
    }

    /// The entries for exactly `word` (ASCII case aside).
    pub fn lookup_exact(&self, word: &str) -> Vec<Entry> {
        self.find(word).into_iter().filter_map(|i| {
            let (headword, offset, size) = self.entry(i);
            match self.read_data(offset, size) {
                Ok(data) => {
                    let (ipa, definition) = parse_fields(&data, self.same_type_sequence.as_deref());
                    (!definition.is_empty() || ipa.is_some()).then(|| Entry {
                        word: headword,
                        ipa,
                        definition,
                        dictionary: self.name.clone(),
                    })
                },
                Err(e) => {
                    eprintln!("Dictionary {}: {:#}.", self.name, e);
                    None
                },
            }
        }).collect()
    }
}

/// The pronunciation and the definition in an entry's data. Without a `sametypesequence`,
/// every field starts with its type; with one, the types are given and the last field runs
/// to the end. Lower-case types are text (NUL-terminated), upper-case ones are binary
/// (their size first, big-endian).
fn parse_fields(data: &[u8], same_type_sequence: Option<&str>) -> (Option<String>, String) {
    let mut ipa = None;
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    let types: Vec<u8> = same_type_sequence.map(|s| s.bytes().collect()).unwrap_or_default();
    let mut n = 0;
    while i < data.len() {
        let (kind, last) = if types.is_empty() {
            let kind = data[i];
            i += 1;
            (kind, false)
        } else {
            if n >= types.len() {
                break;
            }
            (types[n], n + 1 == types.len())
        };
        n += 1;
        let field: &[u8] = if kind.is_ascii_lowercase() {
            let len = if last { data.len() - i } else { data[i..].iter().position(|&b| b == 0).unwrap_or(data.len() - i) };
            let field = &data[i..i + len];
            i += len + 1;
            field
        } else {
            let len = if last {
                data.len() - i
            } else {
                if i + 4 > data.len() {
                    break;
                }
                let len = be_u32(data, i) as usize;
                i += 4;
                len.min(data.len() - i)
            };
            let field = &data[i..i + len];
            i += len;
            field
        };
        let text = String::from_utf8_lossy(field);
        match kind {
            b't' => {
                let t = text.trim().trim_matches(|c| c == '/' || c == '[' || c == ']').trim();
                if !t.is_empty() {
                    ipa = Some(format!("/{}/", t));
                }
            },
            b'm' | b'l' | b'y' | b'k' => parts.push(text.into_owned()),
            b'g' | b'h' | b'x' => parts.push(html_to_text(&text)),
            _ => (),
        }
    }
    let definition = parts.iter().map(|p| tidy(p)).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n");
    let ipa = ipa.or_else(|| ipa_in(&definition));
    (ipa, definition)
}

/// Trailing spaces and runs of empty lines removed.
fn tidy(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim_end) {
        if line.trim().is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// A pronunciation near the start of a definition: `/…/` or `[…]` with IPA letters in it.
fn ipa_in(definition: &str) -> Option<String> {
    let head: String = definition.lines().take(2).collect::<Vec<_>>().join(" ");
    for (open, close) in [('/', '/'), ('[', ']')] {
        let Some(start) = head.find(open) else { continue };
        let Some(len) = head[start + 1..].find(close) else { continue };
        let inner = head[start + 1..start + 1 + len].trim();
        let looks_like_ipa = !inner.is_empty() && inner.chars().count() <= 40 &&
            !inner.contains(char::is_whitespace) &&
            inner.chars().any(|c| "ˈˌːəɪʊʌæɑɒɔɛɜθðʃʒŋɹɡ".contains(c));
        if looks_like_ipa {
            return Some(format!("/{}/", inner));
        }
    }
    None
}

/// Text of an HTML (or Pango, or XDXF) definition: line breaks where the blocks are.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    // Spans set apart by their style only (an inline block, a margin: a bullet, a sense
    // number, a label, as EVE writes them): which of the open ones are.
    let mut spans: Vec<bool> = Vec::new();
    let space = |out: &mut String| if !out.is_empty() && !out.ends_with(char::is_whitespace) { out.push(' ') };
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let raw = &rest[i + 1..i + j];
        let closing = raw.starts_with('/');
        let tag = raw.trim_start_matches('/').to_ascii_lowercase();
        let name = tag.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        if matches!(name, "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "blockquote" | "def" | "ex")
           && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if name == "span" {
            if closing {
                if spans.pop() == Some(true) {
                    space(&mut out);
                }
            } else if !tag.ends_with('/') {
                let apart = tag.contains("inline-block") || tag.contains("margin-left") || tag.contains("margin-right");
                if apart {
                    space(&mut out);
                }
                spans.push(apart);
            }
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    decode_entities(&out)
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &tail[1..e];
            let c = match name {
                "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'),
                "apos" => Some('\''), "nbsp" => Some(' '),
                _ if name.starts_with("#x") || name.starts_with("#X") =>
                    u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
                _ if name.starts_with('#') => name[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            }?;
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            },
            None => {
                out.push('&');
                rest = &tail[1..];
            },
        }
    }
    out.push_str(rest);
    out
}

/// What to look up for `word`, in order: as written, in lower case, then without the
/// English inflections it may have (plural, past, -ing, comparative, -ly, possessive).
pub fn candidates(word: &str) -> Vec<String> {
    let word = word.trim().replace('\u{2019}', "'");
    let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-').trim_matches('\'');
    let mut out: Vec<String> = Vec::new();
    let mut push = |w: String| if w.chars().count() > 1 && !out.contains(&w) { out.push(w) };
    push(word.to_string());
    let lower = word.to_lowercase();
    push(lower.clone());
    let w = lower.strip_suffix("'s").unwrap_or(&lower).to_string();
    push(w.clone());
    let vowel = |c: char| "aeiou".contains(c);
    let undouble = |stem: &str| -> Option<String> {
        let mut chars = stem.chars().rev();
        let (a, b) = (chars.next()?, chars.next()?);
        (a == b && !vowel(a) && !"lsz".contains(a)).then(|| stem[..stem.len() - a.len_utf8()].to_string())
    };
    for (suffix, replacements) in [
        ("ies", &["y"][..]), ("es", &["", "e"][..]), ("s", &[""][..]),
        ("ied", &["y"][..]), ("ed", &["", "e"][..]),
        ("ing", &["", "e"][..]),
        ("iest", &["y"][..]), ("est", &["", "e"][..]), ("ier", &["y"][..]), ("er", &["", "e"][..]),
        ("ily", &["y"][..]), ("ly", &[""][..]),
    ] {
        let Some(stem) = w.strip_suffix(suffix) else { continue };
        if stem.chars().count() < 2 {
            continue;
        }
        for r in replacements {
            push(format!("{}{}", stem, r));
        }
        if matches!(suffix, "ed" | "ing" | "est" | "er") {
            if let Some(single) = undouble(stem) {
                push(single);
            }
        }
    }
    out
}

/// The dictionaries under `dir` (searched recursively), in the order of their paths.
pub fn open_all(dir: &Path) -> Vec<Dictionary> {
    let mut ifos: Vec<PathBuf> = walkdir::WalkDir::new(dir).max_depth(4).follow_links(true).into_iter()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ifo")) && p.is_file())
        .collect();
    ifos.sort();
    ifos.iter().filter_map(|ifo| match Dictionary::open(ifo) {
        Ok(dict) => {
            eprintln!("Dictionary: {} ({} words) from {}.", dict.name, dict.len(), ifo.display());
            Some(dict)
        },
        Err(e) => {
            eprintln!("Dictionary: can't open {}: {:#}.", ifo.display(), e);
            None
        },
    }).collect()
}

/// Looks `word` up in `dicts`: the first form of it (see `candidates`) that one of them has,
/// with every dictionary's entries for that form.
pub fn lookup_in(dicts: &[Dictionary], word: &str) -> Vec<Entry> {
    for candidate in candidates(word) {
        let entries: Vec<Entry> = dicts.iter().flat_map(|d| d.lookup_exact(&candidate)).collect();
        if !entries.is_empty() {
            return entries;
        }
    }
    Vec::new()
}

struct Loaded {
    dir: PathBuf,
    /// When the directory was last changed, to notice dictionaries added since.
    modified: Option<std::time::SystemTime>,
    dicts: Arc<Vec<Dictionary>>,
}

#[derive(Default)]
struct State {
    loaded: Option<Loaded>,
    /// A thread is reading the indexes.
    loading: bool,
}

lazy_static! {
    /// Only held for a moment: the indexes are read without it, in a thread.
    static ref STATE: Mutex<State> = Mutex::new(State::default());
}

/// The dictionaries of `dictionaries_dir`, if they're read, without waiting: the first time
/// and when the directory changed (dictionaries added, the USB drive used), it starts reading
/// them in a thread and answers `None` until they're read.
pub fn dictionaries() -> Option<Arc<Vec<Dictionary>>> {
    let dir = dictionaries_dir();
    let modified = fs::metadata(&dir).and_then(|m| m.modified()).ok();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = state.loaded.as_ref() {
        if l.dir == dir && l.modified == modified {
            return Some(l.dicts.clone());
        }
    }
    if modified.is_none() {
        let dicts = Arc::new(Vec::new());
        state.loaded = Some(Loaded { dir, modified, dicts: dicts.clone() });
        return Some(dicts);
    }
    if !state.loading {
        state.loading = true;
        std::thread::spawn(move || {
            let dicts = Arc::new(open_all(&dir));
            let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
            state.loaded = Some(Loaded { dir, modified, dicts });
            state.loading = false;
        });
    }
    None
}

/// Starts reading the indexes in a thread, so that the first lookup finds them read.
pub fn warm() {
    dictionaries();
}

/// Whether at least one dictionary is read (not while they're being read).
pub fn available() -> bool {
    dictionaries().is_some_and(|d| !d.is_empty())
}

/// Looks `word` up in every dictionary read.
pub fn lookup(word: &str) -> Vec<Entry> {
    dictionaries().map(|d| lookup_in(&d, word)).unwrap_or_default()
}

/// The text shown for `entries` (from `lookup`): each dictionary's definition, under its name
/// when there are several dictionaries.
pub fn display_text(entries: &[Entry]) -> String {
    let several = entries.iter().any(|e| e.dictionary != entries[0].dictionary);
    let mut text = String::new();
    for (i, e) in entries.iter().enumerate() {
        if i > 0 {
            text += "\n\n";
        }
        if several && (i == 0 || entries[i - 1].dictionary != e.dictionary) {
            text += &format!("— {} —\n", e.dictionary);
        }
        text += &e.definition;
    }
    text
}

/// The meaning for a flashcard's back: the start of the first definition, a few lines.
pub fn card_meaning(entry: &Entry) -> String {
    const MAX_LINES: usize = 6;
    const MAX_CHARS: usize = 400;
    let mut out = String::new();
    for line in entry.definition.lines().map(str::trim).filter(|l| !l.is_empty()).take(MAX_LINES) {
        // A line that only repeats the headword or the pronunciation (the first one may be
        // long: EVE's gives the UK and US ones, the level and how common the word is).
        let bare = line.trim_matches(|c: char| !c.is_alphanumeric());
        if bare.eq_ignore_ascii_case(&entry.word) ||
           entry.ipa.as_deref().is_some_and(|ipa| line.contains(ipa.trim_matches('/'))) && (line.len() < 60 || out.is_empty()) {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out += line;
        if out.chars().count() >= MAX_CHARS {
            let cut: String = out.chars().take(MAX_CHARS).collect();
            return format!("{}…", cut.trim_end());
        }
    }
    out
}

#[cfg(test)]
pub mod fixture {
    //! A small dictionary written for the tests, plain and dictzipped.

    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use flate2::{Compress, Compression, FlushCompress};

    /// (headword, data): sorted as StarDict sorts them.
    pub fn words() -> Vec<(&'static str, Vec<u8>)> {
        let mut words = vec![
            ("apple", b"tr\xc3\xa6p\xc9\x99l\0ma round fruit".to_vec()),
            ("Apple", b"t\0ma company".to_vec()),
            ("run", "t/rʌn/\0mto move fast on foot\nto manage (a business)".as_bytes().to_vec()),
            ("ubiquitous", b"hfound <b>everywhere</b><br>&quot;phones are ubiquitous&quot;".to_vec()),
            ("zebra", b"man animal with stripes".to_vec()),
        ];
        words.sort_by(|a, b| super::ascii_casecmp(a.0.as_bytes(), b.0.as_bytes()).then(a.0.cmp(b.0)));
        words
    }

    /// Writes the dictionary `name` into `dir`; `chunk_len` > 0 makes its `.dict.dz` with
    /// chunks that long.
    pub fn write(dir: &Path, name: &str, chunk_len: usize) {
        fs::create_dir_all(dir).unwrap();
        let mut dict = Vec::new();
        let mut idx = Vec::new();
        let words = words();
        for (word, data) in &words {
            idx.extend_from_slice(word.as_bytes());
            idx.push(0);
            idx.extend_from_slice(&(dict.len() as u32).to_be_bytes());
            idx.extend_from_slice(&(data.len() as u32).to_be_bytes());
            dict.extend_from_slice(data);
        }
        // "ran" → run, "Apples" → apple.
        let pos = |w: &str| words.iter().position(|(x, _)| *x == w).unwrap() as u32;
        let mut syn_words = vec![("Apples", pos("apple")), ("ran", pos("run"))];
        syn_words.sort_by(|a, b| super::ascii_casecmp(a.0.as_bytes(), b.0.as_bytes()));
        let mut syn = Vec::new();
        for (w, n) in syn_words {
            syn.extend_from_slice(w.as_bytes());
            syn.push(0);
            syn.extend_from_slice(&n.to_be_bytes());
        }
        fs::write(dir.join(format!("{}.ifo", name)), format!(
            "StarDict's dict ifo file\nversion=2.4.2\nwordcount={}\nsynwordcount=2\nidxfilesize={}\nbookname=Test {}\n",
            words.len(), idx.len(), name)).unwrap();
        fs::write(dir.join(format!("{}.idx", name)), &idx).unwrap();
        fs::write(dir.join(format!("{}.syn", name)), &syn).unwrap();
        if chunk_len == 0 {
            fs::write(dir.join(format!("{}.dict", name)), &dict).unwrap();
            return;
        }
        // dictzip: raw deflate, a full flush after every chunk, the chunk table in "RA".
        let mut compressed = Vec::new();
        let mut sizes = Vec::new();
        let mut compress = Compress::new(Compression::default(), false);
        for chunk in dict.chunks(chunk_len) {
            let mut out = Vec::with_capacity(chunk.len() * 2 + 64);
            let before = compress.total_out();
            compress.compress_vec(chunk, &mut out, FlushCompress::Full).unwrap();
            assert_eq!(compress.total_out() - before, out.len() as u64);
            sizes.push(out.len() as u16);
            compressed.extend_from_slice(&out);
        }
        let mut tail = Vec::with_capacity(64);
        compress.compress_vec(&[], &mut tail, FlushCompress::Finish).unwrap();
        compressed.extend_from_slice(&tail);
        let mut ra = Vec::new();
        ra.extend_from_slice(&1u16.to_le_bytes());
        ra.extend_from_slice(&(chunk_len as u16).to_le_bytes());
        ra.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        for s in &sizes {
            ra.extend_from_slice(&s.to_le_bytes());
        }
        let mut extra = b"RA".to_vec();
        extra.extend_from_slice(&(ra.len() as u16).to_le_bytes());
        extra.extend_from_slice(&ra);
        let mut file = fs::File::create(dir.join(format!("{}.dict.dz", name))).unwrap();
        file.write_all(&[0x1f, 0x8b, 8, 4, 0, 0, 0, 0, 2, 3]).unwrap();
        file.write_all(&(extra.len() as u16).to_le_bytes()).unwrap();
        file.write_all(&extra).unwrap();
        file.write_all(&compressed).unwrap();
        let crc = { let mut h = flate2::Crc::new(); h.update(&dict); h.sum() };
        file.write_all(&crc.to_le_bytes()).unwrap();
        file.write_all(&(dict.len() as u32).to_le_bytes()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titos-dict-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn check(dict: &Dictionary) {
        assert_eq!(dict.len(), 5);
        let run = dict.lookup_exact("run");
        assert_eq!(run.len(), 1);
        assert_eq!(run[0].ipa.as_deref(), Some("/rʌn/"));
        assert_eq!(run[0].definition, "to move fast on foot\nto manage (a business)");
        // Exact case first, then the others.
        let apple: Vec<String> = dict.lookup_exact("Apple").into_iter().map(|e| e.definition).collect();
        assert_eq!(apple, ["a company", "a round fruit"]);
        let apple = dict.lookup_exact("apple");
        assert_eq!(apple[0].definition, "a round fruit");
        assert_eq!(apple[0].ipa.as_deref(), Some("/ræpəl/"));
        // HTML.
        assert_eq!(dict.lookup_exact("UBIQUITOUS")[0].definition, "found everywhere\n\"phones are ubiquitous\"");
        // The .syn.
        assert_eq!(dict.lookup_exact("ran")[0].word, "run");
        assert!(dict.lookup_exact("walk").is_empty());
        assert_eq!(dict.lookup_exact("zebra")[0].definition, "an animal with stripes");
    }

    #[test]
    fn index_size_is_capped() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&[0; 3000]).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(inflate_within(&gz, 3000).unwrap().len(), 3000);
        assert!(inflate_within(&gz, 2999).is_err());
        // Several gzip members count together.
        assert!(inflate_within(&[&gz[..], &gz[..]].concat(), 5000).is_err());
    }

    #[test]
    fn reads_plain_and_dictzip() {
        let dir = temp_dir("formats");
        fixture::write(&dir.join("plain"), "plain", 0);
        fixture::write(&dir.join("dz"), "dz", 7);
        let plain = Dictionary::open(&dir.join("plain/plain.ifo")).unwrap();
        assert_eq!(plain.name, "Test plain");
        check(&plain);
        let dz = Dictionary::open(&dir.join("dz/dz.ifo")).unwrap();
        assert!(matches!(dz.data, DictData::Chunked { chunk_len: 7, .. }));
        check(&dz);
        let all = open_all(&dir);
        assert_eq!(all.len(), 2);
        // Both dictionaries answer; inflections found.
        let entries = lookup_in(&all, "Running,");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].word, "run");
        assert_eq!(entries[0].dictionary, "Test dz");
        assert!(display_text(&entries).starts_with("— Test dz —\nto move fast"));
        assert_eq!(lookup_in(&all, "zebras")[0].word, "zebra");
        assert!(lookup_in(&all, "qwerty").is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// An `.idx` of `(word, offset, size)`, with 64-bit offsets or not.
    fn write_idx(path: &Path, entries: &[(&str, u64, u32)], bits_64: bool) {
        let mut idx = Vec::new();
        for (word, offset, size) in entries {
            idx.extend_from_slice(word.as_bytes());
            idx.push(0);
            if bits_64 {
                idx.extend_from_slice(&offset.to_be_bytes());
            } else {
                idx.extend_from_slice(&(*offset as u32).to_be_bytes());
            }
            idx.extend_from_slice(&size.to_be_bytes());
        }
        fs::write(path, idx).unwrap();
    }

    #[test]
    fn corrupt_offsets_are_refused() {
        // Near 4 GB, the end wraps around in 32-bit arithmetic.
        assert_eq!(chunk_span(0xFFFF_FFF0, 0x20, 7, 3), None);
        assert_eq!(chunk_span(u64::MAX - 2, 0x20, 7, 3), None);
        assert_eq!(chunk_span(1 << 33, 4, 7, 3), None);
        assert_eq!(chunk_span(0, 4, 0, 3), None);
        assert_eq!(chunk_span(5, 4, 7, 3), Some((0, 1)));
        assert_eq!(chunk_span(14, 7, 7, 3), Some((2, 2)));
        assert_eq!(chunk_span(15, 7, 7, 3), None);

        let dir = temp_dir("corrupt");
        fixture::write(&dir.join("dz"), "dz", 7);
        fixture::write(&dir.join("plain"), "plain", 0);
        let words = fixture::words();
        let zebra = words.iter().take_while(|(w, _)| *w != "zebra").map(|(_, d)| d.len() as u64).sum::<u64>();
        let entries = [("apple", 0xFFFF_FFF0, 0x20), ("run", 0xFFFF_FFFF, 0xFFFF_FFFF), ("zebra", zebra, 23)];
        for name in ["dz", "plain"] {
            write_idx(&dir.join(format!("{name}/{name}.idx")), &entries, false);
            let dict = Dictionary::open(&dir.join(format!("{name}/{name}.ifo"))).unwrap();
            assert!(dict.lookup_exact("apple").is_empty(), "{name}");
            assert!(dict.lookup_exact("run").is_empty(), "{name}");
            assert_eq!(dict.lookup_exact("zebra")[0].definition, "an animal with stripes", "{name}");
        }

        // 64-bit offsets: one past 4 GB isn't read as its low 32 bits (0, "apple").
        let ifo = dir.join("dz/dz.ifo");
        let info = fs::read_to_string(&ifo).unwrap() + "idxoffsetbits=64\n";
        fs::write(&ifo, info).unwrap();
        write_idx(&dir.join("dz/dz.idx"), &[("apple", 1 << 32, 20), ("zebra", zebra, 23)], true);
        let dict = Dictionary::open(&ifo).unwrap();
        assert!(dict.lookup_exact("apple").is_empty());
        assert_eq!(dict.lookup_exact("zebra")[0].definition, "an animal with stripes");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn big_plain_gzip_is_refused() {
        use std::io::Write;
        let dir = temp_dir("gz");
        fixture::write(&dir, "small", 0);
        let gz = |path: &Path, data: &[u8]| {
            let mut e = flate2::write::GzEncoder::new(File::create(path).unwrap(), flate2::Compression::fast());
            e.write_all(data).unwrap();
            e.finish().unwrap();
        };
        // A small one is read whole.
        let dict = fs::read(dir.join("small.dict")).unwrap();
        fs::remove_file(dir.join("small.dict")).unwrap();
        gz(&dir.join("small.dict.gz"), &dict);
        let small = Dictionary::open(&dir.join("small.ifo")).unwrap();
        assert!(matches!(small.data, DictData::Whole(_)));
        check(&small);
        // A big one (zeros compress well) isn't.
        gz(&dir.join("small.dict.gz"), &vec![0; MAX_WHOLE_BYTES as usize + 1]);
        let err = Dictionary::open(&dir.join("small.ifo")).err().unwrap();
        assert!(format!("{:#}", err).contains("dictzip"), "{:#}", err);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn same_type_sequence() {
        assert_eq!(parse_fields("/rʌn/\0to run".as_bytes(), Some("tm")),
                   (Some("/rʌn/".to_string()), "to run".to_string()));
        assert_eq!(parse_fields(b"<i>n.</i> a test", Some("h")), (None, "n. a test".to_string()));
        // A pronunciation in the text.
        assert_eq!(parse_fields("run [rʌn]\nv. to move".as_bytes(), Some("m")).0, Some("/rʌn/".to_string()));
        assert_eq!(parse_fields(b"see [1] above", Some("m")).0, None);
    }

    #[test]
    fn inflections() {
        let c = candidates("Running");
        assert!(c.starts_with(&["Running".to_string(), "running".to_string()]));
        assert!(c.contains(&"run".to_string()));
        assert!(candidates("studies").contains(&"study".to_string()));
        assert!(candidates("hoped").contains(&"hope".to_string()));
        assert!(candidates("stopped").contains(&"stop".to_string()));
        assert!(candidates("bigger").contains(&"big".to_string()));
        assert!(candidates("quickly").contains(&"quick".to_string()));
        assert!(candidates("dog’s").contains(&"dog".to_string()));
        assert!(!candidates("falling").contains(&"fal".to_string()));
    }

    #[test]
    fn entities() {
        assert_eq!(html_to_text("a&amp;b &#233; &#x41; &bogus; <p>x</p>"), "a&b é A &bogus; \nx\n");
        // Words kept apart by CSS only.
        assert_eq!(html_to_text("<div><span style=\"display:inline-block;width:.9em\">•</span><span>đàn hồi</span></div>\
                                 <div><i>adj</i><span style=\"margin-left:.6em\"><i>comp.</i> more</span>x</div>"),
                   "• đàn hồi\nadj comp. more x\n");
    }

    #[test]
    fn card_meaning_skips_the_headword() {
        let entry = Entry { word: "run".into(), ipa: Some("/rʌn/".into()),
                            definition: "run /rʌn/\nv. to move fast".into(), dictionary: "d".into() };
        assert_eq!(card_meaning(&entry), "v. to move fast");
    }
}
