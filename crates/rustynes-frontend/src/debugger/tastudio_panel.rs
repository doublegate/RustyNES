//! `TAStudio` piano-roll editor panel (v1.6.0 "Studio" Workstream A2).
//!
//! The graphical face of the [`TasEditor`](crate::tastudio::TasEditor) model
//! (A1/A3/A4): a vertically-scrolling **piano-roll** where each row is one
//! frame and each column is one controller button, modelled on `BizHawk`'s
//! `TAStudio` and FCEUX's TAS Editor.
//!
//! Like every other tool window (`replay_panel` / `netplay_panel` / …) this is
//! a **control + read-out surface only**. It never touches the emulator inside
//! the egui closure — the [`TasEditor`] needs `&mut Nes` for seek / branch /
//! record, which the app holds under the emu lock. Every edit is recorded as a
//! [`TasRequest`] that the app drains after the egui pass and applies under the
//! lock (the same `take_*` pattern the other panels use). Because the editor's
//! seek re-derives state by replaying inputs, the result stays bit-identical —
//! no new determinism surface (see `CLAUDE.md`).
//!
//! The grid renders only the visible rows via [`egui::ScrollArea::show_rows`],
//! so a 100k-frame movie costs the same per frame as a 100-frame one.

use crate::tastudio::TasEditor;
use rustynes_core::{Buttons, FrameInput};

use super::tas_cells::CellLook;

/// The eight standard-controller buttons in wire / display order
/// (`A, B, Select, Start, Up, Down, Left, Right`) with a one-glyph column
/// label. Matches [`Buttons`]'s bit order (LSB first).
const BUTTONS: [(Buttons, &str); 8] = [
    (Buttons::A, "A"),
    (Buttons::B, "B"),
    (Buttons::SELECT, "s"),
    (Buttons::START, "S"),
    (Buttons::UP, "U"),
    (Buttons::DOWN, "D"),
    (Buttons::LEFT, "L"),
    (Buttons::RIGHT, "R"),
];

/// A user action requested from the `TAStudio` window, drained by the app after
/// the egui pass and applied to the `TasEditor` + `Nes` under the emu lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TasRequest {
    /// Move the edit/playback cursor to this frame (deterministic re-derive).
    Seek(usize),
    /// Replace the input at this frame with the given value (button edit).
    SetInput {
        /// Target frame index.
        frame: usize,
        /// The new full per-frame input.
        input: FrameInput,
    },
    /// Set or rename a marker label at this frame.
    SetMarker {
        /// Target frame index.
        frame: usize,
        /// The marker label.
        label: String,
    },
    /// Remove the marker at this frame.
    RemoveMarker(usize),
    /// Insert a blank frame at the cursor (shifts later frames down).
    InsertFrame(usize),
    /// Delete the frame at the cursor (shifts later frames up).
    DeleteFrame(usize),
    /// Fork the current timeline into a new branch.
    CreateBranch,
    /// Restore branch `idx`.
    LoadBranch(usize),
    /// Delete branch `idx`.
    DeleteBranch(usize),
    /// v3.8.0 — overwrite branch `idx` with the working timeline.
    SaveBranch(usize),
    /// v3.8.0 — set branch `idx`'s annotation.
    SetBranchText {
        /// The branch.
        idx: usize,
        /// Its new text.
        text: String,
    },
    /// v3.8.0 — copy a range of a branch's input into the working timeline.
    MergeBranch {
        /// The branch to copy from.
        from: usize,
        /// The first frame copied.
        first: usize,
        /// The last frame copied (inclusive).
        last: usize,
    },
    /// Write the project to a `.rnmproj` file (app opens the save dialog).
    SaveProject,
    /// Load a project from a `.rnmproj` file (app opens the open dialog).
    LoadProject,
    /// v1.8.9 — stamp an input-macro pattern into the log starting at `start`
    /// (one `set_input` per frame).
    StampMacro {
        /// First frame to write.
        start: usize,
        /// The per-frame pattern.
        frames: Vec<FrameInput>,
    },
    /// v2.1.10 "Creator Tools" (B8) — enable / move (`Some((start, end))`) or
    /// disable (`None`) the force-greenzone range: guarantee a cached save-state
    /// at every frame in the range so scrubbing there is instant.
    SetForcedGreenzone(Option<(usize, usize)>),
}

impl TasRequest {
    /// Whether it runs or loads the console itself (v3.8.3). An edit of the input does so
    /// later, by the seek that follows the batch.
    pub const fn moves_the_console(&self) -> bool {
        // Each by its name, so that a new one has to say.
        match self {
            Self::Seek(_) | Self::CreateBranch | Self::LoadBranch(_) | Self::SaveBranch(_) => true,
            Self::SetInput { .. }
            | Self::SetMarker { .. }
            | Self::RemoveMarker(_)
            | Self::InsertFrame(_)
            | Self::DeleteFrame(_)
            | Self::DeleteBranch(_)
            | Self::SetBranchText { .. }
            | Self::MergeBranch { .. }
            | Self::SaveProject
            | Self::LoadProject
            | Self::StampMacro { .. }
            | Self::SetForcedGreenzone(_) => false,
        }
    }
}

/// An in-progress left-drag that paints one button column to a single value,
/// so dragging down a column sets/clears a run of frames in one gesture
/// (`BizHawk`'s "draw input" behaviour). The painted value is fixed at
/// drag-start (`!current` of the first cell) so the drag is idempotent.
#[derive(Clone, Copy)]
struct PaintDrag {
    /// Controller port being painted (0 = P1, 1 = P2).
    port: u8,
    /// The button column being painted.
    button: Buttons,
    /// `true` = press the button on every dragged frame, `false` = release.
    set: bool,
    /// Frames already painted this drag (so we don't re-emit per egui frame).
    last_frame: usize,
}

/// Persistent TAStudio-window UI state (pending requests + view toggles).
pub struct TasStudioPanelState {
    /// Pending actions, drained by the app each frame.
    requests: Vec<TasRequest>,
    /// Active column drag-paint, if any.
    paint: Option<PaintDrag>,
    /// Show the player-2 button columns.
    show_p2: bool,
    /// Keep the cursor row scrolled into view as playback advances.
    follow_cursor: bool,
    /// One-shot: scroll this frame's row into view on the next render.
    scroll_to: Option<usize>,
    /// Last cursor frame observed, so `follow_cursor` can detect advancement
    /// (playback / seek) and auto-scroll without fighting a manual scroll.
    last_cursor: Option<usize>,
    /// v1.8.9 — the input-macro / pattern bank (session-local; record from the
    /// cursor, stamp at the cursor).
    macros: crate::input_macros::MacroBank,
    /// v1.8.9 — number of frames to capture when recording a new macro.
    macro_len: usize,
    /// v3.8.0 — the branch compared with the working timeline, if any.
    compare: Option<Compare>,
    /// v3.8.0 — the inclusive frame range the branches' Merge button copies.
    merge_range: (usize, usize),
    /// v3.8.0 — the branch name being typed, if any.
    naming: Option<Naming>,
    /// v3.8.3 (`T-LUA-TAS-CELLS`) — what a script says of the cells.
    pub(super) cells: super::tas_cells::TasCells,
}

/// v3.8.0 — a branch name being typed and not yet sent.
struct Naming {
    /// The numbering the branch's number belongs to.
    numbering: u64,
    /// The branch.
    branch: usize,
    /// What has been typed.
    text: String,
}

/// v3.8.0 (`T-TAS-BRANCH-TREE`) — a branch compared with the working timeline.
struct Compare {
    /// The branch.
    branch: usize,
    /// The editor's branch numbering it was opened under.
    numbering: u64,
    /// The editor revision `runs` was computed at, so the compare runs once
    /// per edit rather than once per drawn frame.
    revision: u64,
    /// The runs of frames that differ (inclusive).
    runs: Vec<(usize, usize)>,
}

impl Compare {
    /// Compare `branch` with `editor`'s working timeline, or `None` if there
    /// is no such branch.
    fn new(editor: &TasEditor, branch: usize) -> Option<Self> {
        Some(Self {
            branch,
            numbering: editor.branch_numbering(),
            revision: editor.revision(),
            runs: editor.diff_timelines(Some(branch), None, None)?,
        })
    }

    /// The same compare after an edit, or `None` if the branches have been
    /// renumbered since: its number may now name another branch, and Merge
    /// would copy from that one.
    fn refresh(&self, editor: &TasEditor) -> Option<Self> {
        (self.numbering == editor.branch_numbering())
            .then(|| Self::new(editor, self.branch))
            .flatten()
    }
}

impl Default for TasStudioPanelState {
    fn default() -> Self {
        Self {
            requests: Vec::new(),
            paint: None,
            show_p2: false,
            follow_cursor: true,
            scroll_to: None,
            last_cursor: None,
            macros: crate::input_macros::MacroBank::default(),
            macro_len: 8,
            compare: None,
            merge_range: (0, 0),
            naming: None,
            cells: super::tas_cells::TasCells::default(),
        }
    }
}

impl TasStudioPanelState {
    /// Drain the pending requests (the app applies them under the emu lock).
    pub fn take_requests(&mut self) -> Vec<TasRequest> {
        core::mem::take(&mut self.requests)
    }

    fn emit(&mut self, req: TasRequest) {
        self.requests.push(req);
    }

    /// What is being typed as the name of branch `idx`, if anything. A branch
    /// is its number and the numbering that belongs to, so after a delete what
    /// was typed is not shown for whichever branch has the number now.
    fn typed_name(&self, editor: &TasEditor, idx: usize) -> Option<&str> {
        let n = self.naming.as_ref()?;
        ((n.numbering, n.branch) == (editor.branch_numbering(), idx)).then_some(&n.text)
    }

    /// Keep what has been typed as the name of branch `idx` so far.
    fn type_name(&mut self, editor: &TasEditor, idx: usize, text: String) {
        if self.typed_name(editor, idx).is_none() {
            self.leave_name(editor);
        }
        self.naming = Some(Naming {
            numbering: editor.branch_numbering(),
            branch: idx,
            text,
        });
    }

    /// The name field was left, or is gone with the panel: send what was typed,
    /// once, if it is a change and its branch is still there under that number.
    fn leave_name(&mut self, editor: &TasEditor) {
        let Some(Naming {
            numbering,
            branch: idx,
            text,
        }) = self.naming.take()
        else {
            return;
        };
        if numbering == editor.branch_numbering()
            && editor.branch(idx).is_some_and(|b| b.text != text)
        {
            // Before whatever the click that left the field asked for: a delete
            // would renumber the branches first.
            self.requests
                .insert(0, TasRequest::SetBranchText { idx, text });
        }
    }

    /// The panel was not drawn in this pass. If it is not in a window of its
    /// own either, a name being typed has nowhere left to be finished.
    pub(super) fn not_drawn(
        &mut self,
        detached: &std::collections::HashSet<&'static str>,
        editor: Option<&TasEditor>,
    ) {
        // A pass that draws one detached window draws no other panel.
        if super::current_detach_target().is_none() && !detached.contains(WINDOW) {
            // Nobody sees a cell, so no script is asked about one.
            self.cells.begin();
            if let Some(editor) = editor {
                self.leave_name(editor);
            }
        }
    }
}

/// Toggle one `button` of `port` in `input`, returning the edited frame.
/// Pure (no egui / no emulator) so the piano-roll's core edit is unit-tested.
#[must_use]
fn toggle_button(mut input: FrameInput, port: u8, button: Buttons) -> FrameInput {
    let pad = if port == 0 {
        &mut input.p1
    } else {
        &mut input.p2
    };
    pad.toggle(button);
    input
}

/// Set or clear one `button` of `port` in `input` (drag-paint), returning the
/// edited frame. Pure, so it is unit-tested alongside [`toggle_button`].
#[must_use]
fn paint_button(mut input: FrameInput, port: u8, button: Buttons, set: bool) -> FrameInput {
    let pad = if port == 0 {
        &mut input.p1
    } else {
        &mut input.p2
    };
    pad.set(button, set);
    input
}

/// Visual classification of a piano-roll row, driving its background tint.
/// Pure function of the editor state so the colour policy is testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    /// The current edit/playback cursor frame.
    Cursor,
    /// A lag frame (the program polled no controller this frame).
    Lag,
    /// A frame bearing a named marker.
    Marker,
    /// An ordinary frame inside the emulated greenzone.
    Played,
    /// A frame past everything emulated so far (blank, appendable).
    Future,
}

/// Classify `frame` for row tinting. Cursor wins over marker wins over lag.
#[must_use]
fn row_kind(editor: &TasEditor, frame: usize) -> RowKind {
    if frame == editor.cursor() {
        RowKind::Cursor
    } else if editor.marker_at(frame).is_some() {
        RowKind::Marker
    } else if editor.lag_at(frame) == Some(true) {
        RowKind::Lag
    } else if frame < editor.len() {
        RowKind::Played
    } else {
        RowKind::Future
    }
}

fn row_tint(kind: RowKind) -> Option<egui::Color32> {
    match kind {
        RowKind::Cursor => Some(egui::Color32::from_rgb(0x35, 0x55, 0x88)),
        RowKind::Marker => Some(egui::Color32::from_rgb(0x5a, 0x4a, 0x20)),
        RowKind::Lag => Some(egui::Color32::from_rgb(0x4a, 0x22, 0x22)),
        RowKind::Played | RowKind::Future => None,
    }
}

/// How many empty appendable rows to show past the input log so the user can
/// extend the movie by painting into the future.
const FUTURE_PAD: usize = 8;

/// The panel's window id.
const WINDOW: &str = "tas";

pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut TasStudioPanelState,
    editor: Option<&TasEditor>,
) {
    let mut drawn = false;
    super::detachable_window(
        ctx,
        detached,
        WINDOW,
        "TAStudio",
        super::WindowCfg {
            default_size: Some([460.0, 520.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            let Some(editor) = editor else {
                ui.weak("No TAStudio session. Load a ROM and open TAStudio from Tools.");
                return;
            };
            drawn = true;

            // Follow-cursor: when enabled, auto-scroll to the cursor row only
            // when it actually advances (playback / seek), so a manual scroll
            // isn't yanked back every frame while the cursor sits still.
            if state.follow_cursor && state.last_cursor != Some(editor.cursor()) {
                state.scroll_to = Some(editor.cursor());
            }
            state.last_cursor = Some(editor.cursor());

            header(ui, state, editor);
            ui.separator();
            branches(ui, state, editor);
            ui.separator();
            macros(ui, state, editor);
            ui.separator();
            grid(ui, state, editor);
        },
    );
    if !drawn {
        // Collapsed, or closed by its own button.
        state.not_drawn(detached, editor);
    }
}

/// v1.8.9 — the input-macro / pattern bank: record a pattern from the cursor and
/// stamp a saved pattern at the cursor (the FCEUX / `BizHawk` pattern-paint).
fn macros(ui: &mut egui::Ui, state: &mut TasStudioPanelState, editor: &TasEditor) {
    let cursor = editor.cursor();
    ui.collapsing("Macros", |ui| {
        ui.horizontal(|ui| {
            ui.label("Record");
            ui.add(
                egui::DragValue::new(&mut state.macro_len)
                    .range(1..=600)
                    .suffix(" fr"),
            );
            if ui
                .button("\u{23fa} from cursor")
                .on_hover_text("Capture this many frames starting at the cursor as a macro")
                .clicked()
            {
                let frames = editor.extract_macro(cursor, state.macro_len.max(1));
                let name = format!("macro {}", state.macros.macros.len() + 1);
                state
                    .macros
                    .macros
                    .push(crate::input_macros::InputMacro { name, frames });
            }
        });
        // Collect actions during the immutable iter, apply after.
        let mut stamp: Option<Vec<FrameInput>> = None;
        let mut remove: Option<usize> = None;
        for (i, m) in state.macros.macros.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{} ({} fr)", m.name, m.frames.len()));
                if ui
                    .button("Stamp")
                    .on_hover_text("Stamp this pattern at the cursor")
                    .clicked()
                {
                    stamp = Some(m.frames.clone());
                }
                if ui.button("\u{2716}").on_hover_text("Delete").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(frames) = stamp {
            state.emit(TasRequest::StampMacro {
                start: cursor,
                frames,
            });
        }
        if let Some(i) = remove {
            state.macros.macros.remove(i);
        }
    });
}

fn header(ui: &mut egui::Ui, state: &mut TasStudioPanelState, editor: &TasEditor) {
    ui.horizontal(|ui| {
        ui.strong("Frame:");
        ui.monospace(format!("{} / {}", editor.cursor(), editor.len()));
        ui.separator();
        ui.strong("Lag:");
        ui.monospace(format!("{}", editor.lag_count()));
    });
    ui.horizontal(|ui| {
        if ui
            .button(format!("{} Branch", crate::icons::glyph::CODE_BRANCH))
            .on_hover_text("Fork the current timeline into a new branch")
            .clicked()
        {
            state.emit(TasRequest::CreateBranch);
        }
        if ui
            .button("+ Frame")
            .on_hover_text("Insert a blank frame at the cursor")
            .clicked()
        {
            state.emit(TasRequest::InsertFrame(editor.cursor()));
        }
        if ui
            .button("- Frame")
            .on_hover_text("Delete the frame at the cursor")
            .clicked()
        {
            state.emit(TasRequest::DeleteFrame(editor.cursor()));
        }
        // `.rnmproj` file I/O uses the native file dialog; the browser build
        // has no equivalent yet, so these buttons are native-only (showing
        // them on wasm would be misleading no-ops).
        #[cfg(not(target_arch = "wasm32"))]
        {
            ui.separator();
            if ui
                .button("💾 Save")
                .on_hover_text("Save project (.rnmproj)")
                .clicked()
            {
                state.emit(TasRequest::SaveProject);
            }
            if ui
                .button("📂 Load")
                .on_hover_text("Load project (.rnmproj)")
                .clicked()
            {
                state.emit(TasRequest::LoadProject);
            }
        }
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.show_p2, "Show P2");
        ui.checkbox(&mut state.follow_cursor, "Follow cursor");
        if ui
            .button("⏷ Cursor")
            .on_hover_text("Scroll the cursor row into view")
            .clicked()
        {
            state.scroll_to = Some(editor.cursor());
        }
        // v2.1.10 "Creator Tools" (B8) — force-greenzone toggle. When enabled it
        // guarantees a cached state at every frame in the recent window ending at
        // the cursor (capped span), so scrubbing / rewinding there is instant. A
        // pure caching optimisation — it never alters the deterministic timeline.
        ui.separator();
        let mut forced = editor.forced_greenzone_range().is_some();
        if ui
            .checkbox(&mut forced, "Force GZ")
            .on_hover_text(
                "Force-cache a save-state at every frame in the recent window \
                 (up to ~3 min) for instant scrubbing",
            )
            .changed()
        {
            if forced {
                let cursor = editor.cursor();
                let start = cursor.saturating_sub(crate::tastudio::MAX_FORCED_GREENZONE_FRAMES - 1);
                state.emit(TasRequest::SetForcedGreenzone(Some((start, cursor))));
            } else {
                state.emit(TasRequest::SetForcedGreenzone(None));
            }
        }
    });
}

/// v3.8.0 — a branch's name. What is typed is kept in the panel and sent once,
/// when the field is left: each edit of a branch makes the editor's snapshot for
/// scripts, and an open compare, out of date.
fn name_field(
    ui: &mut egui::Ui,
    state: &mut TasStudioPanelState,
    editor: &TasEditor,
    idx: usize,
) -> egui::Response {
    let saved = || editor.branch(idx).map_or("", |b| b.text.as_str());
    let typed = state.typed_name(editor, idx);
    let mut text = typed.unwrap_or_else(saved).to_owned();
    let field = ui.add(
        egui::TextEdit::singleline(&mut text)
            // Its own identity, so a delete does not hand the focus to whichever
            // branch moves into this row.
            .id_salt(("tas_branch_name", editor.branch_numbering(), idx))
            .hint_text("name")
            .desired_width(90.0),
    );
    if field.changed() {
        state.type_name(editor, idx, text);
    }
    // Not `lost_focus`: a panel moved to its own window, or back, is drawn by
    // another egui context, where the field never had it.
    if !field.has_focus() && state.typed_name(editor, idx).is_some() {
        state.leave_name(editor);
    }
    field
}

/// The frames to select for a merge when a run of differing frames is picked:
/// as much of it as a branch of `held` frames has, or `None` if it ends sooner.
fn mergeable((first, last): (usize, usize), held: usize) -> Option<(usize, usize)> {
    (first < held).then(|| (first, last.min(held - 1)))
}

/// Whether merging these frames from a branch of `held` frames copies what they
/// say: they are in order and the branch has all of them.
const fn can_merge((first, last): (usize, usize), held: usize) -> bool {
    first <= last && last < held
}

fn branches(ui: &mut egui::Ui, state: &mut TasStudioPanelState, editor: &TasEditor) {
    let count = editor.branch_count();
    if count == 0 {
        ui.weak("No branches. Use Branch to fork a timeline.");
        return;
    }
    ui.strong(format!("Branches ({count})"));
    // An edit may have changed the compare, or renumbered the branches.
    // Or this may be another game's editor altogether.
    if let Some(c) = &state.compare
        && (c.numbering, c.revision) != (editor.branch_numbering(), editor.revision())
    {
        state.compare = c.refresh(editor);
    }
    egui::ScrollArea::vertical()
        .id_salt("tas_branches")
        .max_height(110.0)
        .show(ui, |ui| {
            for (idx, depth) in editor.branch_tree() {
                let Some(branch) = editor.branch(idx) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    // Numbered from 1, as the Lua API counts them. The indent
                    // stops growing, so a long chain stays on screen.
                    #[allow(clippy::cast_precision_loss)] // at most 16
                    ui.add_space(12.0 * depth.min(16) as f32);
                    let here = editor.current_branch() == Some(idx);
                    let label = format!("#{} @ frame {}", idx + 1, branch.frame);
                    let mut label = egui::RichText::new(label).monospace();
                    if here {
                        label = label.strong().underline();
                    }
                    let label = ui.label(label);
                    if here {
                        label.on_hover_text("The current branch: a new one is forked from it");
                    }
                    name_field(ui, state, editor, idx);
                    if ui.small_button("Load").clicked() {
                        state.emit(TasRequest::LoadBranch(idx));
                    }
                    if ui
                        .small_button("Save")
                        .on_hover_text("Overwrite this branch with the working timeline")
                        .clicked()
                    {
                        state.emit(TasRequest::SaveBranch(idx));
                    }
                    if ui
                        .small_button("Diff")
                        .on_hover_text("Compare this branch's input with the working timeline")
                        .clicked()
                    {
                        state.compare = Compare::new(editor, idx);
                        // The range was picked in another compare.
                        state.merge_range = (0, 0);
                    }
                    if ui
                        .small_button("🗑")
                        .on_hover_text("Delete branch")
                        .clicked()
                    {
                        state.emit(TasRequest::DeleteBranch(idx));
                    }
                });
            }
        });
    compare_row(ui, state, editor);
}

/// v3.8.0 — the open compare: each run of differing frames as a button that
/// selects it, and the merge of the selected range into the working timeline.
fn compare_row(ui: &mut egui::Ui, state: &mut TasStudioPanelState, editor: &TasEditor) {
    /// Runs listed; a compare of unrelated timelines can have thousands.
    const LISTED: usize = 12;
    let Some(compare) = &state.compare else {
        return;
    };
    let from = compare.branch;
    let held = editor.branch(from).map_or(0, |b| b.input_log.len());
    let mut select = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(format!(
            "#{} differs from the working timeline in {} range(s):",
            from + 1,
            compare.runs.len()
        ));
        for &run in compare.runs.iter().take(LISTED) {
            let (first, last) = run;
            // `None` if the branch ends before this run.
            let frames = mergeable(run, held);
            let button = egui::Button::new(format!("{first}-{last}")).small();
            if ui
                .add_enabled(frames.is_some(), button)
                .on_disabled_hover_text("The branch has no input there")
                .clicked()
            {
                select = frames;
            }
        }
        if compare.runs.len() > LISTED {
            ui.weak("...");
        }
    });
    if let Some(run) = select {
        state.merge_range = run;
        state.scroll_to = Some(run.0);
    }
    let end = held.saturating_sub(1);
    ui.horizontal(|ui| {
        ui.label("Merge frames");
        ui.add(egui::DragValue::new(&mut state.merge_range.0).range(0..=end));
        ui.label("to");
        ui.add(egui::DragValue::new(&mut state.merge_range.1).range(0..=end));
        let (first, last) = state.merge_range;
        if ui
            .add_enabled(
                can_merge(state.merge_range, held),
                egui::Button::new("Merge"),
            )
            .on_hover_text("Copy these input frames from the branch into the working timeline")
            .clicked()
        {
            state.emit(TasRequest::MergeBranch { from, first, last });
        }
        if ui.small_button("Close").clicked() {
            state.compare = None;
        }
    });
}

#[allow(clippy::too_many_lines)]
fn grid(ui: &mut egui::Ui, state: &mut TasStudioPanelState, editor: &TasEditor) {
    let ports: &[u8] = if state.show_p2 { &[0, 1] } else { &[0] };
    let row_h = ui.spacing().interact_size.y.max(18.0);
    let total = editor.len() + FUTURE_PAD;
    let pointer_released = ui.input(|i| i.pointer.any_released());

    let mut scroll_area = egui::ScrollArea::vertical()
        .id_salt("tas_grid")
        .auto_shrink([false, false]);
    // The grid is virtualized (`show_rows`), so a target row that is currently
    // off-screen is never instantiated — `Response::scroll_to_me` would never
    // fire for it. Drive the scroll on the builder by row offset instead
    // (row index * row height), which works for any frame, on- or off-screen.
    if let Some(target) = state.scroll_to.take() {
        scroll_area = scroll_area.vertical_scroll_offset(target as f32 * row_h);
    }
    state.cells.begin();
    scroll_area.show_rows(ui, row_h, total, |ui, range| {
        for frame in range {
            let kind = row_kind(editor, frame);
            ui.horizontal(|ui| {
                if let Some(tint) = row_tint(kind) {
                    let r = ui.max_rect();
                    ui.painter().rect_filled(r, 0.0, tint);
                }
                // Frame number — click to seek the cursor there.
                let look = state.cells.draw((frame, 0));
                let mut number =
                    egui::RichText::new(cell_text(look.as_ref(), &format!("{frame:>6}")))
                        .monospace();
                if let Some(color) = background(look.as_ref()) {
                    number = number.background_color(color);
                }
                if ui
                    .add(egui::Label::new(number).sense(egui::Sense::click()))
                    .on_hover_text("Click to seek")
                    .clicked()
                {
                    state.emit(TasRequest::Seek(frame));
                }
                // Marker glyph (read-only here; editing is via the menu).
                if let Some(label) = editor.marker_at(frame) {
                    ui.colored_label(egui::Color32::from_rgb(0xE0, 0xC0, 0x40), "●")
                        .on_hover_text(label.to_owned());
                } else {
                    ui.label(" ");
                }
                let input = editor.input_at(frame).unwrap_or_default();
                for &port in ports {
                    ui.separator();
                    let first = 1 + u32::from(port) * 8;
                    for (column, (button, glyph)) in (first..).zip(BUTTONS) {
                        let look = state.cells.draw((frame, column));
                        button_cell(ui, state, frame, port, button, glyph, input, look.as_ref());
                    }
                }
            });
        }
    });

    if pointer_released {
        state.paint = None;
    }
}

/// A cell's text: the script's icon, and its text or the cell's own.
fn cell_text(look: Option<&CellLook>, own: &str) -> String {
    let text = look.and_then(|l| l.text.as_deref()).unwrap_or(own);
    look.and_then(|l| l.icon.as_deref())
        .and_then(super::tas_cells::icon)
        // An empty cell is a space wide.
        .map_or_else(
            || text.to_owned(),
            |icon| format!("{icon}{}", text.trim_end()),
        )
}

/// The background a script gives a cell.
fn background(look: Option<&CellLook>) -> Option<egui::Color32> {
    let [r, g, b, a] = look?.background?.to_be_bytes();
    Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
}

#[allow(clippy::too_many_arguments)]
fn button_cell(
    ui: &mut egui::Ui,
    state: &mut TasStudioPanelState,
    frame: usize,
    port: u8,
    button: Buttons,
    glyph: &str,
    input: FrameInput,
    look: Option<&CellLook>,
) {
    let pad = if port == 0 { input.p1 } else { input.p2 };
    let pressed = pad.contains(button);
    let fill = if pressed {
        egui::Color32::from_rgb(0x40, 0xA0, 0x40)
    } else {
        egui::Color32::from_gray(0x28)
    };
    let resp = ui.add(
        egui::Button::new(cell_text(look, if pressed { glyph } else { " " }))
            .fill(background(look).unwrap_or(fill))
            .min_size(egui::vec2(14.0, 14.0))
            .sense(egui::Sense::click_and_drag()),
    );

    if resp.clicked() {
        state.emit(TasRequest::SetInput {
            frame,
            input: toggle_button(input, port, button),
        });
    } else if resp.drag_started() {
        // Begin a column paint; the painted value is the toggle of this cell.
        let set = !pressed;
        state.paint = Some(PaintDrag {
            port,
            button,
            set,
            last_frame: frame,
        });
        state.emit(TasRequest::SetInput {
            frame,
            input: paint_button(input, port, button, set),
        });
    } else if let Some(p) = state.paint {
        // Extend an active paint to any cell of the same column we drag over.
        if p.port == port && p.button == button && p.last_frame != frame && resp.hovered() {
            state.paint = Some(PaintDrag {
                last_frame: frame,
                ..p
            });
            state.emit(TasRequest::SetInput {
                frame,
                input: paint_button(input, port, button, p.set),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use rustynes_core::Nes;

    /// What an HD pack was captured with outlasts an edit that only marks a frame.
    #[test]
    fn only_a_seek_or_a_branch_moves_the_console() {
        let label = String::new();
        for request in [
            TasRequest::SetMarker { frame: 1, label },
            TasRequest::RemoveMarker(1),
            TasRequest::DeleteBranch(0),
            TasRequest::SaveProject,
        ] {
            assert!(!request.moves_the_console(), "{request:?}");
        }
        for request in [
            TasRequest::Seek(1),
            TasRequest::CreateBranch,
            TasRequest::LoadBranch(0),
            TasRequest::SaveBranch(0),
        ] {
            assert!(request.moves_the_console(), "{request:?}");
        }
    }

    fn pad(b: Buttons) -> FrameInput {
        FrameInput::new(b, Buttons::empty())
    }

    /// Minimal valid NROM image (16 KiB PRG, 8 KiB CHR) so we can build a real
    /// `Nes` for the editor — mirrors the model's own test fixture.
    fn synth_nrom() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"NES\x1A");
        bytes.extend_from_slice(&[1, 1, 0, 0]);
        bytes.extend_from_slice(&[0u8; 8]);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0] = 0x4C; // JMP $C000
        prg[2] = 0xC0;
        let len = prg.len();
        // reset/nmi/irq vectors all point at $C000
        prg[len - 6] = 0x00;
        prg[len - 5] = 0xC0;
        prg[len - 4] = 0x00;
        prg[len - 3] = 0xC0;
        prg[len - 2] = 0x00;
        prg[len - 1] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.extend_from_slice(&[0u8; 8 * 1024]);
        bytes
    }

    #[test]
    fn toggle_flips_one_button_on_one_port() {
        let f = FrameInput::default();
        let f = toggle_button(f, 0, Buttons::A);
        assert!(f.p1.contains(Buttons::A));
        assert!(!f.p2.contains(Buttons::A));
        let f = toggle_button(f, 0, Buttons::A);
        assert!(!f.p1.contains(Buttons::A), "second toggle clears it");
        let f = toggle_button(f, 1, Buttons::START);
        assert!(f.p2.contains(Buttons::START));
        assert!(!f.p1.contains(Buttons::START));
    }

    #[test]
    fn paint_sets_and_clears_idempotently() {
        let f = FrameInput::default();
        let on = paint_button(f, 0, Buttons::RIGHT, true);
        assert!(on.p1.contains(Buttons::RIGHT));
        // Painting the same value again is a no-op (idempotent drag).
        let still_on = paint_button(on, 0, Buttons::RIGHT, true);
        assert_eq!(on, still_on);
        let off = paint_button(on, 0, Buttons::RIGHT, false);
        assert!(!off.p1.contains(Buttons::RIGHT));
    }

    #[test]
    fn button_table_matches_wire_order() {
        // The column order must equal the controller's LSB-first shift order.
        let bits: Vec<u8> = BUTTONS.iter().map(|(b, _)| b.bits()).collect();
        assert_eq!(bits, vec![1, 2, 4, 8, 16, 32, 64, 128]);
    }

    #[test]
    fn row_kind_priority_cursor_over_marker_over_lag() {
        let nes = Nes::from_rom(&synth_nrom()).unwrap();
        let mut ed = TasEditor::new(&nes, 1 << 20, 8);
        // Append a couple of frames so cursor/len differ.
        ed.set_input(0, pad(Buttons::A));
        ed.set_input(1, pad(Buttons::B));
        ed.set_marker(1, "mark");
        // cursor is 0 by construction.
        assert_eq!(row_kind(&ed, 0), RowKind::Cursor);
        assert_eq!(row_kind(&ed, 1), RowKind::Marker);
        // A frame past the log is Future.
        assert_eq!(row_kind(&ed, 999), RowKind::Future);
    }

    /// A compare follows the working timeline's edits, and closes when the
    /// branch numbers change: the number it holds may now be another branch's,
    /// and Merge copies from that number.
    #[test]
    fn a_compare_never_moves_to_another_branch() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        let mut ed = TasEditor::new(&nes, 1 << 20, 8);
        for button in [Buttons::A, Buttons::B, Buttons::START] {
            ed.set_input(0, pad(button));
            ed.create_branch(&mut nes);
        }
        let compare = Compare::new(&ed, 1).unwrap();
        assert_eq!(compare.runs, [(0, 0)]);
        ed.set_input(0, pad(Buttons::B));
        let compare = compare.refresh(&ed).expect("an edit keeps it open");
        assert_eq!((compare.branch, compare.runs.len()), (1, 0));
        ed.delete_branch(0);
        assert!(compare.refresh(&ed).is_none(), "1 is now the third branch");

        let compare = Compare::new(&ed, 0).unwrap();
        let project = ed.to_rnmproj();
        ed.load_rnmproj(&project).unwrap();
        assert!(compare.refresh(&ed).is_none(), "another project's branch");
    }

    /// Nor to a branch of the next game's editor, whose own counters start over.
    #[test]
    fn a_compare_does_not_survive_its_editor() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        let mut session = || {
            let mut ed = TasEditor::new(&nes, 1 << 20, 8);
            ed.set_input(0, pad(Buttons::A));
            ed.create_branch(&mut nes);
            ed
        };
        let (first, second) = (session(), session());
        let compare = Compare::new(&first, 0).unwrap();
        assert!(compare.refresh(&first).is_some());
        assert!(compare.refresh(&second).is_none());
    }

    /// An editor with `branches` branches of three frames.
    fn branched(branches: usize) -> TasEditor {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        let mut ed = TasEditor::new(&nes, 1 << 20, 8);
        ed.set_input(2, pad(Buttons::A));
        for _ in 0..branches {
            ed.create_branch(&mut nes);
        }
        ed
    }

    /// The name fields alone, in a headless egui context.
    struct Fields {
        ctx: egui::Context,
        state: TasStudioPanelState,
    }

    impl Fields {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                state: TasStudioPanelState::default(),
            }
        }

        /// Draw one frame with this typed in it; the fields, top to bottom.
        fn draw(&mut self, ed: &TasEditor, typed: &str) -> Vec<egui::Response> {
            let mut input = egui::RawInput::default();
            if !typed.is_empty() {
                input.events.push(egui::Event::Text(typed.to_owned()));
            }
            let mut fields = Vec::new();
            let mut output = self.ctx.clone().run_ui(input, |ui| {
                fields = (0..ed.branch_count())
                    .map(|i| name_field(ui, &mut self.state, ed, i))
                    .collect();
            });
            output.textures_delta.clear(); // nothing paints it
            fields
        }

        fn sent(&mut self) -> Vec<(usize, String)> {
            let named = |r| match r {
                TasRequest::SetBranchText { idx, text } => (idx, text),
                other => panic!("{other:?}"),
            };
            self.state.take_requests().into_iter().map(named).collect()
        }
    }

    /// Nothing is sent while a name is typed, and the whole of it once when the
    /// field is left, for another field or for nothing.
    #[test]
    fn a_name_is_sent_once_when_its_field_is_left() {
        let ed = branched(2);
        let mut f = Fields::new();
        f.draw(&ed, "")[1].request_focus();
        for typed in ["r", "oute", "", " b"] {
            f.draw(&ed, typed);
            assert_eq!(f.sent(), []);
        }
        f.draw(&ed, "")[0].request_focus();
        f.draw(&ed, "x");
        assert_eq!(f.sent(), [(1, "route b".to_owned())]);
        f.draw(&ed, "")[0].surrender_focus();
        f.draw(&ed, "");
        f.draw(&ed, "");
        assert_eq!(f.sent(), [(0, "x".to_owned())]);
    }

    /// A field that is left as it was found asks for nothing.
    #[test]
    fn an_unchanged_name_is_not_sent() {
        let mut ed = branched(1);
        ed.set_branch_text(0, "ab");
        let mut state = TasStudioPanelState::default();
        state.type_name(&ed, 0, "abc".to_owned());
        state.type_name(&ed, 0, "ab".to_owned());
        state.leave_name(&ed);
        assert!(state.take_requests().is_empty() && state.naming.is_none());
    }

    /// The name goes before the delete that the same click asked for. After it,
    /// the field's number is another branch's: that one gets neither the focus
    /// nor what was typed.
    #[test]
    fn a_name_stays_with_its_branch_when_one_above_is_deleted() {
        let mut ed = branched(3);
        let mut f = Fields::new();
        f.draw(&ed, "")[1].request_focus();
        f.draw(&ed, "mine");
        f.state.emit(TasRequest::DeleteBranch(0));
        f.draw(&ed, "")[1].surrender_focus();
        f.draw(&ed, "");
        let text = "mine".to_owned();
        assert_eq!(
            f.state.take_requests(),
            [
                TasRequest::SetBranchText { idx: 1, text },
                TasRequest::DeleteBranch(0)
            ]
        );

        // A script deletes it while the field is in use.
        f.draw(&ed, "")[1].request_focus();
        f.draw(&ed, "typed");
        ed.delete_branch(0);
        let fields = f.draw(&ed, "more");
        assert!(fields.iter().all(|r| !r.has_focus()));
        f.draw(&ed, "");
        // Nor when the panel closes after that.
        f.state.not_drawn(&HashSet::new(), Some(&ed));
        assert_eq!(f.sent(), []);
    }

    /// Closing or collapsing the panel leaves the field. Detaching it does not:
    /// the panel is then drawn in a pass of its own, by another context.
    #[test]
    fn a_name_being_typed_survives_the_panel() {
        let ed = branched(1);
        let (docked, mut detached) = (HashSet::new(), HashSet::new());
        detached.insert(WINDOW);
        let mut f = Fields::new();
        f.draw(&ed, "")[0].request_focus();
        f.draw(&ed, "ab");
        f.state.not_drawn(&detached, Some(&ed));
        assert_eq!(f.sent(), []);
        f.state.not_drawn(&docked, Some(&ed));
        f.state.not_drawn(&docked, Some(&ed));
        assert_eq!(f.sent(), [(0, "ab".to_owned())]);

        // Moved to another window in the middle of a name.
        f.draw(&ed, "cd");
        f.ctx = egui::Context::default();
        f.draw(&ed, "");
        let sent = f.sent();
        assert!(matches!(sent.as_slice(), [(0, text)] if text.contains("cd")));
    }

    /// Frames a branch does not have are neither offered nor merged.
    #[test]
    fn a_merge_stays_inside_the_branch() {
        assert_eq!(mergeable((2, 5), 10), Some((2, 5)));
        assert_eq!(mergeable((2, 5), 4), Some((2, 3)), "as much as there is");
        assert_eq!(mergeable((4, 5), 4), None);
        assert_eq!(mergeable((0, 0), 0), None, "an empty branch");
        for held in 0..6 {
            for first in 0..6 {
                for last in 0..6 {
                    // Picking a run never leaves Merge disabled, one that goes
                    // past the branch's end included.
                    if let Some(picked) = mergeable((first, last.max(first)), held) {
                        assert!(can_merge(picked, held), "{first}-{last} of {held}");
                    }
                    let frames = (first..=last).count();
                    let copied = (first..=last).filter(|&f| f < held).count();
                    let whole = frames > 0 && copied == frames;
                    assert_eq!(can_merge((first, last), held), whole);
                }
            }
        }
    }

    #[test]
    fn requests_drain_in_order_then_empty() {
        let mut s = TasStudioPanelState::default();
        assert_eq!(
            s.take_requests(),
            [] as [crate::debugger::tastudio_panel::TasRequest; 0]
        );
        s.emit(TasRequest::Seek(5));
        s.emit(TasRequest::DeleteBranch(2));
        let drained = s.take_requests();
        assert_eq!(drained.len(), 2);
        assert_eq!(drained[0], TasRequest::Seek(5));
        assert!(s.take_requests().is_empty(), "drained once, now empty");
    }
}
