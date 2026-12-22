// Titos: keep the book that is being read laid out, so that opening it doesn't block
// the UI. Laying out a large EPUB chapter takes ~2 s on the Kindle's Cortex-A7.
//
// - When the home screen shows up, the book to continue is opened and laid out in a
//   background thread (`prepare_in_background`).
// - When a reader closes, it hands its document back (`put`).
// - `Reader::new` takes the document if it was prepared for the same file and the
//   same layout settings (`take`). If the background thread is still working, it
//   waits for it instead of starting over.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use crate::device::CURRENT_DEVICE;
use crate::metadata::{ReaderInfo, TEXT_WEIGHTS};
use crate::settings::{Settings, font_search_path};
use crate::document::LayoutConfig;
use crate::document::book::{self, Book};

/// Everything that changes the layout of a document (the engine's `LayoutConfig`).
pub type LayoutSettings = LayoutConfig;

/// The layout of a book: its own reading settings (`reader`) over the reader's defaults.
pub fn layout_settings(reader: Option<&ReaderInfo>, settings: &Settings, dims: (u32, u32)) -> LayoutConfig {
    let rs = &settings.reader;
    let font_family = reader.and_then(|r| r.font_family.clone()).unwrap_or_else(|| rs.font_family.clone());
    LayoutConfig {
        width: dims.0,
        height: dims.1,
        dpi: CURRENT_DEVICE.dpi,
        font_size: reader.and_then(|r| r.font_size).unwrap_or(rs.font_size),
        margin_width: reader.and_then(|r| r.margin_width).unwrap_or(rs.margin_width),
        font_path: font_search_path(&font_family, &rs.font_path).to_string(),
        font_family,
        line_height: reader.and_then(|r| r.line_height).unwrap_or(rs.line_height),
        text_align: reader.and_then(|r| r.text_align).unwrap_or(rs.text_align),
        hyphen_penalty: rs.paragraph_breaker.hyphen_penalty,
        stretch_tolerance: rs.paragraph_breaker.stretch_tolerance,
        ignore_document_css: rs.ignore_document_css,
        embolden: reader.and_then(|r| r.text_weight)
                        .and_then(|w| TEXT_WEIGHTS.get(w))
                        .map_or(0.0, |w| w.1),
    }
}

pub struct Prepared {
    pub path: PathBuf,
    pub settings: LayoutSettings,
    pub doc: Box<dyn Book>,
}

/// Run on the preparing thread with the document, once it's laid out.
pub type Inspect = Box<dyn FnOnce(&mut dyn Book) + Send>;

/// Shared between the UI thread and the preparing threads. The UI thread never waits for
/// a preparation, except `take` for the book being prepared: then waiting is quicker than
/// opening it again.
#[derive(Clone, Default)]
pub struct PreparedSlot(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    done: Condvar,
    // Held by the preparing thread while it works: one book at a time.
    work: Mutex<()>,
}

#[derive(Default)]
struct State {
    prepared: Option<Prepared>,
    // The last book asked for, and its ticket.
    requested: Option<(PathBuf, LayoutSettings)>,
    requested_ticket: u64,
    // The last ticket whose preparation is over (done, superseded or failed).
    done_ticket: u64,
}

impl State {
    fn is_requested(&self, path: &Path, settings: &LayoutSettings) -> bool {
        self.requested.as_ref().is_some_and(|(p, s)| p == path && s == settings)
    }
}

// Marks a ticket as over when the preparing thread ends, even if it panics.
struct Over<'a>(&'a Shared, u64);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.done_ticket = state.done_ticket.max(self.1);
        self.0.done.notify_all();
    }
}

impl PreparedSlot {
    /// Opens and lays out `path` in a background thread, up to `current_page`.
    ///
    /// `inspect` is run on that thread with the document laid out, before it's kept: what
    /// Home shows of the book (its chapter, the first words of its page) is read from the one
    /// document, not from a second one opened for it. With `inspect` the document is looked at
    /// even when it's already there (a reader that closed handed it back).
    pub fn prepare_in_background(&self, path: PathBuf, settings: LayoutSettings, current_page: usize,
                                 inspect: Option<Inspect>) {
        let ticket = {
            let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if inspect.is_none() && state.is_requested(&path, &settings) {
                return;
            }
            state.requested = Some((path.clone(), settings.clone()));
            state.requested_ticket += 1;
            state.requested_ticket
        };
        let shared = self.0.clone();
        thread::spawn(move || {
            let _work = shared.work.lock().unwrap_or_else(|e| e.into_inner());
            let _over = Over(&shared, ticket);
            let ready = {
                let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                // Asked again since (the thread of that request does it), or another book.
                if state.requested_ticket != ticket {
                    return;
                }
                if state.prepared.as_ref().is_some_and(|p| p.path == path && p.settings == settings) {
                    if inspect.is_none() {
                        return;
                    }
                    // Out of the slot while it's looked at: `take` waits for this ticket.
                    state.prepared.take().map(|p| p.doc)
                } else {
                    // The memory of the previous book first.
                    state.prepared = None;
                    None
                }
            };
            let doc = ready.or_else(|| {
                book::open(&path).map(|mut doc| {
                    doc.set_layout(&settings);
                    doc.page_at(0);
                    doc.page_at(current_page);
                    doc
                })
            });
            if let Some(mut doc) = doc {
                if let Some(inspect) = inspect {
                    inspect(doc.as_mut());
                }
                let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                // Still the book that's wanted (asked again meanwhile, perhaps: that request
                // finds it here).
                if state.is_requested(&path, &settings) {
                    state.prepared = Some(Prepared { path, settings, doc });
                }
            } else {
                // It can be asked for again.
                let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.requested_ticket == ticket {
                    state.requested = None;
                }
            }
        });
    }

    /// The prepared document of `path`, if its layout settings match. Waits for it when
    /// it's being prepared.
    pub fn take(&self, path: &Path, settings: &LayoutSettings) -> Option<Box<dyn Book>> {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.is_requested(path, settings) {
            while state.done_ticket < state.requested_ticket {
                state = self.0.done.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        }
        if state.prepared.as_ref().is_some_and(|p| p.path == path && &p.settings == settings) {
            // Taken: asking for it again prepares it again.
            state.requested = None;
            state.prepared.take().map(|p| p.doc)
        } else {
            None
        }
    }

    /// Keeps a document for later (a reader that closes), unless a book is being prepared.
    pub fn put(&self, path: PathBuf, settings: LayoutSettings, doc: Box<dyn Book>) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.done_ticket < state.requested_ticket {
            return;
        }
        state.requested = Some((path.clone(), settings.clone()));
        state.requested_ticket += 1;
        state.done_ticket = state.requested_ticket;
        state.prepared = Some(Prepared { path, settings, doc });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn asking_never_waits() {
        let slot = PreparedSlot::default();
        // Holding the work lock stands for a long preparation.
        let busy = slot.0.work.lock().unwrap();
        let t = Instant::now();
        slot.prepare_in_background(PathBuf::from("/nonexistent/a.epub"), LayoutSettings::default(), 0, None);
        slot.prepare_in_background(PathBuf::from("/nonexistent/b.epub"), LayoutSettings::default(), 0, None);
        assert!(t.elapsed() < Duration::from_millis(100));
        // Not the book being prepared: no waiting either.
        assert!(slot.take(Path::new("/nonexistent/c.epub"), &LayoutSettings::default()).is_none());
        drop(busy);
        // The one being prepared: waits for it (it can't be opened).
        assert!(slot.take(Path::new("/nonexistent/b.epub"), &LayoutSettings::default()).is_none());
    }

    #[test]
    fn a_book_that_cant_be_opened_isnt_inspected() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let slot = PreparedSlot::default();
        let seen = Arc::new(AtomicBool::new(false));
        let path = PathBuf::from("/nonexistent/a.epub");
        // Twice: the second request isn't dropped as a repeat of the first, and ends too.
        for _ in 0..2 {
            let seen = seen.clone();
            slot.prepare_in_background(path.clone(), LayoutSettings::default(), 0,
                                       Some(Box::new(move |_| seen.store(true, Ordering::SeqCst))));
        }
        assert!(slot.take(&path, &LayoutSettings::default()).is_none());
        let t = Instant::now();
        loop {
            let state = slot.0.state.lock().unwrap();
            if state.done_ticket == state.requested_ticket {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "a request never ended");
            drop(state);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!seen.load(Ordering::SeqCst));
    }
}
