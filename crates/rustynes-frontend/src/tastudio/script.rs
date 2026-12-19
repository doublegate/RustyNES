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

use super::TasEditor;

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

/// Apply a frame's queued commands to the editor, in order.
///
/// Edits re-seek the editor so `nes` tracks the change, by the same
/// deterministic replay the panel uses. Commands the editor model has no place
/// for (`SetRecording`, `SetLag`) do nothing.
pub fn apply(editor: &mut TasEditor, nes: &mut Nes, cmds: &[TasCmd]) {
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
            TasCmd::SetMarker { frame, text } => editor.set_marker(*frame, text.clone()),
            TasCmd::RemoveMarker(frame) => editor.remove_marker(*frame),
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
                input_dirty |= editor.set_input(*frame, input);
            }
            // Scripts count branches from 1, the editor from 0.
            TasCmd::LoadBranch(n) => {
                if let Some(i) = n.checked_sub(1)
                    && editor.load_branch(i, nes)
                {
                    input_dirty = false; // the whole timeline was replaced.
                }
            }
            TasCmd::SetBranchText { index, text } => {
                if let Some(i) = index.checked_sub(1) {
                    editor.set_branch_text(i, text.clone());
                }
            }
            // Both seek to the cursor, pending edits included.
            TasCmd::AddBranch { text } => {
                if editor.branches_are_full() {
                    eprintln!(
                        "rustynes: tastudio:addbranch refused: the branches already hold as much \
                         as a project can"
                    );
                    continue;
                }
                let i = editor.create_branch(nes);
                editor.set_branch_text(i, text.clone());
                input_dirty = false;
            }
            TasCmd::SaveBranch(n) => {
                if let Some(i) = n.checked_sub(1)
                    && editor.save_branch(i, nes)
                {
                    input_dirty = false;
                }
            }
            TasCmd::RemoveBranch(n) => {
                if let Some(i) = n.checked_sub(1) {
                    editor.delete_branch(i);
                }
            }
            TasCmd::MergeBranch {
                from,
                into,
                first,
                last,
            } => {
                let into = into.checked_sub(1);
                let changed = editor.merge_timelines(from.checked_sub(1), into, *first..=*last);
                input_dirty |= into.is_none() && changed.is_some_and(|n| n > 0);
            }
            // `SetRecording` and `SetLag`, and any variant added script-side
            // later (`TasCmd` is `#[non_exhaustive]`).
            _ => {}
        }
    }
    if input_dirty {
        let cursor = editor.cursor();
        editor.seek(nes, cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_core::FrameInput;
    use rustynes_script::ScriptEngine;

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
}
