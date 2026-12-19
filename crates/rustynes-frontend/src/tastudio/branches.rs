//! v3.8.0 (`T-TAS-BRANCH-TREE`) — the branch tree: diff, merge, save and the
//! parent links, over the [`Branch`] list [`TasEditor`] already keeps.
//!
//! The tree is the list plus one parent number per branch. Branches are
//! appended after the branch they were forked from and deletion keeps the
//! order, so a parent always has a lower number than its children: no link can
//! form a cycle, and a project that claims one is refused on load.
//!
//! Throughout, a timeline is an `Option<usize>`: `Some(n)` is branch `n` and
//! `None` is the working timeline being edited.
//!
//! **Merging copies whole frames.** A merged frame replaces the target's frame
//! completely (four controllers, the expansion byte and the non-controller
//! input), so the result is the source's input over that range and nothing
//! else. Markers are not merged. Frames the source does not have are not
//! merged either: a range past its end is cut there, rather than writing blank
//! frames over the target's.

use std::ops::RangeInclusive;
use std::sync::Arc;

use rustynes_core::{FrameInput, Nes, diff_input_ranges};

use super::{Branch, TasEditor};

impl TasEditor {
    /// The branch the working timeline descends from: the last one created,
    /// saved or loaded (or the parent of one since deleted).
    #[must_use]
    pub const fn current_branch(&self) -> Option<usize> {
        self.current_branch
    }

    /// A value that changes whenever branch numbers do, after a delete and after
    /// loading a project, and that no two editors share. Whoever keeps a branch
    /// number across edits compares this too, or it may end up holding another
    /// branch's, or another game's.
    #[must_use]
    pub const fn branch_numbering(&self) -> u64 {
        self.branch_numbering
    }

    /// Whether the branches' save-states take up the room a project may: one
    /// more could not be saved. Each is a whole console, and a script can add
    /// one every frame.
    #[must_use]
    pub fn branches_are_full(&self) -> bool {
        self.states_reach(super::RNMPROJ_DECODE_BUDGET)
    }

    fn states_reach(&self, budget: u64) -> bool {
        self.branches
            .iter()
            .map(|b| b.state.len() as u64)
            .sum::<u64>()
            >= budget
    }

    /// How many ancestors branch `idx` has: `0` for a root.
    #[must_use]
    pub fn branch_depth(&self, idx: usize) -> usize {
        // A parent's number is always lower, so this ends.
        std::iter::successors(self.branches.get(idx), |b| {
            b.parent.and_then(|p| self.branches.get(p))
        })
        .count()
        .saturating_sub(1)
    }

    /// The branches in tree order (each parent before its children, siblings
    /// by number), as `(number, depth)`: the order the panel lists them in.
    #[must_use]
    pub fn branch_tree(&self) -> Vec<(usize, usize)> {
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); self.branches.len()];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for (i, b) in self.branches.iter().enumerate() {
            match b.parent {
                Some(p) => children[p].push(i),
                None => stack.push((i, 0)),
            }
        }
        stack.reverse();
        let mut out = Vec::with_capacity(self.branches.len());
        while let Some((i, depth)) = stack.pop() {
            out.push((i, depth));
            stack.extend(children[i].iter().rev().map(|&c| (c, depth + 1)));
        }
        out
    }

    /// Set branch `idx`'s annotation. `false` if there is no such branch.
    pub fn set_branch_text(&mut self, idx: usize, text: impl Into<String>) -> bool {
        let Some(b) = self.branches.get_mut(idx) else {
            return false;
        };
        b.text = text.into();
        self.bump();
        true
    }

    /// Overwrite branch `idx` with the working timeline (its input, markers,
    /// cursor and `nes`'s state there), keeping its place in the tree and its
    /// text, and make it the current branch. `nes` is brought to the cursor
    /// first, as for [`Self::create_branch`]. `false` if there is no such branch.
    pub fn save_branch(&mut self, idx: usize, nes: &mut Nes) -> bool {
        if idx >= self.branches.len() {
            return false;
        }
        self.seek(nes, self.cursor);
        let Some(b) = self.branches.get_mut(idx) else {
            return false;
        };
        b.frame = self.cursor;
        b.input_log = Arc::clone(&self.input_log);
        b.markers.clone_from(&self.markers);
        b.state = nes.snapshot();
        self.current_branch = Some(idx);
        self.bump();
        true
    }

    /// The input of a timeline, or `None` if it names no branch.
    #[must_use]
    pub fn timeline(&self, which: Option<usize>) -> Option<&Arc<Vec<FrameInput>>> {
        which.map_or(Some(&self.input_log), |i| {
            self.branches.get(i).map(|b| &b.input_log)
        })
    }

    /// The runs of frames in which two timelines differ, inclusive
    /// ([`diff_input_ranges`]), or `None` if either names no branch.
    #[must_use]
    pub fn diff_timelines(
        &self,
        a: Option<usize>,
        b: Option<usize>,
        window: Option<(usize, usize)>,
    ) -> Option<Vec<(usize, usize)>> {
        Some(diff_input_ranges(
            self.timeline(a)?,
            self.timeline(b)?,
            window,
        ))
    }

    /// Copy `frames` (inclusive) of `from` into `into`, returning how many
    /// frames changed, or `None` if either names no branch.
    ///
    /// A merge into the working timeline is an input edit like any other: it
    /// invalidates the greenzone from the first changed frame, and the caller
    /// re-seeks. A merge into a branch leaves the working timeline alone.
    pub fn merge_timelines(
        &mut self,
        from: Option<usize>,
        into: Option<usize>,
        frames: RangeInclusive<usize>,
    ) -> Option<usize> {
        let source = Arc::clone(self.timeline(from)?);
        self.timeline(into)?;
        let first = *frames.start();
        let end = frames.end().saturating_add(1).min(source.len());
        let merged = source.get(first..end).unwrap_or_default();
        Some(match into {
            None => merged
                .iter()
                .enumerate()
                .filter(|&(i, &input)| self.set_input(first + i, input))
                .count(),
            Some(idx) => {
                let changed = merge_into_branch(&mut self.branches[idx], first, merged);
                if changed > 0 {
                    self.bump();
                }
                changed
            }
        })
    }
}

/// Write `merged` into `branch` from frame `first`, growing its log if it ends
/// sooner, and drop its save-state if any input before that state changed.
fn merge_into_branch(branch: &mut Branch, first: usize, merged: &[FrameInput]) -> usize {
    let unchanged = |i: usize, input: &FrameInput| branch.input_log.get(first + i) == Some(input);
    let Some(lowest) = merged
        .iter()
        .enumerate()
        .position(|(i, input)| !unchanged(i, input))
    else {
        return 0;
    };
    let changed = merged
        .iter()
        .enumerate()
        .filter(|&(i, input)| !unchanged(i, input))
        .count();
    let log = Arc::make_mut(&mut branch.input_log);
    if log.len() < first + merged.len() {
        log.resize(first + merged.len(), FrameInput::default());
    }
    log[first..first + merged.len()].copy_from_slice(merged);
    // The state was reached by the inputs before `frame`. Any of them moving
    // makes it the state of a run this log no longer describes.
    if first + lowest < branch.frame {
        branch.state = Vec::new();
    }
    changed
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::{RNMPROJ_MAGIC, RnmProjError, rnmproj_decoded_cost_within};
    use super::*;
    use rustynes_core::Buttons;

    /// A committed ROM whose run depends on its input, so a state built from
    /// the wrong input log is a different state.
    fn nestest() -> Vec<u8> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        std::fs::read(manifest.join("../../tests/roms/nestest/nestest.nes"))
            .expect("nestest.nes is committed")
    }

    fn editor() -> (Nes, TasEditor) {
        let mut nes = Nes::from_rom(&nestest()).unwrap();
        let ed = TasEditor::new_from_power_on(&mut nes, 1 << 24, 16);
        (nes, ed)
    }

    fn press(b: Buttons) -> FrameInput {
        FrameInput::new(b, Buttons::empty())
    }

    /// Two branches off one root: the first holds Select on
    /// every frame (which moves nestest's menu cursor), the second holds B.
    fn two_routes() -> (Nes, TasEditor) {
        let (mut nes, mut ed) = editor();
        for f in 0..40 {
            ed.set_input(f, press(Buttons::SELECT));
        }
        ed.seek(&mut nes, 30);
        ed.create_branch(&mut nes);
        for f in 0..40 {
            ed.set_input(f, press(Buttons::B));
        }
        ed.seek(&mut nes, 30);
        ed.create_branch(&mut nes);
        (nes, ed)
    }

    #[test]
    fn branches_form_a_tree_under_the_one_they_were_forked_from() {
        let (mut nes, mut ed) = editor();
        assert_eq!(ed.current_branch(), None);
        let root = ed.create_branch(&mut nes); // 0
        let child = ed.create_branch(&mut nes); // 1, under 0
        assert!(ed.load_branch(root, &mut nes));
        let sibling = ed.create_branch(&mut nes); // 2, under 0
        assert!(ed.load_branch(child, &mut nes));
        let grandchild = ed.create_branch(&mut nes); // 3, under 1
        let parents: Vec<_> = (0..4).map(|i| ed.branch(i).unwrap().parent).collect();
        assert_eq!(parents, [None, Some(root), Some(root), Some(child)]);
        assert_eq!(
            ed.branch_tree(),
            [(root, 0), (child, 1), (grandchild, 2), (sibling, 1)]
        );
        assert_eq!(ed.branch_depth(grandchild), 2);
        assert_eq!(ed.current_branch(), Some(grandchild));
    }

    #[test]
    fn deleting_a_branch_moves_its_children_up_to_its_parent() {
        let (mut nes, mut ed) = editor();
        for _ in 0..4 {
            ed.create_branch(&mut nes); // 0 <- 1 <- 2 <- 3
        }
        ed.delete_branch(1);
        let parents: Vec<_> = (0..3).map(|i| ed.branch(i).unwrap().parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1)]);
        assert_eq!(ed.current_branch(), Some(2), "the same branch, renumbered");
        ed.delete_branch(2);
        assert_eq!(ed.current_branch(), Some(1), "its parent takes its place");
        ed.delete_branch(0);
        assert_eq!(ed.branch(0).unwrap().parent, None, "the child is a root");
        ed.delete_branch(0);
        assert_eq!(ed.current_branch(), None);
    }

    #[test]
    fn saving_a_branch_replaces_its_timeline_and_keeps_its_place() {
        let (mut nes, mut ed) = two_routes();
        assert!(ed.set_branch_text(0, "route a"));
        ed.set_input(3, press(Buttons::START));
        ed.seek(&mut nes, 12);
        assert!(ed.save_branch(1, &mut nes));
        assert!(ed.save_branch(0, &mut nes));
        let saved = ed.branch(0).unwrap();
        assert_eq!(saved.input_log.as_slice(), ed.input_log());
        assert_eq!((saved.frame, saved.parent), (12, None));
        assert_eq!(saved.text, "route a");
        assert_eq!(saved.state, nes.snapshot());
        assert_eq!(ed.branch(1).unwrap().parent, Some(0));
        assert_eq!(ed.current_branch(), Some(0));
        assert!(!ed.save_branch(9, &mut nes), "no such branch");
    }

    #[test]
    fn a_diff_names_the_runs_of_frames_that_differ() {
        let (_nes, mut ed) = two_routes();
        // Branch 1 and the working timeline start equal; change three frames.
        assert_eq!(ed.diff_timelines(Some(1), None, None), Some(vec![]));
        for f in [5, 6, 20] {
            ed.set_input(f, press(Buttons::UP));
        }
        assert_eq!(
            ed.diff_timelines(Some(1), None, None),
            Some(vec![(5, 6), (20, 20)])
        );
        assert_eq!(
            ed.diff_timelines(Some(1), None, Some((6, 19))),
            Some(vec![(6, 6)])
        );
        // A blank frame past the other timeline's end is still a difference.
        ed.set_input(41, FrameInput::default());
        assert_eq!(
            ed.diff_timelines(None, Some(1), Some((30, usize::MAX))),
            Some(vec![(40, 41)])
        );
        assert_eq!(ed.diff_timelines(Some(0), Some(9), None), None);
    }

    /// Players 3 and 4 and the non-controller input count as input: a diff
    /// over the two controllers alone would call these frames equal.
    #[test]
    fn a_diff_sees_every_part_of_the_frame() {
        let (mut nes, mut ed) = two_routes();
        let mut third = press(Buttons::B);
        third.p3 = Buttons::A;
        ed.set_input(7, third);
        nes.set_zapper(1, 40, 50, true);
        let mut zapper = FrameInput::held_on(&nes);
        zapper.p1 = Buttons::B;
        zapper.p2 = Buttons::empty();
        ed.set_input(9, zapper);
        assert_eq!(
            ed.diff_timelines(Some(1), None, None),
            Some(vec![(7, 7), (9, 9)])
        );
    }

    /// The ticket's gate: one branch's frames merged into another give exactly
    /// the expected input log.
    #[test]
    fn merging_a_range_gives_the_expected_input_log() {
        let (_nes, mut ed) = two_routes();
        assert_eq!(ed.merge_timelines(Some(0), Some(1), 10..=19), Some(10));
        let mut expected = vec![press(Buttons::B); 40];
        expected[10..20].fill(press(Buttons::SELECT));
        assert_eq!(ed.branch(1).unwrap().input_log.as_slice(), expected);
        assert_eq!(
            ed.branch(0).unwrap().input_log.as_slice(),
            [press(Buttons::SELECT); 40],
            "the source is not changed"
        );
        assert_eq!(
            ed.input_log(),
            [press(Buttons::B); 40],
            "nor is the working timeline"
        );
        assert_eq!(
            ed.diff_timelines(Some(1), None, None),
            Some(vec![(10, 19)]),
            "diff and merge agree"
        );
        // Merging the same range again changes nothing.
        assert_eq!(ed.merge_timelines(Some(0), Some(1), 10..=19), Some(0));
    }

    #[test]
    fn a_merge_into_the_working_timeline_is_an_input_edit() {
        let (mut nes, mut ed) = two_routes();
        let edits = ed.rerecord_count();
        assert_eq!(ed.merge_timelines(Some(0), None, 38..=99), Some(2));
        assert_eq!(ed.len(), 40, "the source ends at 40, so nothing is added");
        assert_eq!(ed.input_at(39), Some(press(Buttons::SELECT)));
        assert_eq!(ed.rerecord_count(), edits + 2);
        ed.seek(&mut nes, 40);
        assert!(ed.greenzone().has(32));
        ed.merge_timelines(Some(0), None, 20..=20);
        assert!(!ed.greenzone().has(32), "states after the merge are stale");
    }

    /// Blank frames past the working timeline's end are new frames: they change
    /// its length, so the merge counts them and everyone watching is told.
    #[test]
    fn a_merge_of_blank_frames_past_the_end_is_a_change() {
        let (mut nes, mut ed) = editor();
        ed.set_input(2, FrameInput::default());
        ed.create_branch(&mut nes);
        let (_, mut short) = editor();
        short.load_rnmproj(&ed.to_rnmproj()).unwrap();
        short.delete_frame(0);
        short.delete_frame(0);
        short.delete_frame(0);
        let before = short.revision();
        assert_eq!(short.merge_timelines(Some(0), None, 0..=0), Some(1));
        assert_eq!(short.len(), 1);
        assert_ne!(short.revision(), before);
        let now = short.revision();
        assert_eq!(short.merge_timelines(Some(0), None, 0..=0), Some(0));
        assert_eq!(short.revision(), now, "an identical frame is no change");
    }

    #[test]
    fn the_branches_states_are_counted_against_a_budget() {
        let (_, mut ed) = two_routes();
        let one = ed.branch(0).unwrap().state.len() as u64;
        let both = one + ed.branch(1).unwrap().state.len() as u64;
        assert!(ed.states_reach(both) && !ed.states_reach(both + 1));
        assert!(!ed.branches_are_full());
        ed.delete_branch(1);
        assert!(!ed.states_reach(both), "a delete gives its share back");
    }

    /// A branch records the console at the cursor, wherever the console is:
    /// paused frame advance moves it and leaves the cursor.
    #[test]
    fn a_branch_is_taken_at_the_cursor_not_where_the_console_is() {
        let (mut nes, mut ed) = two_routes();
        let at_cursor = nes.snapshot();
        nes.run_frame();
        ed.create_branch(&mut nes);
        assert_eq!(ed.branch(2).unwrap().state, at_cursor);
        nes.run_frame();
        assert!(ed.save_branch(0, &mut nes));
        assert_eq!(ed.branch(0).unwrap().state, at_cursor);
    }

    /// The branch frame is the length of its input at most. Anything else never
    /// came from this editor, and as a cursor it would make the next recorded
    /// frame allocate up to it.
    #[test]
    fn a_branch_past_its_own_input_is_refused() {
        let (_, ed) = two_routes();
        let good = ed.to_rnmproj();
        // The first branch's frame, after the header, the log and the markers.
        let log = FrameInput::encode_log(ed.input_log()).len();
        let at = 8 + 2 + 4 + log + 4 + 4;
        assert_eq!(good[at..at + 4], 30u32.to_le_bytes());
        for (frame, ok) in [(40u32, true), (41, false), (u32::MAX, false)] {
            let mut blob = good.clone();
            blob[at..at + 4].copy_from_slice(&frame.to_le_bytes());
            let (_, mut other) = editor();
            assert_eq!(other.load_rnmproj(&blob).is_ok(), ok, "{frame}");
        }
    }

    #[test]
    fn a_merge_past_the_targets_end_grows_it() {
        let (mut nes, mut ed) = editor();
        ed.set_input(1, press(Buttons::SELECT));
        ed.create_branch(&mut nes); // two frames
        for f in 0..8 {
            ed.set_input(f, press(Buttons::B));
        }
        ed.seek(&mut nes, 0);
        ed.create_branch(&mut nes);
        assert_eq!(ed.merge_timelines(Some(1), Some(0), 6..=7), Some(2));
        let log = &ed.branch(0).unwrap().input_log;
        assert_eq!(log.len(), 8);
        assert_eq!(log[3], FrameInput::default(), "the gap is blank");
        assert_eq!(log[7], press(Buttons::B));
        assert_eq!(ed.merge_timelines(Some(1), Some(0), 99..=100), Some(0));
        assert_eq!(ed.merge_timelines(Some(7), Some(0), 0..=1), None);
        assert_eq!(ed.merge_timelines(Some(0), Some(7), 0..=1), None);
    }

    /// A branch's state was reached by the inputs before its frame. After a
    /// merge changes one of those, loading the branch must replay the new log,
    /// not restore the state of the old one.
    #[test]
    fn loading_a_merged_branch_replays_the_merged_input() {
        let (mut nes, mut ed) = two_routes();
        let stale = ed.branch(1).unwrap().state.clone();
        ed.merge_timelines(Some(0), Some(1), 0..=19);
        assert!(ed.load_branch(1, &mut nes));
        assert_eq!(ed.cursor(), 30);

        let mut linear = Nes::from_rom(&nestest()).unwrap();
        rustynes_core::power_on_for_movie(&mut linear);
        for f in 0..30 {
            press(if f < 20 { Buttons::SELECT } else { Buttons::B }).apply_to(&mut linear);
            linear.run_frame();
        }
        assert_eq!(nes.snapshot(), linear.snapshot(), "the merged run");
        assert_ne!(nes.snapshot(), stale, "the two runs really differ");
    }

    #[test]
    fn a_merge_after_the_branch_frame_keeps_its_state() {
        let (_nes, mut ed) = two_routes();
        let state = ed.branch(1).unwrap().state.clone();
        assert_eq!(ed.merge_timelines(Some(0), Some(1), 30..=39), Some(10));
        assert_eq!(ed.branch(1).unwrap().state, state);
        // Frames before it that were already equal do not make it stale.
        ed.merge_timelines(Some(1), Some(1), 0..=39);
        assert_eq!(ed.branch(1).unwrap().state, state);
    }

    #[test]
    fn the_tree_survives_a_save_and_load() {
        let (mut nes, mut ed) = two_routes();
        ed.set_branch_text(0, "route a");
        ed.merge_timelines(Some(0), Some(1), 0..=4); // drops branch 1's state
        ed.create_branch(&mut nes);
        ed.delete_branch(2);
        let blob = ed.to_rnmproj();
        let (_, mut other) = editor();
        other.load_rnmproj(&blob).expect("round trip");
        assert_eq!(other.branch_count(), 2);
        for i in 0..2 {
            assert_eq!(other.branch(i), ed.branch(i), "branch {i}");
        }
        assert_eq!(other.current_branch(), Some(1));
        assert_eq!(other.to_rnmproj(), blob);
    }

    /// The version-2 layout, written byte by byte: one branch, no links.
    #[test]
    fn a_version_2_project_still_loads_with_its_branches_as_roots() {
        let (nes, mut ed) = editor();
        let log = FrameInput::encode_log(&[press(Buttons::SELECT), press(Buttons::B)]);
        let state = nes.snapshot();
        let len = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
        let mut v2 = RNMPROJ_MAGIC.to_vec();
        v2.extend(2u16.to_le_bytes());
        v2.extend(len(log.len()));
        v2.extend(&log);
        v2.extend(len(0)); // no markers
        v2.extend(len(2)); // two branches
        for _ in 0..2 {
            v2.extend(len(0)); // forked at frame 0
            v2.extend(len(log.len()));
            v2.extend(&log);
            v2.extend(len(0));
            v2.extend(len(state.len()));
            v2.extend(&state);
        }
        ed.load_rnmproj(&v2).expect("a version-2 project loads");
        assert_eq!(ed.branch_count(), 2);
        for i in 0..2 {
            let b = ed.branch(i).unwrap();
            assert_eq!((b.parent, b.text.as_str()), (None, ""));
            assert_eq!(b.input_log.len(), 2);
            assert_eq!(b.state, state);
        }
        assert_eq!(ed.current_branch(), None);
    }

    /// The parent link of the last branch, and the current-branch link, are
    /// the file's last numbers, so a bad one is written straight over them.
    #[test]
    fn a_link_to_a_later_or_missing_branch_is_refused() {
        let (_nes, ed) = two_routes();
        let good = ed.to_rnmproj();
        // ... | parent of branch 1 | its empty text | current branch
        let n = good.len();
        let (_, mut other) = editor();
        for (at, value, refused) in [(n - 12, 2u32, 1), (n - 12, 9, 8), (n - 4, 3, 2)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                other.load_rnmproj(&bad),
                Err(RnmProjError::BadBranchLink(refused)),
                "{value} at {at}"
            );
            assert_eq!(other.branch_count(), 0, "nothing was loaded");
        }
        assert_eq!(other.load_rnmproj(&good), Ok(()));
    }

    /// A branch's text is charged from its declared length, before it is read.
    #[test]
    fn a_huge_declared_branch_text_is_refused_before_decoding() {
        let (_nes, ed) = two_routes();
        let mut blob = ed.to_rnmproj();
        let at = blob.len() - 8; // the length of the last branch's text
        blob[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let (_, mut other) = editor();
        assert!(matches!(
            other.load_rnmproj(&blob),
            Err(RnmProjError::DecodeBudget { .. })
        ));
        assert!(rnmproj_decoded_cost_within(&ed.to_rnmproj(), u64::MAX).is_ok());
    }
}
