// SPDX-License-Identifier: GPL-3.0-or-later
//! What a script says a `TAStudio` cell looks like (v3.8.3, `T-LUA-TAS-CELLS`).
//!
//! `tastudio:onqueryitembg`, `onqueryitemtext` and `onqueryitemicon` were accepted, and
//! nobody asked them. The piano roll cannot: it is drawn in the interface pass, where no
//! script runs. So the roll says here which cells it has shown, the app asks the script
//! for those between two passes, and the next pass draws the answers.
//!
//! A cell is asked for once, and again when the project has changed, another script runs,
//! or the script calls `tastudio:clearIconCache()`. Until then its last look stays, so that
//! an edit does not make the roll flicker. At most [`PER_REDRAW`] cells are asked for in
//! one redraw; the rest are in the next.

use std::collections::{BTreeMap, BTreeSet};

/// The most cells asked for in one redraw: a tall window's rows with both pads are about
/// this many.
pub const PER_REDRAW: usize = 700;

/// Column 0 is the frame number; the pads' buttons follow, A B Select Start Up Down Left
/// Right, player 1's from 1 and player 2's from 9.
pub type Cell = (usize, u32);

/// How a cell is to look. What is `None` is as it would be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellLook {
    /// `0xRRGGBBAA`.
    pub background: Option<u32>,
    /// In place of the button's letter or the frame's number.
    pub text: Option<String>,
    /// One of [`icon`]'s names, before the text.
    pub icon: Option<String>,
}

/// See the module's description.
#[derive(Debug, Default)]
pub struct TasCells {
    /// The cells the last pass drew.
    shown: BTreeSet<Cell>,
    looks: BTreeMap<Cell, CellLook>,
    /// The cells whose look is of now.
    asked: BTreeSet<Cell>,
    /// The last one that was asked for. The next ones are those after it, so that a script
    /// that has all of them asked for again in every redraw still answers for the last.
    last: Option<Cell>,
    /// The script and the state of the project they were asked of.
    asked_of: Option<(u32, u64)>,
}

impl TasCells {
    /// The roll is about to be drawn.
    pub fn begin(&mut self) {
        self.shown.clear();
    }

    /// The roll draws this cell: how is it to look?
    pub fn draw(&mut self, cell: Cell) -> Option<CellLook> {
        self.shown.insert(cell);
        self.looks.get(&cell).cloned()
    }

    /// The cells to ask script `script` for, with the project at `revision`.
    pub fn wanted(&mut self, script: u32, revision: u64) -> Vec<Cell> {
        if self.asked_of != Some((script, revision)) {
            if self.asked_of.is_some_and(|(before, _)| before != script) {
                self.looks.clear();
            }
            self.asked_of = Some((script, revision));
            self.asked.clear();
        }
        // What is out of sight is not kept: a project has hours of cells.
        self.looks.retain(|cell, _| self.shown.contains(cell));
        self.asked.retain(|cell| self.shown.contains(cell));
        let news = self.shown.difference(&self.asked).copied();
        let (before, after): (Vec<_>, Vec<_>) = news.partition(|&cell| Some(cell) <= self.last);
        let news: Vec<Cell> = after.into_iter().chain(before).take(PER_REDRAW).collect();
        self.last = news.last().copied().or(self.last);
        news
    }

    /// The script's answer.
    pub fn answer(&mut self, cell: Cell, look: CellLook) {
        self.asked.insert(cell);
        if look == CellLook::default() {
            self.looks.remove(&cell);
        } else {
            self.looks.insert(cell, look);
        }
    }

    /// Ask again for all of them.
    pub fn ask_again(&mut self) {
        self.asked.clear();
    }

    /// No script has a say in it.
    pub fn clear(&mut self) {
        self.looks.clear();
        self.asked.clear();
        self.asked_of = None;
    }
}

/// The icon of a name a script may give, from the font the menus use. An unknown name
/// shows nothing.
pub fn icon(name: &str) -> Option<char> {
    use crate::icons::glyph;
    Some(match name {
        "bug" => glyph::BUG,
        "branch" => glyph::CODE_BRANCH,
        "clock" => glyph::CLOCK_ROTATE_LEFT,
        "eye" => glyph::EYE,
        "gamepad" => glyph::GAMEPAD,
        "info" => glyph::CIRCLE_INFO,
        "pause" => glyph::PAUSE,
        "play" => glyph::PLAY,
        "question" => glyph::CIRCLE_QUESTION,
        "save" => glyph::FLOPPY_DISK,
        "stop" => glyph::STOP,
        "trophy" => glyph::TROPHY,
        "x" => glyph::XMARK,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(text: &str) -> CellLook {
        CellLook {
            text: Some(text.into()),
            ..CellLook::default()
        }
    }

    #[test]
    fn a_cell_is_asked_for_once_and_again_after_a_change() {
        let mut cells = TasCells::default();
        let draw = |cells: &mut TasCells, frames: std::ops::Range<usize>| {
            cells.begin();
            frames.map(|f| cells.draw((f, 1))).collect::<Vec<_>>()
        };
        assert_eq!(draw(&mut cells, 0..2), [None, None]);
        assert_eq!(cells.wanted(1, 5), [(0, 1), (1, 1)]);
        cells.answer((0, 1), look("x"));
        cells.answer((1, 1), CellLook::default());
        assert_eq!(cells.wanted(1, 5), []);
        assert_eq!(draw(&mut cells, 0..2), [Some(look("x")), None]);
        // An edit: the old look stands until there is a new one.
        assert_eq!(cells.wanted(1, 6).len(), 2);
        assert_eq!(draw(&mut cells, 0..2)[0], Some(look("x")));
        cells.answer((0, 1), CellLook::default());
        assert_eq!(draw(&mut cells, 0..2), [None, None]);
        cells.answer((0, 1), look("y"));
        cells.answer((1, 1), look("z"));
        cells.ask_again();
        assert_eq!(cells.wanted(1, 6).len(), 2);
        // Another script knows nothing of these.
        cells.wanted(2, 6);
        assert_eq!(draw(&mut cells, 0..2), [None, None]);
        // Scrolled away, and back.
        cells.answer((0, 1), look("y"));
        draw(&mut cells, 5..7);
        assert_eq!(cells.wanted(2, 6), [(5, 1), (6, 1)]);
        draw(&mut cells, 0..2);
        assert!(cells.looks.is_empty() && cells.wanted(2, 6).contains(&(0, 1)));
        // Asked to ask again in every redraw, it still gets round to all of them.
        let mut told = BTreeSet::new();
        for _ in 0..3 {
            draw(&mut cells, 0..PER_REDRAW + 14);
            for cell in cells.wanted(2, 6) {
                told.insert(cell);
                cells.answer(cell, CellLook::default());
            }
            cells.ask_again();
        }
        assert_eq!(told.len(), PER_REDRAW + 14);
        draw(&mut cells, 0..5000);
        assert_eq!(cells.wanted(2, 6).len(), PER_REDRAW);
    }
}
