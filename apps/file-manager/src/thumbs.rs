//! Covers and details read in the background: an EPUB's cover, title and author, an
//! image scaled down and its size. One worker thread, newest request first; when one
//! is ready the main loop gets `Event::Thumbnail(path)`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use ui::device::CURRENT_DEVICE;
use rbook::Epub;
use ui::image::Image;
use ui::framebuffer::Pixmap;
use ui::fxhash::FxHashMap;
use ui::view::{Event, Hub};
use crate::fs::Kind;

#[derive(Default, Clone)]
pub struct Meta {
    pub cover: Option<Pixmap>,
    pub title: Option<String>,
    pub author: Option<String>,
    /// Images: width and height in pixels.
    pub dims: Option<(u32, u32)>,
}

enum Slot {
    Pending,
    Ready(Meta),
}

type Key = (PathBuf, u32, u32);

#[derive(Default)]
struct Shared {
    slots: FxHashMap<Key, Slot>,
    queue: VecDeque<(Key, Kind)>,
}

pub struct Thumbs {
    shared: Arc<(Mutex<Shared>, Condvar)>,
}

// Covers kept in memory (a 340×460 gray cover is ~150 KB).
const MAX_SLOTS: usize = 80;

impl Thumbs {
    pub fn new(hub: Hub) -> Thumbs {
        let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let worker = shared.clone();
        thread::spawn(move || loop {
            let (key, kind) = {
                let (lock, cvar) = &*worker;
                let mut s = lock.lock().unwrap();
                loop {
                    if let Some(job) = s.queue.pop_back() {
                        break job;
                    }
                    s = cvar.wait(s).unwrap();
                }
            };
            let meta = read(&key.0, kind, key.1, key.2);
            worker.0.lock().unwrap().slots.insert(key.clone(), Slot::Ready(meta));
            if hub.send(Event::Thumbnail(key.0)).is_err() {
                break;
            }
        });
        Thumbs { shared }
    }

    /// Whether files of this kind have something to read.
    pub fn applies(kind: Kind, path: &Path) -> bool {
        kind == Kind::Image || (kind == Kind::Book && crate::fs::extension(path) == "epub")
    }

    /// The details of `path` with a cover at most `w`×`h`: `None` while they're read
    /// (asked for here, the first time).
    pub fn get(&self, path: &Path, kind: Kind, w: u32, h: u32) -> Option<Meta> {
        if !Thumbs::applies(kind, path) {
            return Some(Meta::default());
        }
        let key = (path.to_path_buf(), w, h);
        let (lock, cvar) = &*self.shared;
        let mut s = lock.lock().unwrap();
        match s.slots.get(&key) {
            Some(Slot::Ready(meta)) => Some(meta.clone()),
            Some(Slot::Pending) => None,
            None => {
                if s.slots.len() >= MAX_SLOTS {
                    s.slots.retain(|_, slot| matches!(slot, Slot::Pending));
                }
                s.slots.insert(key.clone(), Slot::Pending);
                s.queue.push_back((key, kind));
                cvar.notify_one();
                None
            },
        }
    }

    /// Read again (the file was renamed, moved…).
    pub fn forget(&self, path: &Path) {
        let mut s = self.shared.0.lock().unwrap();
        s.slots.retain(|k, slot| k.0 != path || matches!(slot, Slot::Pending));
    }
}

fn read(path: &Path, kind: Kind, w: u32, h: u32) -> Meta {
    let samples = CURRENT_DEVICE.color_samples();
    let mut meta = Meta::default();
    match kind {
        Kind::Image => {
            if let Some(img) = Image::open(path) {
                let (iw, ih) = img.dims();
                meta.dims = Some((iw.round() as u32, ih.round() as u32));
                let scale = (w as f32 / iw).min(h as f32 / ih).min(1.0);
                meta.cover = img.pixmap(scale, samples);
            }
        },
        Kind::Book => match Epub::options().skip_toc(true).skip_spine(true).open(path) {
            Ok(epub) => {
                let md = epub.metadata();
                meta.title = md.title().map(|t| t.value().to_string()).filter(|t| !t.trim().is_empty());
                let author = md.creators().map(|c| c.value().to_string()).collect::<Vec<_>>().join(", ");
                meta.author = Some(author).filter(|a| !a.trim().is_empty());
                // Only the cover image the EPUB names: rendering its first page would need
                // Titos' fonts and its layout engine.
                meta.cover = epub.manifest().cover_image().and_then(|entry| {
                    let name = entry.href().decode().into_owned();
                    let bytes = entry.read_bytes().ok()?;
                    let img = Image::from_memory(&name, &bytes)?;
                    let (iw, ih) = img.dims();
                    img.pixmap((w as f32 / iw).min(h as f32 / ih), samples)
                });
            },
            Err(e) => eprintln!("{}: {}.", path.display(), e),
        },
        _ => (),
    }
    meta
}
