//! Text model of the editor: the text, the cursor (byte index), the selection, Telex and
//! the undo history. Laying it out is `rich`'s job.

use std::ops::Range;
use std::time::{Duration, Instant};
use ui::telex;

// The undo steps kept.
const HISTORY: usize = 200;
// Typing (or deleting) goes in one undo step until it stops this long.
const GROUP_PAUSE: Duration = Duration::from_millis(1500);

/// What an edit does, for grouping the undo steps: letters typed one after the other are
/// undone together, as are deletions; any other edit is a step of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Type,
    Delete,
    Other,
}

pub struct Editor {
    pub text: String,
    pub cursor: usize,
    /// The other end of the selection (the cursor is one end): `None`, no selection.
    pub anchor: Option<usize>,
    pub telex: bool,
    pub dirty: bool,
    // (text, cursor) before each undo step, and the steps undone.
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    // The last step: its kind, when, and where the cursor was left, to group with it.
    last: Option<(EditKind, Instant, usize)>,
}

impl Editor {
    pub fn new(text: String, telex: bool) -> Editor {
        let cursor = text.len();
        Editor { text, cursor, anchor: None, telex, dirty: false, undo: Vec::new(), redo: Vec::new(), last: None }
    }

    /// Runs `f`, an edit of the text, as an undo step (or a part of the last one, for
    /// letters typed in a row). The selection is dropped.
    pub fn edit(&mut self, kind: EditKind, f: impl FnOnce(&mut Editor)) {
        let before = (self.text.clone(), self.cursor);
        f(self);
        self.anchor = None;
        if self.text == before.0 {
            return;
        }
        let now = Instant::now();
        let grouped = kind != EditKind::Other && self.last.is_some_and(|(k, t, c)| {
            k == kind && now.duration_since(t) < GROUP_PAUSE && c == before.1
        });
        if !grouped {
            self.undo.push(before);
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some((kind, now, self.cursor));
        self.dirty = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some((text, cursor)) = self.undo.pop() else { return false };
        self.redo.push((std::mem::replace(&mut self.text, text), self.cursor));
        self.cursor = cursor.min(self.text.len());
        self.after_history();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((text, cursor)) = self.redo.pop() else { return false };
        self.undo.push((std::mem::replace(&mut self.text, text), self.cursor));
        self.cursor = cursor.min(self.text.len());
        self.after_history();
        true
    }

    fn after_history(&mut self) {
        while !self.text.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        self.anchor = None;
        self.last = None;
        self.dirty = true;
    }

    /// The selected bytes, when some are.
    pub fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|r| &self.text[r])
    }

    /// Deletes the selection (not as an undo step of its own: call it in `edit`).
    pub fn delete_selection(&mut self) -> bool {
        let Some(r) = self.selection() else { return false };
        self.text.replace_range(r.clone(), "");
        self.cursor = r.start;
        self.anchor = None;
        true
    }

    /// `s` as it is (no Telex) in place of the selection, or at the cursor.
    pub fn insert_str(&mut self, s: &str) {
        self.delete_selection();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
    }

    /// Selects the word around byte `index`, or puts the cursor there when it's not in one.
    pub fn select_word(&mut self, index: usize) {
        match self.word_at(index) {
            Some(r) => {
                self.anchor = Some(r.start);
                self.cursor = r.end;
            },
            None => {
                self.anchor = None;
                self.cursor = index;
            },
        }
    }

    /// The word around byte `index`: letters, digits and `_`, with `'`, `’` and `-` inside.
    pub fn word_at(&self, index: usize) -> Option<Range<usize>> {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let inner = |c: char| word(c) || c == '\'' || c == '’' || c == '-';
        let mut start = index;
        for (i, c) in self.text[..index].char_indices().rev() {
            if !inner(c) {
                break;
            }
            start = i;
        }
        let mut end = index;
        for (i, c) in self.text[index..].char_indices() {
            if !inner(c) {
                break;
            }
            end = index + i + c.len_utf8();
        }
        // Not ending on an apostrophe or a hyphen.
        while let Some(c) = self.text[start..end].chars().next_back().filter(|&c| !word(c)) {
            end -= c.len_utf8();
        }
        while let Some(c) = self.text[start..end].chars().next().filter(|&c| !word(c)) {
            start += c.len_utf8();
        }
        (start < end).then_some(start..end)
    }

    pub fn insert(&mut self, c: char) {
        telex::insert(&mut self.text, &mut self.cursor, c, self.telex);
        self.dirty = true;
    }

    pub fn delete_backward(&mut self) {
        if let Some((i, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.text.replace_range(i..self.cursor, "");
            self.cursor = i;
            self.dirty = true;
        }
    }

    pub fn delete_forward(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.text.replace_range(self.cursor..self.cursor + c.len_utf8(), "");
            self.dirty = true;
        }
    }

    pub fn move_backward(&mut self) {
        if let Some((i, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = i;
        }
    }

    pub fn move_forward(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    /// The letters the cursor follows, for the keyboard's suggestions: none in the middle
    /// of a word, or with a selection.
    pub fn word(&self) -> &str {
        if self.selection().is_some() || self.text[self.cursor..].chars().next().is_some_and(char::is_alphabetic) {
            return "";
        }
        ui::kbd::word_before(&self.text, self.cursor)
    }

    /// A suggestion tapped: `word` and a space in place of [`Editor::word`] (no Telex).
    pub fn put_word(&mut self, word: &str) {
        ui::kbd::put_suggestion(&mut self.text, &mut self.cursor, word);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing() {
        let mut e = Editor::new(String::new(), true);
        for c in "Vieetj Nam".chars() {
            e.insert(c);
        }
        assert_eq!(e.text, "Việt Nam");
        e.move_backward();
        e.move_backward();
        e.move_backward();
        e.delete_backward();
        assert_eq!(e.text, "ViệtNam");
        assert_eq!(e.cursor, "Việt".len());
        e.delete_forward();
        assert_eq!(e.text, "Việtam");
    }

    #[test]
    fn undo_groups_typing() {
        let mut e = Editor::new("T\n".to_string(), false);
        for c in "ab".chars() {
            e.edit(EditKind::Type, |e| e.insert(c));
        }
        e.edit(EditKind::Other, |e| e.insert_str("!"));
        e.edit(EditKind::Delete, |e| e.delete_backward());
        e.edit(EditKind::Delete, |e| e.delete_backward());
        assert_eq!(e.text, "T\na");
        assert!(e.undo());
        assert_eq!((e.text.as_str(), e.cursor), ("T\nab!", 5));
        assert!(e.undo());
        assert_eq!(e.text, "T\nab");
        assert!(e.undo());
        assert_eq!((e.text.as_str(), e.cursor), ("T\n", 2));
        assert!(!e.undo());
        assert!(e.redo() && e.redo());
        assert_eq!(e.text, "T\nab!");
        // A new edit forgets what was undone.
        e.edit(EditKind::Type, |e| e.insert('c'));
        assert!(!e.can_redo());
        // Moving the cursor starts a new step.
        e.cursor = 2;
        e.edit(EditKind::Type, |e| e.insert('x'));
        e.undo();
        assert_eq!(e.text, "T\nab!c");
        // A step that changes nothing isn't one.
        e.cursor = e.text.len();
        e.edit(EditKind::Delete, |e| e.delete_forward());
        e.cursor = 0;
        e.edit(EditKind::Delete, |e| e.delete_backward());
        e.undo();
        assert_eq!(e.text, "T\nab!");
    }

    #[test]
    fn selection() {
        let mut e = Editor::new("T\nhello, l’été-là don't".to_string(), false);
        e.select_word(e.text.find("ll").unwrap());
        assert_eq!(e.selected_text(), Some("hello"));
        e.select_word(e.text.find("été").unwrap());
        assert_eq!(e.selected_text(), Some("l’été-là"));
        e.select_word(e.text.find("on").unwrap());
        assert_eq!(e.selected_text(), Some("don't"));
        e.select_word(e.text.find(", ").unwrap() + 1);
        assert_eq!((e.selection(), e.cursor), (None, e.text.find(", ").unwrap() + 1));
        e.select_word(e.text.find("ll").unwrap());
        e.edit(EditKind::Type, |e| { e.delete_selection(); e.insert('w'); });
        assert_eq!(e.text, "T\nw, l’été-là don't");
        e.select_all();
        e.edit(EditKind::Other, |e| e.insert_str("ddd"));
        assert_eq!((e.text.as_str(), e.anchor), ("ddd", None));
        e.undo();
        assert_eq!(e.text, "T\nw, l’été-là don't");
    }
}
