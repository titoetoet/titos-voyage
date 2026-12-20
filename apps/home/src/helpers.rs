use std::char;
use std::fmt;
use std::str::FromStr;
use std::time::SystemTime;
use std::num::ParseIntError;
use std::fs::{self, File, Metadata};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::Path;
use std::ops::{Deref, DerefMut};
use serde::{Serialize, Serializer, Deserialize, Deserializer};
use serde::de::{self, Visitor};
use walkdir::DirEntry;
use anyhow::{Error, Context};

pub use document::helpers::{decode_entities, Normalize, CHARACTER_ENTITIES};

pub use ui::text::fold;

pub fn load_json<T, P: AsRef<Path>>(path: P) -> Result<T, Error> where for<'a> T: Deserialize<'a> {
    let file = File::open(path.as_ref())
                    .with_context(|| format!("can't open file {}", path.as_ref().display()))?;
    let reader = BufReader::new(file);
    serde_json::from_reader(reader)
               .with_context(|| format!("can't parse JSON from {}", path.as_ref().display()))
               .map_err(Into::into)
}

/// Writes to a temporary file next to `path`, then renames it over `path`:
/// a failed write (full disk, crash) leaves the previous file intact.
pub fn save_json<T, P: AsRef<Path>>(data: &T, path: P) -> Result<(), Error> where T: Serialize {
    let path = path.as_ref();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{}.tmp", name));
    let result = write_json(data, &tmp).and_then(|_| {
        fs::rename(&tmp, path)
           .with_context(|| format!("can't rename {} to {}", tmp.display(), path.display()))
           .map_err(Into::into)
    });
    if result.is_err() {
        fs::remove_file(&tmp).ok();
    }
    result
}

fn write_json<T: Serialize>(data: &T, path: &Path) -> Result<(), Error> {
    let file = File::create(path)
                    .with_context(|| format!("can't create file {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, data)
               .with_context(|| format!("can't serialize to JSON file {}", path.display()))?;
    let file = writer.into_inner()
                     .map_err(|e| e.into_error())
                     .with_context(|| format!("can't write to file {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("can't sync file {}", path.display()))
        .map_err(Into::into)
}

pub fn load_toml<T, P: AsRef<Path>>(path: P) -> Result<T, Error> where for<'a> T: Deserialize<'a> {
    let s = fs::read_to_string(path.as_ref())
               .with_context(|| format!("can't read file {}", path.as_ref().display()))?;
    toml::from_str(&s)
         .with_context(|| format!("can't parse TOML content from {}", path.as_ref().display()))
         .map_err(Into::into)
}

/// Like `save_json`: through a temporary file, a failed write leaves the previous file intact.
pub fn save_toml<T, P: AsRef<Path>>(data: &T, path: P) -> Result<(), Error> where T: Serialize {
    let path = path.as_ref();
    let s = toml::to_string(data)
                 .context("can't convert to TOML format")?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{}.tmp", name));
    let result = write_synced(s.as_bytes(), &tmp).and_then(|_| {
        fs::rename(&tmp, path)
           .with_context(|| format!("can't rename {} to {}", tmp.display(), path.display()))
           .map_err(Into::into)
    });
    if result.is_err() {
        fs::remove_file(&tmp).ok();
    }
    result
}

fn write_synced(data: &[u8], path: &Path) -> Result<(), Error> {
    let mut file = File::create(path)
                        .with_context(|| format!("can't create file {}", path.display()))?;
    file.write_all(data)
        .with_context(|| format!("can't write to file {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("can't sync file {}", path.display()))
        .map_err(Into::into)
}

pub trait Fingerprint {
    fn fingerprint(&self, epoch: SystemTime) -> io::Result<Fp>;
}

impl Fingerprint for Metadata {
    fn fingerprint(&self, epoch: SystemTime) -> io::Result<Fp> {
        let m = self.modified()?.duration_since(epoch)
                    .map_or_else(|e| e.duration().as_secs(), |v| v.as_secs());
        Ok(Fp(m.rotate_left(32) ^ self.len()))
    }
}

#[derive(Debug, Copy, Clone, Hash, Eq, PartialEq)]
pub struct Fp(u64);

impl Deref for Fp {
    type Target = u64;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Fp {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl FromStr for Fp {
    type Err = ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        u64::from_str_radix(s, 16).map(Fp)
    }
}

impl fmt::Display for Fp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016X}", self.0)
    }
}

impl Serialize for Fp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

struct FpVisitor;

impl<'de> Visitor<'de> for FpVisitor {
    type Value = Fp;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Self::Value::from_str(value)
             .map_err(|e| E::custom(format!("can't parse fingerprint: {}", e)))
    }
}

impl<'de> Deserialize<'de> for Fp {
    fn deserialize<D>(deserializer: D) -> Result<Fp, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(FpVisitor)
    }
}

pub trait AsciiExtension {
    fn to_alphabetic_digit(self) -> Option<u32>;
}

impl AsciiExtension for char {
    fn to_alphabetic_digit(self) -> Option<u32> {
        if self.is_ascii_uppercase() {
            Some(self as u32 - 65)
        } else {
            None
        }
    }
}

pub mod datetime_format {
    use chrono::NaiveDateTime;
    use serde::{self, Deserialize, Serializer, Deserializer};

    pub const FORMAT: &str = "%Y-%m-%d %H:%M:%S";

    pub fn serialize<S>(date: &NaiveDateTime, serializer: S) -> Result<S::Ok, S::Error> where S: Serializer {
        let s = format!("{}", date.format(FORMAT));
        serializer.serialize_str(&s)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<NaiveDateTime, D::Error> where D: Deserializer<'de> {
        let s = String::deserialize(deserializer)?;
        NaiveDateTime::parse_from_str(&s, FORMAT)
                     .map_err(serde::de::Error::custom)
    }
}

pub trait IsHidden {
    fn is_hidden(&self) -> bool;
}

impl IsHidden for DirEntry {
    fn is_hidden(&self) -> bool {
        self.file_name()
             .to_str()
             .map_or(false, |s| s.starts_with('.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_entities() {
        assert_eq!(decode_entities("a &amp b"), "a &amp b");
        assert_eq!(decode_entities("a &zZz; b"), "a &zZz; b");
        assert_eq!(decode_entities("a &amp; b"), "a & b");
        assert_eq!(decode_entities("a &#x003E; b"), "a > b");
        assert_eq!(decode_entities("a &#38; b"), "a & b");
        assert_eq!(decode_entities("a &lt; b &gt; c"), "a < b > c");
    }

    #[test]
    fn save_toml_replaces_the_file_whole() {
        let dir = std::env::temp_dir().join(format!("titos-save-toml-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("titos.toml");
        let mut m = std::collections::BTreeMap::new();
        m.insert("a".to_string(), 1);
        save_toml(&m, &path).unwrap();
        m.insert("b".to_string(), 2);
        save_toml(&m, &path).unwrap();
        assert_eq!(load_toml::<std::collections::BTreeMap<String, i32>, _>(&path).unwrap(), m);
        // A directory in the temporary file's place: the write fails, the file stays.
        fs::create_dir_all(dir.join(".titos.toml.tmp/x")).unwrap();
        assert!(save_toml(&std::collections::BTreeMap::<String, i32>::new(), &path).is_err());
        assert_eq!(load_toml::<std::collections::BTreeMap<String, i32>, _>(&path).unwrap(), m);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_json_keeps_the_old_file_when_writing_fails() {
        struct Broken;
        impl Serialize for Broken {
            fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("broken"))
            }
        }
        let dir = std::env::temp_dir().join(format!("titos-save-json-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        save_json(&vec![1, 2], &path).unwrap();
        save_json(&vec![3], &path).unwrap();
        assert_eq!(load_json::<Vec<u8>, _>(&path).unwrap(), vec![3]);
        assert!(save_json(&Broken, &path).is_err());
        assert_eq!(load_json::<Vec<u8>, _>(&path).unwrap(), vec![3]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).ok();
    }
}
