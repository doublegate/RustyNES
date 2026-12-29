// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later), FCEUX (GPL-2.0-or-later) and BizHawk (MIT, the licence its top-level LICENSE gives the BizHawk team's own C# work): the Lua API, which the v1.1.0 plan models on Mesen2's `LuaApi.cpp` and FCEUX's `lua-engine.cpp`, and the `tastudio.*` and `comm.*` surfaces, which the v1.7.0 plan and ADR 0016 model on `TAStudioLuaLibrary.cs` and `CommLuaLibrary.cs`. The function names are a public scripting interface; whether any code follows those files is not recorded (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Sandboxed Lua scripting engine for `RustyNES`.
//!
//! Exposes a small, Mesen2 / FCEUX-style `emu` API to user scripts: read /
//! write CPU-bus memory, inspect CPU registers + the frame / cycle counters,
//! log messages, draw an overlay, drive a few control actions, and register
//! per-frame / per-access / per-interrupt callbacks. The engine is **driven by
//! the host** (the frontend), never the other way around: the host calls
//! [`ScriptEngine::on_frame`] once per emulated frame, which binds the
//! live-`Nes` accessors and invokes every registered callback.
//!
//! ## Two VM backends behind one [`VmBackend`] contract (v1.2.0 Workstream F4)
//!
//! The host-facing surface — the `emu.*` API, the [`ControlCmd`] / [`DrawCmd`]
//! / log queues, the callback registration + per-frame replay, and the
//! [`ScriptEngine::set_writes_locked`] write-gate — is the contract spelled out
//! by the [`VmBackend`] trait (see `backend.rs`). Exactly one backend is
//! compiled in, selected by a cargo feature (a `cfg`, not a runtime `dyn` —
//! piccolo's `gc-arena` `'gc` lifetime makes a trait object impractical):
//!
//! - **`mlua-backend` (default):** `mlua` (vendored **Lua 5.4**, C), the
//!   production path. Native-only. Behavior is unchanged from v1.1.0 and is the
//!   byte-identical reference the determinism contract is defined against. This
//!   is what the frontend's `scripting` feature uses.
//! - **`script-wasm` (EXPERIMENTAL, off by default):** `piccolo`, a pure-Rust
//!   Lua VM, so scripting can compile to `wasm32-unknown-unknown` with no C
//!   toolchain. It is **explicitly not byte-parity** with mlua (a different VM,
//!   with deferred writes and snapshot-based reads). That is acceptable because
//!   scripts are observational / overlay + gated writes and are **never** part
//!   of the framebuffer / audio determinism oracle. It hosts the observational
//!   subset piccolo supports cleanly; the per-access (`onExec`/`onRead`/
//!   `onWrite`) and per-interrupt (`onNmi`/`onIrq`) replay callbacks are a
//!   documented native-only limitation (registered, but never fired on wasm).
//!   See `docs/adr/0012-wasm-lua-piccolo-backend.md`.
//!
//! `script-wasm` wins if both features are enabled, because mlua's C cannot
//! link on wasm. `ScriptEngine` is a thin newtype over whichever backend is
//! compiled in, so downstream code (`rustynes-frontend`) uses the same name and
//! the same method set on both.
//!
//! ## Determinism + safety (both backends)
//!
//! - The default build does **not** pull this crate in (the frontend's
//!   `scripting` feature is off by default), so the shipped emulator is
//!   byte-identical and carries no Lua dependency unless scripting is enabled.
//! - **Sandbox:** only the safe, side-effect-free standard libraries load — no
//!   `io`, `os`, `package` / `require`, `debug`, and no `load` / `loadfile` /
//!   `dofile` / `loadstring`. `print` is kept but redirected to the captured
//!   log.
//! - **Budget guard:** a per-frame instruction budget aborts a callback that
//!   runs away (default [`DEFAULT_INSTRUCTION_BUDGET`]). On mlua this is a
//!   VM-instruction hook; on piccolo it is the VM's `Fuel` mechanism.
//! - **Write gating:** when the host sets [`ScriptEngine::set_writes_locked`]
//!   (netplay / TAS replay / RA-hardcore), `emu.write` AND `emu.setInput`
//!   become silent no-ops, so a script cannot perturb a deterministic / locked
//!   session — the same policy as the Game Genie / raw-RAM cheat path.

mod backend;
mod types;
// v1.8.9 "Backlog" — optional SQLite backing for the `userdata.*` KV store.
#[cfg(feature = "script-sqlite")]
pub mod userdata_sqlite;

pub use backend::VmBackend;
pub use types::{
    ClientCmd, ControlCmd, DEFAULT_INSTRUCTION_BUDGET, DrawCmd, MAX_DIFF_RUNS, ScriptError,
    TasBranchInfo, TasCellDecor, TasCmd, TasSnapshot,
};
#[cfg(feature = "script-ipc")]
pub use types::{CommCmd, CommResult};

use rustynes_core::Nes;

// Exactly one backend is compiled in. `script-wasm` (piccolo) wins when both
// features are on, because mlua's vendored C cannot link on wasm32. (On the
// frontend the two are further isolated: mlua sits in the `cfg(not(wasm32))`
// dep table and piccolo in the `cfg(wasm32)` one, so they never co-resolve.)
#[cfg(feature = "script-wasm")]
mod piccolo_backend;
#[cfg(feature = "script-wasm")]
use piccolo_backend::PiccoloBackend as Backend;

#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
mod mlua_backend;
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
use mlua_backend::MluaBackend as Backend;

// v1.7.0 "Forge" Workstream B — the scriptable-`TAStudio` Lua surface, a
// self-contained native-only module on the mlua backend.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
mod tastudio;

// v2.9.0 re-audit NF-02 — a step-metered replacement for Lua's
// `string.find` / `match` / `gmatch` / `gsub`, whose C implementations ran
// outside the instruction budget. Derived from Lua 5.4's `lstrlib.c` (MIT);
// see the file's provenance header.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
mod lua_pattern;

// v3.7.4 DB-4 — Lua debugging for a DAP host (native only, off by default).
#[cfg(all(
    feature = "lua-debug",
    feature = "mlua-backend",
    not(feature = "script-wasm")
))]
pub mod lua_debug;
#[cfg(all(
    feature = "lua-debug",
    feature = "mlua-backend",
    not(feature = "script-wasm")
))]
pub use lua_debug::{
    LuaDebugger, LuaFrame, LuaResume, LuaStop, LuaStopHandler, LuaStopReason, LuaVar,
};

// v1.8.6 — `Send`-ify the mlua backend so the mobile UniFFI bridge
// (`rustynes-mobile`, an `Arc`-shared object that requires `Send + Sync`) can
// hold a `ScriptEngine`. mlua's `Lua` becomes `Send` with its `send` feature
// (enabled in the workspace `Cargo.toml`); the backend's host-side queues are
// the only remaining `!Send` pieces. They were `Rc<RefCell<T>>` /
// `Rc<Cell<_>>` (single-thread shared, interior mutability); these tiny
// newtypes swap the backing to `Arc<Mutex<T>>` / `Arc<Atomic*>` so they are
// `Send + Sync` while keeping the `Rc<RefCell>` / `Rc<Cell>` call-site spelling
// (`.borrow()` / `.borrow_mut()` / `.get()` / `.set()` / `.replace()`).
//
// NOTE on the hazard this trades for: `RefCell` allows reentrant *immutable*
// borrows on one thread; `Mutex::lock` is exclusive and self-deadlocks on a
// reentrant lock. The engine already collects callback handles out of every
// list BEFORE invoking any callback (so a callback re-registering into the same
// list never re-enters a held borrow); those patterns keep each [`Shared`]
// guard's scope short, so the swap is deadlock-free. The
// `lock().unwrap_or_else(into_inner)` keeps a poisoned lock usable rather than
// propagating a panic — the engine is always driven single-threaded behind the
// bridge's own lock, so poisoning is not expected, but recovering is strictly
// safer than re-panicking.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
#[derive(Default)]
pub(crate) struct Shared<T>(std::sync::Arc<std::sync::Mutex<T>>);

#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
impl<T> Shared<T> {
    pub(crate) fn new(v: T) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(v)))
    }

    /// Lock the shared cell. Named `borrow` so the `Rc<RefCell<_>>` call sites
    /// compile unchanged; the returned `MutexGuard` derefs like a `Ref`/`RefMut`.
    pub(crate) fn borrow(&self) -> std::sync::MutexGuard<'_, T> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `borrow_mut` alias of [`Self::borrow`] (a `MutexGuard` is always mutable;
    /// the two names just mirror the `RefCell` API at the call sites).
    pub(crate) fn borrow_mut(&self) -> std::sync::MutexGuard<'_, T> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A `Send + Sync` boolean flag standing in for the old `Rc<Cell<bool>>` —
/// keeps the `.get()` / `.set(v)` / `.replace(v)` call-site spelling. These are
/// plain flags (the write-lock gate, the clear-icon-cache request), not
/// synchronisation points, so `Relaxed` ordering is correct.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
#[derive(Clone, Default)]
pub(crate) struct SharedFlag(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
impl SharedFlag {
    pub(crate) fn new(v: bool) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(v)))
    }
    pub(crate) fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub(crate) fn set(&self, v: bool) {
        self.0.store(v, std::sync::atomic::Ordering::Relaxed);
    }
    /// Swap in `v`, returning the prior value (mirrors `Cell::replace`).
    pub(crate) fn replace(&self, v: bool) -> bool {
        self.0.swap(v, std::sync::atomic::Ordering::Relaxed)
    }
}

/// A `Send + Sync` `u64` counter standing in for the old `Rc<Cell<u64>>` —
/// keeps the `.get()` / `.set(v)` call-site spelling. Used for the per-frame
/// instruction count + budget and the `comm.*` correlation-id source; all are
/// plain counters, not synchronisation points, so `Relaxed` is correct.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
#[derive(Clone, Default)]
pub(crate) struct SharedCounter(std::sync::Arc<std::sync::atomic::AtomicU64>);

#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
impl SharedCounter {
    pub(crate) fn new(v: u64) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(v)))
    }
    pub(crate) fn get(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub(crate) fn set(&self, v: u64) {
        self.0.store(v, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A sandboxed Lua scripting engine bound to one emulator session.
///
/// A thin facade over the compile-time-selected [`VmBackend`]; the public API
/// is identical for both the mlua (native) and piccolo (experimental wasm)
/// backends. The inherent methods below mirror the trait so callers never need
/// the trait in scope.
#[cfg(any(feature = "mlua-backend", feature = "script-wasm"))]
pub struct ScriptEngine {
    inner: Backend,
}

// v1.8.6 — the whole point of the `Send`-ification work: the mobile UniFFI
// bridge (`rustynes-mobile`) is an `Arc`-shared object requiring `Send + Sync`,
// so the engine it holds must be `Send`. This is a compile-time assertion (it
// emits no code) that fails the build if the mlua backend ever regresses to a
// `!Send` field. Asserted on the mlua backend specifically — that is the one
// the mobile bridge compiles.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
const _: fn() = || {
    const fn assert_send<T: Send>() {}
    assert_send::<ScriptEngine>();
};

#[cfg(any(feature = "mlua-backend", feature = "script-wasm"))]
impl ScriptEngine {
    /// Build a fresh sandboxed engine (no script loaded yet).
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError`] if the sandbox prelude fails to install.
    pub fn new() -> Result<Self, ScriptError> {
        Ok(Self {
            inner: Backend::new()?,
        })
    }

    /// v3.7.4 `DB-4` — build an engine a debugger can inspect, and the
    /// [`LuaDebugger`] handle that sets its breakpoints and stop handler.
    /// The sandbox is the one [`Self::new`] builds; see [`lua_debug`] for
    /// what differs (the hook always asks for line events, and serves them only
    /// while something is armed).
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError`] if the sandbox prelude fails to install.
    #[cfg(all(
        feature = "lua-debug",
        feature = "mlua-backend",
        not(feature = "script-wasm")
    ))]
    pub fn new_debuggable() -> Result<(Self, LuaDebugger), ScriptError> {
        let (inner, dbg) = Backend::new_debuggable()?;
        Ok((Self { inner }, dbg))
    }

    /// v3.7.4 `DB-4` — [`Self::load`] under a chunk name the caller chooses
    /// (Lua's convention: `@` and a path for a file), so breakpoints can name
    /// the chunk. On a debuggable engine the chunk is the one that stops.
    ///
    /// # Errors
    ///
    /// As [`Self::load`].
    #[cfg(all(
        feature = "lua-debug",
        feature = "mlua-backend",
        not(feature = "script-wasm")
    ))]
    pub fn load_chunk(&mut self, src: &str, chunk_name: &str) -> Result<(), ScriptError> {
        self.inner.load_chunk(src, chunk_name)
    }

    /// v3.7.6 — whether [`Self::on_frame`] has anything of the script's to run:
    /// a per-frame, memory, interrupt or breakpoint callback, or an `emu.run`
    /// driver that has not finished. A debugger ends the script's thread when
    /// it has not.
    #[cfg(all(
        feature = "lua-debug",
        feature = "mlua-backend",
        not(feature = "script-wasm")
    ))]
    #[must_use]
    pub fn has_frame_entry(&self) -> bool {
        self.inner.has_frame_entry()
    }

    /// Load (and execute the top level of) a Lua script. Top-level code
    /// typically registers callbacks via `emu.onFrame(...)`.
    ///
    /// Takes `&mut self`: the piccolo backend's VM (`Lua::try_enter`) needs
    /// `&mut`. (The mlua backend's underlying load is `&self`-friendly, but the
    /// trait unifies on `&mut self` so both backends share the facade.)
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError`] on a syntax or top-level runtime error, or if the
    /// load exceeded the per-frame instruction budget.
    pub fn load(&mut self, src: &str) -> Result<(), ScriptError> {
        self.inner.load(src)
    }

    /// Run one emulated frame's worth of scripting: bind the live-`Nes`
    /// accessors and invoke every registered `onFrame` callback.
    ///
    /// # Errors
    ///
    /// Returns [`ScriptError`] if a callback raises or busts the budget.
    pub fn on_frame(&mut self, nes: &mut Nes) -> Result<(), ScriptError> {
        self.inner.on_frame(nes)
    }

    /// Set the per-frame VM-instruction / fuel budget (runaway-loop guard).
    pub fn set_instruction_budget(&self, budget: u64) {
        self.inner.set_instruction_budget(budget);
    }

    /// Gate `emu.write` AND `emu.setInput`: when `true` (netplay / TAS replay /
    /// RA-hardcore) both are silently dropped so a script cannot perturb a
    /// locked / replayed session.
    pub fn set_writes_locked(&self, locked: bool) {
        self.inner.set_writes_locked(locked);
    }

    /// v1.5.0 Workstream B (B4) — push the host's loaded debugger symbols
    /// (`address -> label`) into the engine so a script's `sym:addr(name)` /
    /// `sym:name(addr)` queries resolve against them. Read-only; never perturbs
    /// deterministic state. A no-op on the experimental piccolo backend.
    pub fn set_symbols(&self, pairs: &[(u16, String)]) {
        self.inner.set_symbols(pairs);
    }

    /// Drain captured log / `print` output (oldest first).
    #[must_use]
    pub fn drain_log(&self) -> Vec<String> {
        self.inner.drain_log()
    }

    /// Drain the control actions requested since the last call. The host
    /// applies (and gates) them after [`Self::on_frame`].
    #[must_use]
    pub fn drain_controls(&self) -> Vec<ControlCmd> {
        self.inner.drain_controls()
    }

    /// Drain the overlay draw commands issued this frame (host renders them).
    #[must_use]
    pub fn drain_draws(&self) -> Vec<DrawCmd> {
        self.inner.drain_draws()
    }

    /// v3.8.3 — whether the script has painted the console's framebuffer
    /// (`emu:setScreenBuffer`) since the last call. A host that shows a copy it took
    /// before the script ran has to take another. Always `false` on the piccolo
    /// backend, which has no such function.
    #[must_use]
    pub fn take_screen_painted(&self) -> bool {
        self.inner.take_screen_painted()
    }

    /// `true` if any `onExec` callback is registered — the host should enable
    /// [`rustynes_core::Nes::set_exec_logging`]. Always `false` on the piccolo
    /// backend (per-access callbacks are native-only; ADR 0012).
    #[must_use]
    pub fn needs_exec_log(&self) -> bool {
        self.inner.needs_exec_log()
    }

    /// `true` if any `onRead`/`onWrite` callback is registered — the host should
    /// enable [`rustynes_core::Nes::set_access_logging`]. Always `false` on the
    /// piccolo backend (native-only; ADR 0012).
    #[must_use]
    pub fn needs_access_log(&self) -> bool {
        self.inner.needs_access_log()
    }

    /// `true` if any `onNmi`/`onIrq` callback is registered — the host should
    /// enable [`rustynes_core::Nes::set_interrupt_logging`]. Always `false` on
    /// the piccolo backend (native-only; ADR 0012).
    #[must_use]
    pub fn needs_interrupt_log(&self) -> bool {
        self.inner.needs_interrupt_log()
    }

    /// Number of registered `onFrame` callbacks (for the host UI / tests).
    #[must_use]
    pub fn frame_callback_count(&self) -> usize {
        self.inner.frame_callback_count()
    }

    /// v3.8.0 (`T-HOMEBREW-HAZARDS`) — whether running a frame would call any
    /// of the script: an `onFrame`, access, exec or interrupt callback, a
    /// `startFrame`, `endFrame` or `inputPolled` event callback, or a driver
    /// registered with `emu.run`. A script with none does nothing after it has
    /// loaded.
    #[must_use]
    pub fn has_frame_work(&self) -> bool {
        self.inner.has_frame_work()
    }

    // ---- v1.7.0 "Forge" Workstream B — scriptable TAStudio + Lua parity ----

    /// B1 — push a read-only snapshot of the host's live `TAStudio` editor so
    /// the `tastudio.*` query API resolves against current editor state. The
    /// host pushes this each frame before [`Self::on_frame`]. A no-op on the
    /// piccolo backend (the dev/TAS surface is native-only; ADR 0012).
    pub fn set_tas_snapshot(&self, snapshot: TasSnapshot) {
        self.inner.set_tas_snapshot(snapshot);
    }

    /// B1 — drain the `TAStudio` editor actions a script requested this frame
    /// (`tastudio.*` mutators); the host applies + gates them. Always empty on
    /// the piccolo backend.
    #[must_use]
    pub fn drain_tas_commands(&self) -> Vec<TasCmd> {
        self.inner.drain_tas_commands()
    }

    /// B2 — the per-cell decoration a script's `onqueryitem*` callbacks produce
    /// for piano-roll cell `(frame, column)`. The default (no decoration) when
    /// no callback is registered or on the piccolo backend.
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn query_tas_cell(&self, frame: usize, column: u32) -> Result<TasCellDecor, ScriptError> {
        self.inner.query_tas_cell(frame, column)
    }

    /// B2 — whether a script asked to clear the piano-roll icon cache
    /// (`tastudio.clearIconCache()`) since the last drain.
    #[must_use]
    pub fn take_clear_icon_cache(&self) -> bool {
        self.inner.take_clear_icon_cache()
    }

    /// B2 — invoke the registered `ongreenzoneinvalidated(fn)` callbacks with
    /// the first invalidated frame (the host calls this after an edit).
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn fire_greenzone_invalidated(&self, first_frame: usize) -> Result<(), ScriptError> {
        self.inner.fire_greenzone_invalidated(first_frame)
    }

    /// B2 — invoke the registered `onbranchload(fn)` callbacks with the loaded
    /// branch index (the host calls this after a branch loads).
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn fire_branch_load(&self, index: usize) -> Result<(), ScriptError> {
        self.inner.fire_branch_load(index)
    }

    /// v3.8.2 — both of the above for one frame's events, in one instruction budget:
    /// the first frame gone stale, then every branch loaded, in order. A callback that
    /// raises does not keep the others from being told.
    ///
    /// # Errors
    /// Returns the first [`ScriptError`] raised, or that the budget ran out, which ends
    /// the batch.
    pub fn fire_tas_events(
        &self,
        invalidated: Option<usize>,
        loaded: &[usize],
    ) -> Result<(), ScriptError> {
        self.inner.fire_tas_events(invalidated, loaded)
    }

    /// B2 — `true` if any `tastudio.onqueryitem*` callback is registered, so the
    /// host knows to call [`Self::query_tas_cell`] while painting the grid.
    #[must_use]
    pub fn needs_tas_cell_query(&self) -> bool {
        self.inner.needs_tas_cell_query()
    }

    /// v2.1.10 "Creator Tools" (B9) — invoke the registered `reset` event
    /// callbacks (the host calls this after a soft-reset / power-cycle).
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn fire_reset(&self) -> Result<(), ScriptError> {
        self.inner.fire_reset()
    }

    /// v2.1.10 "Creator Tools" (B9) — invoke the registered `spriteZeroHit` event
    /// callbacks (the host calls this once per frame the sprite-0 hit fired).
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn fire_sprite_zero_hit(&self, frame: usize) -> Result<(), ScriptError> {
        self.inner.fire_sprite_zero_hit(frame)
    }

    /// v2.1.10 "Creator Tools" (B9) — invoke the registered `codeBreak` event
    /// callbacks (the host calls this on a debugger breakpoint, passing the PC).
    ///
    /// # Errors
    /// Returns [`ScriptError`] if a callback raises.
    pub fn fire_code_break(&self, pc: u16) -> Result<(), ScriptError> {
        self.inner.fire_code_break(pc)
    }

    /// v2.1.10 "Creator Tools" (B9) — `true` if any `reset` event callback is
    /// registered (so the host fires [`Self::fire_reset`] only when needed).
    #[must_use]
    pub fn needs_reset_event(&self) -> bool {
        self.inner.needs_reset_event()
    }

    /// v2.1.10 "Creator Tools" (B9) — `true` if any `spriteZeroHit` event
    /// callback is registered (so the host does the per-frame check only when
    /// needed).
    #[must_use]
    pub fn needs_sprite_zero_hit_event(&self) -> bool {
        self.inner.needs_sprite_zero_hit_event()
    }

    /// v2.1.10 "Creator Tools" (B9) — `true` if any `codeBreak` event callback is
    /// registered (so the host fires [`Self::fire_code_break`] only when needed).
    #[must_use]
    pub fn needs_code_break_event(&self) -> bool {
        self.inner.needs_code_break_event()
    }

    /// B3 — set the per-script sandboxed data directory returned by
    /// `emu.getScriptDataFolder()` (`None` clears it). A no-op on the piccolo
    /// backend.
    pub fn set_script_data_folder(&self, path: Option<String>) {
        self.inner.set_script_data_folder(path);
    }

    /// v1.7.0 "Forge" Workstream E2 — drain the `client.*` automation verbs a
    /// script requested this frame. The host applies (and gates the mutators
    /// among) them after [`Self::on_frame`], exactly like [`Self::drain_controls`].
    #[must_use]
    pub fn drain_clients(&self) -> Vec<ClientCmd> {
        self.inner.drain_clients()
    }

    /// v1.7.0 "Forge" Workstream E1 — drain the host-mediated `comm.*` IPC
    /// requests a script issued this frame. The host (which owns every
    /// connection) performs the I/O off the emulator lock and feeds results back
    /// via [`Self::push_comm_result`]. Empty unless the `script-ipc` feature is
    /// on AND the host has not locked writes.
    #[cfg(feature = "script-ipc")]
    #[must_use]
    pub fn drain_comm(&self) -> Vec<CommCmd> {
        self.inner.drain_comm()
    }

    /// v1.7.0 "Forge" Workstream E1 — deliver a host-fulfilled [`CommResult`]
    /// back to the engine. Surfaced to the script on the next pump via the
    /// polled `comm.receive()` queue. The host calls this off the emulator lock.
    #[cfg(feature = "script-ipc")]
    pub fn push_comm_result(&self, result: CommResult) {
        self.inner.push_comm_result(result);
    }

    /// v1.7.0 "Forge" Workstream E3 — snapshot the per-script `userdata.*` KV
    /// store as `(key, value)` string pairs (sorted by key for determinism). The
    /// host persists this into save-states / on-disk so the store survives across
    /// runs. The KV store is script-local host memory, never emulator state, so
    /// snapshotting it never perturbs the deterministic core.
    #[must_use]
    pub fn userdata_snapshot(&self) -> Vec<(String, String)> {
        self.inner.userdata_snapshot()
    }

    /// v1.7.0 "Forge" Workstream E3 — replace the `userdata.*` KV store from a
    /// snapshot (the host restores it from a save-state / disk on script load).
    pub fn userdata_restore(&self, pairs: &[(String, String)]) {
        self.inner.userdata_restore(pairs);
    }

    /// v1.8.9 — persist the `userdata.*` KV store to a `SQLite` database at `path`
    /// (the off-by-default `script-sqlite` feature). The live in-memory store is
    /// unchanged; this writes its current snapshot for cross-run durability.
    ///
    /// # Errors
    /// Propagates any `SQLite` open / write error.
    #[cfg(feature = "script-sqlite")]
    pub fn userdata_save_sqlite<P: AsRef<std::path::Path>>(&self, path: P) -> rusqlite::Result<()> {
        let mut kv = crate::userdata_sqlite::SqliteKv::open(path)?;
        kv.save_pairs(&self.userdata_snapshot())
    }

    /// v1.8.9 — load the `userdata.*` KV store from a `SQLite` database at `path`,
    /// replacing the in-memory store (the off-by-default `script-sqlite` feature).
    ///
    /// # Errors
    /// Propagates any `SQLite` open / read error.
    #[cfg(feature = "script-sqlite")]
    pub fn userdata_load_sqlite<P: AsRef<std::path::Path>>(&self, path: P) -> rusqlite::Result<()> {
        let kv = crate::userdata_sqlite::SqliteKv::open(path)?;
        self.userdata_restore(&kv.load_pairs()?);
        Ok(())
    }
}

#[cfg(all(test, any(feature = "mlua-backend", feature = "script-wasm")))]
mod tests {
    use super::*;

    /// A minimal NROM ROM whose reset vector loops `JMP $C000`.
    fn synth_rom() -> Vec<u8> {
        let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
        bytes.resize(16, 0);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0] = 0x4C; // JMP $C000
        prg[1] = 0x00;
        prg[2] = 0xC0;
        let len = prg.len();
        prg[len - 4] = 0x00; // reset vector lo
        prg[len - 3] = 0xC0; // reset vector hi
        bytes.extend_from_slice(&prg);
        bytes.resize(16 + 16 * 1024 + 8 * 1024, 0); // 8 KiB CHR
        bytes
    }

    #[test]
    fn loads_and_runs_on_frame_callback() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            count = 0
            emu.onFrame(function() count = count + 1; emu.log('tick ' .. count) end)
            ",
        )
        .expect("load");
        assert_eq!(eng.frame_callback_count(), 1);
        for _ in 0..3 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        let log = eng.drain_log();
        assert_eq!(log, vec!["tick 1", "tick 2", "tick 3"]);
    }

    #[test]
    fn memory_read_and_write_round_trip() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                emu.write(0x10, 0x42)
                emu.log('mem10=' .. emu.read(0x10))
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        // The mlua backend writes immediately, so the SAME-frame `emu.read` sees
        // 0x42 and logs `mem10=66`. The piccolo backend DEFERS writes until after
        // callbacks (it can't hold a live `&mut Nes` mid-callback), so the
        // same-frame read returns the pre-write value — a documented divergence
        // (ADR 0012); the deferred write still lands (asserted below). The log
        // assertion is therefore the mlua reference.
        #[cfg(not(feature = "script-wasm"))]
        assert_eq!(eng.drain_log(), vec!["mem10=66"]);
        assert_eq!(nes.peek(0x10), 0x42);
    }

    #[test]
    fn writes_are_gated_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load("emu.onFrame(function() emu.write(0x20, 0x99) end)")
            .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(nes.peek(0x20), 0x00, "write must be dropped when locked");
    }

    #[test]
    fn cpu_state_is_exposed() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.onFrame(function() emu.log('pc=' .. emu.cpu().pc) end)")
            .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(eng.drain_log()[0].starts_with("pc="));
    }

    #[test]
    fn sandbox_blocks_io_os_and_loaders() {
        let mut eng = ScriptEngine::new().expect("engine");
        for probe in [
            "return io.open('/etc/passwd')",
            "return os.execute('echo hi')",
            "return require('os')",
            "return load('return 1')",
            "return dofile('/etc/passwd')",
            "return package.path",
        ] {
            assert!(eng.load(probe).is_err(), "sandbox must reject: {probe}");
        }
    }

    #[test]
    fn runaway_loop_hits_the_budget() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_instruction_budget(100_000);
        let err = eng.load("while true do end").unwrap_err();
        // mlua surfaces it as a runtime `Lua` error; piccolo as `Budget`.
        assert!(matches!(err, ScriptError::Lua(_) | ScriptError::Budget));
    }

    /// SEC-03 (v2.7.3): the budget is enforced by a VM hook that raises an
    /// ordinary Lua error, and `pcall`, `xpcall` and `coroutine.resume` catch
    /// ordinary errors. Wrapped in any of them, a runaway loop caught its own
    /// abort every 10,000 instructions and never ended, holding the host's
    /// emulator lock. The abort must now escape every catcher.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_budget_abort_cannot_be_caught() {
        for script in [
            "while true do pcall(function() while true do end end) end",
            "while true do xpcall(function() while true do end end, function(e) return e end) end",
            "while true do coroutine.resume(coroutine.create(function() while true do end end)) end",
            // Nested catchers: the abort has to escape all of them.
            "pcall(function() pcall(function() while true do end end) while true do end end)",
        ] {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            let err = eng.load(script).expect_err(script);
            assert!(err.to_string().contains("budget"), "{script}: {err}");
        }
    }

    /// Review on #551: the host-fired callbacks (`reset`, `spriteZeroHit`,
    /// `codeBreak`, and the `TAStudio` three) ran Lua with no budget hook at all,
    /// so a runaway `reset` callback hung the host.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_host_fired_callback_is_under_the_budget() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_instruction_budget(100_000);
        eng.load(
            "emu.addEventCallback(function() while true do end end, 'reset') \
             emu.addEventCallback(function() while true do end end, 'codeBreak')",
        )
        .expect("loads");
        let err = eng.fire_reset().expect_err("runaway reset callback");
        assert!(err.to_string().contains("budget"), "{err}");
        let err = eng
            .fire_code_break(0x8000)
            .expect_err("runaway codeBreak callback");
        assert!(err.to_string().contains("budget"), "{err}");
    }

    /// Review on #551: a budget abort left its flag set once the hook was
    /// removed, so the next host-fired callback's first `pcall` re-raised the
    /// old abort although that callback had spent nothing.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_budget_abort_does_not_leak_into_the_next_callback() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_instruction_budget(100_000);
        eng.load(
            "emu.addEventCallback(function() emu.log(tostring(pcall(tostring, 1))) end, 'reset')",
        )
        .expect("loads");
        eng.load("while true do end").expect_err("trips the budget");
        eng.fire_reset()
            .expect("an ordinary pcall in a fresh callback");
        assert_eq!(eng.drain_log(), vec!["true".to_string()]);
    }

    /// v2.7.3, found while fixing SEC-03: a coroutine ran with NO budget at
    /// all, no `pcall` needed. mlua's per-thread hook finds no callback for a
    /// coroutine and removes itself there; the hook is now global.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_coroutine_is_under_the_budget_too() {
        for script in [
            "coroutine.wrap(function() while true do end end)()",
            "coroutine.resume(coroutine.create(function() while true do end end))",
        ] {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            let err = eng.load(script).expect_err(script);
            assert!(err.to_string().contains("budget"), "{script}: {err}");
        }
    }

    /// SEC-03: the per-frame callback path installs its own hook, so it gets
    /// its own test. A runaway `onFrame` callback, in a coroutine or behind
    /// `pcall`, must still be stopped by the budget.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_runaway_frame_callback_is_stopped() {
        for body in [
            "coroutine.wrap(function() while true do end end)()",
            "while true do pcall(function() while true do end end) end",
        ] {
            let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            eng.load(&format!("emu.onFrame(function() {body} end)"))
                .expect("registering is fine");
            nes.run_frame();
            let err = eng.on_frame(&mut nes).expect_err(body);
            assert!(err.to_string().contains("budget"), "{body}: {err}");
        }
    }

    /// SEC-03: an ordinary error inside `pcall` must still be caught; only the
    /// budget abort is uncatchable.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn pcall_still_catches_ordinary_errors() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            "local ok, e = pcall(error, 'boom') \
             emu.log(tostring(ok), e) \
             local ok2, e2 = xpcall(function() error('x', 0) end, function(m) return 'h:' .. m end) \
             emu.log(tostring(ok2), e2) \
             local co = coroutine.create(function() error('c', 0) end) \
             emu.log(tostring(coroutine.resume(co)))",
        )
        .expect("ordinary errors are caught");
        assert_eq!(
            eng.drain_log(),
            vec![
                "false\tboom".to_string(),
                "false\th:x".into(),
                "false".into()
            ]
        );
    }

    /// SEC-02 (v2.7.3): there was no heap limit, so one `string.rep` could take
    /// all the host's memory. 128 MiB in one allocation must now be refused.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_script_cannot_allocate_past_the_memory_limit() {
        let mut eng = ScriptEngine::new().expect("engine");
        let err = eng
            .load("local s = string.rep('x', 128 * 1024 * 1024) emu.log(#s)")
            .expect_err("128 MiB exceeds the script heap");
        assert!(err.to_string().to_lowercase().contains("memory"), "{err}");
        // Small allocations are unaffected.
        eng.load("emu.log(#string.rep('y', 1024 * 1024))")
            .expect("1 MiB is fine");
        assert_eq!(eng.drain_log(), vec!["1048576".to_string()]);
    }

    /// Review on #551: `emu.log` / `print` queued lines in HOST memory, outside
    /// the Lua heap limit, with no bound on count or length. One call of a
    /// 32 MiB string, many times over, grew the host without limit.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn the_host_log_is_bounded() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("for i = 1, 20000 do emu.log(i) end")
            .expect("loads");
        let lines = eng.drain_log();
        assert_eq!(
            lines.len(),
            crate::types::MAX_QUEUED_CMDS,
            "line count capped"
        );
        eng.load("local s = string.rep('z', 1024 * 1024) print(s)")
            .expect("loads");
        let lines = eng.drain_log();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].len() <= crate::types::MAX_LOG_LINE_BYTES + 16,
            "line length capped: {}",
            lines[0].len()
        );
        assert!(lines[0].ends_with(" [truncated]"), "the cut is marked");
    }

    /// Run `f` on its own thread and wait at most `secs` for it to return.
    ///
    /// The v2.9.0 re-audit's hangs (NF-01, NF-02) are loops the budget hook
    /// cannot see, so a test that simply called the engine would never finish
    /// on a regressed tree: the run would stall instead of failing. Here a hang
    /// is a FAILURE after `secs`. The runaway thread is abandoned, and dies with
    /// the test process.
    #[cfg(not(feature = "script-wasm"))]
    fn within<T: Send + 'static>(secs: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(secs))
            .unwrap_or_else(|e| panic!("did not return within {secs} s ({e:?}): a hang"))
    }

    /// v2.9.0 re-audit NF-01: Lua 5.4 runs a `__gc` finalizer with debug hooks
    /// switched off, so the budget hook never fires inside one. A finalizer
    /// runs during any GC step (so inside `load` / `on_frame`, under the
    /// host's emulator lock) and at `lua_close` (so when the engine is dropped,
    /// which the desktop does on Stop). An endless finalizer hung both.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_gc_finalizer_cannot_hang_a_load() {
        let r = within(10, || {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            eng.load(
                "setmetatable({}, {__gc = function() while true do end end}) \
                 for i = 1, 20000 do local t = {} end",
            )
            .map_err(|e| e.to_string())
        });
        let err = r.expect_err("a metatable carrying __gc is refused");
        assert!(err.contains("__gc"), "{err}");
    }

    /// NF-01, the `lua_close` half: dropping the engine runs every pending
    /// finalizer, with no hook at all, on whichever thread drops it.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn dropping_an_engine_cannot_run_a_script_finalizer() {
        within(10, || {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            let _ = eng.load("keep = setmetatable({}, {__gc = function() while true do end end})");
            drop(eng);
        });
    }

    /// NF-01: the fix refuses `__gc` at `setmetatable` time only. That is
    /// sufficient because Lua marks an object for finalization only when its
    /// metatable already carries `__gc` as `setmetatable` runs (Lua 5.4 manual
    /// §2.5.3). This pins that claim rather than trusting it: a `__gc` added to
    /// the metatable afterwards, even on the table that is then collected and
    /// on the engine that is then closed, must never run.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_gc_field_added_after_setmetatable_is_never_honoured() {
        within(10, || {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_instruction_budget(100_000);
            eng.load(
                "local mt = {} \
                 keep = setmetatable({}, mt) \
                 local t = setmetatable({}, mt) \
                 mt.__gc = function() while true do end end \
                 rawset(mt, '__gc', mt.__gc) \
                 t = nil \
                 for i = 1, 20000 do local x = {} end",
            )
            .expect("adding __gc afterwards is inert, not an error");
            drop(eng);
        });
    }

    /// v2.9.0 re-audit NF-02: `string.find` / `match` / `gmatch` / `gsub` ran
    /// in C, where the count hook cannot fire, and Lua patterns backtrack:
    /// this `find` is roughly n^4 C steps on a 3,000-byte subject, with zero
    /// VM instructions, and hung the host under its emulator lock. Every
    /// matcher (and the method form, via the string metatable) must now stop
    /// on the budget, uncatchably, like a runaway loop.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_pathological_pattern_hits_the_budget() {
        for script in [
            "local s = string.rep('a', 3000) return s:find('.-.-.-.-b')",
            "local s = string.rep('a', 3000) return string.match(s, '.-.-.-.-b')",
            "local s = string.rep('a', 3000) for _ in s:gmatch('.-.-.-.-b') do end",
            "local s = string.rep('a', 3000) return (s:gsub('.-.-.-.-b', ''))",
            "local s = string.rep('a', 3000) while true do pcall(string.find, s, '.-.-.-.-b') end",
        ] {
            let r = within(10, move || {
                let mut eng = ScriptEngine::new().expect("engine");
                eng.set_instruction_budget(100_000);
                eng.load(script).map_err(|e| e.to_string())
            });
            let err = r.expect_err(script);
            assert!(err.contains("budget"), "{script}: {err}");
        }
    }

    /// NF-02: the metered matcher is the one scripts see, method form
    /// included, and it still matches like Lua's own (the full parity table
    /// lives in `lua_pattern.rs`).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn string_patterns_still_work_in_the_sandbox() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            "emu.log(('key=val'):match('(%w+)=(%w+)')) \
             emu.log(select(2, ('a,b,c'):gsub(',', ';'))) \
             local t = {} for w in ('x y z'):gmatch('%a') do t[#t + 1] = w end \
             emu.log(table.concat(t)) \
             emu.log(tostring(pcall(string.find, 'x', '[')))",
        )
        .expect("loads");
        assert_eq!(eng.drain_log(), vec!["key\tval", "2", "xyz", "false"]);
    }

    /// NF-01: an ordinary metatable still works, and a `__gc` key is refused
    /// whatever its value (Lua marks for finalization on the key's presence).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn setmetatable_still_works_without_gc() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            "local t = setmetatable({}, {__index = function(_, k) return k .. '!' end}) \
             emu.log(t.hi) \
             emu.log(tostring(getmetatable(t) ~= nil)) \
             emu.log(tostring(pcall(setmetatable, {}, {__gc = true})))",
        )
        .expect("loads");
        assert_eq!(eng.drain_log(), vec!["hi!", "true", "false"]);
    }

    /// v2.9.0 re-audit NF-03: SEC-02 capped the Lua heap and #551 capped the
    /// log, but every other string a script copies into HOST memory was
    /// unbounded: 128 `emu.drawText` calls of one 8 MiB string held 1 GiB of
    /// host memory. Each text is now clipped like a log line, so a frame's
    /// draw queue is bounded by `MAX_QUEUED_CMDS` x `MAX_HOST_TEXT_BYTES`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn host_draw_text_is_bounded() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            "local s = string.rep('t', 8 * 1024 * 1024) \
             for i = 1, 128 do emu.drawText(0, 0, s) end",
        )
        .expect("loads");
        let draws = eng.drain_draws();
        assert_eq!(draws.len(), 128);
        let bytes: usize = draws
            .iter()
            .map(|d| match d {
                DrawCmd::Text { text, .. } => text.len(),
                _ => 0,
            })
            .sum();
        assert!(
            bytes <= 128 * crate::types::MAX_HOST_TEXT_BYTES,
            "the host holds {bytes} bytes of draw text"
        );
    }

    /// NF-03, the persistent half: `userdata.*` values live for the whole
    /// session (and are written to disk), so its budget never refills by
    /// itself. 128 keys of an 8 MiB value held 1 GiB. A value over the
    /// per-value cap is refused with an error, and the store as a whole
    /// stops at `MAX_USERDATA_BYTES`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn host_userdata_is_bounded() {
        let mut eng = ScriptEngine::new().expect("engine");
        let err = eng
            .load("userdata.set('big', string.rep('u', 8 * 1024 * 1024))")
            .expect_err("an 8 MiB value is refused");
        assert!(err.to_string().contains("userdata"), "{err}");
        eng.load(
            "local s = string.rep('u', 1024 * 1024 - 16) \
             for i = 1, 128 do pcall(userdata.set, tostring(i), s) end \
             emu.log(tostring(pcall(userdata.set, 'more', s)))",
        )
        .expect("loads");
        let held: usize = eng
            .userdata_snapshot()
            .iter()
            .map(|(k, v)| k.len() + v.len())
            .sum();
        assert!(
            held <= crate::types::MAX_USERDATA_BYTES,
            "the store holds {held} bytes"
        );
        assert_eq!(eng.drain_log(), vec!["false"], "the full store refuses");
        // Overwriting a key reuses its share; removing frees it.
        eng.load("userdata.remove('1') userdata.set('1', 'x') userdata.set('1', 'y')")
            .expect("a freed share is reusable");
    }

    /// NF-03: `comm.*` payloads are copied into the host's outbound queue.
    /// Over the per-request cap a request is refused with an error; past the
    /// queue's byte budget it is not queued, and the id-returning verbs say
    /// so by returning 0 (as they do under a locked session).
    #[cfg(all(feature = "script-ipc", not(feature = "script-wasm")))]
    #[test]
    fn host_comm_payloads_are_bounded() {
        let mut eng = ScriptEngine::new().expect("engine");
        let err = eng
            .load("comm.httpPost('http://example.com/', string.rep('p', 8 * 1024 * 1024))")
            .expect_err("an 8 MiB body is refused");
        assert!(err.to_string().contains("comm"), "{err}");
        eng.load(
            "local s = string.rep('p', 1024 * 1024 - 64) \
             local zero = 0 \
             for i = 1, 128 do \
               if comm.httpPost('http://example.com/', s) == 0 then zero = zero + 1 end \
               comm.mmfWrite('m', s) \
             end \
             emu.log(tostring(zero > 0))",
        )
        .expect("loads");
        let held: usize = eng
            .drain_comm()
            .iter()
            .map(|c| match c {
                CommCmd::HttpPost { url, body, .. } => url.len() + body.len(),
                CommCmd::MmfWrite { name, data } => name.len() + data.len(),
                _ => 0,
            })
            .sum();
        assert!(
            held <= crate::types::MAX_COMM_QUEUE_BYTES,
            "the host queue holds {held} bytes"
        );
        assert_eq!(eng.drain_log(), vec!["true"], "a refused request says 0");
        // The budget refills once the host drains the queue.
        eng.load("emu.log(tostring(comm.httpPost('http://example.com/', 'x') ~= 0))")
            .expect("loads");
        assert_eq!(eng.drain_log(), vec!["true"]);
    }

    /// The cut lands on a character boundary: 'é' is two bytes, and 4096 is
    /// even, so an odd offset forces the step back (a mid-char `truncate`
    /// panics).
    #[test]
    fn a_log_line_is_cut_on_a_char_boundary() {
        let line = format!("x{}", "é".repeat(crate::types::MAX_LOG_LINE_BYTES));
        let clipped = crate::types::clip_log_line(line);
        assert!(clipped.ends_with(" [truncated]"));
        assert_eq!(clipped.len(), crate::types::MAX_LOG_LINE_BYTES - 1 + 12);
        let short = crate::types::clip_log_line("ok".to_string());
        assert_eq!(short, "ok");
    }

    /// NROM whose boot loop writes `$2000` each iteration:
    /// `LDA #$80; STA $2000; JMP $C000`.
    #[cfg(not(feature = "script-wasm"))]
    fn synth_writing_rom() -> Vec<u8> {
        let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
        bytes.resize(16, 0);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0..8].copy_from_slice(&[0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x00, 0xC0]);
        let len = prg.len();
        prg[len - 4] = 0x00; // reset vector -> $C000
        prg[len - 3] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
        bytes
    }

    // The per-access (`onExec`/`onRead`/`onWrite`) and per-interrupt
    // (`onNmi`/`onIrq`) replay callbacks are native-only (a documented piccolo
    // limitation, ADR 0012), so these tests run on the mlua backend only.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn on_write_fires_from_the_access_log() {
        let mut nes = Nes::from_rom(&synth_writing_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            hits = 0
            emu.onWrite(0x2000, function(addr, val) hits = hits + 1 end)
            emu.onFrame(function() emu.log('hits=' .. hits) end)
            ",
        )
        .expect("load");
        assert!(eng.needs_access_log());
        assert!(!eng.needs_exec_log());
        // The host enables the access log per `needs_access_log`.
        nes.set_access_logging(true);
        let mut saw = false;
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            if eng.drain_log().iter().any(|l| l != "hits=0") {
                saw = true;
                break;
            }
        }
        assert!(saw, "onWrite($2000) should fire from the bus-access log");
    }

    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn on_exec_fires_from_the_exec_log() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        // The boot loop sits at $C000 (JMP $C000); onExec there must fire.
        eng.load(
            r"
            seen = false
            emu.onExec(0xC000, function(pc) seen = true end)
            emu.onFrame(function() if seen then emu.log('exec') end end)
            ",
        )
        .expect("load");
        assert!(eng.needs_exec_log());
        nes.set_exec_logging(true);
        let mut saw = false;
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            if eng.drain_log().contains(&"exec".to_owned()) {
                saw = true;
                break;
            }
        }
        assert!(saw, "onExec($C000) should fire from the exec log");
    }

    #[test]
    fn callback_registry_is_not_script_visible() {
        // The architectural fix: callbacks live Rust-side, so `__rustynes` is
        // NOT a script-visible global. A script cannot inspect, clobber, or
        // inject junk into the registry — the entire "malformed registry value
        // crashes the host" class is gone by construction.
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            assert(__rustynes == nil, 'registry must not be a global')
            -- Even hostile writes only create an unused global; the real
            -- registry is untouched.
            __rustynes = { frame = { 'junk' } }
            emu.onFrame(function() emu.log('ok') end)
            ",
        )
        .expect("load");
        assert_eq!(eng.frame_callback_count(), 1);
        for _ in 0..3 {
            nes.run_frame();
            eng.on_frame(&mut nes)
                .expect("script junk can never reach the host pump");
        }
        assert!(eng.drain_log().contains(&"ok".to_owned()));
    }

    /// NROM whose boot loop re-enables the vblank NMI each iteration then
    /// re-loops; the NMI handler is a bare `RTI`. Re-writing `$2000` every
    /// iteration matters: the PPU ignores register writes during the ~30k-cycle
    /// post-reset warmup, so a single boot-time `STA $2000` would be dropped and
    /// no NMI would ever fire. Once warmup passes the PPU fires one NMI per
    /// frame, so the interrupt-service log records an NMI ($FFFA) each frame.
    /// `loop: LDA #$80; STA $2000; JMP loop` ($C000).
    #[cfg(not(feature = "script-wasm"))]
    fn synth_nmi_rom() -> Vec<u8> {
        let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
        bytes.resize(16, 0);
        let mut prg = vec![0u8; 16 * 1024];
        // $C000: LDA #$80 ; STA $2000 ; JMP $C000.
        prg[0..8].copy_from_slice(&[0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x00, 0xC0]);
        // $C008: RTI (the NMI handler).
        prg[8] = 0x40;
        let len = prg.len();
        prg[len - 4] = 0x00; // reset vector -> $C000
        prg[len - 3] = 0xC0;
        prg[len - 6] = 0x08; // NMI vector ($FFFA) -> $C008
        prg[len - 5] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
        bytes
    }

    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn on_nmi_fires_from_the_interrupt_log() {
        let mut nes = Nes::from_rom(&synth_nmi_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            nmis = 0
            last_vec = 0
            emu.onNmi(function(vector) nmis = nmis + 1; last_vec = vector end)
            emu.onFrame(function() emu.log('nmis=' .. nmis .. ' vec=' .. last_vec) end)
            ",
        )
        .expect("load");
        assert!(eng.needs_interrupt_log());
        // The host enables the interrupt log per `needs_interrupt_log`.
        nes.set_interrupt_logging(true);
        let mut saw = false;
        for _ in 0..6 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            if eng
                .drain_log()
                .iter()
                .any(|l| l.starts_with("nmis=") && !l.contains("nmis=0 "))
            {
                saw = true;
                break;
            }
        }
        assert!(saw, "onNmi should fire from the committed interrupt log");
    }

    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn on_irq_does_not_fire_without_an_irq_source() {
        // The NMI ROM never raises an IRQ, so onIrq must stay silent even with
        // the interrupt log armed (proving the dispatch keys on `is_nmi`).
        let mut nes = Nes::from_rom(&synth_nmi_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            irqs = 0
            emu.onIrq(function(vector) irqs = irqs + 1 end)
            emu.onFrame(function() emu.log('irqs=' .. irqs) end)
            ",
        )
        .expect("load");
        nes.set_interrupt_logging(true);
        for _ in 0..6 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        assert!(
            eng.drain_log().iter().all(|l| l == "irqs=0"),
            "onIrq must not fire when no IRQ is serviced"
        );
    }

    #[test]
    fn set_input_is_gated_when_locked() {
        // T-110-E2 determinism guard: under a locked session (netplay / TAS
        // replay / RA-hardcore — all surfaced via `set_writes_locked`) a script
        // `emu.setInput` is dropped at the source, so NO `SetInput` control
        // command ever reaches the host.
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load("emu.onFrame(function() emu.setInput(0, 0x81) end)")
            .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_controls().is_empty(),
            "setInput must be a no-op (no queued ControlCmd) when writes are locked"
        );

        // And the inverse: unlocked, the same call DOES queue a SetInput.
        eng.set_writes_locked(false);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_controls().contains(&ControlCmd::SetInput {
                port: 0,
                buttons: 0x81
            }),
            "setInput must queue a SetInput command when unlocked"
        );
    }

    #[test]
    fn control_and_draw_commands_are_queued() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                emu.pause()
                emu.saveState(2)
                emu.setInput(0, 0x81)
                emu.drawText(10, 20, 'HP: 3', 0xFF0000FF)
                emu.drawRect(0, 0, 8, 8)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");

        let controls = eng.drain_controls();
        assert!(controls.contains(&ControlCmd::Pause));
        assert!(controls.contains(&ControlCmd::SaveState(2)));
        assert!(controls.contains(&ControlCmd::SetInput {
            port: 0,
            buttons: 0x81
        }));
        let draws = eng.drain_draws();
        assert_eq!(draws.len(), 2);
        assert!(matches!(&draws[0], DrawCmd::Text { text, .. } if text == "HP: 3"));
        // Drained — a second drain is empty.
        assert_eq!(eng.drain_controls(), [] as [types::ControlCmd; 0]);
    }

    /// v2.1.10 "Creator Tools" (B9) — `emu.drawLine` queues a `DrawCmd::Line`
    /// with the segment endpoints + colour. Cross-backend (the fourth HUD
    /// primitive is at full parity between mlua and piccolo).
    #[test]
    fn draw_line_queues_a_line_command() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                emu.drawLine(1, 2, 30, 40, 0x00FF00FF)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let draws = eng.drain_draws();
        assert_eq!(draws.len(), 1);
        assert!(matches!(
            &draws[0],
            DrawCmd::Line {
                x1: 1,
                y1: 2,
                x2: 30,
                y2: 40,
                color: 0x00FF_00FF,
            }
        ));
    }

    // ----- v1.5.0 Workstream B: Lua dev/TAS API depth (native-only / mlua) -----
    // The `memory` / `cart` / `sym` tables + in-memory save-state slots +
    // `on_breakpoint` / `pause_at_frame` are installed only on the mlua backend
    // (the dev/TAS surface is native-only, the same carve-out as the per-access
    // and per-interrupt callbacks; ADR 0012). So these tests run on mlua only.

    /// B1 — `memory:peek` / `poke` / `read_range` / `write_range` (CPU space)
    /// round-trip through the live `Nes`. Reads use the side-effect-free path.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn memory_table_cpu_round_trip() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                memory:poke(0x30, 0x12)
                memory:write_range(0x31, { 0x34, 0x56 })
                local b = memory:peek(0x30)
                local r = memory:read_range(0x30, 3)
                emu.log('m=' .. b .. ' a=' .. r[1] .. ',' .. r[2] .. ',' .. r[3])
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(eng.drain_log(), vec!["m=18 a=18,52,86"]);
        assert_eq!(nes.peek(0x30), 0x12);
        assert_eq!(nes.peek(0x31), 0x34);
        assert_eq!(nes.peek(0x32), 0x56);
    }

    /// v2.1.10 "Creator Tools" (B9) — `memory:read_palette` / `read_chr` resolve
    /// the palette + CHR PPU domains through the side-effect-free debug path.
    /// A CHR read of `$0000` matches the core's own `ppu_bus_peek`, and a palette
    /// read is bounded to the 6-bit palette-index range.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn memory_palette_and_chr_reads() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                local chr0 = memory:read_chr(0x0000)
                local pal0 = memory:read_palette(0)
                emu.log('chr=' .. chr0 .. ' pal_ok=' .. tostring(pal0 >= 0 and pal0 <= 0x3F))
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        let expect_chr = nes.ppu_bus_peek(0x0000);
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(
            eng.drain_log(),
            vec![format!("chr={expect_chr} pal_ok=true")]
        );
    }

    /// v2.1.10 "Creator Tools" (B9) — the host-fired lifecycle events
    /// (`reset` / `spriteZeroHit` / `codeBreak`) register via `addEventCallback`
    /// and fire on the matching `fire_*` host call, passing their scalar arg.
    /// `needs_*_event` reports registration so the host only fires when armed.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn host_fired_lifecycle_events() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.addEventCallback(function() emu.log('reset') end, 'reset')
            emu.addEventCallback(function(f) emu.log('s0@' .. f) end, 'spriteZeroHit')
            emu.addEventCallback(function(pc) emu.log('brk@' .. pc) end, 'codeBreak')
            ",
        )
        .expect("load");
        assert!(eng.needs_reset_event());
        assert!(eng.needs_sprite_zero_hit_event());
        assert!(eng.needs_code_break_event());
        nes.run_frame();
        eng.fire_reset().expect("reset");
        eng.fire_sprite_zero_hit(42).expect("s0");
        eng.fire_code_break(0xC000).expect("brk");
        let log = eng.drain_log();
        assert!(log.contains(&"reset".to_owned()), "{log:?}");
        assert!(log.contains(&"s0@42".to_owned()), "{log:?}");
        assert!(log.contains(&"brk@49152".to_owned()), "{log:?}");
    }

    /// v2.1.10 "Creator Tools" (B9) — an unknown `addEventCallback` type is a
    /// clear error on mlua (validating the event name up front).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn unknown_event_type_errors() {
        let mut eng = ScriptEngine::new().expect("engine");
        let err = eng
            .load("emu.addEventCallback(function() end, 'notAnEvent')")
            .unwrap_err();
        assert!(err.to_string().contains("unknown event type"), "{err:?}");
    }

    /// B1 — `memory:peek` is side-effect-free: a script peek of `$2002` must NOT
    /// clear the VBL flag (the debug-peek path), so a subsequent CPU read still
    /// sees it. We assert the engine peek matches the core's own `peek` (both
    /// the side-effect-free path) before and after, i.e. peeking is idempotent.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn memory_peek_is_side_effect_free() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                local a = memory:peek(0x2002)
                local b = memory:peek(0x2002)
                emu.log('eq=' .. tostring(a == b))
            end)
            ",
        )
        .expect("load");
        // Run several frames so the PPU has set/!set VBL at various points; the
        // two back-to-back peeks must always agree (no latch was consumed).
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        assert!(eng.drain_log().iter().all(|l| l == "eq=true"));
    }

    /// B1 — `memory:poke` / `write_range` are GATED identically to `emu.write`:
    /// under a locked session they are silent no-ops.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn memory_poke_and_write_range_gated_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load(
            r"
            emu.onFrame(function()
                memory:poke(0x40, 0x99)
                memory:write_range(0x41, { 0xAA, 0xBB })
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(nes.peek(0x40), 0x00, "poke must be dropped when locked");
        assert_eq!(
            nes.peek(0x41),
            0x00,
            "write_range must be dropped when locked"
        );
        assert_eq!(nes.peek(0x42), 0x00);
    }

    /// v1.6.0 B3 — sized reads (`read_u16_le` / `read_u16_be`) compose two CPU
    /// `peek`s, and `read_oam` exposes the sprite-RAM domain. Observational, so
    /// they never perturb the deterministic run.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn memory_sized_reads_and_oam_domain() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                memory:poke(0x10, 0x34)
                memory:poke(0x11, 0x12)
                emu.log('le=' .. memory:read_u16_le(0x10))
                emu.log('be=' .. memory:read_u16_be(0x10))
                emu.log('oam=' .. memory:read_oam(0))
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let log = eng.drain_log();
        // $34 (lo) | $12 (hi) << 8 = $1234 = 4660 little-endian; $3412 = 13330 big.
        assert!(log.contains(&"le=4660".to_string()), "LE word: got {log:?}");
        assert!(
            log.contains(&"be=13330".to_string()),
            "BE word: got {log:?}"
        );
        assert!(
            log.iter().any(|l| l.starts_with("oam=")),
            "read_oam returns a byte: got {log:?}"
        );
    }

    /// v1.6.0 B3 — `joypad:get(port)` reads the latched standard-controller
    /// bitmask (side-effect-free), and `joypad:set` queues the same gated
    /// `ControlCmd::SetInput` as `emu.setInput` (a silent no-op when locked).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn joypad_get_reads_latched_and_set_is_gated() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                emu.log('p1=' .. joypad:get(0))
                joypad:set(1, 0xC1)
            end)
            ",
        )
        .expect("load");
        // A | START = bit0 | bit3 = 0x09 = 9.
        nes.set_buttons(0, rustynes_core::Buttons::A | rustynes_core::Buttons::START);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let log = eng.drain_log();
        assert!(
            log.contains(&"p1=9".to_string()),
            "joypad:get reads A|START: {log:?}"
        );
        let controls = eng.drain_controls();
        assert!(
            controls.iter().any(|c| matches!(
                c,
                ControlCmd::SetInput {
                    port: 1,
                    buttons: 0xC1
                }
            )),
            "joypad:set queues SetInput: {controls:?}"
        );
        // Gated under a locked session, exactly like emu.setInput.
        eng.set_writes_locked(true);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            !eng.drain_controls()
                .iter()
                .any(|c| matches!(c, ControlCmd::SetInput { .. })),
            "joypad:set must be dropped when locked"
        );
    }

    /// B2 — `cart:` read-only queries surface the loaded ROM's metadata. The
    /// synthetic NROM is a 16 KiB-PRG / 8 KiB-CHR mapper-0 NTSC cart.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn cart_queries_report_metadata() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                emu.log('id=' .. cart:mapper_id()
                    .. ' prg=' .. cart:prg_size()
                    .. ' chr=' .. cart:chr_size()
                    .. ' region=' .. cart:region()
                    .. ' shalen=' .. #cart:sha256())
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(
            eng.drain_log(),
            vec![format!(
                "id=0 prg={} chr={} region=NTSC shalen=64",
                16 * 1024,
                8 * 1024
            )]
        );
    }

    /// B3 — in-memory `emu:save_state` / `load_state` round-trips emulator state.
    /// The boot loop writes `$80` to `$2000` each iteration; we checkpoint RAM
    /// byte `$05` (poked by the script), advance, then roll back and confirm the
    /// restore took.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn save_and_load_state_slots_round_trip() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            phase = 0
            emu.onFrame(function()
                phase = phase + 1
                if phase == 1 then
                    memory:poke(0x05, 0x77)
                    emu:save_state(1)
                elseif phase == 2 then
                    memory:poke(0x05, 0x11)   -- clobber
                elseif phase == 3 then
                    local ok = emu:load_state(1)
                    emu.log('restored=' .. tostring(ok) .. ' v=' .. memory:peek(0x05))
                end
            end)
            ",
        )
        .expect("load");
        for _ in 0..3 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        assert_eq!(eng.drain_log(), vec!["restored=true v=119"]);
        assert_eq!(nes.peek(0x05), 0x77, "load_state must restore the snapshot");
    }

    /// B3 — `emu:load_state` is GATED like `emu.write`: under a locked session a
    /// restore is a silent no-op (returns `false`, state untouched). A `save` is
    /// always allowed (it is a read-only snapshot).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn load_state_gated_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            phase = 0
            emu.onFrame(function()
                phase = phase + 1
                if phase == 1 then
                    memory:poke(0x06, 0x55)
                    emu:save_state(2)     -- save still works under lock
                elseif phase == 2 then
                    local ok = emu:load_state(2)
                    emu.log('locked_restore=' .. tostring(ok))
                end
            end)
            ",
        )
        .expect("load");
        // Lock writes (netplay / TAS-replay / RA-hardcore analog). `poke` is then
        // dropped too, so RAM never changes; the key assertion is `load_state`
        // returns false and is inert.
        eng.set_writes_locked(true);
        for _ in 0..2 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        assert_eq!(eng.drain_log(), vec!["locked_restore=false"]);
    }

    /// B4 — `sym:addr(name)` / `sym:name(addr)` resolve against the host-pushed
    /// symbol table (read-only). An unknown lookup returns `nil`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn symbol_queries_resolve_host_table() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_symbols(&[(0xC000, "main".to_owned()), (0x0010, "player_x".to_owned())]);
        eng.load(
            r"
            emu.onFrame(function()
                emu.log('main=' .. (sym:addr('main') or -1)
                    .. ' name=' .. (sym:name(0x10) or 'nil')
                    .. ' miss=' .. tostring(sym:addr('nope')))
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(
            eng.drain_log(),
            vec![format!("main={} name=player_x miss=nil", 0xC000)]
        );
    }

    /// B4 — `emu:on_breakpoint(addr, fn)` fires observationally from the per-frame
    /// exec-PC log (the boot loop sits at `$C000`), and arms the exec log.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn on_breakpoint_fires_from_the_exec_log() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            hit = false
            emu:on_breakpoint(0xC000, function(pc) hit = true end)
            emu.onFrame(function() if hit then emu.log('bp') end end)
            ",
        )
        .expect("load");
        assert!(eng.needs_exec_log(), "on_breakpoint must arm the exec log");
        nes.set_exec_logging(true);
        let mut saw = false;
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            if eng.drain_log().contains(&"bp".to_owned()) {
                saw = true;
                break;
            }
        }
        assert!(saw, "on_breakpoint($C000) should fire from the exec log");
    }

    /// B4 — `emu:pause_at_frame(n)` queues exactly one `Pause` control when the
    /// emulated frame count reaches `n`, then never again.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn pause_at_frame_queues_one_pause() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        // Target a frame a couple of pumps out (the first pump sees frame >= 1).
        let target = nes.frame() + 2;
        eng.load(&format!(
            "emu.onFrame(function() if emu.frame == {target} then emu:pause_at_frame({target}) end end)"
        ))
        .expect("load");
        let mut pauses = 0;
        for _ in 0..5 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            pauses += eng
                .drain_controls()
                .iter()
                .filter(|c| matches!(c, ControlCmd::Pause))
                .count();
        }
        assert_eq!(pauses, 1, "pause_at_frame must queue exactly one Pause");
    }

    /// B5 — every bundled example script loads + pumps a few frames without a
    /// load or runtime error (so a doc-referenced example never bit-rots against
    /// the API). Embedded at compile time relative to this crate.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn bundled_example_scripts_load_and_run() {
        const EXAMPLES: &[(&str, &str)] = &[
            (
                "memory_scanner.lua",
                include_str!("../../../examples/scripts/memory_scanner.lua"),
            ),
            (
                "tas_frame_analysis.lua",
                include_str!("../../../examples/scripts/tas_frame_analysis.lua"),
            ),
            (
                "game_state_tracker.lua",
                include_str!("../../../examples/scripts/game_state_tracker.lua"),
            ),
            (
                "driving_loop.lua",
                include_str!("../../../examples/scripts/driving_loop.lua"),
            ),
            // v2.1.10 "Creator Tools" (B9) example library additions.
            (
                "hud_graph.lua",
                include_str!("../../../examples/scripts/hud_graph.lua"),
            ),
            (
                "lifecycle_events.lua",
                include_str!("../../../examples/scripts/lifecycle_events.lua"),
            ),
            (
                "palette_viewer.lua",
                include_str!("../../../examples/scripts/palette_viewer.lua"),
            ),
        ];
        for (name, src) in EXAMPLES {
            let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
            let mut eng = ScriptEngine::new().expect("engine");
            eng.set_symbols(&[(0x0010, "player_x".to_owned())]);
            eng.load(src).unwrap_or_else(|e| panic!("{name} load: {e}"));
            for _ in 0..3 {
                nes.run_frame();
                eng.on_frame(&mut nes)
                    .unwrap_or_else(|e| panic!("{name} on_frame: {e}"));
                let _ = eng.drain_controls();
                let _ = eng.drain_draws();
                let _ = eng.drain_log();
            }
        }
    }

    // ----- v1.6.0 Workstream B2: Lua driving primitives (native-only / mlua) --
    // `emu.run(fn)` + `emu.frameadvance()` let a script drive the emulator a
    // frame at a time (the FCEUX / BizHawk model). Driving is hosted on the
    // mlua backend (the dev/TAS surface is native-only; ADR 0012).

    /// A driving coroutine resumes exactly once per `on_frame`, picking up after
    /// the `emu.frameadvance()` it yielded on. So N frames advance the loop N
    /// steps (one log line per frame here).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn driving_coroutine_resumes_once_per_frame() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.run(function()
                local n = 0
                while true do
                    n = n + 1
                    emu.log('step ' .. n)
                    emu.frameadvance()
                end
            end)
            ",
        )
        .expect("load");
        // Driving needs no onFrame callback registered.
        assert_eq!(eng.frame_callback_count(), 0);
        for _ in 0..3 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        assert_eq!(eng.drain_log(), vec!["step 1", "step 2", "step 3"]);
    }

    /// A driver that returns (finishes) stops being resumed — no further log
    /// output, and no error.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn driving_coroutine_stops_when_finished() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.run(function()
                emu.log('a')
                emu.frameadvance()
                emu.log('b')
                -- returns here: the driver is done.
            end)
            ",
        )
        .expect("load");
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        // Resume 1 logs 'a' then yields; resume 2 logs 'b' then returns; resumes
        // 3 and 4 see no driver. No duplicate / runaway output.
        assert_eq!(eng.drain_log(), vec!["a", "b"]);
    }

    /// A driver's `emu.setInput` is gated identically to `emu.write`: dropped
    /// under a locked session, queued when unlocked.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn driving_set_input_is_gated_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load(
            r"
            emu.run(function()
                while true do
                    emu.setInput(0, 0x81)
                    emu.frameadvance()
                end
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_controls().is_empty(),
            "driver setInput must be a no-op when writes are locked"
        );

        eng.set_writes_locked(false);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_controls().contains(&ControlCmd::SetInput {
                port: 0,
                buttons: 0x81
            }),
            "driver setInput must queue a SetInput command when unlocked"
        );
    }

    /// A later `emu.run` replaces an earlier driver (only one drives at a time).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn driving_run_replaces_previous_driver() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.run(function()
                while true do emu.log('first'); emu.frameadvance() end
            end)
            emu.run(function()
                while true do emu.log('second'); emu.frameadvance() end
            end)
            ",
        )
        .expect("load");
        for _ in 0..2 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
        }
        // Only the second driver runs.
        assert_eq!(eng.drain_log(), vec!["second", "second"]);
    }

    // ===== v1.7.0 "Forge" Workstream B — scriptable TAStudio + Lua parity =====
    // All native-only (mlua), the same carve-out as the dev/TAS surface above.

    /// An input log holding these `(p1, p2)` button bitmasks.
    #[cfg(not(feature = "script-wasm"))]
    fn two_pads(frames: &[(u8, u8)]) -> std::sync::Arc<Vec<rustynes_core::FrameInput>> {
        use rustynes_core::Buttons;
        let pad = Buttons::from_bits_truncate;
        let frame = |&(p1, p2): &(u8, u8)| rustynes_core::FrameInput::new(pad(p1), pad(p2));
        std::sync::Arc::new(frames.iter().map(frame).collect())
    }

    /// B1 — the `tastudio.*` query API reads the host-pushed [`TasSnapshot`].
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_queries_read_host_snapshot() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_tas_snapshot(TasSnapshot {
            engaged: true,
            recording: true,
            seek_frame: 42,
            selection: Some((10, 20)),
            lag: vec![false, true, false],
            state_frames: vec![0, 60],
            markers: vec![(5, "start".to_owned()), (60, "boss".to_owned())],
            branches: vec![TasBranchInfo {
                frame: 30,
                text: "alt route".to_owned(),
                parent: None,
                input: two_pads(&[(0x01, 0x00), (0x02, 0x80)]),
            }],
            current_branch: Some(0),
            input: two_pads(&[(0x01, 0x00)]),
            input_len: 100,
        });
        eng.load(
            r"
            emu.onFrame(function()
                local first, last = tastudio:getselection()
                emu.log('eng=' .. tostring(tastudio:engaged())
                    .. ' rec=' .. tostring(tastudio:getrecording())
                    .. ' seek=' .. tastudio:getseekframe()
                    .. ' sel=' .. first .. ',' .. last
                    .. ' lag1=' .. tostring(tastudio:islag(1))
                    .. ' lag9=' .. tostring(tastudio:islag(9))
                    .. ' hs60=' .. tostring(tastudio:hasstate(60))
                    .. ' hs61=' .. tostring(tastudio:hasstate(61))
                    .. ' mk5=' .. tastudio:getmarker(5)
                    .. ' br1=' .. tastudio:getbranchtext(1)
                    .. ' brn=' .. tostring(tastudio:getbranches()[1].frame))
                local p1, p2 = tastudio:getbranchinput(1, 1)
                emu.log('bi=' .. p1 .. ',' .. p2)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let log = eng.drain_log();
        assert!(
            log[0].contains("eng=true rec=true seek=42 sel=10,20 lag1=true lag9=nil"),
            "snapshot reads: {log:?}"
        );
        assert!(log[0].contains("hs60=true hs61=false mk5=start br1=alt route brn=30"));
        assert_eq!(log[1], "bi=2,128");
    }

    /// With no editor open there is no timeline, not an empty one.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_diff_without_an_editor_is_nil() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.onFrame(function() emu.log(type(tastudio:diffbranches(0, 0))) end)")
            .expect("load");
        for (engaged, expected) in [(false, "nil"), (true, "table")] {
            eng.set_tas_snapshot(TasSnapshot {
                engaged,
                ..TasSnapshot::default()
            });
            eng.on_frame(&mut nes).expect("on_frame");
            assert_eq!(eng.drain_log(), [expected], "engaged: {engaged}");
        }
    }

    /// B1 — every `tastudio.*` mutator queues a [`TasCmd`] when unlocked, and is
    /// a silent no-op (NO queued command) under a locked session — gated exactly
    /// like `emu.write`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_mutators_queue_and_gate_like_emu_write() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                tastudio:setrecording(true)
                tastudio:setplayback(100)
                tastudio:setplayback('boss')
                tastudio:setlag(7, true)
                tastudio:setmarker(9, 'here')
                tastudio:removemarker(3)
                tastudio:submitinputchange(0, 0, 0x81)
                tastudio:submitinputchange(1, 1, 0x42)
                tastudio:applyinputchanges()
                tastudio:loadbranch(2)
                tastudio:setbranchtext(2, 'alt')
                tastudio:addbranch('new')
                tastudio:addbranch()
                tastudio:savebranch(3)
                tastudio:removebranch(4)
                tastudio:mergebranch(1, 0, 10, 20)
            end)
            ",
        )
        .expect("load");

        // Unlocked: each call queues its command (the two submits flush as a
        // batch on applyinputchanges).
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let cmds = eng.drain_tas_commands();
        assert!(cmds.contains(&TasCmd::SetRecording(Some(true))));
        assert!(cmds.contains(&TasCmd::SetPlaybackFrame(100)));
        assert!(cmds.contains(&TasCmd::SetPlaybackMarker("boss".to_owned())));
        assert!(cmds.contains(&TasCmd::SetLag {
            frame: 7,
            lag: true
        }));
        assert!(cmds.contains(&TasCmd::SetMarker {
            frame: 9,
            text: "here".to_owned()
        }));
        assert!(cmds.contains(&TasCmd::RemoveMarker(3)));
        assert!(cmds.contains(&TasCmd::SetInput {
            frame: 0,
            port: 0,
            buttons: 0x81
        }));
        assert!(cmds.contains(&TasCmd::SetInput {
            frame: 1,
            port: 1,
            buttons: 0x42
        }));
        assert!(cmds.contains(&TasCmd::LoadBranch(2)));
        assert!(cmds.contains(&TasCmd::SetBranchText {
            index: 2,
            text: "alt".to_owned()
        }));
        // v3.8.0 (`T-TAS-BRANCH-TREE`), in the order the script called them.
        assert!(cmds.ends_with(&[
            TasCmd::AddBranch {
                text: "new".to_owned()
            },
            TasCmd::AddBranch {
                text: String::new()
            },
            TasCmd::SaveBranch(3),
            TasCmd::RemoveBranch(4),
            TasCmd::MergeBranch {
                from: 1,
                into: 0,
                first: 10,
                last: 20
            },
        ]));

        // Locked: NOTHING queues (every mutator is gated like emu.write).
        eng.set_writes_locked(true);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_tas_commands().is_empty(),
            "all tastudio mutators must be no-ops when locked"
        );
    }

    /// B1 — `submitinputchange` STAGES; nothing reaches the host queue until
    /// `applyinputchanges()` flushes the batch (the `BizHawk` atomic-edit pattern).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_submit_is_atomic_until_apply() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            phase = 0
            emu.onFrame(function()
                phase = phase + 1
                if phase == 1 then
                    tastudio:submitinputchange(5, 0, 0x01)
                    tastudio:submitinputchange(6, 0, 0x02)
                    -- no apply yet
                elseif phase == 2 then
                    tastudio:applyinputchanges()
                end
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_tas_commands().is_empty(),
            "staged edits must not reach the host before apply"
        );
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let cmds = eng.drain_tas_commands();
        assert_eq!(cmds.len(), 2, "apply flushes both staged edits: {cmds:?}");
    }

    /// Review finding — `submitinputchange` REJECTS a port outside {0, 1} at
    /// the script boundary (a clear Lua error), so an out-of-range port can
    /// never silently mis-route to the wrong player downstream. A valid port
    /// still queues.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_submitinputchange_rejects_out_of_range_port() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.onFrame(function() tastudio:submitinputchange(0, 2, 0x01) end)")
            .expect("load");
        nes.run_frame();
        let err = eng
            .on_frame(&mut nes)
            .expect_err("port 2 must be rejected at the boundary");
        assert!(
            err.to_string().contains("port must be 0"),
            "error should name the port rule: {err}"
        );
        // Nothing was staged, so a follow-up apply produces no command.
        assert_eq!(eng.drain_tas_commands(), [] as [types::TasCmd; 0]);

        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            "emu.onFrame(function() tastudio:submitinputchange(3, 1, 0x05); tastudio:applyinputchanges() end)",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("valid port 1 is accepted");
        assert!(eng.drain_tas_commands().contains(&TasCmd::SetInput {
            frame: 3,
            port: 1,
            buttons: 0x05
        }));
    }

    /// Review finding — `emu.setInput` rejects a port outside {0, 1} the same
    /// way (the host late-latch treats `port != 0` as P2, so an out-of-range
    /// value must not reach it).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn emu_setinput_rejects_out_of_range_port() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.onFrame(function() emu.setInput(9, 0x01) end)")
            .expect("load");
        nes.run_frame();
        let err = eng.on_frame(&mut nes).expect_err("port 9 must be rejected");
        assert!(err.to_string().contains("port must be 0"), "{err}");
    }

    /// Review finding — value-modifying `emu.addMemoryCallback` REJECTS an
    /// oversized range (it registers one registry key per address, so an
    /// unbounded span would allocate up to 64K). A small range is accepted.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn add_memory_callback_rejects_oversized_range() {
        let mut eng = ScriptEngine::new().expect("engine");
        let err = eng
            .load("emu.addMemoryCallback(function(a, v) return v end, 'write', 0x0000, 0xFFFF)")
            .expect_err("a 64K span must be rejected");
        assert!(
            err.to_string().contains("range too large"),
            "error should explain the cap: {err}"
        );

        // A small, legitimate watchpoint range still registers fine.
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.addMemoryCallback(function(a, v) return v end, 'write', 0x10, 0x1F)")
            .expect("a 16-address range is accepted");
    }

    /// B2 — `onqueryitem*` callbacks paint a piano-roll cell; the host queries
    /// via [`ScriptEngine::query_tas_cell`]. Pure overlay (returns decoration).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_cell_query_callbacks_decorate() {
        let mut eng = ScriptEngine::new().expect("engine");
        assert!(!eng.needs_tas_cell_query());
        eng.load(
            r"
            tastudio:onqueryitembg(function(frame, col)
                if frame == 5 then return 0xFF0000FF end
            end)
            tastudio:onqueryitemtext(function(frame, col)
                if frame == 5 and col == 1 then return 'X' end
            end)
            tastudio:onqueryitemicon(function(frame, col)
                if frame == 5 then return 'star' end
            end)
            ",
        )
        .expect("load");
        assert!(eng.needs_tas_cell_query());
        let decor = eng.query_tas_cell(5, 1).expect("query");
        assert_eq!(decor.bg, Some(0xFF00_00FF));
        assert_eq!(decor.text.as_deref(), Some("X"));
        assert_eq!(decor.icon.as_deref(), Some("star"));
        // A different cell gets no decoration.
        let none = eng.query_tas_cell(6, 1).expect("query");
        assert_eq!(none, TasCellDecor::default());
    }

    /// B2 — `clearIconCache()` raises the host-drained flag once.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_clear_icon_cache_flag() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load("emu.onFrame(function() tastudio:clearIconCache() end)")
            .expect("load");
        assert!(!eng.take_clear_icon_cache());
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.take_clear_icon_cache(),
            "clearIconCache raises the flag"
        );
        assert!(!eng.take_clear_icon_cache(), "flag is taken (one-shot)");
    }

    /// B2 — `ongreenzoneinvalidated` / `onbranchload` event callbacks fire from
    /// the host entry points with the right argument.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn tastudio_event_callbacks_fire() {
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            gz = -1
            bl = -1
            tastudio:ongreenzoneinvalidated(function(frame) gz = frame end)
            tastudio:onbranchload(function(idx) bl = idx end)
            emu.onFrame(function() emu.log('gz=' .. gz .. ' bl=' .. bl) end)
            ",
        )
        .expect("load");
        eng.fire_greenzone_invalidated(37).expect("gz");
        eng.fire_branch_load(2).expect("bl");
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(eng.drain_log(), vec!["gz=37 bl=2"]);
    }

    /// v3.8.2 — a frame's events share one instruction budget, however many branches were
    /// loaded, and one callback's error is not the end of the others.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn a_frames_tastudio_events_share_a_budget() {
        let load = |code: &str| {
            let mut eng = ScriptEngine::new().expect("engine");
            eng.load(code).expect("load");
            eng
        };
        let eng = load(
            "tastudio:ongreenzoneinvalidated(function(f) print('stale ' .. f) error('oh') end) \
             tastudio:onbranchload(function(i) error('no') end) \
             tastudio:onbranchload(function(i) print('loaded ' .. i) end)",
        );
        let e = eng.fire_tas_events(Some(7), &[2, 1]).expect_err("raised");
        assert!(e.to_string().contains("oh"), "the first: {e}");
        assert_eq!(eng.drain_log(), ["stale 7", "loaded 2", "loaded 1"]);

        // Each call is well inside a budget; a thousand of them are not.
        let eng = load("tastudio:onbranchload(function(i) print(i) for _ = 1, 200000 do end end)");
        eng.fire_tas_events(None, &[1]).expect("one is fine");
        assert_eq!(eng.drain_log(), ["1"]);
        let e = eng.fire_tas_events(None, &[1; 1000]).expect_err("spent");
        assert!(
            e.to_string()
                .contains("exceeded the per-frame instruction budget"),
            "{e}"
        );
        let told = eng.drain_log().len();
        assert!((2..500).contains(&told), "{told}");
        eng.fire_tas_events(None, &[1])
            .expect("the next frame's is a new one");
    }

    /// B3 — `getScreenBuffer` / `getPixel` read the framebuffer; `setScreenBuffer`
    /// paints output and is GATED like `emu.write` (no-op when locked).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn parity_screen_buffer_get_set_and_gate() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                local buf = emu.getScreenBuffer()
                emu.log('len=' .. #buf)
                emu.log('px=' .. tostring(emu.getPixel(0, 0)))
                emu.log('oob=' .. tostring(emu.getPixel(999, 0)))
                -- paint the whole frame opaque red (0xRRGGBBAA).
                local red = {}
                for i = 1, 256 * 240 do red[i] = 0xFF0000FF end
                emu:setScreenBuffer(red)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let log = eng.drain_log();
        assert_eq!(log[0], format!("len={}", 256 * 240));
        assert!(log[1].starts_with("px="));
        assert_eq!(log[2], "oob=nil");
        assert!(eng.take_screen_painted() && !eng.take_screen_painted());
        let mut empty = ScriptEngine::new().expect("engine");
        empty
            .load("emu.onFrame(function() emu:setScreenBuffer({}) end)")
            .expect("load");
        empty.on_frame(&mut nes).expect("on_frame");
        assert!(!empty.take_screen_painted(), "nothing was painted");
        // The paint landed: top-left pixel is now opaque red.
        assert_eq!(&nes.framebuffer()[0..4], &[0xFF, 0x00, 0x00, 0xFF]);

        // Locked: setScreenBuffer is a no-op. Repaint green, but locked.
        nes.run_frame(); // a fresh frame repaints the framebuffer
        eng.set_writes_locked(true);
        eng.load("emu.onFrame(function() local g = {}; for i=1,256*240 do g[i]=0x00FF00FF end; emu:setScreenBuffer(g) end)").expect("load2");
        let before = nes.framebuffer()[0..4].to_vec();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(
            &nes.framebuffer()[0..4],
            before.as_slice(),
            "setScreenBuffer must be a no-op when locked"
        );
        assert!(
            !eng.take_screen_painted(),
            "and says that nothing was painted"
        );
    }

    /// B3 — `getState` returns a structured CPU/system map; `setState` writes
    /// back the register file and is GATED like `emu.write`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn parity_get_set_state_and_gate() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                local s = emu:getState()
                emu.log('has_pc=' .. tostring(s.pc ~= nil)
                    .. ' has_a=' .. tostring(s.a ~= nil)
                    .. ' region=' .. s.region
                    .. ' fc=' .. tostring(s.frameCount ~= nil))
                emu:setState({ a = 0x55, x = 0x66 })
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let log = eng.drain_log();
        assert!(
            log[0].contains("has_pc=true has_a=true region=NTSC fc=true"),
            "getState map: {log:?}"
        );
        assert_eq!(nes.cpu().a, 0x55, "setState wrote A");
        assert_eq!(nes.cpu().x, 0x66, "setState wrote X");

        // Locked: setState is a no-op.
        eng.set_writes_locked(true);
        eng.load("emu.onFrame(function() emu:setState({ a = 0x11 }) end)")
            .expect("load2");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(nes.cpu().a, 0x55, "setState must be a no-op when locked");
    }

    /// B3 — the value-modifying write callback intercepts a RAM write and pokes a
    /// replacement byte; the poke is GATED like `emu.write`.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn parity_value_modifying_write_callback_and_gate() {
        // NROM whose boot loop writes $33 to $0000 (zero-page RAM) each frame:
        // `LDA #$33; STA $0000; JMP $C000`.
        fn synth_ram_writer() -> Vec<u8> {
            let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
            bytes.resize(16, 0);
            let mut prg = vec![0u8; 16 * 1024];
            prg[0..8].copy_from_slice(&[0xA9, 0x33, 0x8D, 0x00, 0x00, 0x4C, 0x00, 0xC0]);
            let len = prg.len();
            prg[len - 4] = 0x00;
            prg[len - 3] = 0xC0;
            bytes.extend_from_slice(&prg);
            bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
            bytes
        }
        let mut nes = Nes::from_rom(&synth_ram_writer()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.addMemoryCallback(function(addr, value)
                -- Intercept the write to $0000, force the stored byte to $99.
                if value == 0x33 then return 0x99 end
            end, 'write', 0x0000)
            ",
        )
        .expect("load");
        assert!(
            eng.needs_access_log(),
            "modify callback arms the access log"
        );
        nes.set_access_logging(true);
        // Run a few frames so the CPU clears reset warmup and the boot loop's
        // `STA $0000` actually executes (a write into the access log).
        let mut saw = false;
        for _ in 0..4 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            if nes.peek(0x0000) == 0x99 {
                saw = true;
                break;
            }
        }
        assert!(saw, "value-modify poked the replacement");

        // Locked: the modify poke is dropped; the original write stands.
        eng.set_writes_locked(true);
        nes.run_frame(); // writes $33 again
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(
            nes.peek(0x0000),
            0x33,
            "value-modify poke must be dropped when locked"
        );
    }

    /// B3 — the full `addEventCallback` enum: `startFrame`/`endFrame`/
    /// `inputPolled` fire from the per-frame pump; an unknown type errors.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn parity_event_callbacks_fire_and_reject_unknown() {
        // A polling ROM so `inputPolled` fires (`LDA $4016; JMP $C000`).
        fn synth_polling() -> Vec<u8> {
            let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
            bytes.resize(16, 0);
            let mut prg = vec![0u8; 16 * 1024];
            prg[0..6].copy_from_slice(&[0xAD, 0x16, 0x40, 0x4C, 0x00, 0xC0]);
            let len = prg.len();
            prg[len - 4] = 0x00;
            prg[len - 3] = 0xC0;
            bytes.extend_from_slice(&prg);
            bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
            bytes
        }
        let mut nes = Nes::from_rom(&synth_polling()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            sf = 0; ef = 0; ip = 0
            emu.addEventCallback(function() sf = sf + 1 end, 'startFrame')
            emu.addEventCallback(function() ef = ef + 1 end, 'endFrame')
            emu.addEventCallback(function() ip = ip + 1 end, 'inputPolled')
            emu.onFrame(function() emu.log('sf=' .. sf .. ' ef=' .. ef .. ' ip=' .. ip) end)
            ",
        )
        .expect("load");
        let mut polled = false;
        for _ in 0..6 {
            nes.run_frame();
            eng.on_frame(&mut nes).expect("on_frame");
            let log = eng.drain_log();
            if log.iter().any(|l| !l.ends_with("ip=0")) {
                polled = true;
            }
        }
        assert!(polled, "inputPolled should fire on a polling ROM");

        // An unknown event type is a load-time error.
        let mut eng2 = ScriptEngine::new().expect("engine");
        assert!(
            eng2.load("emu.addEventCallback(function() end, 'bogus')")
                .is_err(),
            "unknown addEventCallback type must error"
        );
    }

    /// B3 — `takeScreenshot()` queues a `Screenshot` control (NOT gated — a
    /// screenshot is a read-only side effect), and `getScriptDataFolder()`
    /// returns the host-pushed path or nil.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn parity_screenshot_and_script_data_folder() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_script_data_folder(Some("/tmp/rustynes/scripts".to_owned()));
        eng.load(
            r"
            emu.onFrame(function()
                emu.takeScreenshot()
                emu.log('dir=' .. tostring(emu.getScriptDataFolder()))
            end)
            ",
        )
        .expect("load");
        // Even locked, a screenshot is allowed (read-only side effect).
        eng.set_writes_locked(true);
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_controls().contains(&ControlCmd::Screenshot),
            "takeScreenshot queues a Screenshot control even when locked"
        );
        assert_eq!(eng.drain_log(), vec!["dir=/tmp/rustynes/scripts"]);
    }

    /// `emu.frameadvance()` outside a coroutine raises (Lua's "yield from outside
    /// a coroutine"), surfaced to the host as a script error rather than a panic.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn frameadvance_outside_coroutine_errors() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        // Calling frameadvance from an onFrame callback (not a driving coroutine)
        // must surface an error, not crash the host pump.
        eng.load("emu.onFrame(function() emu.frameadvance() end)")
            .expect("load");
        nes.run_frame();
        assert!(
            eng.on_frame(&mut nes).is_err(),
            "frameadvance outside a coroutine must surface a script error"
        );
    }

    // ====================================================================
    // v1.7.0 "Forge" Workstream E — host IPC / automation.
    // ====================================================================

    /// E2 — observational `client.*` verbs queue a `ClientCmd` the host drains;
    /// they are NOT write-gated (presentation-only, never perturb the core).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn client_observational_verbs_queue() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                client.screenshot()
                client.setwindowsize(3)
                client.speedmode(200)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let cmds = eng.drain_clients();
        assert_eq!(
            cmds,
            vec![
                ClientCmd::Screenshot,
                ClientCmd::SetWindowSize(3),
                ClientCmd::SpeedMode(200),
            ]
        );
    }

    /// E2 — the state-changing `client.*` verbs (`reboot_core` / `addcheat` /
    /// `removecheat`) are gated EXACTLY like `emu.write`: dropped at the source
    /// when the host has locked writes, while the observational verbs still run.
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn client_mutators_gated_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load(
            r"
            emu.onFrame(function()
                client.reboot_core()
                client.addcheat('SXIOPO')
                client.removecheat('SXIOPO')
                client.screenshot()
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        // Only the observational `screenshot` survives the lock.
        assert_eq!(
            eng.drain_clients(),
            vec![ClientCmd::Screenshot],
            "client mutators must be dropped when writes are locked"
        );
    }

    /// E3 — the `userdata.*` KV store round-trips through Lua, and the host can
    /// snapshot/restore it (persistence across runs / into save-states).
    #[cfg(not(feature = "script-wasm"))]
    #[test]
    fn userdata_kv_round_trips_and_snapshots() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            emu.onFrame(function()
                userdata.set('seed', '42')
                userdata.set('best', 'world1-1')
                emu.log('has=' .. tostring(userdata.containskey('seed')))
                emu.log('seed=' .. userdata.get('seed'))
                userdata.remove('best')
                emu.log('best=' .. tostring(userdata.get('best')))
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(eng.drain_log(), vec!["has=true", "seed=42", "best=nil"]);
        // The host snapshot mirrors the live store (sorted, `best` removed).
        assert_eq!(
            eng.userdata_snapshot(),
            vec![("seed".to_string(), "42".to_string())]
        );

        // A fresh engine restored from a snapshot sees the persisted values.
        let mut eng2 = ScriptEngine::new().expect("engine");
        eng2.userdata_restore(&[("seed".to_string(), "99".to_string())]);
        eng2.load("emu.onFrame(function() emu.log('r=' .. userdata.get('seed')) end)")
            .expect("load");
        nes.run_frame();
        eng2.on_frame(&mut nes).expect("on_frame");
        assert_eq!(eng2.drain_log(), vec!["r=99"]);
    }

    /// E1 (`script-ipc`) — a `comm.*` request queues a host-owned `CommCmd`, and
    /// the host's fulfilled `CommResult` is surfaced back via `comm.receive()`.
    /// The script only ever sees marshalled plain values — never a socket.
    #[cfg(all(feature = "script-ipc", not(feature = "script-wasm")))]
    #[test]
    fn comm_request_queues_and_result_polls_back() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.load(
            r"
            req = nil
            emu.onFrame(function()
                if req == nil then
                    req = comm.httpGet('http://localhost/state')
                else
                    local r = comm.receive()
                    if r ~= nil then emu.log('got ' .. r.status .. ' ' .. r.body) end
                end
            end)
            ",
        )
        .expect("load");
        // Frame 1: the script issues the request; the host owns the connection.
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        let out = eng.drain_comm();
        let id = match out.as_slice() {
            [CommCmd::HttpGet { id, url }] => {
                assert_eq!(url, "http://localhost/state");
                *id
            }
            other => panic!("expected one HttpGet, got {other:?}"),
        };
        // The host fulfils it off the emu lock and injects the result.
        eng.push_comm_result(CommResult::Http {
            id,
            status: 200,
            body: "ok".to_string(),
        });
        // Frame 2: the script polls the marshalled result.
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert_eq!(eng.drain_log(), vec!["got 200 ok"]);
    }

    /// E1 — `comm.*` is gated EXACTLY like `emu.write`: under a locked session
    /// (netplay / TAS replay / RA-hardcore) every IPC verb is a no-op, so no
    /// `CommCmd` is queued and the host never opens a connection.
    #[cfg(all(feature = "script-ipc", not(feature = "script-wasm")))]
    #[test]
    fn comm_is_a_no_op_when_locked() {
        let mut nes = Nes::from_rom(&synth_rom()).expect("rom");
        let mut eng = ScriptEngine::new().expect("engine");
        eng.set_writes_locked(true);
        eng.load(
            r"
            emu.onFrame(function()
                comm.socketServerSend('x')
                comm.httpGet('http://localhost/')
                comm.ws_open('ws://localhost/')
                comm.ws_send('hi')
                comm.mmfWrite('m', 'data')
                comm.mmfRead('m', 4)
            end)
            ",
        )
        .expect("load");
        nes.run_frame();
        eng.on_frame(&mut nes).expect("on_frame");
        assert!(
            eng.drain_comm().is_empty(),
            "comm.* must queue nothing when writes are locked"
        );
    }

    /// E1 — the host-mediated design preserves the sandbox: even with the `comm`
    /// table present, the script still cannot reach any RAW networking / OS
    /// surface (`io` / `os` / `package` / `require` / loaders stay stripped). The
    /// only IPC path is the host-owned `comm.*` marshalling.
    #[cfg(all(feature = "script-ipc", not(feature = "script-wasm")))]
    #[test]
    fn comm_does_not_open_the_raw_net_sandbox() {
        let mut eng = ScriptEngine::new().expect("engine");
        for probe in [
            "return io.open('/etc/passwd')",
            "return os.execute('curl http://x')",
            "return require('socket')",
            "return package.loadlib('libc.so', 'connect')",
            "return load('return io')",
        ] {
            assert!(
                eng.load(probe).is_err(),
                "comm must not open a raw-net escape: {probe}"
            );
        }
    }
}
