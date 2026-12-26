//! The editor side of the Lua `tastudio` API: what a script's queries read and
//! what its queued commands do.
//!
//! Split out of `app.rs` at v3.8.0 (`T-TAS-BRANCH-TREE`), so the whole path
//! from a Lua call to the edited project is testable without a window. The
//! gating is not here: a locked session (netplay, a replayed movie, hardcore)
//! never queues a command in the first place.

use std::collections::HashMap;
use std::sync::Arc;

use rustynes_core::{Buttons, Nes};
use rustynes_script::{TasBranchInfo, TasCmd, TasSnapshot};

use super::cost::label_cost;
use super::{RNMPROJ_DECODE_BUDGET, TasEditor};

/// The read-only view a script's `tastudio` queries resolve against.
#[must_use]
pub fn snapshot(editor: &TasEditor) -> TasSnapshot {
    // Per-frame lag verdicts for the played prefix (`None` reads back as
    // `false`; a script bound-checks against `input_len`).
    let lag: Vec<bool> = (0..editor.len())
        .map(|f| editor.lag_at(f) == Some(true))
        .collect();
    let branches = (0..editor.branch_count())
        .filter_map(|i| editor.branch(i))
        .map(|b| TasBranchInfo {
            frame: b.frame,
            text: b.text.clone(),
            parent: b.parent,
            input: Arc::clone(&b.input_log),
        })
        .collect();
    TasSnapshot {
        engaged: true,
        // `recording` / `selection` are piano-roll UI concerns the editor
        // model doesn't own; reported as the default until it tracks them.
        recording: false,
        seek_frame: editor.cursor(),
        selection: None,
        lag,
        state_frames: editor.greenzone().cached_frames().collect(),
        markers: editor.markers().map(|(f, l)| (f, l.to_owned())).collect(),
        branches,
        current_branch: editor.current_branch(),
        input: editor.timeline(None).map_or_default(Arc::clone),
        input_len: editor.len(),
    }
}

/// v3.8.2 (`T-LUA-TAS-EVENTS`) — tell the script what happened in the editor
/// ([`TasEditor::take_events`]): a stale range first, then the branches loaded.
///
/// # Errors
///
/// The first thing a callback raised. The others are told all the same, unless the
/// batch has used up a frame's instruction budget, which it shares.
pub fn fire(
    engine: &rustynes_script::ScriptEngine,
    events: &super::TasEvents,
) -> Result<(), rustynes_script::ScriptError> {
    if *events == super::TasEvents::default() {
        return Ok(());
    }
    // Scripts number branches from 1 (`TasCmd::LoadBranch`).
    let loaded: Vec<usize> = events.loaded.iter().map(|index| index + 1).collect();
    engine.fire_tas_events(events.invalidated, &loaded)
}

/// Apply a frame's queued commands to the editor, in order.
///
/// Edits re-seek the editor so `nes` tracks the change, by the same
/// deterministic replay the panel uses. Commands the editor model has no place
/// for (`SetRecording`, `SetLag`) do nothing, and one that would grow the
/// project past what can be opened again is refused, changing nothing.
pub fn apply(editor: &mut TasEditor, nes: &mut Nes, cmds: &[TasCmd]) {
    apply_within(editor, nes, cmds, RNMPROJ_DECODE_BUDGET);
}

/// The room a batch of commands has left in the project.
///
/// The project is measured once per batch, at the first command that grows
/// it; each command after that adds only its own difference, so a script
/// that fills a long log does not walk it again for every frame.
struct Room {
    budget: u64,
    /// The project's cost, or `None` until it is needed (again).
    used: Option<u64>,
    /// Whether a refusal has been reported: once per batch is enough.
    reported: bool,
}

impl Room {
    /// Whether replacing a part that costs `old` with one that costs `new`
    /// leaves a project that can be opened again. Asked before the change.
    ///
    /// A change that grows nothing is always allowed, also in a project that
    /// is past the budget already: the panel may have made it so.
    fn allows(&mut self, editor: &TasEditor, old: u64, new: u64) -> bool {
        if new == old {
            return true;
        }
        let used = self.used.unwrap_or_else(|| editor.project_cost());
        let after = used.saturating_sub(old).saturating_add(new);
        if new > old && after > self.budget {
            self.used = Some(used);
            if !self.reported {
                self.reported = true;
                eprintln!(
                    "rustynes: tastudio: a script's edit was refused: the project would be too \
                     large to open again ({after} bytes in memory, of {} allowed)",
                    self.budget
                );
            }
            return false;
        }
        self.used = Some(after);
        true
    }
}

/// [`apply`] against an explicit budget (the tests use a small one).
fn apply_within(editor: &mut TasEditor, nes: &mut Nes, cmds: &[TasCmd], budget: u64) {
    let mut room = Room {
        budget,
        used: None,
        reported: false,
    };
    // Named markers resolve to the frames they had when the batch began.
    let by_name = |c: &TasCmd| matches!(c, TasCmd::SetPlaybackMarker(_));
    let markers: HashMap<String, usize> = if cmds.iter().any(by_name) {
        editor.markers().map(|(f, l)| (l.to_owned(), f)).collect()
    } else {
        HashMap::new()
    };
    // Each input edit only invalidates the greenzone; the replay is the
    // `seek`. So edits accumulate and the cursor is re-sought ONCE: by the next
    // command that seeks, or at the end.
    let mut input_dirty = false;
    for cmd in cmds {
        match cmd {
            TasCmd::SetPlaybackFrame(f) => {
                input_dirty = false; // the seek subsumes a pending re-seek.
                editor.seek(nes, *f);
            }
            TasCmd::SetPlaybackMarker(name) => {
                if let Some(&f) = markers.get(name) {
                    input_dirty = false;
                    editor.seek(nes, f);
                }
            }
            TasCmd::SetMarker { frame, text } => {
                let old = editor.marker_cost(*frame);
                // A project file holds a frame number in 32 bits.
                if u32::try_from(*frame).is_ok() && room.allows(editor, old, label_cost(text.len()))
                {
                    editor.set_marker(*frame, text.clone());
                }
            }
            TasCmd::RemoveMarker(frame) => {
                editor.remove_marker(*frame);
                room.used = None;
            }
            TasCmd::SetInput {
                frame,
                port,
                buttons,
            } => {
                // Merge the edit into the frame's existing input for the
                // edited port. The script boundary rejects any `port > 1`;
                // this mirrors it, so one can never reach P2 here.
                let mut input = editor.input_at(*frame).unwrap_or_default();
                let pad = Buttons::from_bits_truncate(*buttons);
                match *port {
                    0 => input.p1 = pad,
                    1 => input.p2 = pad,
                    _ => continue,
                }
                if room.allows(editor, 0, editor.growth_cost(*frame)) {
                    input_dirty |= editor.set_input(*frame, input);
                }
            }
            _ => apply_to_branches(editor, nes, cmd, &mut room, &mut input_dirty),
        }
    }
    if input_dirty {
        let cursor = editor.cursor();
        editor.seek(nes, cursor);
    }
    debug_assert!(
        room.used.is_none_or(|used| used == editor.project_cost()),
        "the running total is the project's cost"
    );
}

/// The branch commands of [`apply_within`]. Scripts count branches from 1, the
/// editor from 0. `input_dirty` is whether an edit is waiting for its re-seek.
fn apply_to_branches(
    editor: &mut TasEditor,
    nes: &mut Nes,
    cmd: &TasCmd,
    room: &mut Room,
    input_dirty: &mut bool,
) {
    match cmd {
        TasCmd::LoadBranch(n) => {
            if let Some(i) = n.checked_sub(1)
                && editor.branch(i).is_some()
                && room.allows(
                    editor,
                    editor.timeline_cost(None),
                    editor.timeline_cost(Some(i)),
                )
            {
                if editor.load_branch(i, nes) {
                    *input_dirty = false; // the whole timeline was replaced.
                } else {
                    room.used = None;
                }
            }
        }
        TasCmd::SetBranchText { index, text } => {
            if let Some(i) = index.checked_sub(1)
                && let Some(b) = editor.branch(i)
                && room.allows(editor, b.text.len() as u64, text.len() as u64)
            {
                editor.set_branch_text(i, text.clone());
            }
        }
        // Both seek to the cursor, pending edits included. They are sought
        // here first, because the state they would keep is part of the cost.
        TasCmd::AddBranch { text } => {
            *input_dirty = false;
            let state = editor.state_at_cursor(nes);
            if room.allows(editor, 0, editor.fork_cost(state.len(), text.len())) {
                let i = editor.fork_at_cursor(state);
                editor.set_branch_text(i, text.clone());
            }
        }
        TasCmd::SaveBranch(n) => {
            if let Some(i) = n.checked_sub(1)
                && editor.branch(i).is_some()
            {
                *input_dirty = false;
                let state = editor.state_at_cursor(nes);
                // The branch keeps its text, so only the rest moves.
                let held = editor.branch(i).map_or(0, |b| b.state.len());
                let old = editor.timeline_cost(Some(i)) + held as u64;
                let new = editor.timeline_cost(None) + state.len() as u64;
                if room.allows(editor, old, new) {
                    editor.save_at_cursor(i, state);
                }
            }
        }
        TasCmd::RemoveBranch(n) => {
            if let Some(i) = n.checked_sub(1) {
                editor.delete_branch(i);
                room.used = None;
            }
        }
        TasCmd::MergeBranch {
            from,
            into,
            first,
            last,
        } => {
            let (from, into) = (from.checked_sub(1), into.checked_sub(1));
            if let Some((old, new)) = editor.merge_cost(from, into, &(*first..=*last))
                && room.allows(editor, old, new)
            {
                let changed = editor.merge_timelines(from, into, *first..=*last);
                *input_dirty |= into.is_none() && changed.is_some_and(|n| n > 0);
                // A merge may also drop the branch's state.
                room.used = None;
            }
        }
        // `SetRecording` and `SetLag`, and any variant added script-side
        // later (`TasCmd` is `#[non_exhaustive]`).
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_core::FrameInput;
    use rustynes_script::ScriptEngine;

    use crate::tastudio::rnmproj_decoded_cost_within;

    /// An editor over `nestest` whose working timeline holds A for 20 frames,
    /// with the cursor at frame 10.
    fn session() -> (Nes, TasEditor) {
        let rom = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/roms/nestest/nestest.nes");
        let mut nes = Nes::from_rom(&std::fs::read(rom).expect("nestest.nes is committed"))
            .expect("nestest loads");
        let mut ed = TasEditor::new_from_power_on(&mut nes, 1 << 24, 16);
        for f in 0..20 {
            ed.set_input(f, FrameInput::new(Buttons::A, Buttons::empty()));
        }
        ed.seek(&mut nes, 10);
        (nes, ed)
    }

    /// Run `body` as one frame callback against the session, the way
    /// `App::pump_scripts` does, and return what it logged. The probe console
    /// is separate, so the script's frame does not move the editor's.
    fn run(nes: &mut Nes, ed: &mut TasEditor, body: &str) -> Vec<String> {
        let mut engine = ScriptEngine::new().expect("engine");
        engine.set_tas_snapshot(snapshot(ed));
        engine
            .load(&format!("emu.onFrame(function() {body} end)"))
            .expect("load");
        engine.on_frame(nes).expect("the callback runs");
        apply(ed, nes, &engine.drain_tas_commands());
        engine.drain_log()
    }

    /// v3.8.2 (`T-LUA-TAS-EVENTS`) — a script hears of the edits that made cached
    /// states stale and of the branches loaded, whoever made them: the piano roll's
    /// calls on the editor here, and a script's own. An edit that made none stale is
    /// no event, nor is the replay that builds them again.
    #[test]
    fn a_script_hears_of_stale_states_and_loaded_branches() {
        let (mut nes, mut ed) = session();
        ed.seek(&mut nes, 20);
        assert_eq!(
            ed.take_events(),
            crate::tastudio::TasEvents::default(),
            "nobody listened"
        );
        ed.listen(Some(1));
        let mut engine = ScriptEngine::new().expect("engine");
        engine
            .load(
                "tastudio:ongreenzoneinvalidated(function(f) print('stale ' .. f) end) \
                 tastudio:onbranchload(function(i) print('loaded ' .. i) end)",
            )
            .expect("load");
        let said = |ed: &mut TasEditor| {
            fire(&engine, &ed.take_events()).expect("the callbacks run");
            engine.drain_log()
        };
        let b = FrameInput::new(Buttons::B, Buttons::empty());
        assert_eq!(said(&mut ed), [""; 0]);
        ed.set_input(18, b);
        assert_eq!(said(&mut ed), [""; 0], "no state is kept after frame 18");
        // States are kept at 0 and 16: two edits, one event, of the earlier, in
        // whichever order they come.
        for (input, frames) in [(b, [12, 9]), (FrameInput::default(), [9, 12])] {
            for frame in frames {
                ed.set_input(frame, input);
            }
            assert_eq!(said(&mut ed), ["stale 10"], "{frames:?}");
            ed.set_input(5, input);
            assert_eq!(said(&mut ed), [""; 0], "no state is left to go stale");
            ed.seek(&mut nes, 20);
            assert_eq!(said(&mut ed), [""; 0], "built again");
        }
        // Every other way to change the timeline tells it too.
        let last = ed.len() - 1;
        ed.insert_frame(8);
        assert_eq!(said(&mut ed), ["stale 8"], "inserted");
        ed.seek(&mut nes, 20);
        ed.delete_frame(6);
        assert_eq!(said(&mut ed), ["stale 6"], "deleted");
        ed.seek(&mut nes, 20);
        ed.create_branch(&mut nes);
        ed.set_input(4, FrameInput::new(Buttons::START, Buttons::empty()));
        ed.seek(&mut nes, 20);
        said(&mut ed);
        assert_eq!(ed.merge_timelines(Some(0), None, 0..=last), Some(1));
        assert_eq!(said(&mut ed), ["stale 5"], "merged");
        ed.seek(&mut nes, 20);
        ed.set_input(3, b);
        ed.seek(&mut nes, 20);
        assert!(ed.load_branch(0, &mut nes));
        let log = said(&mut ed);
        assert_eq!(log, ["stale 1", "loaded 1"]);
        ed.seek(&mut nes, 5);
        run(&mut nes, &mut ed, "tastudio:loadbranch(1)");
        assert!(said(&mut ed).contains(&"loaded 1".into()), "a script's own");

        // The number told is the branch's when it is told: two deleted in the same pass,
        // one before it and one that was loaded as well.
        ed.create_branch(&mut nes);
        ed.create_branch(&mut nes);
        let loaded = |log: Vec<String>| -> Vec<String> {
            log.into_iter()
                .filter(|l| l.starts_with("loaded"))
                .collect()
        };
        run(
            &mut nes,
            &mut ed,
            "tastudio:loadbranch(2) tastudio:loadbranch(3) tastudio:loadbranch(1) \
             tastudio:removebranch(1) tastudio:removebranch(1)",
        );
        assert_eq!(
            loaded(said(&mut ed)),
            ["loaded 1"],
            "the third, and it alone"
        );
        // Another project's branches are others.
        let project = ed.to_rnmproj();
        assert!(ed.load_branch(0, &mut nes));
        ed.load_rnmproj(&project).expect("loads");
        assert_eq!(loaded(said(&mut ed)), [""; 0]);
        // And a script that starts later hears nothing old.
        assert!(ed.load_branch(0, &mut nes));
        ed.listen(None);
        assert!(ed.load_branch(0, &mut nes));
        ed.listen(Some(2));
        assert_eq!(said(&mut ed), [""; 0]);
        // Nor does one that takes the place of another within a redraw.
        assert!(ed.load_branch(0, &mut nes));
        ed.listen(Some(3));
        assert_eq!(said(&mut ed), [""; 0]);
        assert!(ed.load_branch(0, &mut nes));
        ed.listen(Some(3));
        assert_eq!(loaded(said(&mut ed)), ["loaded 1"], "its own");
    }

    /// The ticket's gate: Lua adds, saves, removes, diffs and merges.
    #[test]
    fn lua_adds_saves_diffs_merges_and_removes_branches() {
        let (mut nes, mut ed) = session();
        run(&mut nes, &mut ed, "tastudio:addbranch('route a')");
        assert_eq!(ed.branch(0).unwrap().text, "route a");
        assert_eq!(ed.branch(0).unwrap().frame, 10);

        // Edit the working timeline, and fork it in the same batch: the
        // branch holds the edit and the state the edit leads to.
        run(
            &mut nes,
            &mut ed,
            "for f = 5, 9 do tastudio:submitinputchange(f, 0, 0x04) end
             tastudio:applyinputchanges()
             tastudio:addbranch('route b')",
        );
        let b = ed.branch(1).unwrap();
        assert_eq!((b.text.as_str(), b.parent), ("route b", Some(0)));
        assert_eq!(b.input_log[7].p1, Buttons::SELECT);
        let mut replay = Nes::from_rom(
            &std::fs::read(
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests/roms/nestest/nestest.nes"),
            )
            .unwrap(),
        )
        .unwrap();
        rustynes_core::power_on_for_movie(&mut replay);
        for input in &b.input_log[..10] {
            input.apply_to(&mut replay);
            replay.run_frame();
        }
        assert_eq!(b.state, replay.snapshot(), "the edited run's state");
        assert_ne!(b.state, ed.branch(0).unwrap().state, "which is another run");

        let log = run(
            &mut nes,
            &mut ed,
            "local b = tastudio:getbranches()
             emu.log(#b .. ' ' .. tostring(b[1].parent) .. ' ' .. b[2].parent
                 .. ' ' .. b[2].length .. ' ' .. tastudio:getcurrentbranch())
             local d = tastudio:diffbranches(1, 2)
             emu.log(#d .. ' ' .. d[1].first .. '-' .. d[1].last)
             emu.log(#tastudio:diffbranches(0, 2) .. ' ' .. #tastudio:diffbranches(1, 2, 10, 19))
             emu.log(tostring(tastudio:diffbranches(1, 3)))",
        );
        assert_eq!(log, ["2 nil 1 20 2", "1 5-9", "0 0", "nil"]);

        // Merge one frame of route b into route a, and route a's frame 7 into
        // the working timeline, then save the latter over route b.
        run(
            &mut nes,
            &mut ed,
            "tastudio:mergebranch(2, 1, 6, 6)
             tastudio:mergebranch(1, 0, 7, 7)
             tastudio:savebranch(2)",
        );
        let held = |i: usize| -> Vec<u8> {
            ed.branch(i).unwrap().input_log[4..9]
                .iter()
                .map(|f| f.p1.bits())
                .collect()
        };
        assert_eq!(held(0), [1, 1, 4, 1, 1]);
        assert_eq!(held(1), [1, 4, 4, 1, 4]);

        run(&mut nes, &mut ed, "tastudio:removebranch(1)");
        assert_eq!(ed.branch_count(), 1);
        let left = ed.branch(0).unwrap();
        assert_eq!((left.text.as_str(), left.parent), ("route b", None));
    }

    /// A compare returns so many runs and says where the next one starts; going
    /// on from there gives every run once. Exactly as many is not more.
    #[test]
    fn a_long_compare_is_given_in_parts() {
        const MOST: usize = rustynes_script::MAX_DIFF_RUNS;
        let (mut nes, mut ed) = session();
        ed.create_branch(&mut nes);
        // The branch has 20 frames and the working timeline runs in between.
        let differ = |ed: &mut TasEditor, runs: usize| {
            for n in 0..runs {
                let b = FrameInput::new(Buttons::B, Buttons::empty());
                ed.set_input(2 * n, b);
            }
        };
        // Give the branch a long log of the same input first.
        for f in 20..2 * (MOST + 10) {
            ed.set_input(f, FrameInput::default());
        }
        ed.save_branch(0, &mut nes);
        let body = "local total, from, calls = 0, 0, 0
             while from do
               local runs, more = tastudio:diffbranches(0, 1, from)
               total, from, calls = total + #runs, more, calls + 1
             end
             local runs, more = tastudio:diffbranches(0, 1)
             emu.log(#runs .. ' ' .. tostring(more) .. ' ' .. total .. ' ' .. calls)";
        differ(&mut ed, MOST);
        let log = run(&mut nes, &mut ed, body);
        assert_eq!(log, [format!("{MOST} nil {MOST} 1")]);
        differ(&mut ed, MOST + 3);
        let log = run(&mut nes, &mut ed, body);
        assert_eq!(log, [format!("{MOST} {} {} 2", 2 * MOST, MOST + 3)]);
    }

    /// `loadbranch(n)` loads the branch `getbranches()[n]` describes. Until
    /// v3.8.0 the host counted it from 0, so it loaded the next one.
    #[test]
    fn lua_loads_the_branch_it_names() {
        let (mut nes, mut ed) = session();
        run(&mut nes, &mut ed, "tastudio:addbranch('first')");
        ed.set_input(0, FrameInput::new(Buttons::B, Buttons::empty()));
        run(&mut nes, &mut ed, "tastudio:addbranch('second')");
        run(&mut nes, &mut ed, "tastudio:loadbranch(1)");
        assert_eq!(ed.current_branch(), Some(0));
        assert_eq!(ed.input_at(0).unwrap().p1, Buttons::A);
        // Branch numbers a script gets wrong do nothing.
        run(
            &mut nes,
            &mut ed,
            "tastudio:loadbranch(0) tastudio:savebranch(0) tastudio:removebranch(0)
             tastudio:removebranch(9) tastudio:setbranchtext(0, 'x')
             tastudio:mergebranch(9, 0, 0, 5)",
        );
        assert_eq!((ed.branch_count(), ed.current_branch()), (2, Some(0)));
        assert_eq!(ed.branch(0).unwrap().text, "first");
    }

    /// A session with a root branch, a second one whose log is longer than the
    /// working timeline, and a marker: something for every call to grow.
    fn growable() -> (Nes, TasEditor) {
        let (mut nes, mut ed) = session();
        ed.set_marker(3, "m");
        ed.create_branch(&mut nes);
        for f in 20..60 {
            ed.set_input(f, FrameInput::new(Buttons::B, Buttons::empty()));
        }
        ed.create_branch(&mut nes);
        assert!(ed.load_branch(0, &mut nes));
        (nes, ed)
    }

    /// Every call that can grow a project is refused one byte short of what
    /// the project would then cost, changing nothing, and allowed at exactly
    /// that. The cost is the loader's own, so what is allowed opens again.
    #[test]
    fn no_call_grows_a_project_past_what_can_be_opened() {
        let text = || "a longer text".to_owned();
        let merge = |from, into| TasCmd::MergeBranch {
            from,
            into,
            first: 10,
            last: 59,
        };
        let calls = [
            TasCmd::SetMarker {
                frame: 7,
                text: String::new(),
            },
            TasCmd::SetMarker {
                frame: 3,
                text: text(),
            },
            TasCmd::SetInput {
                frame: 90,
                port: 0,
                buttons: 1,
            },
            TasCmd::AddBranch { text: text() },
            TasCmd::SetBranchText {
                index: 1,
                text: text(),
            },
            TasCmd::LoadBranch(2),
            merge(2, 1),
            merge(2, 0),
        ];
        for call in calls {
            let grown = {
                let (mut nes, mut ed) = growable();
                let before = ed.project_cost();
                apply_within(&mut ed, &mut nes, std::slice::from_ref(&call), u64::MAX);
                assert!(ed.project_cost() > before, "{call:?} grows the project");
                rnmproj_decoded_cost_within(&ed.to_rnmproj(), u64::MAX).unwrap()
            };
            for (budget, allowed) in [(grown - 1, false), (grown, true)] {
                let (mut nes, mut ed) = growable();
                let before = ed.to_rnmproj();
                apply_within(&mut ed, &mut nes, std::slice::from_ref(&call), budget);
                assert_eq!(ed.to_rnmproj() != before, allowed, "{call:?} at {budget}");
            }
        }
    }

    /// Saving over a branch counts only the difference, so it is possible in a
    /// project with no room for another branch.
    #[test]
    fn a_save_is_charged_the_difference() {
        let grown = |budget| {
            let (mut nes, mut ed) = growable();
            let add = TasCmd::SetInput {
                frame: 90,
                port: 0,
                buttons: 1,
            };
            apply_within(&mut ed, &mut nes, &[add], u64::MAX);
            let before = (ed.project_cost(), ed.to_rnmproj());
            apply_within(&mut ed, &mut nes, &[TasCmd::SaveBranch(1)], budget);
            (before.0, ed.project_cost(), ed.to_rnmproj() != before.1)
        };
        let (before, after, changed) = grown(u64::MAX);
        assert!(changed && after > before);
        assert!(!grown(after - 1).2);
        assert_eq!(grown(after), (before, after, true));
    }

    /// A project past the limit (the panel can make one) can still be edited
    /// and made smaller.
    #[test]
    fn a_project_past_the_limit_can_shrink() {
        let (mut nes, mut ed) = growable();
        let over = ed.project_cost();
        let shrink = [
            TasCmd::SetInput {
                frame: 2,
                port: 0,
                buttons: 2,
            },
            TasCmd::SetBranchText {
                index: 1,
                text: String::new(),
            },
            TasCmd::SetMarker {
                frame: 3,
                text: String::new(),
            },
            TasCmd::SaveBranch(2),
            TasCmd::RemoveBranch(1),
        ];
        apply_within(&mut ed, &mut nes, &shrink, 1);
        assert_eq!(ed.input_at(2).unwrap().p1, Buttons::B);
        assert_eq!(ed.marker_at(3), Some(""));
        assert_eq!(ed.branch_count(), 1);
        assert_eq!(ed.branch(0).unwrap().input_log.len(), 20);
        assert!(ed.project_cost() < over);
    }

    /// Branches whose state a merge dropped still hold their whole log. A
    /// script that adds them without end, in one batch or over many, stops at
    /// the limit, and the project it built saves and opens under it.
    #[test]
    fn a_project_filled_by_a_script_opens_again() {
        let fill = |batch: usize| {
            let (mut nes, mut ed) = session();
            let each = ed.timeline_cost(None);
            // A fork needs room for its state until the merge drops it.
            let state = nes.snapshot().len() as u64;
            let budget = ed.project_cost() + state + 8 * each;
            for _ in 0..40 / batch {
                let mut cmds = Vec::new();
                for _ in 0..batch {
                    let n = ed.branch_count() + 1 + cmds.len() / 4;
                    cmds.push(TasCmd::SetInput {
                        frame: 0,
                        port: 0,
                        buttons: 1,
                    });
                    cmds.push(TasCmd::AddBranch {
                        text: "filled".to_owned(),
                    });
                    cmds.push(TasCmd::SetInput {
                        frame: 0,
                        port: 0,
                        buttons: 2,
                    });
                    cmds.push(TasCmd::MergeBranch {
                        from: 0,
                        into: n,
                        first: 0,
                        last: 0,
                    });
                }
                apply_within(&mut ed, &mut nes, &cmds, budget);
            }
            let count = ed.branch_count();
            assert!((5..40).contains(&count), "stopped at the limit: {count}");
            assert!((0..count).all(|i| ed.branch(i).unwrap().state.is_empty()));
            let file = ed.to_rnmproj();
            assert_eq!(
                rnmproj_decoded_cost_within(&file, budget),
                Ok(ed.project_cost())
            );
            let (_, mut opened) = session();
            opened.load_rnmproj_within(&file, budget).expect("opens");
            assert_eq!(opened.to_rnmproj(), file);
            count
        };
        assert_eq!(fill(1), fill(20), "one batch or many, the same limit");
    }

    /// A frame number from a script is any number: one past the limit is
    /// refused without walking there, and a marker the file could not name is
    /// not kept.
    #[test]
    fn a_frame_out_of_reach_is_refused() {
        let (mut nes, mut ed) = growable();
        let before = ed.to_rnmproj();
        for frame in [1 << 31, 1 << 32, usize::MAX] {
            let input = TasCmd::SetInput {
                frame,
                port: 0,
                buttons: 1,
            };
            apply(&mut ed, &mut nes, &[input]);
        }
        for frame in [1 << 32, usize::MAX] {
            let text = String::new();
            apply(&mut ed, &mut nes, &[TasCmd::SetMarker { frame, text }]);
        }
        assert_eq!(ed.to_rnmproj(), before);
        let text = String::new();
        let frame = u32::MAX as usize;
        apply(&mut ed, &mut nes, &[TasCmd::SetMarker { frame, text }]);
        assert_eq!(ed.marker_at(frame), Some(""));
    }
}
