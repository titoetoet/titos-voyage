//! Titos: what a tap does to the reader's selection, as decided (2026-12-12).
//!
//! A selection runs from its first word, its *start* (gốc), to its last one, its *end*,
//! in the book's order, whichever way it was made (a drag up leaves the word the finger
//! stopped on as its start). A tap on a word:
//!
//! - on its start: drops it (a single word is its own start);
//! - after its end: stretches it to that word;
//! - before its start: it becomes the words from that word to the old start, which is then
//!   its end (what was after the old start is let go), the tapped word its new start;
//! - inside it: shrinks it to the words from its start to that one;
//! - on its end: leaves it as it is.
//!
//! A tap off the words drops it, but on a line's blank, after its last word or before its
//! first (a short line, an indent), the tap is on that word (`line_word`), as on a computer.

use crate::document::book::Pos;
use crate::geom::{Point, Rectangle};

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Tap {
    Drop,
    Keep,
    Set([Pos; 2]),
}

/// What a tap on the word at `pos` does to the selection `[start, end]`.
pub fn tap(sel: [Pos; 2], pos: Pos) -> Tap {
    let [start, end] = sel;
    if pos == start {
        Tap::Drop
    } else if pos == end {
        Tap::Keep
    } else if pos > end {
        Tap::Set([start, pos])
    } else if pos < start {
        Tap::Set([pos, start])
    } else {
        Tap::Set([start, pos])
    }
}

/// The word a tap at `pt` off the words is on, if it's on a line's blank: the line's last
/// word if `pt` is after it, its first if before it, `pt` within the words' column (the
/// leftmost and rightmost words of `words`, a page's). `None` in the margins, between
/// paragraphs, between lines.
pub fn line_word(pt: Point, words: &[(Rectangle, Pos)]) -> Option<Pos> {
    let left = words.iter().map(|(r, _)| r.min.x).min()?;
    let right = words.iter().map(|(r, _)| r.max.x).max()?;
    if pt.x < left || pt.x > right {
        return None;
    }
    let line = words.iter().filter(|(r, _)| r.min.y <= pt.y && pt.y < r.max.y);
    let (mut first, mut last): (Option<&(Rectangle, Pos)>, Option<&(Rectangle, Pos)>) = (None, None);
    for w in line {
        if first.is_none_or(|f| w.0.min.x < f.0.min.x) {
            first = Some(w);
        }
        if last.is_none_or(|l| w.0.max.x > l.0.max.x) {
            last = Some(w);
        }
    }
    let (first, last) = (first?, last?);
    if pt.x >= last.0.max.x {
        Some(last.1)
    } else if pt.x <= first.0.min.x {
        Some(first.1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rect;

    #[test]
    fn a_single_word() {
        assert_eq!(tap([10, 10], 10), Tap::Drop);
        assert_eq!(tap([10, 10], 20), Tap::Set([10, 20]));
        assert_eq!(tap([10, 10], 3), Tap::Set([3, 10]));
    }

    #[test]
    fn after_the_end_stretches() {
        assert_eq!(tap([10, 20], 30), Tap::Set([10, 30]));
    }

    #[test]
    fn before_the_start_turns_on_it() {
        // 1..2 then 3 above 1: 3..1, 3 the new start; then 4 below 1 stretches from 3.
        assert_eq!(tap([10, 20], 5), Tap::Set([5, 10]));
        assert_eq!(tap([5, 10], 15), Tap::Set([5, 15]));
        assert_eq!(tap([5, 15], 5), Tap::Drop);
    }

    #[test]
    fn inside_shrinks_from_the_start() {
        assert_eq!(tap([10, 30], 20), Tap::Set([10, 20]));
    }

    #[test]
    fn the_start_drops_the_end_keeps() {
        assert_eq!(tap([10, 30], 10), Tap::Drop);
        assert_eq!(tap([10, 30], 30), Tap::Keep);
    }

    fn page() -> Vec<(Rectangle, Pos)> {
        vec![
            // A full line, then a short one, then an indented one after a gap.
            (rect![100, 100, 300, 130], 1), (rect![320, 100, 500, 130], 2), (rect![520, 100, 900, 130], 3),
            (rect![100, 140, 300, 170], 4), (rect![320, 140, 400, 170], 5),
            (rect![200, 220, 400, 250], 6), (rect![420, 220, 900, 250], 7),
        ]
    }

    #[test]
    fn a_short_line_s_blank_is_its_last_word() {
        assert_eq!(line_word(Point::new(700, 155), &page()), Some(5));
    }

    #[test]
    fn an_indent_is_the_line_s_first_word() {
        assert_eq!(line_word(Point::new(150, 235), &page()), Some(6));
    }

    #[test]
    fn margins_and_gaps_are_off_the_words() {
        assert_eq!(line_word(Point::new(50, 155), &page()), None);
        assert_eq!(line_word(Point::new(950, 155), &page()), None);
        assert_eq!(line_word(Point::new(500, 195), &page()), None);
        assert_eq!(line_word(Point::new(310, 115), &page()), None);
    }
}
