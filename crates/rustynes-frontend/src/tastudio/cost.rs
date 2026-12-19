//! What a `TAStudio` project takes in memory, counted one way for both sides.
//!
//! The loader refuses a `.rnmproj` that would decode past
//! [`RNMPROJ_DECODE_BUDGET`](super::RNMPROJ_DECODE_BUDGET), and a script may
//! not grow a project past it, so a project a script built can be saved and
//! opened again. The two agree because both charge the same [`Cost`]: the
//! loader from a file's declared counts, before it decodes anything, and
//! [`TasEditor::project_cost`] from the live project.
//!
//! There is no separate limit on the number of branches: each one is charged
//! its own struct, its whole input log and its markers, whether or not it
//! shares them with another branch while it is loaded.

use std::collections::BTreeMap;
#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
use std::ops::RangeInclusive;

use rustynes_core::FrameInput;

#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
use super::branches::run_of;
use super::{Branch, RnmProjError, TasEditor};

/// Bytes one decoded marker costs at least: its `BTreeMap` key and `String`
/// header (the label's own bytes are charged separately, from its length).
pub(super) const MARKER_DECODED_BYTES: u64 = (size_of::<usize>() + size_of::<String>()) as u64;

/// A running total that refuses to pass its budget.
pub(super) struct Cost {
    charged: u64,
    budget: u64,
}

impl Cost {
    pub(super) const fn new(budget: u64) -> Self {
        Self { charged: 0, budget }
    }

    pub(super) const fn charged(&self) -> u64 {
        self.charged
    }

    /// Charge `count` items of `each` bytes, refusing once the budget would be
    /// exceeded.
    pub(super) fn charge(&mut self, count: u64, each: u64) -> Result<(), RnmProjError> {
        let needed = count
            .checked_mul(each)
            .and_then(|n| n.checked_add(self.charged))
            .unwrap_or(u64::MAX);
        if needed > self.budget {
            return Err(RnmProjError::DecodeBudget {
                needed,
                budget: self.budget,
            });
        }
        self.charged = needed;
        Ok(())
    }

    /// `n` markers, without their labels.
    pub(super) fn markers(&mut self, n: usize) -> Result<(), RnmProjError> {
        self.charge(n as u64, MARKER_DECODED_BYTES)
    }

    /// `n` branches' own structs, without what they hold.
    pub(super) fn branches(&mut self, n: usize) -> Result<(), RnmProjError> {
        self.charge(n as u64, size_of::<Branch>() as u64)
    }

    /// A label, a branch's text or a save-state: `len` bytes as they are.
    pub(super) fn bytes(&mut self, len: usize) -> Result<(), RnmProjError> {
        self.charge(len as u64, 1)
    }

    /// A live timeline: its input log and its markers.
    fn timeline(
        &mut self,
        log: &[FrameInput],
        markers: &BTreeMap<usize, String>,
    ) -> Result<(), RnmProjError> {
        self.charge(FrameInput::log_cost(log.iter()), 1)?;
        self.markers(markers.len())?;
        markers.values().try_for_each(|l| self.bytes(l.len()))
    }
}

/// What `walk` charges, with no budget to stop it.
fn total(walk: impl FnOnce(&mut Cost) -> Result<(), RnmProjError>) -> u64 {
    let mut cost = Cost::new(u64::MAX);
    // Refused only past `u64::MAX`, which is then the answer.
    walk(&mut cost).map_or(u64::MAX, |()| cost.charged)
}

impl TasEditor {
    /// What this project decodes to once saved: what
    /// [`rnmproj_decoded_cost_within`](super::rnmproj_decoded_cost_within)
    /// answers for [`Self::to_rnmproj`].
    #[must_use]
    pub fn project_cost(&self) -> u64 {
        total(|c| {
            c.timeline(&self.input_log, &self.markers)?;
            c.branches(self.branches.len())?;
            self.branches.iter().try_for_each(|b| {
                c.timeline(&b.input_log, &b.markers)?;
                c.bytes(b.state.len())?;
                c.bytes(b.text.len())
            })
        })
    }
}

/// What each script command would change, known before it runs.
#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
impl TasEditor {
    /// What the working timeline's marker at `frame` costs, or `0` for none.
    pub(super) fn marker_cost(&self, frame: usize) -> u64 {
        self.marker_at(frame).map_or(0, |l| label_cost(l.len()))
    }

    /// The share of a timeline's log and markers (`None` is the working one),
    /// or `0` if there is no such branch.
    pub(super) fn timeline_cost(&self, which: Option<usize>) -> u64 {
        let (log, markers) = match which {
            None => (&self.input_log, &self.markers),
            Some(i) => match self.branches.get(i) {
                Some(b) => (&b.input_log, &b.markers),
                None => return 0,
            },
        };
        total(|c| c.timeline(log, markers))
    }

    /// What a branch holding the working timeline, a state of `state` bytes
    /// and a text of `text` bytes costs.
    pub(super) fn fork_cost(&self, state: usize, text: usize) -> u64 {
        total(|c| {
            c.branches(1)?;
            c.timeline(&self.input_log, &self.markers)?;
            c.bytes(state)?;
            c.bytes(text)
        })
    }

    /// What input at `frame` adds to the working log: nothing inside it, and
    /// past its end every blank frame up to there. Counted, not walked: a
    /// script may name any frame.
    pub(super) fn growth_cost(&self, frame: usize) -> u64 {
        let Some(added) = frame.checked_sub(self.input_log.len()) else {
            return 0;
        };
        let blank = FrameInput::default();
        // The first blank frame may also end the last one's extra input, which
        // is an event of its own.
        let first = self.input_log.last().map_or_else(
            || FrameInput::log_cost([&blank].into_iter()),
            |last| {
                FrameInput::log_cost([last, &blank].into_iter())
                    - FrameInput::log_cost([last].into_iter())
            },
        );
        FrameInput::log_cost([&blank].into_iter())
            .saturating_mul(added as u64)
            .saturating_add(first)
    }
    /// What [`Self::merge_timelines`] with the same arguments makes of
    /// `into`'s input log: its cost now and its cost after, or `None` if
    /// either names no branch. The merged log is walked, not built.
    pub(super) fn merge_cost(
        &self,
        from: Option<usize>,
        into: Option<usize>,
        frames: &RangeInclusive<usize>,
    ) -> Option<(u64, u64)> {
        let merged = run_of(self.timeline(from)?, frames);
        let target = self.timeline(into)?;
        let before = FrameInput::log_cost(target.iter());
        if merged.is_empty() {
            return Some((before, before));
        }
        // Not empty, so `first` is inside the source and the gap is bounded.
        let first = *frames.start();
        let kept = &target[..first.min(target.len())];
        let after = target.get(first + merged.len()..).unwrap_or_default();
        let blank = FrameInput::default();
        let gap = std::iter::repeat_n(&blank, first - kept.len());
        let log = kept.iter().chain(gap).chain(merged).chain(after);
        Some((before, FrameInput::log_cost(log)))
    }
}

/// What a marker with a label of `len` bytes costs.
#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
pub(super) fn label_cost(len: usize) -> u64 {
    total(|c| {
        c.markers(1)?;
        c.bytes(len)
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use rustynes_core::{Buttons, ExtraInput, Nes};

    use super::super::rnmproj_decoded_cost_within;
    use super::*;

    fn plain(b: Buttons) -> FrameInput {
        FrameInput::new(b, Buttons::empty())
    }

    /// A frame with non-controller input, which costs events of its own.
    fn extra(microphone: bool) -> FrameInput {
        let mut held = ExtraInput::default();
        held.microphone = microphone;
        let mut frame = plain(Buttons::A);
        frame.extra = Some(held);
        frame
    }

    /// The working timeline is `log`; branch 0 is `other`, without a state.
    fn project(log: Vec<FrameInput>, other: Vec<FrameInput>) -> TasEditor {
        let rom =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/nestest/nestest.nes");
        let mut nes = Nes::from_rom(&std::fs::read(rom).unwrap()).unwrap();
        let mut ed = TasEditor::from_inputs(&nes, other, 1 << 20, 16);
        ed.set_marker(1, "in the branch too");
        ed.create_branch(&mut nes);
        ed.branches[0].state.clear();
        ed.branches[0].text = "other".to_owned();
        ed.input_log = Arc::new(log);
        ed
    }

    fn file_cost(ed: &TasEditor) -> u64 {
        rnmproj_decoded_cost_within(&ed.to_rnmproj(), u64::MAX).unwrap()
    }

    /// The live count is the loader's, and a branch without a state still
    /// costs its frames.
    #[test]
    fn a_live_project_costs_what_its_file_does() {
        let file = project(vec![], vec![]).to_rnmproj();
        for cut in 1..=file.len() {
            let cut = &file[..file.len() - cut];
            let cost = rnmproj_decoded_cost_within(cut, u64::MAX);
            assert!(cost.is_err(), "{} of {} bytes", cut.len(), file.len());
        }
        let mixed = vec![extra(true), extra(false), plain(Buttons::B), extra(true)];
        let mut ed = project(vec![plain(Buttons::A); 500], mixed);
        assert_eq!(ed.project_cost(), file_cost(&ed));
        let small = ed.project_cost();
        ed.branches[0].input_log = Arc::clone(&ed.input_log);
        assert_eq!(ed.project_cost(), file_cost(&ed));
        assert!(ed.project_cost() > small, "shared frames are charged again");
        assert!(ed.to_rnmproj().len() as u64 <= ed.project_cost());
    }

    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    #[test]
    fn the_growth_of_an_edit_is_known_before_it() {
        for log in [vec![], vec![plain(Buttons::A); 3], vec![extra(true); 3]] {
            for frame in [0, 2, 3, 4, 40] {
                let mut ed = project(log.clone(), vec![]);
                let expected = ed.project_cost() + ed.growth_cost(frame);
                let input = ed.input_at(frame).unwrap_or_default();
                ed.set_input(frame, input);
                assert_eq!(ed.project_cost(), expected, "{} {frame}", log.len());
            }
        }
    }

    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    #[test]
    fn the_cost_of_a_merge_is_known_before_it() {
        let source = vec![plain(Buttons::B), extra(true), extra(false), extra(true)];
        for target in [vec![], vec![extra(true)], vec![plain(Buttons::A); 9]] {
            for frames in [0..=0, 1..=2, 3..=90, 2..=usize::MAX, 4..=9] {
                for into in [None, Some(0)] {
                    let mut ed = match into {
                        None => project(target.clone(), source.clone()),
                        Some(_) => project(source.clone(), target.clone()),
                    };
                    let from = into.map_or(Some(0), |_| None);
                    let (old, new) = ed.merge_cost(from, into, &frames).unwrap();
                    let before = ed.project_cost();
                    ed.merge_timelines(from, into, frames.clone());
                    assert_eq!(ed.project_cost() + old, before + new, "{frames:?}");
                    assert_eq!(ed.project_cost(), file_cost(&ed));
                }
            }
        }
        let ed = project(vec![], vec![]);
        assert_eq!(ed.merge_cost(Some(1), None, &(0..=1)), None);
        assert_eq!(ed.merge_cost(None, Some(1), &(0..=1)), None);
    }
}
