// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to BizHawk (MIT, the licence its top-level LICENSE gives the BizHawk team's own C# work): the `tastudio.*` Lua surface, "the TAStudioLuaLibrary model"; the v1.7.0 plan gives `TAStudioLuaLibrary.cs` as the source (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! v1.7.0 "Forge" Workstream B (B1/B2) — the `tastudio.*` Lua surface.
//!
//! v1.6.0 built the `TAStudio` *editor* (the piano-roll model: input log +
//! greenzone + lag log + markers + branches, in `rustynes-frontend`); this
//! module makes it **programmable** — the `BizHawk` `TAStudioLuaLibrary` model —
//! so bots, generated-input TASes, and analysis mods can drive and annotate it.
//!
//! ## How it bridges two crates without a dependency cycle
//!
//! The live `TasEditor` lives in `rustynes-frontend`, which `rustynes-script`
//! must NOT depend on. So this surface uses the exact two host-mediated
//! patterns the rest of the engine already uses:
//!
//! - **Queries** (`engaged` / `getseekframe` / `islag` / `hasstate` /
//!   `getbranches` / ...) read a [`crate::TasSnapshot`] the host pushes each
//!   frame (the `set_symbols` host-push pattern). Read-only, never deterministic
//!   state.
//! - **Mutators** (`setrecording` / `setplayback` / `submitinputchange` /
//!   `applyinputchanges` / marker + branch edits) queue a [`crate::TasCmd`] the
//!   host drains and applies (the `ControlCmd` queue pattern). Every mutator is
//!   **gated IDENTICALLY to `emu.write`**: under a locked session
//!   (netplay / TAS replay / RA-hardcore, surfaced via `set_writes_locked`) the
//!   queue is never appended to, so a script cannot perturb a deterministic /
//!   replayed run.
//! - **B2 callbacks** (`onqueryitembg|text|icon` + `clearIconCache`,
//!   `ongreenzoneinvalidated`, `onbranchload`) are stored Rust-side as registry
//!   keys (never script-visible, like every other callback). The cell-query
//!   callbacks are pure overlay (they return a colour / text / icon the host
//!   paints over the grid; they cannot mutate state); the event callbacks are
//!   observational. The host invokes them through the
//!   [`crate::ScriptEngine::query_tas_cell`] / `fire_*` entry points.
//!
//! Everything here is native-only (the mlua backend), the same carve-out as the
//! dev/TAS `memory`/`cart`/`sym`/driving surface (ADR 0012): the experimental
//! piccolo wasm backend inherits the default no-ops on the [`crate::VmBackend`]
//! trait.

use mlua::{Function, Lua, RegistryKey, Table, Value};

// v2.9.0 re-audit NF-03: every string this surface copies to the host (a
// marker, a branch annotation, a cell's text or icon key) is clipped with
// `clip_host_text`, so the count-capped queue is byte-bounded too.
use crate::types::{
    MAX_DIFF_RUNS, MAX_QUEUED_CMDS, TasBranchInfo, TasCellDecor, TasCmd, TasSnapshot,
    clip_host_text,
};
use crate::{Shared, SharedFlag};
use rustynes_core::{FrameInput, diff_input_ranges_up_to};
use std::sync::Arc;

/// All shared engine-side state backing the `tastudio` Lua table. Held by the
/// mlua backend and cloned (the `Shared` / `SharedFlag` `Arc` handles) into the
/// table's closures + the host entry points. Self-contained so the backend only
/// stores one field for the whole Workstream-B `TAStudio` surface.
#[derive(Clone)]
pub struct TasState {
    /// The host-pushed read-only editor snapshot (refreshed each frame).
    pub snapshot: Shared<TasSnapshot>,
    /// Editor actions queued this frame (drained + gated + applied by the host).
    pub commands: Shared<Vec<TasCmd>>,
    /// Staged input edits from `submitinputchange`, flushed to [`Self::commands`]
    /// as a batch by `applyinputchanges` (the `BizHawk` atomic-edit pattern), so
    /// the host re-seeks at most once per apply.
    pub pending_input: Shared<Vec<TasCmd>>,
    /// `onqueryitembg(fn)` callbacks (Lua registry keys; Rust-side).
    pub query_bg: Shared<Vec<RegistryKey>>,
    /// `onqueryitemtext(fn)` callbacks.
    pub query_text: Shared<Vec<RegistryKey>>,
    /// `onqueryitemicon(fn)` callbacks.
    pub query_icon: Shared<Vec<RegistryKey>>,
    /// `ongreenzoneinvalidated(fn)` callbacks (observational).
    pub greenzone_cbs: Shared<Vec<RegistryKey>>,
    /// `onbranchload(fn)` callbacks (observational).
    pub branch_load_cbs: Shared<Vec<RegistryKey>>,
    /// Set by `tastudio.clearIconCache()`, taken by the host.
    pub clear_icon_cache: SharedFlag,
}

impl TasState {
    /// Fresh, empty state (no editor pushed, no callbacks, no queued commands).
    pub fn new() -> Self {
        Self {
            snapshot: Shared::new(TasSnapshot::default()),
            commands: Shared::new(Vec::new()),
            pending_input: Shared::new(Vec::new()),
            query_bg: Shared::new(Vec::new()),
            query_text: Shared::new(Vec::new()),
            query_icon: Shared::new(Vec::new()),
            greenzone_cbs: Shared::new(Vec::new()),
            branch_load_cbs: Shared::new(Vec::new()),
            clear_icon_cache: SharedFlag::new(false),
        }
    }

    /// `true` if any cell-query callback is registered.
    pub fn needs_cell_query(&self) -> bool {
        !self.query_bg.borrow().is_empty()
            || !self.query_text.borrow().is_empty()
            || !self.query_icon.borrow().is_empty()
    }
}

/// Push a TAS command into the host-drained queue unless it is at the per-frame
/// cap (the same backstop as the `emu.*` control queue).
fn push_capped(q: &Shared<Vec<TasCmd>>, cmd: TasCmd) {
    let mut q = q.borrow_mut();
    if q.len() < MAX_QUEUED_CMDS {
        q.push(cmd);
    }
}

/// Register a colon-call callback `fn` (the leading `self`/table arg ignored)
/// into a Rust-side registry-key list, so a script can register but never
/// inspect / clobber the registry — the same hardening as every `emu.*`
/// callback.
fn install_cb_registrar(
    lua: &Lua,
    table: &Table,
    name: &str,
    list: &Shared<Vec<RegistryKey>>,
) -> mlua::Result<()> {
    let list = list.clone();
    table.set(
        name,
        lua.create_function(move |lua, (_this, f): (Value, Function)| {
            list.borrow_mut().push(lua.create_registry_value(f)?);
            Ok(())
        })?,
    )
}

/// Install the persistent `tastudio` global table (the colon-call convention,
/// like `memory:` / `cart:` / `sym:`). All accessors close over `state` + the
/// shared `writes_locked` cell; the query accessors read the host-pushed
/// snapshot, the mutators queue gated [`TasCmd`]s.
#[allow(clippy::too_many_lines)] // one create_function per API entry.
pub fn install(lua: &Lua, state: &TasState, writes_locked: &SharedFlag) -> mlua::Result<()> {
    let t = lua.create_table()?;

    // ---- Queries (read the host-pushed snapshot; never deterministic) ----

    let snap = state.snapshot.clone();
    t.set(
        "engaged",
        lua.create_function(move |_, _this: Value| Ok(snap.borrow().engaged))?,
    )?;
    let snap = state.snapshot.clone();
    t.set(
        "getrecording",
        lua.create_function(move |_, _this: Value| Ok(snap.borrow().recording))?,
    )?;
    let snap = state.snapshot.clone();
    t.set(
        "getseekframe",
        lua.create_function(move |_, _this: Value| {
            Ok(u64::try_from(snap.borrow().seek_frame).unwrap_or(0))
        })?,
    )?;
    // `getselection()` -> (first, last) or (nil, nil) when nothing is selected.
    let snap = state.snapshot.clone();
    t.set(
        "getselection",
        lua.create_function(move |_, _this: Value| {
            Ok(snap
                .borrow()
                .selection
                .map_or((None, None), |(a, b)| (Some(a as u64), Some(b as u64))))
        })?,
    )?;
    // `islag(frame)` -> bool, or nil for a frame not yet emulated.
    let snap = state.snapshot.clone();
    t.set(
        "islag",
        lua.create_function(move |_, (_this, frame): (Value, usize)| {
            Ok(snap.borrow().lag.get(frame).copied())
        })?,
    )?;
    // `hasstate(frame)` -> bool (a greenzone save-state exists at `frame`).
    let snap = state.snapshot.clone();
    t.set(
        "hasstate",
        lua.create_function(move |_, (_this, frame): (Value, usize)| {
            Ok(snap.borrow().state_frames.contains(&frame))
        })?,
    )?;
    // `getmarker(frame)` -> label or nil.
    let snap = state.snapshot.clone();
    t.set(
        "getmarker",
        lua.create_function(move |_, (_this, frame): (Value, usize)| {
            Ok(snap
                .borrow()
                .markers
                .iter()
                .find(|(f, _)| *f == frame)
                .map(|(_, l)| l.clone()))
        })?,
    )?;
    // `getbranches()` -> array of { frame=, text=, parent=, length= } in
    // branch order.
    let snap = state.snapshot.clone();
    t.set(
        "getbranches",
        lua.create_function(move |lua, _this: Value| {
            // Clone the branch (frame, text) pairs out and release the lock
            // before building the Lua table (don't hold the guard across the
            // table-construction calls; clippy flags a `MutexGuard` held to
            // scope end).
            let branches: Vec<TasBranchInfo> = snap.borrow().branches.clone();
            let arr = lua.create_table()?;
            for (i, branch) in branches.into_iter().enumerate() {
                let entry = lua.create_table()?;
                entry.set("frame", u64::try_from(branch.frame).unwrap_or(0))?;
                entry.set("text", branch.text)?;
                // v3.8.0 — the tree: a root has no `parent` field.
                entry.set("parent", branch.parent.map(|p| p + 1))?;
                entry.set("length", branch.input.len())?;
                arr.set(i + 1, entry)?;
            }
            Ok(arr)
        })?,
    )?;
    // `getbranchtext(index)` -> text or nil (1-based, matching Lua arrays).
    let snap = state.snapshot.clone();
    t.set(
        "getbranchtext",
        lua.create_function(move |_, (_this, index): (Value, usize)| {
            Ok(snap
                .borrow()
                .branches
                .get(index.wrapping_sub(1))
                .map(|b| b.text.clone()))
        })?,
    )?;
    // `getbranchinput(index, frame)` -> (p1, p2) button bitmasks or (nil, nil).
    let snap = state.snapshot.clone();
    t.set(
        "getbranchinput",
        lua.create_function(move |_, (_this, index, frame): (Value, usize, usize)| {
            Ok(snap
                .borrow()
                .branches
                .get(index.wrapping_sub(1))
                .and_then(|b| b.input.get(frame).copied())
                .map_or((None, None), |f| (Some(f.p1.bits()), Some(f.p2.bits()))))
        })?,
    )?;
    // v3.8.0 (`T-TAS-BRANCH-TREE`) — `getcurrentbranch()` -> the branch the
    // working timeline descends from, or nil.
    let snap = state.snapshot.clone();
    t.set(
        "getcurrentbranch",
        lua.create_function(move |_, _this: Value| {
            Ok(snap.borrow().current_branch.map(|i| i + 1))
        })?,
    )?;
    // `diffbranches(a, b [, first, last])` -> array of { first=, last= }, or
    // nil when either timeline does not exist. Timeline 0 is the working one.
    // At most `MAX_DIFF_RUNS` of them; if there are more, the second result is
    // the frame the next one starts at, to pass as `first`.
    let snap = state.snapshot.clone();
    t.set(
        "diffbranches",
        lua.create_function(
            move |lua,
                  (_this, a, b, first, last): (
                Value,
                usize,
                usize,
                Option<usize>,
                Option<usize>,
            )| {
                // With no editor open there is no timeline to compare.
                if !snap.borrow().engaged {
                    return Ok((None, None));
                }
                // Two pointer copies, then the lock is released: the compare
                // and the table building run without it.
                let (a, b) = {
                    let snap = snap.borrow();
                    (timeline(&snap, a), timeline(&snap, b))
                };
                let (Some(a), Some(b)) = (a, b) else {
                    return Ok((None, None));
                };
                let window = (first.unwrap_or(0), last.unwrap_or(usize::MAX));
                let (found, next) = diff_input_ranges_up_to(&a, &b, Some(window), MAX_DIFF_RUNS);
                let runs = lua.create_table()?;
                for (first, last) in found {
                    let run = lua.create_table()?;
                    run.set("first", first)?;
                    run.set("last", last)?;
                    runs.push(run)?;
                }
                Ok((Some(runs), next))
            },
        )?,
    )?;

    // ---- Mutators (queue a gated TasCmd; dropped under a locked session) ----

    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "setrecording",
        lua.create_function(move |_, (_this, on): (Value, bool)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::SetRecording(Some(on)));
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "togglerecording",
        lua.create_function(move |_, _this: Value| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::SetRecording(None));
            }
            Ok(())
        })?,
    )?;
    // `setplayback(target)` accepts a frame number OR a marker name (string).
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "setplayback",
        lua.create_function(move |_, (_this, target): (Value, Value)| {
            if !locked.get() {
                let cmd = match target {
                    Value::Integer(n) => {
                        Some(TasCmd::SetPlaybackFrame(usize::try_from(n).unwrap_or(0)))
                    }
                    Value::Number(n) if n >= 0.0 =>
                    {
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        Some(TasCmd::SetPlaybackFrame(n as usize))
                    }
                    Value::String(s) => Some(TasCmd::SetPlaybackMarker(clip_host_text(
                        s.to_string_lossy(),
                    ))),
                    _ => None,
                };
                if let Some(cmd) = cmd {
                    push_capped(&cmds, cmd);
                }
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "setlag",
        lua.create_function(move |_, (_this, frame, lag): (Value, usize, bool)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::SetLag { frame, lag });
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "setmarker",
        lua.create_function(move |_, (_this, frame, text): (Value, usize, String)| {
            if !locked.get() {
                push_capped(
                    &cmds,
                    TasCmd::SetMarker {
                        frame,
                        text: clip_host_text(text),
                    },
                );
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "removemarker",
        lua.create_function(move |_, (_this, frame): (Value, usize)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::RemoveMarker(frame));
            }
            Ok(())
        })?,
    )?;
    // `submitinputchange(frame, port, buttons)` STAGES an edit; it does NOT
    // touch the editor until `applyinputchanges()` flushes the batch. The stage
    // is gated too (no staging under a locked session), so a locked session
    // never accumulates pending edits.
    let pending = state.pending_input.clone();
    let locked = writes_locked.clone();
    t.set(
        "submitinputchange",
        lua.create_function(
            move |_, (_this, frame, port, buttons): (Value, usize, u8, u8)| {
                // Reject any port outside {0 = P1, 1 = P2} at the script
                // boundary so an out-of-range port can never silently apply to
                // the wrong player downstream (the host trusts the queued
                // value). A clear Lua error beats a silent mis-route.
                if port > 1 {
                    return Err(mlua::Error::RuntimeError(format!(
                        "submitinputchange: port must be 0 (P1) or 1 (P2), got {port}"
                    )));
                }
                if !locked.get() {
                    let mut p = pending.borrow_mut();
                    if p.len() < MAX_QUEUED_CMDS {
                        p.push(TasCmd::SetInput {
                            frame,
                            port,
                            buttons,
                        });
                    }
                }
                Ok(())
            },
        )?,
    )?;
    // `applyinputchanges()` flushes the staged edits into the host command queue
    // as one batch (still gated — under a lock the staged list is empty anyway).
    let pending = state.pending_input.clone();
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "applyinputchanges",
        lua.create_function(move |_, _this: Value| {
            if !locked.get() {
                let batch = std::mem::take(&mut *pending.borrow_mut());
                for cmd in batch {
                    push_capped(&cmds, cmd);
                }
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "loadbranch",
        lua.create_function(move |_, (_this, index): (Value, usize)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::LoadBranch(index));
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "setbranchtext",
        lua.create_function(move |_, (_this, index, text): (Value, usize, String)| {
            if !locked.get() {
                push_capped(
                    &cmds,
                    TasCmd::SetBranchText {
                        index,
                        text: clip_host_text(text),
                    },
                );
            }
            Ok(())
        })?,
    )?;

    // ---- v3.8.0 (`T-TAS-BRANCH-TREE`): add, save, remove, merge. The host
    // applies these after the frame's callbacks, so `getbranches` shows the
    // result from the next frame on. ----

    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "addbranch",
        lua.create_function(move |_, (_this, text): (Value, Option<String>)| {
            if !locked.get() {
                let text = clip_host_text(text.unwrap_or_default());
                push_capped(&cmds, TasCmd::AddBranch { text });
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "savebranch",
        lua.create_function(move |_, (_this, index): (Value, usize)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::SaveBranch(index));
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "removebranch",
        lua.create_function(move |_, (_this, index): (Value, usize)| {
            if !locked.get() {
                push_capped(&cmds, TasCmd::RemoveBranch(index));
            }
            Ok(())
        })?,
    )?;
    let cmds = state.commands.clone();
    let locked = writes_locked.clone();
    t.set(
        "mergebranch",
        lua.create_function(
            move |_, (_this, from, into, first, last): (Value, usize, usize, usize, usize)| {
                if !locked.get() {
                    push_capped(
                        &cmds,
                        TasCmd::MergeBranch {
                            from,
                            into,
                            first,
                            last,
                        },
                    );
                }
                Ok(())
            },
        )?,
    )?;

    // ---- B2 callbacks (Rust-side registry keys; not script-visible) ----

    install_cb_registrar(lua, &t, "onqueryitembg", &state.query_bg)?;
    install_cb_registrar(lua, &t, "onqueryitemtext", &state.query_text)?;
    install_cb_registrar(lua, &t, "onqueryitemicon", &state.query_icon)?;
    install_cb_registrar(lua, &t, "ongreenzoneinvalidated", &state.greenzone_cbs)?;
    install_cb_registrar(lua, &t, "onbranchload", &state.branch_load_cbs)?;

    let clear = state.clear_icon_cache.clone();
    t.set(
        "clearIconCache",
        lua.create_function(move |_, _this: Value| {
            clear.set(true);
            Ok(())
        })?,
    )?;

    lua.globals().set("tastudio", &t)?;
    Ok(())
}

/// The input of the timeline a script names: `0` is the working one, `n` is
/// branch `n` as `getbranches` counts them.
fn timeline(snap: &TasSnapshot, which: usize) -> Option<Arc<Vec<FrameInput>>> {
    if which == 0 {
        return Some(Arc::clone(&snap.input));
    }
    snap.branches.get(which - 1).map(|b| Arc::clone(&b.input))
}

/// Invoke the registered `onqueryitem*` callbacks for one cell `(frame, column)`
/// and fold their returns into a [`TasCellDecor`] the host paints. Pure
/// overlay: callbacks return a value, they never mutate state. The last
/// non-`nil` return wins for each facet (so a later registration can override).
pub fn query_cell(
    lua: &Lua,
    state: &TasState,
    frame: usize,
    column: u32,
) -> mlua::Result<TasCellDecor> {
    let mut decor = TasCellDecor::default();
    let f = u64::try_from(frame).unwrap_or(0);
    // Resolve every callback handle up front, releasing each `RefCell` borrow
    // BEFORE any Lua runs. A cell-query callback that registers another callback
    // (or otherwise re-enters this list) would otherwise double-borrow-panic.
    let bg_fns = resolve_cbs(lua, &state.query_bg)?;
    let text_fns = resolve_cbs(lua, &state.query_text)?;
    let icon_fns = resolve_cbs(lua, &state.query_icon)?;
    // bg -> u32 colour (0xRRGGBBAA).
    for cb in bg_fns {
        if let Some(c) = cb.call::<Option<u32>>((f, column))? {
            decor.bg = Some(c);
        }
    }
    // text -> string.
    for cb in text_fns {
        if let Some(s) = cb.call::<Option<String>>((f, column))? {
            decor.text = Some(clip_host_text(s));
        }
    }
    // icon -> string key.
    for cb in icon_fns {
        if let Some(s) = cb.call::<Option<String>>((f, column))? {
            decor.icon = Some(clip_host_text(s));
        }
    }
    Ok(decor)
}

/// Resolve a registry-key callback list into owned [`Function`] handles,
/// releasing the `RefCell` borrow before the caller invokes any of them — so a
/// callback that re-enters the same list (registering another callback) can't
/// double-borrow-panic.
pub fn resolve_cbs(lua: &Lua, list: &Shared<Vec<RegistryKey>>) -> mlua::Result<Vec<Function>> {
    list.borrow()
        .iter()
        .map(|k| lua.registry_value::<Function>(k))
        .collect()
}

/// Invoke every registered callback in `list`, passing a single `usize` arg
/// (`ongreenzoneinvalidated(firstFrame)` / `onbranchload(index)`). Observational.
pub fn fire_event(lua: &Lua, list: &Shared<Vec<RegistryKey>>, arg: usize) -> mlua::Result<()> {
    // Collect the handles up front so the RefCell borrow is released before any
    // callback runs (a callback could register another).
    let fns = resolve_cbs(lua, list)?;
    let a = u64::try_from(arg).unwrap_or(0);
    for f in fns {
        f.call::<()>(a)?;
    }
    Ok(())
}
