//! A game of Sudoku: the puzzle (from rumenx-sudoku), its solution, what the player wrote
//! (digits and pencil notes), the undo history and the time played. Saved as plain text.

use std::fmt::Write as _;
use std::time::{Duration, Instant};
use rumenx_sudoku::{Board, Difficulty};

pub type Cells = [[u8; 9]; 9];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Easy,
    Medium,
    Hard,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Easy, Level::Medium, Level::Hard];

    pub fn label(self) -> &'static str {
        match self {
            Level::Easy => "Easy",
            Level::Medium => "Medium",
            Level::Hard => "Hard",
        }
    }

    fn difficulty(self) -> Difficulty {
        match self {
            Level::Easy => Difficulty::Easy,
            Level::Medium => Difficulty::Medium,
            Level::Hard => Difficulty::Hard,
        }
    }

    fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.label().eq_ignore_ascii_case(s.trim()))
    }
}

/// A cell as it was before a move.
#[derive(Debug, Clone, Copy)]
struct Undo {
    // Every cell the move changed: the digit's cell, and the notes it cleared around.
    cells: [(u8, u8, u8, u16); 21],
    len: u8,
}

pub struct Game {
    pub level: Level,
    givens: Cells,
    solution: Cells,
    cells: Cells,
    notes: [[u16; 9]; 9],
    undo: Vec<Undo>,
    played: Duration,
    since: Option<Instant>,
}

fn peers(r: usize, c: usize) -> impl Iterator<Item = (usize, usize)> {
    let (br, bc) = (r / 3 * 3, c / 3 * 3);
    (0..9).map(move |i| (r, i))
          .chain((0..9).map(move |i| (i, c)))
          .chain((0..9).map(move |i| (br + i / 3, bc + i % 3)))
          .filter(move |&p| p != (r, c))
}

impl Game {
    pub fn new(level: Level) -> Game {
        // `generate` retries on its own; a failure after that many tries doesn't happen
        // in practice, an easier puzzle then.
        let puzzle = Board::generate(level.difficulty(), 20)
            .or_else(|_| Board::generate(Difficulty::Easy, 20))
            .expect("can't generate a puzzle");
        let solution = puzzle.solve().expect("a generated puzzle has a solution");
        Game::from_parts(level, puzzle.0, solution.0)
    }

    fn from_parts(level: Level, givens: Cells, solution: Cells) -> Game {
        Game {
            level,
            givens,
            solution,
            cells: givens,
            notes: [[0; 9]; 9],
            undo: Vec::new(),
            played: Duration::ZERO,
            since: Some(Instant::now()),
        }
    }

    pub fn value(&self, r: usize, c: usize) -> u8 {
        self.cells[r][c]
    }

    pub fn is_given(&self, r: usize, c: usize) -> bool {
        self.givens[r][c] != 0
    }

    pub fn notes(&self, r: usize, c: usize) -> u16 {
        self.notes[r][c]
    }

    /// Another cell in its row, column or box has the same digit.
    pub fn conflicts(&self, r: usize, c: usize) -> bool {
        let v = self.cells[r][c];
        v != 0 && peers(r, c).any(|(pr, pc)| self.cells[pr][pc] == v)
    }

    /// How many times `digit` is on the grid.
    pub fn count(&self, digit: u8) -> usize {
        self.cells.iter().flatten().filter(|&&v| v == digit).count()
    }

    pub fn filled(&self) -> usize {
        self.cells.iter().flatten().filter(|&&v| v != 0).count()
    }

    pub fn is_solved(&self) -> bool {
        self.cells == self.solution
    }

    pub fn has_progress(&self) -> bool {
        self.cells != self.givens || self.notes.iter().flatten().any(|&n| n != 0)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn snapshot(&self, cells: &[(usize, usize)]) -> Undo {
        let mut u = Undo { cells: [(0, 0, 0, 0); 21], len: 0 };
        for &(r, c) in cells.iter().take(21) {
            u.cells[u.len as usize] = (r as u8, c as u8, self.cells[r][c], self.notes[r][c]);
            u.len += 1;
        }
        u
    }

    /// Writes `digit` (0 erases) in a cell that isn't given. Writing the digit already
    /// there erases it. A digit takes itself out of the notes of its row, column and box.
    pub fn set(&mut self, r: usize, c: usize, digit: u8) -> bool {
        if self.is_given(r, c) || self.is_solved() {
            return false;
        }
        let digit = if self.cells[r][c] == digit { 0 } else { digit };
        if digit == 0 && self.cells[r][c] == 0 && self.notes[r][c] == 0 {
            return false;
        }
        let bit = 1u16 << digit;
        let mut touched = vec![(r, c)];
        if digit != 0 {
            touched.extend(peers(r, c).filter(|&(pr, pc)| self.notes[pr][pc] & bit != 0));
            // A box shares cells with the row and the column.
            touched[1..].sort_unstable();
            touched.dedup();
        }
        self.undo.push(self.snapshot(&touched));
        self.cells[r][c] = digit;
        self.notes[r][c] = 0;
        if digit != 0 {
            for (pr, pc) in peers(r, c) {
                self.notes[pr][pc] &= !bit;
            }
        }
        if self.is_solved() {
            self.pause();
        }
        true
    }

    /// Toggles a pencil note in an empty cell.
    pub fn toggle_note(&mut self, r: usize, c: usize, digit: u8) -> bool {
        if self.cells[r][c] != 0 || self.is_solved() || !(1..=9).contains(&digit) {
            return false;
        }
        self.undo.push(self.snapshot(&[(r, c)]));
        self.notes[r][c] ^= 1 << digit;
        true
    }

    /// The solution's digit in a cell: the cell given, or the first one empty or wrong.
    pub fn hint(&mut self, at: Option<(usize, usize)>) -> Option<(usize, usize)> {
        let wrong = |g: &Game, r: usize, c: usize| g.cells[r][c] != g.solution[r][c];
        let (r, c) = at.filter(|&(r, c)| wrong(self, r, c))
                       .or_else(|| (0..81).map(|i| (i / 9, i % 9)).find(|&(r, c)| wrong(self, r, c)))?;
        // Undo puts back what the player had, the wrong digit included.
        self.set(r, c, self.solution[r][c]);
        Some((r, c))
    }

    pub fn undo(&mut self) -> Option<(usize, usize)> {
        let u = self.undo.pop()?;
        for &(r, c, v, n) in &u.cells[..u.len as usize] {
            self.cells[r as usize][c as usize] = v;
            self.notes[r as usize][c as usize] = n;
        }
        if !self.is_solved() {
            self.resume();
        }
        Some((u.cells[0].0 as usize, u.cells[0].1 as usize))
    }

    pub fn played(&self) -> Duration {
        self.played + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }

    pub fn pause(&mut self) {
        if let Some(s) = self.since.take() {
            self.played += s.elapsed();
        }
    }

    pub fn resume(&mut self) {
        if self.since.is_none() && !self.is_solved() {
            self.since = Some(Instant::now());
        }
    }

    // ---------------------------------------------------------------- saving

    pub fn to_text(&self) -> String {
        let grid = |cells: &Cells| cells.iter().flatten().map(|&v| char::from(b'0' + v)).collect::<String>();
        let mut s = String::new();
        writeln!(s, "level {}", self.level.label()).ok();
        writeln!(s, "givens {}", grid(&self.givens)).ok();
        writeln!(s, "solution {}", grid(&self.solution)).ok();
        writeln!(s, "cells {}", grid(&self.cells)).ok();
        let notes: Vec<String> = self.notes.iter().flatten().map(|n| n.to_string()).collect();
        writeln!(s, "notes {}", notes.join(",")).ok();
        writeln!(s, "played {}", self.played().as_secs()).ok();
        s
    }

    pub fn from_text(text: &str) -> Option<Game> {
        let mut level = None;
        let (mut givens, mut solution, mut cells, mut notes, mut played) = (None, None, None, None, 0);
        let grid = |s: &str| -> Option<Cells> {
            let digits: Vec<u8> = s.trim().bytes().map(|b| b.wrapping_sub(b'0')).collect();
            if digits.len() != 81 || digits.iter().any(|&d| d > 9) {
                return None;
            }
            let mut g = [[0; 9]; 9];
            for (i, d) in digits.into_iter().enumerate() {
                g[i / 9][i % 9] = d;
            }
            Some(g)
        };
        for line in text.lines() {
            let (key, value) = line.split_once(' ')?;
            match key {
                "level" => level = Level::parse(value),
                "givens" => givens = grid(value),
                "solution" => solution = grid(value),
                "cells" => cells = grid(value),
                "notes" => {
                    let n: Vec<u16> = value.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if n.len() == 81 {
                        let mut g = [[0; 9]; 9];
                        for (i, v) in n.into_iter().enumerate() {
                            g[i / 9][i % 9] = v & 0x3fe;
                        }
                        notes = Some(g);
                    }
                },
                "played" => played = value.trim().parse().unwrap_or(0),
                _ => (),
            }
        }
        let (givens, solution) = (givens?, solution?);
        let mut game = Game::from_parts(level?, givens, solution);
        if let Some(cells) = cells {
            for r in 0..9 {
                for c in 0..9 {
                    if givens[r][c] == 0 {
                        game.cells[r][c] = cells[r][c];
                    }
                }
            }
        }
        if let Some(notes) = notes {
            game.notes = notes;
        }
        game.played = Duration::from_secs(played);
        if game.is_solved() {
            game.since = None;
        }
        Some(game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        let mut g = Game::new(Level::Easy);
        g.pause();
        g
    }

    fn empty_cell(g: &Game) -> (usize, usize) {
        (0..81).map(|i| (i / 9, i % 9)).find(|&(r, c)| g.value(r, c) == 0).unwrap()
    }

    #[test]
    fn givens_are_fixed() {
        let mut g = game();
        let (r, c) = (0..81).map(|i| (i / 9, i % 9)).find(|&(r, c)| g.is_given(r, c)).unwrap();
        assert!(!g.set(r, c, 0));
        assert!(g.value(r, c) != 0);
    }

    #[test]
    fn set_undo_and_notes() {
        let mut g = game();
        let (r, c) = empty_cell(&g);
        // A note in a peer: placing the digit clears it.
        let (pr, pc) = peers(r, c).find(|&(pr, pc)| g.value(pr, pc) == 0).unwrap();
        let d = g.solution[r][c];
        assert!(g.toggle_note(pr, pc, d));
        assert!(g.set(r, c, d));
        assert_eq!(g.value(r, c), d);
        assert_eq!(g.notes(pr, pc) & (1 << d), 0);
        assert_eq!(g.undo(), Some((r, c)));
        assert_eq!(g.value(r, c), 0);
        assert_ne!(g.notes(pr, pc) & (1 << d), 0);
        // The same digit again erases.
        g.set(r, c, d);
        g.set(r, c, d);
        assert_eq!(g.value(r, c), 0);
    }

    #[test]
    fn conflicts_and_hints_solve() {
        let mut g = game();
        let (r, c) = empty_cell(&g);
        let d = g.solution[r][c];
        let wrong = (1..=9).find(|&x| x != d && peers(r, c).any(|(pr, pc)| g.value(pr, pc) == x)).unwrap();
        g.set(r, c, wrong);
        assert!(g.conflicts(r, c));
        assert_eq!(g.hint(Some((r, c))), Some((r, c)));
        assert_eq!(g.value(r, c), d);
        assert!(!g.conflicts(r, c));
        while g.hint(None).is_some() {}
        assert!(g.is_solved());
        assert_eq!(g.filled(), 81);
        assert!(!g.set(0, 0, 0));
    }

    #[test]
    fn saves_and_loads() {
        let mut g = game();
        let (r, c) = empty_cell(&g);
        g.set(r, c, 5);
        let (r2, c2) = empty_cell(&g);
        g.toggle_note(r2, c2, 3);
        let text = g.to_text();
        let h = Game::from_text(&text).unwrap();
        assert_eq!(h.to_text(), text);
        assert_eq!(h.value(r, c), 5);
        assert_eq!(h.notes(r2, c2), 1 << 3);
        assert!(Game::from_text("garbage").is_none());
    }
}
