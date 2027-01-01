//! v2.8.0 Phase 5 — the emulation core extracted from `App`.
//!
//! [`EmuCore`] owns everything the per-frame produce path touches — the
//! `Nes`, the TAS movie state machine, run-ahead, the presented
//! framebuffer, perf instrumentation, raw cheats, the Vs. coin latch, and
//! the pacing deadlines — while `App` keeps the platform-resident pieces
//! (window/gfx, the cpal stream, input devices, config, dialogs) and
//! passes them in per call ([`FrameSinks`] / [`FrameInputs`]).
//!
//! Increment 1 (this step) is a PURE STRUCTURAL refactor: `App` owns the
//! `EmuCore` and calls it synchronously from exactly the old call sites, so
//! behavior is byte-for-byte unchanged. The split is the load-bearing
//! boundary for the emulation-thread separation (increment 3): everything
//! in `EmuCore` is `Send`-owned per-frame state; everything that stays on
//! `App` is the winit-thread-resident surface.
//!
//! Netplay deliberately does NOT live here: a netplay session paces
//! wall-clock with its own stall/frame-advantage logic and is driven from
//! `App` (it early-exits before the core produce path), exactly as before.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rustynes_core::{Buttons, DeviceInput, Nes};
use web_time::Instant;

use crate::cheats::RawCheat;
use crate::movie_ui::MovieUi;
use crate::perf::PerfStats;

/// v1.7.0 "Forge" Workstream A1 — one queued debugger writeback edit.
///
/// Applied through the SAME gated post-frame poke stage the raw RAM cheats use.
/// Unlike a `RawCheat` it is one-shot (drained, not retained), so a
/// tile/palette/OAM edit from a debugger panel lands exactly once on the next
/// produced frame and then stops perturbing the run — preserving the
/// determinism contract for any later replay/record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugPoke {
    /// Write one byte into CPU work RAM (`$0000-$1FFF`); the same target as a
    /// raw RAM cheat, exposed for the assembler + hex-editor inline poke.
    CpuRam {
        /// CPU work-RAM address (`$0000-$1FFF`; the core no-ops outside it).
        addr: u16,
        /// Byte value to write.
        value: u8,
    },
    /// Write one byte into the PPU bus (`$0000-$3FFF`): CHR / nametable /
    /// palette. Routes through `Nes::debug_poke_ppu`.
    PpuBus {
        /// PPU-bus address (`$0000-$3FFF`).
        addr: u16,
        /// Byte value to write.
        value: u8,
    },
    /// Write one OAM byte (`idx` = 0..256). Routes through `Nes::poke_oam_byte`.
    Oam {
        /// OAM byte index (0..256: per sprite, 0 = Y, 1 = tile, 2 = attr, 3 = X).
        idx: u8,
        /// Byte value to write.
        value: u8,
    },
    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — write one PRG-ROM or CHR-ROM byte in
    /// place, by offset within that section of the image (not a CPU / PPU
    /// address). Routes through `Nes::debug_poke_rom`, and every write that
    /// lands is fed to [`EmuCore::rom_patch`], so "Save patch..." writes
    /// exactly the edits the running game has. Gated more tightly than the
    /// other pokes: see [`rom_write_refusal`].
    Rom {
        /// Which section.
        space: rustynes_core::RomSpace,
        /// The offset within it.
        offset: u32,
        /// Byte value to write.
        value: u8,
    },
    /// v3.7.0 — drop every live ROM edit: write the clean image's bytes back
    /// into the console wherever the session's recorder holds an edit, and
    /// restart the recorder with none ([`revert_rom_edits`]). Under the
    /// same gate as [`DebugPoke::Rom`]. The memory panel's "Reset edits", and
    /// the way out of [`RECORDING_REFUSED_FOR_ROM_EDITS`].
    RomReset,
}

/// v3.7.0 — why a recording cannot start over live ROM edits.
///
/// Covers a movie recording (F6, F8 branch, the menu and replay-panel buttons
/// that call them) and a `TAStudio` session (`EmuCore::recording_refusal`).
///
/// A movie stamps the clean image's identity (`Nes::rom_sha256` does not
/// change with an edit) and holds only inputs, so a run recorded on edited
/// ROM would replay as a different game on the ROM it names. RAM pins do not
/// count: they are raw cheats, which recordings already exclude.
pub const RECORDING_REFUSED_FOR_ROM_EDITS: &str = "the ROM has live debugger edits: save the \
     patch and load the patched ROM, or reset the edits (Memory panel, PRG-ROM / CHR-ROM, \
     Reset edits), before recording a movie";

/// v3.8.0 — take the console for a netplay session.
///
/// In the one order that cannot lose the player's save: stop the emulation
/// thread, then, under the lock, write the save and read off who we are. `pause` sets or clears the thread's
/// netplay pause.
///
/// The save has to be written with the thread stopped. The session clears the
/// save RAM some ticks later, and a frame run between the write and the stop
/// could have saved the game once more (Antigravity on #783, round 5). The other
/// sessions (a movie, `TAStudio`, a race) write and replace it in one go under
/// the lock, so no frame comes between ([`EmuCore::start_sandboxed_session`]).
///
/// # Errors
///
/// Why there is no session. Nothing has changed, and the thread runs on.
#[cfg(not(target_arch = "wasm32"))]
pub fn claim_for_netplay(
    emu: &EmuHandle,
    pause: &dyn Fn(bool),
) -> Result<rustynes_netplay::SessionIdentity, &'static str> {
    pause(true);
    let mut core = emu.lock();
    let claimed = match core.session_refusal() {
        Some(why) => Err(why),
        None if core.flush_battery_now() => core.netplay_identity().ok_or("no game is loaded"),
        None => Err(SAVE_UNWRITTEN),
    };
    if claimed.is_err() {
        core.next_frame_time = Some(Instant::now());
        drop(core);
        pause(false);
    }
    claimed
}

/// Why a session that replaces the game's save RAM did not start.
pub const SAVE_UNWRITTEN: &str = "the game's save could not be written, and this would lose it";

/// v3.7.0 (#646 review) — why playback and netplay refuse live ROM edits.
///
/// Both run the console as it stands, while the movie
/// and the netplay identity name the clean ROM's hash, so a movie would
/// replay against bytes it was not recorded on and a netplay peer or viewer
/// would desync on the first edited byte read.
pub const SESSION_REFUSED_FOR_ROM_EDITS: &str = "the ROM has live debugger edits: save the \
     patch and load the patched ROM, or reset the edits (Memory panel, PRG-ROM / CHR-ROM, \
     Reset edits), before playing a movie or starting netplay";

/// v3.7.0 — why a queued [`DebugPoke::Rom`] write is refused this frame, or
/// `None` when it may land.
///
/// A ROM edit changes the game itself for the rest of the session (it is not
/// a one-frame perturbation like a RAM poke, and no save state, movie or
/// netplay frame carries it), so it is refused whenever the session's
/// timeline must be reproducible from its inputs alone:
///
/// - `RetroAchievements` hardcore (`hardcore_blocked`): a patched game is not
///   the game the achievement set was made for;
/// - a movie recording or playing, or a `TAStudio` session open
///   (`movie_idle == false`): the `.rnm` would claim the clean ROM's identity
///   and replay differently on it. This is checked from the movie state
///   itself, not only through `writes_locked`;
/// - `writes_locked`, the app's combined gate (netplay, which would desync
///   the peers, and TAS record / replay).
///
/// A refused write is a no-op: it is drained from the queue, nothing in the
/// console or the recorder changes, and the reason is published on
/// [`EmuCore::rom_write_status`] for the memory panel to show.
#[must_use]
pub const fn rom_write_refusal(
    writes_locked: bool,
    movie_idle: bool,
    hardcore_blocked: bool,
) -> Option<&'static str> {
    if hardcore_blocked {
        Some("ROM edits are off in RetroAchievements hardcore")
    } else if !movie_idle {
        Some("ROM edits are off while a movie records or plays, or TAStudio is open")
    } else if writes_locked {
        Some("ROM edits are off during netplay and TAS replay")
    } else {
        None
    }
}

/// v3.7.0 — apply one ROM write to the console and the recorder together, or
/// neither.
///
/// The recorder is checked first: a write it could not record (no iNES image
/// to record against, or a board whose ROM section is not the image's
/// section byte for byte in length) is refused before the console changes, so
/// the live game and the saved patch never disagree.
///
/// # Errors
///
/// A message for the memory panel.
pub fn apply_rom_write(
    nes: &mut Nes,
    recorder: Option<&mut crate::patch_recorder::PatchRecorder>,
    space: rustynes_core::RomSpace,
    offset: usize,
    value: u8,
) -> Result<(), String> {
    use rustynes_core::RomSpace;
    let rec = recorder.ok_or_else(|| {
        "ROM edits need an iNES image to record against (not FDS, NSF or UNIF)".to_string()
    })?;
    let layout = rec.layout();
    let image_len = match space {
        RomSpace::Prg => layout.prg_len,
        RomSpace::Chr => layout.chr_len,
    };
    let board_len = nes
        .debug_rom_len(space)
        .ok_or_else(|| rustynes_core::RomWriteError::Unsupported(space).to_string())?;
    if board_len != image_len {
        return Err(format!(
            "this board's {} is {board_len:#x} bytes but the image's is {image_len:#x}",
            space.label()
        ));
    }
    nes.debug_poke_rom(space, offset, value)
        .map_err(|e| e.to_string())?;
    let recorded = match space {
        RomSpace::Prg => rec.set_prg(offset, value),
        RomSpace::Chr => rec.set_chr(offset, value),
    };
    // In range for the console means in range for the recorder: the lengths
    // were checked equal above.
    recorded.map_err(|e| e.to_string())
}

/// v3.7.0 — write the clean image's byte back into `nes` at every offset
/// `recorder` holds an edit at, and restart the recorder with none. Returns
/// how many bytes were restored (0 with no recorder).
///
/// # Errors
///
/// The first write the console refused; none can be, since every edit landed
/// through the same buffer.
pub fn revert_rom_edits(
    nes: &mut Nes,
    recorder: Option<&mut crate::patch_recorder::PatchRecorder>,
) -> Result<usize, String> {
    let Some(rec) = recorder else {
        return Ok(0);
    };
    let reverted = rec.revert();
    for &(space, offset, clean) in &reverted {
        nes.debug_poke_rom(space, offset, clean)
            .map_err(|e| e.to_string())?;
    }
    Ok(reverted.len())
}

#[cfg(not(target_arch = "wasm32"))]
use crate::config::ExpansionDevice;

/// Maximum number of frames to catch up in a single pace iteration.
/// If the system slipped further (e.g. hibernate, debugger pause), we snap
/// `next_frame_time = now` instead of producing a long burst.
pub const MAX_CATCHUP_FRAMES: u32 = 3;

/// Cloneable shared handle to the emulation core (v2.8.0 Phase 5,
/// increment 2b): an `Arc<Mutex<EmuCore>>` behind a tiny API so every
/// access site goes through one explicit, deliberate `lock()`.
///
/// ⚠️ The mutex is **non-reentrant**: never call `lock()` (directly or via
/// any `App` helper that locks internally — produce paths, housekeeping,
/// `flush_fds_save`, save/load state, ROM load) while a guard from a prior
/// `lock()` is still alive in the same scope. The conversion convention in
/// `app.rs` is: bind a guard explicitly (`let mut guard = self.emu.lock();
/// let emu = &mut *guard;`) for multi-field regions and let single-field
/// accesses use a statement-temporary guard; a guard never spans a call
/// into another locking helper.
///
/// On wasm32 there are no threads, so the lock never contends — the
/// uniform type keeps the module tree identical across targets. On native
/// the emulation thread (increment 3) holds the lock for the duration of
/// each frame produce; the winit thread takes it briefly for UI reads,
/// input-latch writes, and command handling.
#[derive(Clone)]
pub struct EmuHandle {
    inner: std::sync::Arc<std::sync::Mutex<EmuCore>>,
    /// Threads blocked in [`Self::lock`] now.
    waiting: std::sync::Arc<AtomicU32>,
}

/// Hard cap on run-ahead depth, in frames.
///
/// One constant because two independent `3` literals are exactly what caused
/// the defect they now both express: `update_runahead_throttle` predicted a
/// depth the produce path would never run, because its cap and
/// `effective_run_ahead`'s cap were separate literals that drifted. (PR #358
/// review.)
/// v2.3.6: no longer native-only. It was `#[cfg(not(target_arch = "wasm32"))]`
/// because its only two users (`effective_run_ahead`, `update_runahead_throttle`)
/// are, but the Latency Oracle panel compiles on every target and needs the same
/// cap to clamp its recommendation — and reintroducing a bare `3` there is
/// exactly the drift this constant was created to stop.
pub(crate) const MAX_RUN_AHEAD_DEPTH: u32 = 3;

/// v2.9.7 — the largest overclock the Settings field offers (`0..=80`). A
/// hand-edited config above it is clamped here, where the value reaches the
/// core, rather than trusted.
pub(crate) const MAX_OVERCLOCK_SCANLINES: u16 = rustynes_core::MAX_EXTRA_SCANLINES;

/// v2.9.7 — the extra-scanline overclock the core should run the next frame
/// with.
///
/// The overclock changes how many CPU cycles a frame contains, so it is part of
/// the emulated timeline. A movie replays inputs against that timeline, so a
/// recording made with the overclock would desync on a player without it, and
/// two netplay peers with different settings would disagree from the first
/// frame. The rule is therefore simple: **stock timing (0) whenever the
/// timeline is shared**, the configured value (clamped to
/// [`MAX_OVERCLOCK_SCANLINES`]) otherwise. Netplay reaches the core outside
/// [`EmuCore::produce_one_frame`], so its drive sites call
/// [`force_stock_timing`] instead of this.
#[must_use]
pub(crate) const fn effective_extra_scanlines(configured: u16, timeline_shared: bool) -> u16 {
    if timeline_shared {
        0
    } else if configured > MAX_OVERCLOCK_SCANLINES {
        MAX_OVERCLOCK_SCANLINES
    } else {
        configured
    }
}

/// v2.9.7 — put the core back on stock timing before a netplay tick advances
/// it. Netplay drives the `Nes` directly (not through
/// [`EmuCore::produce_one_frame`]), and every peer must run the same timeline,
/// so a locally configured overclock never applies there. The comparison keeps
/// the common case (already 0) to a read.
///
/// v3.8.2 — and with breakpoints off. The session runs whole frames, in step with
/// its peers and again on a rollback; one cut short by a breakpoint would count as
/// finished here and nowhere else. The list is kept, and can be switched on again
/// after the session. (Event breakpoints only report, and stop nothing.)
pub(crate) const fn force_stock_timing(nes: &mut Nes) {
    if nes.breakpoints_enabled() {
        nes.set_breakpoints_enabled(false);
    }
    if nes.extra_scanlines() != 0 {
        nes.set_extra_scanlines(0);
    }
}

/// v2.3.3 F21 — fraction of the frame budget at which the run-ahead throttle
/// engages, measured rather than chosen.
///
/// It was **0.85**, and the F18 depth sweep shows that is too high to protect
/// what it exists to protect. Sixteen validity-gated captures, four per depth,
/// with the display-side hold distribution measured from `since_present`:
///
/// | depth | median produce cost | % of budget | frames held for the wrong duration |
/// |---|---|---|---|
/// | 1 | 8.671 ms | 52.1% | **1.7%** |
/// | 2 | 12.884 ms | 77.4% | **10.7%** |
///
/// At 77.4% the display is already visibly degraded — one frame in nine shown
/// for the wrong number of refreshes — while the old 0.85 gate had not fired.
/// That band, harmful but unthrottled, is the defect this constant fixes.
///
/// **0.75 is chosen to sit between the two MEASURED points**, above the healthy
/// 52.1% and below the harmful 77.4%. It is deliberately not tuned finer: the
/// sweep has no conditions between those two, so any more precise value would be
/// interpolation presented as measurement. The engage test uses the produce
/// MEDIAN (not p95) for the reason the surrounding comment gives — on the
/// emulation thread the tail is OS descheduling, not run-ahead's compute.
#[cfg(not(target_arch = "wasm32"))]
const RUNAHEAD_THROTTLE_ENGAGE: f32 = 0.75;

/// Samples the produce-cost ring must hold before its median is read at all.
///
/// This is a MINIMUM (is the statistic meaningful yet?), and is emphatically not
/// the ring's capacity or its turnover period — [`crate::perf::WINDOW`] is both
/// of those. Conflating the two is what F27 fixes; the name says which one this
/// is so the next reader cannot repeat the substitution.
#[cfg(not(target_arch = "wasm32"))]
const THROTTLE_MIN_SAMPLES: usize = 120;

/// Fraction of the frame budget the PREDICTED cost one depth up must fall under
/// before a throttled step is given back.
///
/// The gap against `RUNAHEAD_THROTTLE_ENGAGE` is the hysteresis. It was a bare
/// `0.70` at both its use sites while the engage side had a named constant and a
/// documented derivation, which is the asymmetry that let the release arm be
/// re-tuned twice (F21's 0.55 experiment, F23) without either change landing
/// next to the reasoning for the value it replaced.
#[cfg(not(target_arch = "wasm32"))]
const RUNAHEAD_THROTTLE_RELEASE: f32 = 0.70;

/// The throttle's per-frame-linear cost model: the median produce cost at
/// `running` run-ahead frames, divided over the `running + 1` frames it pays
/// for (F18: +4.49 and +4.21 ms per depth, equal within 6%).
///
/// One function because the engage cascade and the release arm both need it,
/// and until v3.0.1 each wrote the formula out separately, free to drift.
/// `f64` so both conversions are total and lossless (see the engage arm).
#[cfg(not(target_arch = "wasm32"))]
fn per_frame_cost(produce_p50_ms: f32, running: u32) -> f64 {
    f64::from(produce_p50_ms) / (f64::from(running) + 1.0)
}

/// The two must not be swapped back. A minimum-to-report at or above the ring's
/// capacity would mean the throttle either never reports or reports only on a
/// full ring, and the F27 defect was precisely a confusion between these two
/// quantities -- so the relationship is enforced by the compiler rather than
/// left to the next reader to notice.
#[cfg(not(target_arch = "wasm32"))]
const _: () = assert!(THROTTLE_MIN_SAMPLES < crate::perf::WINDOW);

impl EmuHandle {
    /// Wrap a fresh core in the shared handle.
    #[must_use]
    pub fn new(core: EmuCore) -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(core)),
            waiting: std::sync::Arc::default(),
        }
    }

    /// [`Self::lock`], adding the time spent BLOCKED to `acc`.
    ///
    /// v2.3.3 — the winit thread acquires this mutex six times in one redraw
    /// handler and none of those acquisitions was timed, while the producer's
    /// single acquisition was (`PerfStats::produce_wait`). A redraw blocked
    /// behind a produce was therefore billed entirely as render *work* — the
    /// third instance in this campaign of blocking recorded as work, after
    /// `cost_*` and the F8 `wait` series itself.
    ///
    /// Accumulates rather than returning, because what matters is the total
    /// blocked time across a whole redraw, not any single acquisition; the
    /// caller keeps one `Duration` for the handler and passes it here at each
    /// site. Costs two `Instant::now()` calls per acquisition, which is the
    /// same overhead the producer side has carried since v2.3.3 F1.
    pub fn lock_timed(&self, acc: &mut Duration) -> std::sync::MutexGuard<'_, EmuCore> {
        let t = Instant::now();
        let guard = self.lock();
        *acc += t.elapsed();
        guard
    }

    /// Lock the core if no other thread holds it, without waiting; `None`
    /// only when it is held (v3.2.0, the netplay tick, which skips a frame
    /// rather than block the UI thread). A poisoned lock is recovered exactly
    /// as [`Self::lock`] recovers it -- reporting it as "held" would make that
    /// caller skip every frame forever after one panic.
    pub fn try_lock(&self) -> Option<std::sync::MutexGuard<'_, EmuCore>> {
        match self.inner.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// Whether a thread is blocked in [`Self::lock`] now.
    #[cfg(test)]
    pub fn is_awaited(&self) -> bool {
        self.waiting.load(Ordering::Acquire) != 0
    }

    /// Lock the core. Poisoning is ignored deliberately: a panic on one
    /// thread must not wedge the other (the core's state is a plain value;
    /// the next frame either works or panics identically).
    pub fn lock(&self) -> std::sync::MutexGuard<'_, EmuCore> {
        #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
        debug_assert!(
            !gpu_phase_active(),
            "EmuHandle::lock() called from the GPU phase of a frame. v2.3.0 split the \
             shell render into `run_shell_ui` (holds this lock) and `paint_shell` (must \
             not), because holding it across the blocking swapchain acquire + present \
             parked the emulation thread for up to a full display refresh every frame. \
             Re-locking inside the paint/overlay path silently reintroduces that stall \
             with no other symptom than the stutter coming back."
        );
        if let Some(guard) = self.try_lock() {
            return guard;
        }
        self.waiting.fetch_add(1, Ordering::AcqRel);
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.waiting.fetch_sub(1, Ordering::AcqRel);
        guard
    }

    /// For the emulation thread, between two turns and without the lock: let a
    /// thread that is waiting for it have it first.
    ///
    /// `std`'s mutex is not fair. A thread that unlocks and locks again at once
    /// nearly always wins against one that has to be woken, so without this the
    /// window could wait for seconds whenever no pacing sleep came between two
    /// frames: in fast-forward, and on a machine too slow for real time. Costs one
    /// load when nobody waits. It sleeps rather than yields, because this thread may
    /// have the higher priority, and gives up after a few milliseconds, so a waiter
    /// the system does not run cannot stop the game.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn let_waiters_in(&self) {
        const PATIENCE: Duration = Duration::from_millis(5);
        if self.waiting.load(Ordering::Acquire) == 0 {
            return;
        }
        let start = Instant::now();
        while self.waiting.load(Ordering::Acquire) != 0 && start.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_micros(50));
        }
    }
}

// v2.3.0 "Datum II" — debug-only guard for the phase-1/phase-2 lock-scope
// invariant introduced when `render_shell` was split.
//
// The split is load-bearing for frame pacing but is enforced by nothing except
// care: today the native `extra` closure deliberately uses the `ss_dir` / `ss_sha`
// values snapshotted *before* the pass precisely so it need not re-lock, and a
// future panel that re-locked inside the paint path would compile fine, pass every
// test, and quietly restore the stall. This makes that mistake fail loudly in debug
// builds. Zero cost in release (`debug_assertions` off) and never compiled on wasm,
// which has no emulation thread to starve.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
thread_local! {
    static GPU_PHASE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True while the calling thread is inside a frame's GPU phase.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
#[must_use]
pub fn gpu_phase_active() -> bool {
    GPU_PHASE.with(std::cell::Cell::get)
}

/// RAII marker for the GPU phase of a frame — construct it around the
/// paint/encode/present region so any `EmuHandle::lock` inside trips the
/// debug assertion above.
#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
pub struct GpuPhaseGuard;

#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
impl GpuPhaseGuard {
    /// Enter the GPU phase.
    #[must_use]
    pub fn enter() -> Self {
        GPU_PHASE.with(|c| c.set(true));
        Self
    }
}

#[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
impl Drop for GpuPhaseGuard {
    fn drop(&mut self) {
        GPU_PHASE.with(|c| c.set(false));
    }
}

/// The emulation thread (increment 3) moves an `EmuHandle` across a thread
/// boundary, which requires `EmuCore: Send`. `Box<dyn Mapper>` is `Send`
/// (the `Mapper` trait bounds it) and the core holds no `Rc`/`Cell`, so it
/// is — assert it at compile time so a future non-`Send` field is caught
/// here, not at the spawn site. Native-only (wasm has no threads).
#[cfg(not(target_arch = "wasm32"))]
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<EmuCore>();
};

/// Per-pace input snapshot, computed by `App` and consumed by the core.
///
/// `App` derives it from its winit-thread-resident input state (keyboard
/// maps, gilrs, mouse); this is the data that crosses the future thread
/// boundary as plain values.
// Independent gate/state bits — bitflags would obscure the produce logic.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
pub struct FrameInputs {
    /// Latched controller state for players 1-4.
    pub buttons: [Buttons; 4],
    /// Whether the Four Score adapter is enabled (players 3/4 latch).
    pub four_score: bool,
    /// v2.2.0 "Capstone" — Famicom built-in microphone held (read on `$4016`
    /// bit 2). `false` (default) keeps the `$4016` read byte-identical.
    pub microphone: bool,
    /// The rewind gesture is held (already hardcore-gated by `App`).
    pub rewind_held: bool,
    /// RA hardcore gating is active (disables raw cheats; rewind is
    /// already folded into `rewind_held`).
    pub hardcore_blocked: bool,
    /// Configured run-ahead depth (0-3); the core further gates it on
    /// movie activity + the budget throttle.
    pub run_ahead: u32,
    /// Configured expansion device on the player-2 port.
    #[cfg(not(target_arch = "wasm32"))]
    pub expansion: ExpansionDevice,
    /// Cursor mapped to NES screen coordinates (`u16::MAX` = off-screen),
    /// for the Zapper / Vaus.
    #[cfg(not(target_arch = "wasm32"))]
    pub mouse_nes: (u16, u16),
    /// Left mouse button held (Zapper trigger / Vaus fire).
    #[cfg(not(target_arch = "wasm32"))]
    pub mouse_pressed: bool,
    /// v1.1.0 beta.1 (T-110-B2) — turbo/autofire mask: the buttons that
    /// rapid-fire while held (empty = off, byte-identical input). Applied at
    /// latch keyed on the emulated frame, to every player port.
    pub turbo_mask: Buttons,
    /// Frames the turbo buttons hold each on/off state (clamped to >= 1).
    pub turbo_period: u32,
    /// v3.8.4 — `[input] allow_opposing_directions`. Each pad above is clean already; this is
    /// for the one place that joins two of them (`hold_live_input`).
    pub opposing_directions: bool,
    /// v1.1.0 beta.1 (T-110-B1) — Power Pad mat button mask (bit `i` = mat
    /// button `i+1`). Consumed only when the player-2 expansion device is a
    /// Power Pad.
    pub power_pad: u16,
    /// v1.2.0 Workstream F2 — whether the Power Pad is the active wasm touch
    /// device. On native the Power Pad selection lives in `expansion`
    /// (above); on wasm there is no `expansion` field, so this non-gated flag
    /// gates the wasm-only Power Pad latch arm in [`EmuCore::latch`].
    /// All-zero/`false` by default = byte-identical latch.
    #[cfg(target_arch = "wasm32")]
    pub power_pad_active: bool,
    /// v1.2.0 Workstream D — accumulated mouse motion this frame `(dx, dy)`,
    /// consumed only when the expansion device is a SNES mouse.
    #[cfg(not(target_arch = "wasm32"))]
    pub mouse_delta: (i16, i16),
    /// v1.2.0 Workstream D — right mouse button held (SNES mouse right button;
    /// the left button reuses `mouse_pressed`).
    #[cfg(not(target_arch = "wasm32"))]
    pub mouse_right: bool,
    /// v1.5.0 "Lens" Workstream D4 — SNES-mouse reported sensitivity (0 = low,
    /// 1 = medium, 2 = high), the 2-bit serial-report field. Default `0` (low)
    /// matches the previous hardcoded value, so the device report is
    /// byte-identical to a pre-D4 config.
    #[cfg(not(target_arch = "wasm32"))]
    pub mouse_sensitivity: u8,
    /// v1.2.0 Workstream D — Family BASIC keyboard pressed-key matrix bitmap
    /// (one byte per matrix row). Consumed only when the expansion device is a
    /// Family BASIC keyboard. All-zero (no keys) by default = byte-identical.
    #[cfg(not(target_arch = "wasm32"))]
    pub family_keyboard: [u8; 9],
    /// v1.3.0 Workstream F1 — Konami Hyper Shot button mask (bit 0 = P1 Run,
    /// 1 = P1 Jump, 2 = P2 Run, 3 = P2 Jump). Consumed only when the expansion
    /// device is a Konami Hyper Shot. 0 by default = byte-identical latch.
    #[cfg(not(target_arch = "wasm32"))]
    pub konami_hyper_shot: u8,
    /// v1.3.0 Workstream F1 — Bandai Hyper Shot sensor mask (bits 0..=3 = the
    /// A=0 group, 4..=7 = the A=1 group). Consumed only when the expansion
    /// device is a Bandai Hyper Shot. 0 by default = byte-identical latch.
    #[cfg(not(target_arch = "wasm32"))]
    pub bandai_hyper_shot: u8,
    /// v3.7.4 (IN-4) — the Network Controller's extra keys (bit `i` = report
    /// bit `8 + i`). Consumed only when the device is a Network Controller.
    #[cfg(not(target_arch = "wasm32"))]
    pub network_keys: u16,
}

#[cfg(not(target_arch = "wasm32"))]
impl FrameInputs {
    /// Nothing pressed and nothing moved, with the device `expansion`: what a console that
    /// was just opened is given before the player's first input (v3.8.4).
    pub(crate) const fn at_rest(expansion: ExpansionDevice) -> Self {
        Self {
            buttons: [Buttons::empty(); 4],
            four_score: false,
            microphone: false,
            rewind_held: false,
            hardcore_blocked: false,
            run_ahead: 0,
            expansion,
            mouse_nes: (u16::MAX, u16::MAX),
            mouse_pressed: false,
            turbo_mask: Buttons::empty(),
            turbo_period: 1,
            opposing_directions: false,
            power_pad: 0,
            mouse_delta: (0, 0),
            mouse_right: false,
            mouse_sensitivity: 0,
            family_keyboard: [0; 9],
            konami_hyper_shot: 0,
            bandai_hyper_shot: 0,
            network_keys: 0,
        }
    }
}

/// v3.8.4 — the device a game gets when the player chose `chosen`.
///
/// That is `chosen`, but for a player who chose nothing and a Vs. System game whose header
/// says it is played with the light gun: such a game cannot be played without it.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn device_for(chosen: ExpansionDevice, nes: &Nes) -> ExpansionDevice {
    if chosen == ExpansionDevice::None && nes.wants_vs_zapper() {
        ExpansionDevice::Zapper
    } else {
        chosen
    }
}

/// The SNES mouse as the host's is moved.
#[cfg(not(target_arch = "wasm32"))]
fn held_snes_mouse(inputs: &FrameInputs) -> DeviceInput {
    let (dx, dy) = inputs.mouse_delta;
    DeviceInput::SnesMouse {
        dx,
        dy,
        left: inputs.mouse_pressed,
        right: inputs.mouse_right,
        // v1.5.0 D4 — reported sensitivity is now configurable (was hardcoded 0);
        // default 0 keeps the report byte-identical.
        sensitivity: inputs.mouse_sensitivity.min(2),
    }
}

/// v3.7.4 (IN-2) — the Hori Track from the host: the axes from
/// the mouse motion (4 host pixels a step, the signed 4-bit range), rotation
/// switch at R (axis 1 points left, axis 2 down), its embedded pad from the
/// P1 bindings and the mouse buttons (A, B).
#[cfg(not(target_arch = "wasm32"))]
fn held_hori_track(inputs: &FrameInputs) -> DeviceInput {
    let (dx, dy) = inputs.mouse_delta;
    #[allow(clippy::cast_possible_truncation)] // clamped
    let axis = |v: i16| (v / 4).clamp(-8, 7) as i8;
    let mut pad = inputs.buttons[0].bits();
    if inputs.mouse_pressed {
        pad |= Buttons::A.bits();
    }
    if inputs.mouse_right {
        pad |= Buttons::B.bits();
    }
    DeviceInput::HoriTrack {
        buttons: pad,
        axis1: axis(dx.saturating_neg()),
        axis2: axis(dy),
        speed_lo: false,
        rotation_l: false,
    }
}

/// What the player holds on the two ports beside or instead of the pads, for
/// [`Nes::hold_devices`]. The one place where the setting becomes devices (v3.8.4): the
/// Network Controller is on port 1 (`$4016`), every other on port 2; the core puts a light
/// gun where the console takes it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn held_devices(nes: &Nes, inputs: &FrameInputs) -> [DeviceInput; 2] {
    let (x, y) = inputs.mouse_nes;
    let fire = inputs.mouse_pressed;
    let on_port_2 = match device_for(inputs.expansion, nes) {
        ExpansionDevice::None => DeviceInput::None,
        ExpansionDevice::Zapper => DeviceInput::Zapper {
            x,
            y,
            trigger: fire,
        },
        ExpansionDevice::Vaus => {
            #[allow(clippy::cast_possible_truncation)]
            let position = if x == u16::MAX {
                0x80
            } else {
                x.min(255) as u8
            };
            DeviceInput::Vaus { position, fire }
        }
        ExpansionDevice::PowerPad => DeviceInput::PowerPad(inputs.power_pad),
        ExpansionDevice::SnesMouse => held_snes_mouse(inputs),
        ExpansionDevice::FamilyKeyboard => DeviceInput::FamilyKeyboard(inputs.family_keyboard),
        ExpansionDevice::FamilyTrainer => DeviceInput::FamilyTrainer(inputs.power_pad),
        ExpansionDevice::SuborKeyboard => DeviceInput::SuborKeyboard(inputs.family_keyboard),
        ExpansionDevice::KonamiHyperShot => DeviceInput::KonamiHyperShot(inputs.konami_hyper_shot),
        ExpansionDevice::BandaiHyperShot => DeviceInput::BandaiHyperShot(inputs.bandai_hyper_shot),
        ExpansionDevice::HoriTrack => held_hori_track(inputs),
        // v3.7.4 (IN-4): beside the P1 pad, whose buttons are in its report.
        ExpansionDevice::NetworkController => {
            let report =
                u32::from(inputs.buttons[0].bits()) | (u32::from(inputs.network_keys) << 8);
            return [DeviceInput::NetworkController(report), DeviceInput::None];
        }
    };
    [DeviceInput::None, on_port_2]
}

/// The same in the browser, which has the Power Pad of the touch overlay and nothing else
/// (v1.2.0 Workstream F2).
#[cfg(target_arch = "wasm32")]
pub(crate) const fn held_devices(_nes: &Nes, inputs: &FrameInputs) -> [DeviceInput; 2] {
    let mat = if inputs.power_pad_active {
        DeviceInput::PowerPad(inputs.power_pad)
    } else {
        DeviceInput::None
    };
    [DeviceInput::None, mat]
}

/// The buttons and the microphone that are held now, for a frame of live play.
///
/// v1.1.0 beta.1 (T-110-B2) — turbo/autofire is gated here, keyed on the emulated frame, so
/// the strobe is reproducible under rollback / TAS and the latched bits are exactly what a
/// real turbo pad would emit.
fn latch_pads(nes: &mut Nes, inputs: &FrameInputs) {
    let frame = nes.frame();
    let turbo = |b| apply_turbo(b, frame, inputs.turbo_mask, inputs.turbo_period);
    nes.set_buttons(0, turbo(inputs.buttons[0]));
    nes.set_buttons(1, turbo(inputs.buttons[1]));
    if inputs.four_score {
        nes.set_buttons(2, turbo(inputs.buttons[2]));
        nes.set_buttons(3, turbo(inputs.buttons[3]));
    }
    // v2.2.0 "Capstone" — Famicom microphone ($4016 bit 2). Latched at the SAME point as
    // the buttons; byte-identical when released.
    nes.set_microphone(inputs.microphone);
}

/// All that the player holds, for a frame of live play: the pads, what a script put in their
/// place, and the devices on both ports. One way in for every such frame, the first after a
/// movie among them (v3.8.4).
fn hold_live_input(nes: &mut Nes, inputs: &FrameInputs, script: ScriptInput) {
    latch_pads(nes, inputs);
    // v1.2.0 (T-110-E2) — Lua setInput override: replace ports 0/1 AFTER
    // the keyboard/turbo latch, so the script's recorded bitmask wins for
    // this frame. Applied at the late-latch point, so a session that
    // replays this exact input stream stays bit-identical. Gated to never
    // set under lock (see `pump_scripts`), so never while a movie plays.
    for (port, bits) in script.into_iter().enumerate() {
        if let Some(bits) = bits {
            nes.set_buttons(port, Buttons::from_bits_truncate(bits));
        }
    }
    nes.hold_devices(held_devices(nes, inputs));
    // v3.8.4: the cabinet's gun is in the place of the right stick, so the buttons are the
    // left one's, on `$4017`. Player 1's pad has nothing to do there and presses them too,
    // as in RetroArch: one player has the gun and the buttons. Two sticks can be held against
    // each other, one cannot, so the two are cleaned once more, unless the player allows that
    // or a script put its own in.
    if matches!(
        DeviceInput::capture(nes.expansion_device(0)),
        DeviceInput::VsZapper { .. }
    ) {
        let held = rustynes_core::FrameInput::held_on(nes);
        let mut both = held.p1 | held.p2;
        if script == [None; 2] && !inputs.opposing_directions {
            both = crate::input::socd_neutral(both);
        }
        nes.set_buttons(1, both);
    }
}

/// What a script's `setInput` put in the place of the pads of ports 1 and 2.
type ScriptInput = [Option<u8>; 2];

/// Where a script's input is that was put in the place of the pads. It is for one frame, and a
/// turn can run several with one latch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ScriptHeld {
    /// Nowhere.
    #[default]
    No,
    /// Held for the next frame.
    ForOne,
    /// It has had its frame: for the next one the player's own is put in again.
    Over,
}

/// v1.1.0 beta.1 (T-110-B2) — apply turbo/autofire to one port's buttons.
///
/// The `mask` buttons strobe on/off while held; all other buttons pass through.
/// The phase is a pure function of the emulated `frame` number (and `period`),
/// so the result is deterministic and reproducible under rollback / TAS replay
/// — the gate is applied where input meets the NES, and the gated bits are what
/// get latched / recorded / sent over netplay.
#[must_use]
pub(crate) fn apply_turbo(buttons: Buttons, frame: u64, mask: Buttons, period: u32) -> Buttons {
    // Nothing to strobe if no turbo button is configured OR none is held.
    if mask.is_empty() || (buttons & mask).is_empty() {
        return buttons;
    }
    let period = u64::from(period.max(1));
    let on = (frame / period).is_multiple_of(2);
    if on { buttons } else { buttons & !mask }
}

/// Mutable borrows of the caller-resident sinks the produce path feeds.
///
/// The synchronous (winit-thread) drive passes the `!Send`
/// [`AudioOutput`](crate::audio::AudioOutput) + the live RA session; the
/// emulation thread passes its owned `Send`
/// [`AudioProducer`](crate::audio::AudioProducer) and `ra: None` (RA stays
/// on the winit thread — `rc_client` is single-threaded C — driven per
/// published frame via `drive_ra`).
pub struct FrameSinks<'a> {
    /// Audio sink (the DRC resampler stage lives behind it).
    #[cfg(not(target_arch = "wasm32"))]
    pub audio: Option<&'a mut dyn crate::audio::AudioSink>,
    /// `RetroAchievements` session (None when the emu thread produces).
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    pub ra: Option<&'a mut rustynes_ra::RaSession>,
    /// wasm has no app-resident sinks (Web Audio is a thread-local ring).
    #[cfg(target_arch = "wasm32")]
    pub _marker: core::marker::PhantomData<&'a ()>,
}

/// Side effects a produce call surfaced for `App` to act on (UI-thread
/// work: status pushes into the debugger, RA token persistence).
#[derive(Default)]
pub struct ProduceFx {
    /// The RA session was polled, so what the windows show of it may be old.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    pub ra_polled: bool,
    /// v1.1.0 beta.2 (Workstream C) — a breakpoint fired this frame at this PC.
    /// `App` pauses emulation + opens the debugger so the user can inspect.
    pub breakpoint_hit: Option<u16>,
    /// v1.4.0 Workstream D (D2) — an event-driven breakpoint fired this frame.
    /// `App` pauses emulation + opens the debugger and reports the event kind +
    /// frame/cycle/scanline/dot context.
    pub event_break_hit: Option<rustynes_core::EventBreakHit>,
}

/// v3.8.2 (S4.1) — why the debugger stopped the game: the part of
/// [`ProduceFx`] the emulation thread hands to the window thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreakStop {
    /// The breakpoint's PC, if one was hit.
    pub pc: Option<u16>,
    /// The event breakpoint that fired, if one did.
    pub event: Option<rustynes_core::EventBreakHit>,
}

impl ProduceFx {
    /// The debugger stop this produce ran into. Whoever drives production must
    /// run no further frame until the window thread has acted on it.
    #[must_use]
    pub const fn break_stop(&self) -> Option<BreakStop> {
        if self.breakpoint_hit.is_none() && self.event_break_hit.is_none() {
            return None;
        }
        Some(BreakStop {
            pc: self.breakpoint_hit,
            event: self.event_break_hit,
        })
    }

    /// Merge a later frame's effects into the accumulated set (statuses:
    /// last-wins; edges: sticky-OR).
    // On the default build (RA off) the body is empty — self/later unused
    // and const-able are cfg artifacts.
    #[allow(
        unused_variables,
        clippy::needless_pass_by_value,
        clippy::needless_pass_by_ref_mut,
        clippy::unused_self,
        clippy::missing_const_for_fn
    )]
    fn merge(&mut self, later: Self) {
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        {
            self.ra_polled |= later.ra_polled;
        }
        if later.breakpoint_hit.is_some() {
            self.breakpoint_hit = later.breakpoint_hit;
        }
        if later.event_break_hit.is_some() {
            self.event_break_hit = later.event_break_hit;
        }
    }
}

/// v2.9.7 — why [`EmuCore::restore_state_blob`] refused a blob.
#[derive(Debug)]
pub enum RestoreStateError {
    /// No ROM is loaded, so there is nothing to restore into.
    NoRom,
    /// The core rejected the blob (malformed, a different version, or a
    /// single-console state offered to a cabinet or the reverse).
    Snapshot(rustynes_core::SnapshotError),
}

impl core::fmt::Display for RestoreStateError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoRom => f.write_str("no ROM is loaded"),
            Self::Snapshot(e) => write!(f, "{e}"),
        }
    }
}

/// Run `replay` with the breakpoints off, and arm them again after it. They stop the
/// game; a replay that has to land on a given frame would be cut inside one.
pub(crate) fn without_breakpoints<R>(nes: &mut Nes, replay: impl FnOnce(&mut Nes) -> R) -> R {
    let (enabled, events) = (nes.breakpoints_enabled(), nes.event_breakpoints());
    nes.set_breakpoints_enabled(false);
    nes.set_event_breakpoints(0);
    let out = replay(nes);
    nes.set_breakpoints_enabled(enabled);
    nes.set_event_breakpoints(events);
    out
}

/// What an HD pack reads of the console, as it was when the frame shown was made.
///
/// With run-ahead the console is back on an earlier frame by the time the picture is drawn:
/// read then, animated tiles (fire, say) flickered, conditions were decided by a frame
/// other than the one they change, and `frameRange` lagged behind it (v3.8.2).
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
#[derive(Debug, Default)]
pub struct HdSeen {
    /// Whether a frame was captured; if not, the rest means nothing.
    pub captured: bool,
    /// The tile record of each pixel ([`Nes::hd_tile_source`]) and the number of its bytes
    /// ([`Nes::hd_tile_content_ids`]). Read at the redraw, they were another frame's once the
    /// debugger had stepped on (v3.8.3, `T-HDPACK-IDS-AFTER-STEP`).
    pub tiles: Vec<rustynes_core::rustynes_ppu::HdTileSource>,
    /// See [`Self::tiles`].
    pub ids: Vec<u16>,
    /// The bytes of the tiles the pixel records name, 16 a tile
    /// ([`Nes::hd_tile_contents`]).
    pub chr: Vec<u8>,
    /// Where the background was scrolled to ([`Nes::hd_bg_scroll`]). Read from the console
    /// after a rollback or a step back, it was another frame's (v3.8.3).
    pub scroll: (i32, i32),
    /// The memory the pack's conditions watch ([`EmuCore::hd_watched`]).
    pub watched: crate::hdpack::WatchedMemory,
    /// The frame's number.
    pub frame: u64,
    /// How many were captured, for telling this one from the last.
    pub taken: u64,
}

/// The emulation core: the per-frame produce state extracted from `App`.
// The produce loop's state bag: its flags (HD capture, the write lock, the
// sprite-limit option, the run-ahead throttle) are unrelated switches read in
// different places, not states of one thing. (v3.1.0's `disable_sprite_limit`
// made the `hd-pack` build count four.)
#[allow(clippy::struct_excessive_bools)]
pub struct EmuCore {
    /// The running single-console emulator (None until a single-console ROM is
    /// loaded, or while a Vs. `DualSystem` cabinet is loaded — see [`Self::dual`]).
    pub nes: Option<Nes>,
    /// v2.3.3 F3 — the loaded ROM's mapper display name, cached at load.
    ///
    /// The status bar renders this every displayed frame. Reading it from
    /// `Nes::mapper_info()` instead costs **1,367 ns per frame measured**, because
    /// `Mapper::debug_info()` builds a whole debug structure — MMC3's runs ~25
    /// `format!` calls and four `Vec` allocations — of which the status bar keeps
    /// only `.name` and drops the rest. That happened *inside* `self.emu.lock()`,
    /// so it also widened the lock window the emulator thread contends for.
    ///
    /// This is **allocation hygiene, not an optimization**: 1.37 µs is 0.008% of
    /// a 16.639 ms frame and no frame-time change is claimed or expected (see
    /// `docs/performance.md` v2.3.3 F1). It removes ~1,500 discarded allocations
    /// per second because there is no reason to make them, not because they were
    /// costing anything measurable.
    ///
    /// Maintained by [`Self::set_nes`] / [`Self::set_dual`] / [`Self::clear_rom`]
    /// so it cannot drift from `nes`; do not assign `nes` directly.
    pub mapper_name: String,
    /// v2.1.2 F2.1 — a loaded Vs. `DualSystem` cabinet (two cross-wired consoles).
    /// Mutually exclusive with [`Self::nes`]: exactly one is `Some` while a ROM
    /// is loaded. Additive so the single-console produce/present/latch paths stay
    /// byte-identical; the dual path is a parallel branch at each chokepoint. The
    /// advanced frontend features (run-ahead, rewind, netplay, TAS) are scoped
    /// out while a cabinet is loaded (ADR 0032) — they snapshot a single `Nes`
    /// and are disabled in dual mode. Save states are the exception since
    /// v2.9.7 (`T-PS-dual-savestate`): [`Self::save_state_blob`] and
    /// [`Self::restore_state_blob`] use the cabinet's own "RVSD" snapshot.
    pub dual: Option<Box<rustynes_core::VsDualSystem>>,
    /// TAS movie record/playback state machine.
    pub movie: MovieUi,
    /// v2.9.9 (NF-12) — a recording that a ROM install or Close ROM ended
    /// (see [`Self::set_nes`]), held for the app to offer for saving through
    /// its usual save path. Taken with [`Self::take_interrupted_recording`].
    interrupted_recording: Option<rustynes_core::Movie>,
    /// v3.8.0 — counts the consoles installed and closed, so a request made for
    /// one is not carried out on the next, the same ROM reloaded included.
    installs: u32,
    /// v3.8.2 — the frame a breakpoint stopped part-way, by its number, and the
    /// input it began with. The next produce finishes it: to a movie and the
    /// history that is the same frame, not another.
    split_frame: Option<(u64, rustynes_core::FrameInput)>,
    /// v3.8.2 — the sound of the part of that frame that has run, for the A/V
    /// recording: kept until the frame is finished, and dropped if it never is.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    av_split_audio: Vec<f32>,
    /// v3.8.0 — the last attempt to write the game's save failed
    /// ([`Self::save_is_unwritten`]).
    save_unwritten: bool,
    /// Frame-pacing / audio instrumentation (Phase 0).
    pub perf: PerfStats,
    /// The framebuffer the renderer presents (with run-ahead active it is
    /// the visible FUTURE frame while `nes` holds the persistent one). In dual
    /// mode this holds the MAIN console's framebuffer (the sub console's is in
    /// [`Self::present_fb_sub`]); the present path composes the two per the
    /// configured layout.
    pub present_fb: Vec<u8>,
    /// v3.8.0 — the last [`Self::produce_one_frame`] ran no frame of the game: a
    /// race was waiting for its ghost's head start. `RetroAchievements` counts
    /// frames, and must not count this one.
    #[cfg(not(target_arch = "wasm32"))]
    pub race_held_frame: bool,
    /// v2.1.2 F2.1 — the SUB console's framebuffer in Vs. `DualSystem` mode
    /// (empty otherwise). Harvested each produced frame alongside [`Self::present_fb`]
    /// so the present path can compose the two-screen image from these two owned
    /// buffers. The compose runs under the same brief present lock as the
    /// single-console `present_fb` copy (a cheap memcpy, not heavy work).
    pub present_fb_sub: Vec<u8>,
    /// What an HD pack or the pack builder reads of the frame shown, taken when it was
    /// made. Its `chr` is empty unless [`Self::hd_capture`] is set (a pack is loaded).
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub hd_seen: HdSeen,
    /// v1.8.9 — set by `App` while an HD-pack compositor is loaded or the builder
    /// records; gates the produce-time CHR snapshot above and, since v3.8.2, the
    /// PPU's own HD telemetry (no cost when no pack is active). Written only by
    /// [`Self::set_hd_capture`], which keeps the console's arm flag with it.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub(crate) hd_capture: bool,
    /// Which addresses those are (`HdCompositor::watched_addresses`).
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub(crate) hd_watched: Vec<u32>,
    /// v1.7.0 "Forge" Workstream D1 — the scrubbable-session `HistoryViewer`: a
    /// per-frame input log + periodic start-anchors recorded in lock-step with
    /// the rewind ring, used to scrub the timeline and export the last N seconds
    /// as a `.rnm`. Output-only — it observes the inputs already latched and
    /// copies the save-states the core already produced, so it cannot perturb
    /// the deterministic timeline. Recorded on persistent forward frames only
    /// (never on a rewind step). Empty / unrecorded keeps the produce path
    /// byte-identical.
    pub history: crate::history_viewer::HistoryViewer,
    /// Enabled raw RAM cheats, pulled from the cheat panel each frame.
    pub raw_cheats: Vec<RawCheat>,
    /// v3.5.0 (`T-SPEEDRUN-MEMIF`) — the speedrun timer and memory-export
    /// block (`--splits`, `--memif`). `None` unless asked for. Fed once per
    /// persistent frame, after run-ahead's rollback, so it times and
    /// publishes exactly the timeline a replay reproduces. Read-only.
    #[cfg(not(target_arch = "wasm32"))]
    pub speedrun: Option<crate::speedrun_host::SpeedrunHost>,
    /// v3.8.0 (`T-GHOST-RACE`) — the running ghost race, if any. It reads the
    /// player's console and draws on `present_fb`; nothing it does reaches the
    /// console between a race's start and its end.
    #[cfg(not(target_arch = "wasm32"))]
    pub race: crate::race::RaceHost,
    /// v3.8.2 — what the race and the History Viewer cost on this thread since the last
    /// row of the performance log; `None` while no log is written, and then nothing is
    /// measured.
    #[cfg(not(target_arch = "wasm32"))]
    pub race_perf: Option<crate::perf::RacePerf>,
    /// v1.7.0 "Forge" Workstream A1 — one-shot debugger writeback edits, queued
    /// by the editing-capable debugger panels (tile/CHR, palette, nametable,
    /// OAM, hex). Drained in the SAME gated post-frame stage as `raw_cheats`,
    /// under the SAME write gate (`writes_locked` + `hardcore_blocked`), so the
    /// edits are a no-op under netplay / TAS replay/record / RA-hardcore. Empty
    /// (the no-edit default) makes the produce path byte-identical.
    pub debug_pokes: Vec<DebugPoke>,
    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — the live-patch recorder for the loaded
    /// cartridge, built from the clean image at ROM load (`None` for an image
    /// it cannot record against: FDS, NSF, UNIF, a Vs. `DualSystem` cabinet).
    /// Every [`DebugPoke::Rom`] write that lands is fed to it, and only those,
    /// so its edited image is the live game's ROM; "Save patch..." encodes it.
    /// Reinstalling the same image ([`Self::set_nes`]) restarts it clean, since
    /// the new console has no edits.
    pub rom_patch: Option<crate::patch_recorder::PatchRecorder>,
    /// v3.7.0 — the outcome of the last [`DebugPoke::Rom`] write, for the
    /// memory panel: `Ok` with what was written, `Err` with why it was refused.
    /// `None` until the first ROM write.
    pub rom_write_status: Option<Result<String, String>>,
    /// v3.7.0 — ROM writes that landed (and were recorded) since the recorder
    /// started; shown by the memory panel.
    pub rom_writes: usize,
    /// v3.7.0 — a `TAStudio` session is open (`App` republishes it each frame
    /// from `DebuggerOverlay::tas_active`). Its project exports a power-on
    /// movie of the clean image's identity, so ROM writes are refused while
    /// it is open, as while a movie records.
    pub tas_session_active: bool,
    /// v1.7.0 "Forge" Workstream A1 — the combined write gate (`true` under
    /// netplay / TAS replay or record). `App` republishes it each frame from the
    /// EXACT same condition `emu.write` uses (T-110-E2). When `true`, the
    /// post-frame `debug_pokes` drain is skipped — locked = no-op = byte-identical.
    pub writes_locked: bool,
    /// v2.9.7 — the configured PPU overclock: extra idle scanlines per frame
    /// (`[enhancements] overclock_scanlines`, pushed by `App` on ROM load, power
    /// cycle and a Settings change). This is the CONFIGURED value; the one the
    /// core runs with is `effective_extra_scanlines` of it, applied at the top
    /// of every produced frame, which is 0 while a movie records or plays.
    /// `0` (the default) is stock timing, byte-identical to a core that never
    /// heard of the setting.
    pub overclock_scanlines: u16,
    /// v3.1.0 — the configured CPU-multiplier overclock (`[enhancements]
    /// cpu_overclock`, pushed by `App` beside `overclock_scanlines`). Applied
    /// at the top of every produced frame while no movie is recording or
    /// playing; during a movie the movie's own options hold the console (its
    /// recorded multiplier). `0` and `1` are stock.
    pub cpu_overclock: u8,
    /// v3.1.0 — the configured sprite-limit option (`[enhancements]
    /// disable_sprite_limit`), applied like `cpu_overclock`.
    pub disable_sprite_limit: bool,
    /// v3.6.2 — the configured `[enhancements] disable_game_corrections`,
    /// applied like `disable_sprite_limit`.
    pub disable_game_corrections: bool,
    /// v3.6.2 — whether the installed game gets the coherent mid-line copy
    /// correction by default: what a freshly-loaded console chose from its
    /// ROM (`rustynes_core::game_corrections`), captured by [`Self::set_nes`]
    /// so the setting can be turned back on mid-game.
    game_correction_default: bool,
    /// Vs. System coin-hold countdown (frames until `clear_coin`).
    pub vs_coin_frames: u8,
    /// Per-region frame duration (NTSC ~16.639 ms, PAL/Dendy ~19.997 ms).
    /// This is the *console rate base* and never changes with the speed
    /// preset (region / display-sync / perf logic read it); the speed factor
    /// scales the PACING only, via [`Self::effective_frame_duration`].
    pub frame_duration: Duration,
    /// v1.0.0 — emulation-speed factor (transient, NOT persisted; always
    /// launches at 1.0). 200% (`2.0`) halves the effective frame period so
    /// the pacer produces twice the frames/sec; 50% (`0.5`) doubles it.
    /// Applied only at the pacing sites through
    /// [`Self::effective_frame_duration`] — `frame_duration` (the console
    /// rate) is left intact for region / display-sync / perf math.
    pub speed: f32,
    /// v3.4.0 (`T-RA-HARDCORE`) — RA hardcore, as of the last produce call
    /// (`FrameInputs::hardcore_blocked`, latched by [`Self::produce_due_frames`]
    /// and [`Self::produce_one_frame`]). The pacing sites read it through
    /// [`Self::effective_frame_duration`], so a slowdown set before hardcore
    /// took effect cannot keep slowing the game.
    pub hardcore: bool,
    /// Wall-clock target for the next emulator frame.
    pub next_frame_time: Option<Instant>,
    /// Scratch buffer for draining APU samples toward the audio sink.
    pub audio_buf: Vec<f32>,
    /// Run-ahead scratch (persistent-frame snapshot + discard sink).
    #[cfg(not(target_arch = "wasm32"))]
    pub runahead: crate::runahead::RunAhead,
    /// Run-ahead budget throttle (hysteresis on the produce-cost MEDIAN — see
    /// `update_runahead_throttle`, which explains why p95 was the wrong signal).
    #[cfg(not(target_arch = "wasm32"))]
    pub runahead_throttled: bool,
    /// v2.3.3 F21 — how many depths the budget throttle has taken OFF the
    /// configured run-ahead, rather than whether it fired at all.
    ///
    /// The throttle used to be all-or-nothing: over budget, drop to depth 0.
    /// Measured at `run_ahead = 2` on a host that cannot afford it, that traded
    /// **8.57% -> 0.73%** of frames held for the wrong duration — a real win —
    /// but it bought it by disabling the feature outright, and the F18 sweep
    /// shows it did not have to. Depth 1 costs 52.1% of the frame budget and
    /// shows **1.7%** wrong: stepping 2 -> 1 keeps nearly all the cadence
    /// benefit AND one frame of latency reduction, where 2 -> 0 discards the
    /// latter for nothing.
    ///
    /// `runahead_throttled` is kept as `steps > 0` so the Performance panel and
    /// the perf log keep their existing meaning ("the throttle is doing
    /// something") without needing to understand the depth arithmetic.
    pub runahead_throttle_steps: u32,
    /// v2.3.3 F21 — cumulative run-ahead depth CHANGES, either direction.
    ///
    /// The only metric that sees the artefact matching the reported shudder: a
    /// depth change displaces the displayed frame by the run-ahead depth, so the
    /// picture jumps forward N frames and back. Every hold-duration statistic is
    /// blind to it, because the frames either side are each shown for exactly
    /// the right number of refreshes.
    ///
    /// **Counts depth STEPS, not visible displacements (v2.3.3 F28).** Since the
    /// engage arm may cascade, one evaluation can drop several depths in a single
    /// frame — which the viewer sees as ONE displacement, of several depths,
    /// while this counter advances once per depth. The two were the same number
    /// until F28 and are not any more. Read it as "how far the throttle moved",
    /// and pair it with [`Self::runahead_engages`] against
    /// [`Self::runahead_releases`] to tell a cascade from an oscillation: a
    /// cascade is engages arriving together with no release between them.
    /// Flagged in review on PR #371, where the doc still promised the older
    /// meaning.
    pub runahead_throttle_toggles: u64,
    /// v2.3.3 F24 — produced frames since the last throttle transition.
    ///
    /// `update_runahead_throttle` is called after EVERY produced frame but was
    /// only guarded on `samples < 120`, with no notion of whether the median
    /// window had advanced. One unchanged median could therefore drive a
    /// transition on every consecutive frame: depth 2 -> 1 -> 0 without ever
    /// MEASURING depth 1, and the release path had the identical defect.
    ///
    /// It also made the toggle counter untrustworthy. Several transitions
    /// against one stale median are indistinguishable from real oscillation, and
    /// F22's "3 engages / 2 releases, identical across three captures" is
    /// exactly what that artefact would produce — its reproducibility, which
    /// read as evidence the signal was genuine, is equally consistent with
    /// re-evaluating a single measurement. Raised in review on PR #368.
    ///
    /// **F27 — the counter was right, its threshold was wrong.** F24 gated on
    /// 120 frames, which is the ring's minimum-to-report, not its capacity of
    /// [`crate::perf::WINDOW`] = 600. So the guard permitted a second transition
    /// while 80% of the median still described the pre-transition depth, and the
    /// oscillation survived it unchanged — which is why F24 measured as no
    /// improvement and looked like a refutation of the stale-median theory when
    /// it was really an under-strength test of it.
    ///
    /// The per-evaluation log (F26) is what settled it. Transitions arrive in
    /// immediate pairs sharing a median to three decimals — `12.958` engaging
    /// twice, `4.994` releasing twice — so the second of each pair was decided
    /// on a measurement of the depth the first had just left.
    pub throttle_frames_since_change: usize,
    /// v2.3.3 F22 — depth changes that REDUCED run-ahead (the engage arm).
    ///
    /// `runahead_throttle_toggles` proved the oscillation exists (~3 depth
    /// changes per 45 s at `run_ahead = 2`) but one counter cannot say which arm
    /// fires, and the two have different causes. An engage means the MEASURED
    /// cost crossed the band; a release means the PREDICTED cost one depth up
    /// fell under it. Three toggles could be 2 engages + 1 release (the throttle
    /// chasing a rising cost), 1 + 2 (a release predictor that is too
    /// optimistic), or an alternating pair (genuine hysteresis failure) — three
    /// different defects, and the aggregate is consistent with all of them.
    ///
    /// Split rather than theorised about: two theory-first attempts at this
    /// oscillation have already been falsified by measurement today.
    ///
    /// Like [`Self::runahead_throttle_toggles`], this counts depth STEPS: an F28
    /// cascade that drops two depths in one evaluation advances it twice. That
    /// is the intended reading — the question this counter answers is how far
    /// the engage arm moved, and the convergence measurements in
    /// `docs/performance.md` are stated in those units.
    pub runahead_engages: u64,
    /// v2.3.3 F22 — depth changes that RESTORED run-ahead (the release arm).
    /// See [`Self::runahead_engages`].
    pub runahead_releases: u64,
    /// v2.3.3 F23 — the MEASURED median cost, ms, when the engage arm last fired.
    ///
    /// F22 established the oscillation alternates (3 engages / 2 releases,
    /// identical across three captures — deterministic, not noise). Alternation
    /// that survives a 20-point band and a four-window debounce says the two
    /// arms are not testing the same quantity: engage compares the MEASURED
    /// median at the current depth, release compares a PREDICTED cost one depth
    /// up. A band between two different quantities is not hysteresis.
    ///
    /// These three fields record what each arm actually saw, so that stops being
    /// an inference. If `engage_cost` and `release_cost` are near-identical while
    /// `release_pred` sits under the release band, the prediction is turning one
    /// cost into two verdicts and the arms need a common quantity — not a wider
    /// gap between them.
    pub thr_engage_cost_ms: f32,
    /// v2.3.3 F23 — the MEASURED median cost, ms, when the release arm last
    /// fired. See [`Self::thr_engage_cost_ms`].
    pub thr_release_cost_ms: f32,
    /// v2.3.3 F23 — the PREDICTED one-depth-up cost, ms, that the release arm
    /// accepted. See [`Self::thr_engage_cost_ms`].
    pub thr_release_pred_ms: f32,
    /// SHA-256 of the loaded FDS disk AS LOADED, before any disk write: the
    /// game's save identity ([`save_identity`]) and the `.fds.sav` key. Set
    /// with [`Self::bind_fds_save`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fds_disk_sha256: Option<[u8; 32]>,
    /// v2.9.9 (NF-16) — the loaded disk's `.fds.sav` binding: where the
    /// writable disk is persisted, and the write policy's state. `None` for a
    /// non-FDS game, with no data directory, and for the rest of a ROM session
    /// once a movie, `TAStudio` or netplay took the console over
    /// ([`Self::release_battery_for_session`]), exactly as the cartridge
    /// battery is released.
    #[cfg(not(target_arch = "wasm32"))]
    fds_save: Option<FdsSave>,
    /// v2.7.3 (FE-01) — the loaded cartridge's battery RAM, bound to its
    /// `.sav` file. `None` for a cart without a battery, before any ROM loads,
    /// and when an existing `.sav` could not be used (it is then left
    /// untouched). Set by [`Self::attach_battery`] at the two ROM-load sites,
    /// never by [`Self::set_nes`]: that setter also re-installs the SAME
    /// running `Nes` (the input-binding reload), and loading the file there
    /// would roll live save RAM back to the last write.
    #[cfg(not(target_arch = "wasm32"))]
    pub battery: Option<crate::battery_save::BatterySave>,
    /// v2.9.7 "Tandem" — the browser's battery save: the `IndexedDB`
    /// counterpart of [`Self::battery`], driven by the wasm frontend. While a
    /// stored save is being read ([`crate::web_battery::WebBattery::is_pending`])
    /// [`Self::produce_one_frame`] produces nothing, so the game's first frame
    /// already sees its save, as it does on the desktop. Compiled natively only
    /// for tests (the gate is tested there); a native build has no such field.
    #[cfg(any(target_arch = "wasm32", test))]
    pub web_battery: crate::web_battery::WebBattery,
    /// v3.8.0 — a session (a movie, `TAStudio`, netplay, a race) took the save RAM
    /// from a game whose saves were being kept, and it has not been given back
    /// ([`Self::saving_is_off`]). v3.8.2: what it takes to give it back
    /// ([`Self::power_cycle_console`]).
    #[cfg(not(target_arch = "wasm32"))]
    save_let_go: Option<SaveLetGo>,
    /// v1.2.0 (T-110-E2) — Lua `emu.setInput` per-port button override, applied
    /// at the next [`Self::latch`] (the deterministic late-latch point, the same
    /// place a real keypress enters) then consumed (one-shot per command).
    /// `None` (default) leaves `latch` byte-identical. Set ONLY by the host's
    /// `pump_scripts` AFTER the script's write-gate clears (netplay / TAS replay
    /// / RA-hardcore), so a locked / replayed session is never perturbed.
    pub script_input_override: ScriptInput,
    /// Where the last of them is that was put in (v3.8.4).
    script_held: ScriptHeld,
    /// v1.6.0 "Studio" Workstream G — active A/V recorder, armed via the
    /// Tools menu. A read-only tap: when `Some`, each produced frame's
    /// framebuffer + drained audio are *copied* into the recorder AFTER the
    /// emulator has produced them (it never advances the emulator or alters
    /// the per-frame output, so determinism is unaffected). Native-only +
    /// behind the default-OFF `av-record` feature; `None` (idle) is fully
    /// inert and byte-identical to a build without the feature.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    pub av_recorder: Option<crate::av_record::AvRecorder>,
    /// v3.8.3 — a recording that ended by itself, for the app to finish: with the reason
    /// when a write failed, without one when its game was closed or replaced.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    av_ended: Vec<(crate::av_record::AvRecorder, Option<String>)>,
    /// v3.8.3 — the finished frames `RetroAchievements` has still to look at.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    ra_frames: crate::ra_frames::RaFrames,
    /// v1.6.0 "Studio" Workstream H — HD-pack HD-AUDIO mixer, installed by the
    /// host when a pack that declares `<bgm>`/`<sfx>` tracks loads. A read-only
    /// tap on the FRONTEND audio path: when `Some`, each produced frame the
    /// mixer peeks the `$4100` HD-audio-control register (a side-effect-free
    /// read of the already-produced bus state) and sums the selected OGG track
    /// into the drained APU buffer in place — AFTER the core handed the frame
    /// off, so it never advances the emulator or alters the deterministic
    /// per-frame audio. Native-only + behind the default-OFF `hd-pack` feature;
    /// `None` (idle, and the only state with no audio pack) is byte-identical to
    /// a build without HD audio.
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    pub hd_audio: Option<crate::hd_audio::HdAudioMixer>,
    /// v1.7.0 "Forge" Workstream H4 — running count of "lag frames" since the
    /// ROM loaded: produced (non-rewind) frames in which the running program did
    /// NOT read a controller port (`$4016`/`$4017`). Sampled via the core's
    /// output-only `debug-hooks` `was_input_polled_this_frame()` telemetry AFTER
    /// each forward frame — a pure observation that never advances the emulator
    /// or perturbs the deterministic timeline. Reset to 0 on ROM load / reset /
    /// power-cycle. Displayed (off by default) in the status bar.
    pub lag_frames: u32,
}

/// v2.9.9 (NF-16) — an FDS disk's `.fds.sav` binding and its write policy
/// (see [`EmuCore::fds_due_write`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct FdsSave {
    /// `<data_dir>/fds-saves/<pristine sha>.fds.sav`.
    path: std::path::PathBuf,
    /// Calls since the last periodic dirty check.
    frames: u32,
    /// The last write failed: write at the next check even if the disk is
    /// clean (its dirty latch was cleared when that write's copy was taken).
    retry: bool,
}

/// v3.8.2 — a game as a session finds it, from [`EmuCore::before_session`] to
/// [`EmuCore::release_battery_for_session`]. Empty for a game that saves on no disk,
/// and in the browser, which keeps no FDS disk.
#[derive(Default)]
pub struct BeforeSession {
    /// The console, which carries the player's own disk. The session's writes
    /// replace it, and [`EmuCore::power_cycle_console`] puts it back.
    #[cfg(not(target_arch = "wasm32"))]
    disk: Option<Vec<u8>>,
    /// A write of the game's that the session cuts off, for the log.
    #[cfg(not(target_arch = "wasm32"))]
    lost: Option<&'static str>,
}

#[cfg(not(target_arch = "wasm32"))]
impl BeforeSession {
    /// Taken of `nes` the moment before it becomes the session's. Changes nothing.
    /// Costs a whole snapshot for a game on a disk, so once a session and not once
    /// a frame.
    pub(crate) fn of(nes: &mut Nes) -> Self {
        if nes.disk_side_count() == 0 {
            return Self::default();
        }
        // There is no way to put another disk image into a running console,
        // but a snapshot carries it.
        let mut disk = Vec::new();
        nes.snapshot_core_into_slim(&mut disk);
        // Asked, and put back as if it had not been.
        let told = nes.disk_refusal();
        let lost = nes.take_last_disk_save_refusal();
        nes.set_disk_refusal(told);
        Self {
            disk: Some(disk),
            lost,
        }
    }
}

/// v3.8.2 — the player's save while a session has the console: the bindings
/// [`EmuCore::release_battery_for_session`] took off it, and what they held.
/// The battery's bytes are its policy's baseline, since a session starts only
/// once they were written.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct SaveLetGo {
    battery: Option<crate::battery_save::BatterySave>,
    /// The disk's binding, and a snapshot of the console with the disk in it.
    disk: Option<(FdsSave, Vec<u8>)>,
}

/// v2.9.9 (NF-16) — a copy of the FDS disk taken under the emu lock, to be
/// written with it released ([`EmuCore::fds_due_write`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub struct FdsWrite {
    path: std::path::PathBuf,
    bytes: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FdsWrite {
    /// Write the copy (creating `fds-saves/` if needed) with `write_atomic`,
    /// so a crash mid-write leaves the previous file intact.
    ///
    /// # Errors
    ///
    /// The directory creation's or the atomic write's I/O error.
    pub fn write(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::atomic_write::write_atomic(&self.path, &self.bytes)
    }
}

/// What the shell shows of a loaded game ([`EmuCore::game_facts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameFacts {
    /// A Vs. `DualSystem` cabinet: two consoles, of which these are the main one's.
    pub cabinet: bool,
    /// Sides of the disk, 0 for a cartridge.
    pub disk_sides: usize,
    /// The one in the drive.
    pub inserted_disk_side: Option<usize>,
    /// It takes coins.
    pub vs_system: bool,
    /// The cartridge has a barcode reader.
    pub barcode_reader: bool,
    /// The region's name.
    pub region: &'static str,
}

/// v2.9.9 (NF-17) — the save identity of `nes`: the key of its save-state
/// slots and its cheat file.
///
/// For a cartridge (and an NSF) this is [`Nes::rom_sha256`], the v2.9.8
/// identity. For an FDS disk it is the image AS LOADED, before any disk write
/// -- `fds_pristine`, the hash the load path takes from the pristine image and
/// keeps in [`EmuCore::fds_disk_sha256`] to key the `.fds.sav`. The desktop
/// boots the `.fds.sav` image when one exists, and `Nes::from_disk*` hashes
/// whatever bytes it is given, so `rom_sha256` changed with every launch after
/// the game's first disk save and the previous session's slots and cheats were
/// not found.
///
/// `fds_pristine` is ignored for a console with no disk drive, so a stale key
/// left from an earlier FDS game can never relabel a cartridge.
///
/// Since the core half of NF-17, the load path boots a saved disk through
/// [`boot_saved_disk`], which hands the pristine hash to
/// [`Nes::set_rom_identity`]; `rom_sha256` itself is then the pristine image's,
/// so this returns `rom_sha256` for every console the desktop builds, and
/// movies, netplay, the HD-pack and per-game keys and RA progress, which read
/// `rom_sha256` directly, agree with it. It is kept, not removed, as the guard
/// for a console that reaches the core without that call: the two keys it
/// covers are the ones a user loses outright when the identity moves.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn save_identity(nes: &Nes, fds_pristine: Option<[u8; 32]>) -> [u8; 32] {
    match fds_pristine {
        Some(sha) if nes.disk_side_count() > 0 => sha,
        _ => *nes.rom_sha256(),
    }
}

/// v2.9.9 (NF-17, core half) — boot the SAVED copy of an FDS disk (the
/// `.fds.sav` the game last wrote) under the identity of the pristine image
/// whose hash is `pristine`.
///
/// `Nes::from_disk*` hashes the bytes it is given, so without the
/// [`Nes::set_rom_identity`] call the console would report the written disk's
/// hash and every store keyed on `rom_sha256` -- slots and the `.rns` tag,
/// cheats, movies and `TAStudio`, netplay's ROM match, the HD-pack and
/// per-game keys, the RA progress sidecar, the history viewer -- would change
/// identity at the game's first disk save. The `.fds.sav` itself is already
/// keyed by `pristine`, so after this call the two agree.
///
/// # Errors
///
/// The core's [`rustynes_core::rustynes_mappers::RomError`] when the saved
/// image or the BIOS does not parse; the caller falls back to the pristine disk.
#[cfg(not(target_arch = "wasm32"))]
pub fn boot_saved_disk(
    saved: &[u8],
    bios: &[u8],
    sample_rate: u32,
    pristine: [u8; 32],
) -> Result<Nes, rustynes_core::rustynes_mappers::RomError> {
    let mut nes = Nes::from_disk_with_sample_rate(saved, bios, sample_rate)?;
    nes.set_rom_identity(pristine);
    Ok(nes)
}

impl EmuCore {
    /// What a script holds down is for the game it ran with (v3.8.4): paused right after, it
    /// was still there for the first frame of the next one.
    pub(crate) const fn forget_script_input(&mut self) {
        self.script_input_override = [None, None];
    }

    /// Install a freshly-loaded single-console emulator, refreshing the cached
    /// [`Self::mapper_name`] in the same step.
    ///
    /// **Assign through this, never `emu.nes = Some(..)` directly.** The cache is
    /// only correct if every install refreshes it, and there are several install
    /// sites (ROM load, reset-with-new-config, netplay session start, movie
    /// load). Routing them through one setter makes that structural instead of a
    /// convention four call sites have to remember.
    ///
    /// v2.9.9 (NF-12): installing a game ends any movie session first (see
    /// `end_movie_session`). Call this only to install a game, never
    /// to put back a console taken out for a borrow split -- that would end a
    /// movie the player is still running.
    pub fn set_nes(&mut self, nes: Nes) {
        self.end_movie_session();
        self.forget_script_input();
        // v3.7.0 — the new console carries no ROM edit. Keep a recorder only
        // for the same image (netplay start, movie load and reset-with-new-
        // config reinstall it), restarted clean; a ROM load installs its own
        // after this (`App::load_rom_at`).
        self.rom_patch = self
            .rom_patch
            .take()
            .and_then(|r| r.restarted_for(nes.image_sha256()));
        self.rom_write_status = None;
        self.rom_writes = 0;
        self.mapper_name = nes.mapper_info().name;
        self.game_correction_default = nes.coherent_midline_copy();
        self.dual = None;
        self.nes = Some(nes);
        self.leave_split_frame();
        // v3.8.2 (S3.1) — a new console starts with the HD telemetry on.
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        self.set_hd_capture(self.hd_capture);
    }

    /// v3.8.2 (S3.1) — turn the HD-pack capture on or off: the produce-time CHR
    /// snapshot, and the per-pixel tile telemetry of the console
    /// ([`Nes::set_hd_tile_telemetry`]). `App` calls it when a pack or the
    /// builder starts or stops, and again under the lock just before it reads
    /// the telemetry, so that no reader can meet an unarmed console. Repeating a
    /// value does nothing.
    ///
    /// Turning it off drops the CHR snapshot, which the next pack would
    /// otherwise hash its first tiles against.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub fn set_hd_capture(&mut self, wanted: bool) {
        self.hd_capture = wanted;
        if !wanted {
            self.hd_seen.captured = false;
            self.hd_seen.chr.clear();
        }
        if let Some(nes) = self.nes.as_mut() {
            nes.set_hd_tile_telemetry(wanted);
        }
    }

    /// v3.7.0 — whether the session's ROM differs from the clean image
    /// (any PRG / CHR edit the recorder holds). RAM pins do not count.
    #[must_use]
    pub fn has_rom_edits(&self) -> bool {
        self.rom_patch
            .as_ref()
            .is_some_and(crate::patch_recorder::PatchRecorder::has_edits)
    }

    /// v3.7.0 — why a movie recording or a `TAStudio` session may not start
    /// now, or `None`. Every production entry point that starts one asks this
    /// first (F6 / menu / replay panel record, F8 / menu branch, `TAStudio`
    /// open, on desktop and in the browser); the source-shape test
    /// `every_recording_entry_point_refuses_live_rom_edits` checks that.
    #[must_use]
    pub fn recording_refusal(&self) -> Option<&'static str> {
        self.race_refusal().or_else(|| {
            self.has_rom_edits()
                .then_some(RECORDING_REFUSED_FOR_ROM_EDITS)
        })
    }

    /// v3.8.0 (`T-GHOST-RACE`) — nothing else starts while a ghost race runs: it
    /// would take the race's options for the player's and end a run nobody
    /// asked to end. Every entry point asks [`Self::recording_refusal`] or
    /// [`Self::session_refusal`] first, so this is the one place that decides
    /// (`race`, "What ends a race"). Another race is not "something else":
    /// [`Self::start_race`] does not ask.
    #[allow(clippy::unused_self, clippy::missing_const_for_fn)] // wasm has no race
    fn race_refusal(&self) -> Option<&'static str> {
        #[cfg(not(target_arch = "wasm32"))]
        if self.race.is_active() {
            return Some(crate::race::RACE_RUNS);
        }
        None
    }

    /// v3.7.0 (#646 review) — why movie playback or a netplay session
    /// (host, join, spectate, the browser lobby) may not start now, or
    /// `None`: the same rule as [`Self::recording_refusal`], since each runs
    /// the edited console under the clean ROM's hash. The source-shape test
    /// `every_playback_and_netplay_entry_point_refuses_live_rom_edits` checks
    /// every entry point asks it.
    #[must_use]
    pub fn session_refusal(&self) -> Option<&'static str> {
        self.race_refusal().or_else(|| {
            self.has_rom_edits()
                .then_some(SESSION_REFUSED_FOR_ROM_EDITS)
        })
    }

    /// v3.7.0 — start a live-patch recorder against `image`, the bytes the
    /// installed single console was built from (`App::rom_bytes`). Called by
    /// every ROM-load path after [`Self::set_nes`]. No recorder when no
    /// single console is installed, when `image` is not that console's image
    /// (its `image_sha256` differs), or when it is not an iNES image the
    /// recorder can lay out (FDS, NSF, UNIF): ROM writes are then refused with
    /// that reason.
    pub fn start_rom_patch(&mut self, image: &[u8]) {
        let same_image = self.nes.as_ref().is_some_and(|nes| {
            let digest: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(image).into();
            digest == *nes.image_sha256()
        });
        self.rom_patch = same_image
            .then(|| crate::patch_recorder::PatchRecorder::new(image).ok())
            .flatten();
        self.rom_write_status = None;
        self.rom_writes = 0;
    }

    /// Install a Vs. `DualSystem` cabinet, refreshing the cached mapper name from
    /// the MAIN console (the one whose status the shell reports).
    pub fn set_dual(
        &mut self,
        #[cfg_attr(
            not(all(feature = "hd-pack", not(target_arch = "wasm32"))),
            allow(unused_mut)
        )]
        mut dual: Box<rustynes_core::VsDualSystem>,
    ) {
        self.end_movie_session();
        self.forget_script_input();
        // v3.7.0 — a cabinet's ROM is not edited (two consoles, one image).
        self.rom_patch = None;
        self.rom_write_status = None;
        self.rom_writes = 0;
        self.mapper_name = dual.main().mapper_info().name;
        // v3.8.2 (S3.1) — no HD pack is ever drawn over a cabinet.
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        for console in <[&mut Nes; 2]>::from(dual.split_mut()) {
            console.set_hd_tile_telemetry(false);
        }
        self.nes = None;
        self.dual = Some(dual);
        self.leave_split_frame();
    }

    /// v2.9.9 (NF-22) — run `f` on every loaded console: the single console,
    /// or BOTH consoles of a Vs. `DualSystem` cabinet (main, then sub).
    ///
    /// The live Settings applies (palette, APU mask / gain / filter, OAM
    /// decay, fast dot path, console model) wrote `nes` alone, which is `None`
    /// while a cabinet is installed, so a change reached a cabinet only at the
    /// next Power Cycle (`build_dual_cabinet` configures both consoles at
    /// load). A no-op with no ROM.
    pub fn for_each_console(&mut self, mut f: impl FnMut(&mut Nes)) {
        if let Some(nes) = self.nes.as_mut() {
            f(nes);
        } else if let Some(dual) = self.dual.as_mut() {
            let (main, sub) = dual.split_mut();
            f(main);
            f(sub);
        }
    }

    /// v3.8.3 — whether a game is loaded: a console, or a Vs. `DualSystem` cabinet, which
    /// is in `dual` and leaves `nes` empty. The shell asked `nes` alone, so with a cabinet
    /// running its menus said that nothing was loaded, and without the emulation thread
    /// the cabinet never ran.
    #[must_use]
    pub const fn is_loaded(&self) -> bool {
        self.nes.is_some() || self.dual.is_some()
    }

    /// v3.8.3 — what the shell's menus and status bar show of the loaded game. `None`
    /// without one.
    #[must_use]
    pub fn game_facts(&self) -> Option<GameFacts> {
        let cabinet = self.dual.as_deref();
        let nes = self
            .nes
            .as_ref()
            .or_else(|| cabinet.map(rustynes_core::VsDualSystem::main))?;
        Some(GameFacts {
            cabinet: cabinet.is_some(),
            disk_sides: nes.disk_side_count(),
            inserted_disk_side: nes.inserted_disk_side(),
            vs_system: cabinet.is_some() || nes.is_vs_system(),
            barcode_reader: nes.has_barcode_reader(),
            region: match nes.region() {
                rustynes_core::Region::Pal => "PAL",
                rustynes_core::Region::Dendy => "Dendy",
                rustynes_core::Region::Ntsc => "NTSC",
            },
        })
    }

    /// v3.8.3 — the picture of the game as RGBA with its width and height: the console's,
    /// or both screens of a cabinet arranged as `layout` says. `None` without a game.
    #[must_use]
    pub fn picture(&self, layout: crate::gfx::DualLayout) -> Option<(Vec<u8>, u32, u32)> {
        if let Some(nes) = self.nes.as_ref() {
            let (w, h) = (crate::gfx::NES_W, crate::gfx::NES_H);
            return Some((nes.framebuffer().to_vec(), w, h));
        }
        let dual = self.dual.as_ref()?;
        let mut both = Vec::new();
        let (w, h) = crate::gfx::compose_dual_into(
            &mut both,
            dual.main_framebuffer(),
            dual.sub_framebuffer(),
            layout,
        );
        Some((both, w, h))
    }

    /// v2.9.7 — the loaded game's identity (the save-state slot key): the
    /// single console's `rom_sha256`, or the MAIN console's for a Vs.
    /// `DualSystem` cabinet (both consoles run the same image). `None` with no
    /// ROM loaded. v2.9.9 (NF-17): an FDS disk's is the pristine image's
    /// ([`save_identity`]), so a disk save does not move the slots.
    #[must_use]
    pub fn loaded_rom_sha256(&self) -> Option<[u8; 32]> {
        self.nes
            .as_ref()
            .map(|nes| self.identity_of(nes))
            .or_else(|| self.dual.as_ref().map(|d| *d.main().rom_sha256()))
    }

    /// v2.9.9 (NF-17) — [`save_identity`] with this core's FDS key; plain
    /// `rom_sha256` on wasm32, whose FDS loads always boot the pristine image
    /// (the browser keeps no `.fds.sav`).
    #[cfg_attr(
        target_arch = "wasm32",
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn identity_of(&self, nes: &Nes) -> [u8; 32] {
        #[cfg(not(target_arch = "wasm32"))]
        {
            save_identity(nes, self.fds_disk_sha256)
        }
        #[cfg(target_arch = "wasm32")]
        {
            *nes.rom_sha256()
        }
    }

    /// v2.9.7 (`T-PS-dual-savestate`) — a save-state blob of whatever is
    /// loaded, with its slot key: a single console's `Nes::snapshot`, or a
    /// cabinet's `VsDualSystem::snapshot` (the "RVSD" container holding both
    /// consoles and the latch that wires them together).
    ///
    /// Both kinds share the ROM's slot files. The same image always loads the
    /// same way (the `vs_db` flag decides), and the two containers carry
    /// different magic, so a blob of the other kind fails to restore with an
    /// error rather than being misread. Before v2.9.7 the desktop's F1 with a
    /// cabinet loaded returned silently and saved nothing.
    #[must_use]
    pub fn save_state_blob(&self) -> Option<([u8; 32], Vec<u8>)> {
        if let Some(nes) = self.nes.as_ref() {
            return Some((self.identity_of(nes), nes.snapshot()));
        }
        self.dual
            .as_ref()
            .map(|d| (*d.main().rom_sha256(), d.snapshot()))
    }

    /// v2.9.7 — restore a blob from [`Self::save_state_blob`] into whatever
    /// is loaded. A cabinet restores atomically: on error both consoles are
    /// unchanged (`VsDualSystem::restore`).
    ///
    /// # Errors
    ///
    /// The core's [`rustynes_core::SnapshotError`] for a malformed blob or one
    /// of the other kind; [`RestoreStateError::NoRom`] with nothing loaded.
    pub fn restore_state_blob(&mut self, blob: &[u8]) -> Result<(), RestoreStateError> {
        let before = self.timeline();
        let restored = if let Some(nes) = self.nes.as_mut() {
            nes.restore(blob).map_err(RestoreStateError::Snapshot)
        } else {
            self.dual
                .as_mut()
                .map_or(Err(RestoreStateError::NoRom), |dual| {
                    dual.restore(blob).map_err(RestoreStateError::Snapshot)
                })
        };
        // v2.9.9 (NF-13) — the restored machine is not where the history
        // viewer's input log continues from; start a fresh timeline.
        if restored.is_ok() {
            self.history.clear();
            // v3.8.2 — nor what a recording's input leads to: it goes on, but
            // makes no claim to replay.
            self.movie.invalidate_attestation();
            self.leave_split_frame();
        } else {
            self.history.came_back(before, self.timeline());
        }
        restored
    }

    /// v3.8.2 — `Nes::timeline_generation` of the one console, if there is one.
    fn timeline(&self) -> u64 {
        self.nes.as_ref().map_or(0, Nes::timeline_generation)
    }

    /// Insert FDS disk side `side`, or eject the disk with `None`.
    ///
    /// From v3.3.0 to v3.4.x this also cleared the history timeline
    /// (`T-HISTORY-DISK-SWAP`), because a `.rnm` could not record a swap and
    /// a clip spanning one could not replay it. v3.5.0 records it
    /// (`ExtraInput::disk_side`, read by `FrameInput::held_on`, which the
    /// history viewer captures with), so the timeline is kept and a clip
    /// spanning the swap replays it (`a_history_clip_spanning_a_disk_swap_replays_it`).
    ///
    /// Returns the disk's side count when the swap happened, and `None` (with
    /// nothing changed) when no FDS game is loaded or `side` is past the last
    /// side, as from a stale menu click.
    pub fn swap_disk(&mut self, side: Option<usize>) -> Option<usize> {
        let nes = self.nes.as_mut()?;
        let count = nes.disk_side_count();
        if count == 0 || side.is_some_and(|s| s >= count) {
            return None;
        }
        nes.set_disk_side(side);
        Some(count)
    }

    /// The side [`Self::swap_disk`] moves to on "next side": ejected, side 0,
    /// side 1, ..., the last side, then ejected again. `None` without an FDS
    /// game.
    #[must_use]
    pub fn next_disk_side(&self) -> Option<Option<usize>> {
        let nes = self.nes.as_ref()?;
        let count = nes.disk_side_count();
        if count == 0 {
            return None;
        }
        Some(match nes.inserted_disk_side() {
            None => Some(0),
            Some(s) if s + 1 < count => Some(s + 1),
            Some(_) => None,
        })
    }

    /// Drop any loaded ROM and the cached name with it, so a stale mapper label
    /// cannot outlive the ROM it described.
    pub fn clear_rom(&mut self) {
        self.end_movie_session();
        self.forget_script_input();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.save_let_go = None;
        }
        self.nes = None;
        self.dual = None;
        self.leave_split_frame();
        self.mapper_name.clear();
        // v3.5.0 — the speedrun timer and the memory-export block describe
        // the game that just went away: drop its timer and publish "no game"
        // (flag bit 0 clear), as docs/memory-export-interface.md promises.
        // `no_game` existed but nothing called it, so a closed game stayed
        // published with its hash, RAM and timer (Antigravity on #624,
        // round 4). The next game rebinds on its first frame.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(sr) = self.speedrun.as_mut() {
            sr.no_game();
        }
    }

    /// v2.9.9 (NF-12) — end the movie session because the game is going away.
    ///
    /// A movie belongs to the ROM it was recorded on, and while it runs
    /// `MovieUi::before_frame` holds that game's options -- mirroring override,
    /// Game Genie codes, Vs. DIP and PPU, console model -- against the console
    /// every frame. Left running across an install, it forced them onto the
    /// NEW game (an MMC3 game with a forced mirroring override is the hazard
    /// ADR 0031 guards against), and `stop_playback` later "restored" the old
    /// game's player options onto it, so the damage outlived the movie. A
    /// recording kept appending the new game's input under the old game's
    /// identity, which never replays.
    ///
    /// Playback is stopped with no console (the incoming one is built from
    /// the player's own settings, so there is nothing to restore). A recording
    /// is finished and kept in `interrupted_recording` for the app to save:
    /// everything recorded up to the swap is a valid movie of the old game.
    /// Every install path goes through [`Self::set_nes`] / [`Self::set_dual`]
    /// / [`Self::clear_rom`], so the native, command-line and browser loads
    /// are all covered here rather than at each call site.
    fn end_movie_session(&mut self) {
        // v3.8.0 — a race belongs to its game too; its recording is kept below.
        #[cfg(not(target_arch = "wasm32"))]
        self.race.unload();
        self.movie.stop_playback(None);
        self.installs = self.installs.wrapping_add(1);
        // v3.8.3 — an A/V recording too: it went on into the next game, at the picture
        // rate of the one it was started on, or stood armed with no game at all.
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        self.end_av_recording(None);
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        self.ra_frames.clear();
        // A recording begun and not one frame long is nothing to offer.
        if let Some(movie) = self.movie.finish_recording().filter(|m| !m.is_empty()) {
            self.interrupted_recording = Some(movie);
        }
    }

    /// v2.9.9 (NF-12) — the recording a ROM install or Close ROM ended, if
    /// any, for the app to save (native: the `.rnm` dialog; browser: a
    /// download). Its `rom_sha256` is the game it was recorded on.
    pub const fn take_interrupted_recording(&mut self) -> Option<rustynes_core::Movie> {
        self.interrupted_recording.take()
    }

    /// Empty core (no ROM).
    #[must_use]
    pub fn new() -> Self {
        Self {
            nes: None,
            mapper_name: String::new(),
            dual: None,
            movie: MovieUi::default(),
            interrupted_recording: None,
            installs: 0,
            split_frame: None,
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            av_split_audio: Vec::new(),
            save_unwritten: false,
            perf: PerfStats::default(),
            #[cfg(not(target_arch = "wasm32"))]
            race_held_frame: false,
            present_fb: Vec::new(),
            present_fb_sub: Vec::new(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_seen: HdSeen::default(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_capture: false,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_watched: Vec::new(),
            history: crate::history_viewer::HistoryViewer::default(),
            raw_cheats: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            speedrun: None,
            #[cfg(not(target_arch = "wasm32"))]
            race: crate::race::RaceHost::default(),
            #[cfg(not(target_arch = "wasm32"))]
            race_perf: None,
            debug_pokes: Vec::new(),
            rom_patch: None,
            rom_write_status: None,
            rom_writes: 0,
            tas_session_active: false,
            writes_locked: false,
            overclock_scanlines: 0,
            cpu_overclock: 0,
            disable_sprite_limit: false,
            disable_game_corrections: false,
            game_correction_default: false,
            vs_coin_frames: 0,
            frame_duration: rustynes_core::FRAME_DURATION_NTSC,
            speed: 1.0,
            hardcore: false,
            next_frame_time: None,
            audio_buf: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            runahead: crate::runahead::RunAhead::default(),
            #[cfg(not(target_arch = "wasm32"))]
            runahead_throttled: false,
            runahead_throttle_steps: 0,
            runahead_throttle_toggles: 0,
            // F27 — start "one window elapsed" so the FIRST decision is gated
            // only by the ring having enough samples to report. There is nothing
            // stale to wait out at power-on: the ring fills from empty at the
            // configured depth, so every sample in it already describes the
            // regime being judged. Starting at 0 would instead make a host that
            // genuinely cannot afford its configured depth run over budget for a
            // full 10 s window before the throttle was allowed to help it.
            throttle_frames_since_change: crate::perf::WINDOW,
            runahead_engages: 0,
            runahead_releases: 0,
            thr_engage_cost_ms: 0.0,
            thr_release_cost_ms: 0.0,
            thr_release_pred_ms: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            fds_disk_sha256: None,
            #[cfg(not(target_arch = "wasm32"))]
            fds_save: None,
            #[cfg(not(target_arch = "wasm32"))]
            battery: None,
            #[cfg(any(target_arch = "wasm32", test))]
            web_battery: crate::web_battery::WebBattery::new(),
            #[cfg(not(target_arch = "wasm32"))]
            save_let_go: None,
            script_input_override: [None, None],
            script_held: ScriptHeld::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            av_recorder: None,
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            av_ended: Vec::new(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
            ra_frames: crate::ra_frames::RaFrames::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
            hd_audio: None,
            lag_frames: 0,
        }
    }

    /// v1.7.0 "Forge" Workstream H4 — the lag-frame count since this ROM loaded
    /// (forward frames in which the program polled no controller). Pure
    /// observation; reset by [`Self::reset_lag_frames`] on ROM load / reset.
    #[must_use]
    pub const fn lag_frames(&self) -> u32 {
        self.lag_frames
    }

    /// Reset the lag-frame counter (called on ROM load / reset / power-cycle so
    /// the readout reflects only the current session).
    // A runtime state mutator, not a compile-time helper — deliberately not
    // `const fn` so it reads as the side-effecting reset it is.
    #[allow(clippy::missing_const_for_fn)]
    pub fn reset_lag_frames(&mut self) {
        self.lag_frames = 0;
    }

    /// Latch the per-pace input snapshot into the emulator (controllers +
    /// any expansion device). The single latest-possible point before
    /// `run_frame` consumes it.
    // const-able only on wasm (the expansion-device block is native-only).
    #[cfg_attr(target_arch = "wasm32", allow(clippy::missing_const_for_fn))]
    pub fn latch(&mut self, inputs: &FrameInputs) {
        // v1.2.0 (T-110-E2) — consume the Lua setInput override (one-shot per
        // command) regardless of whether a ROM is loaded, so a stale override
        // can never carry into a freshly-loaded ROM. Taken here so the override
        // enters at exactly the same point a real keypress does — the
        // deterministic late-latch. It is only ever SET (in `pump_scripts`) when
        // the script write-gate is clear, so under netplay / TAS replay /
        // RA-hardcore it stays `None` and this whole block is a no-op.
        // v2.1.2 F2.1 — Vs. `DualSystem` cabinet: P1/P2 drive the main console's
        // ports, P3/P4 the sub console's (`VsDualSystem::set_buttons` splits them).
        // The four-score flag does not apply — a cabinet always wires both
        // consoles' two ports — so all four are latched. Turbo keys off the main
        // console's frame for a reproducible strobe.
        if let Some(dual) = self.dual.as_mut() {
            let frame = dual.main().frame();
            let turbo = |b| apply_turbo(b, frame, inputs.turbo_mask, inputs.turbo_period);
            for (port, &b) in inputs.buttons.iter().enumerate() {
                dual.set_buttons(port, turbo(b));
            }
            // v3.8.4: no device is driven here, so neither console keeps one.
            dual.hold_devices([DeviceInput::None; 4]);
            return;
        }
        if let Some(nes) = self.nes.as_mut() {
            // v3.8.4: while a movie plays, what is held is the movie's, which puts it in
            // before the frame (`MovieUi::before_frame`). If that was its last, the frame is
            // live after all and comes back here (`Self::produce_one_frame`).
            if !self.movie.is_playing() {
                // Dropped if it was asked for before a recording was begun or hardcore came on:
                // neither takes a script's input.
                let asked = core::mem::take(&mut self.script_input_override);
                let script = if self.movie.is_recording() || inputs.hardcore_blocked {
                    ScriptInput::default()
                } else {
                    asked
                };
                self.script_held = if script == [None; 2] {
                    ScriptHeld::No
                } else {
                    ScriptHeld::ForOne
                };
                hold_live_input(nes, inputs, script);
            }
        }
    }

    /// v3.8.3 — the motion in `inputs` has been played in the first frame of a turn that
    /// catches up: for the others the mouse lies still. It used to move as far in each.
    #[cfg(not(target_arch = "wasm32"))]
    fn still_pointer(&mut self, inputs: &FrameInputs) {
        if inputs.mouse_delta == (0, 0) || self.movie.is_playing() {
            return;
        }
        let still = FrameInputs {
            mouse_delta: (0, 0),
            ..*inputs
        };
        if let Some(nes) = self.nes.as_mut() {
            nes.hold_devices(held_devices(nes, &still));
        }
    }

    /// v2.8.0 Phase 3 — the run-ahead depth to use for the next frame.
    ///
    /// 0 (plain frame) when: configured off; movie recording/playback is
    /// active (the hidden frames would consume movie inputs); or the budget
    /// throttle is engaged. Netplay never reaches this path (it is driven
    /// from `App` and never calls the core produce).
    #[cfg(not(target_arch = "wasm32"))]
    fn effective_run_ahead(&self, configured: u32) -> u32 {
        if self.movie.status().mode != crate::movie_ui::MovieMode::Idle {
            return 0;
        }
        // v3.8.2 (S4.2) — an armed breakpoint can stop a frame half-way. Run-ahead
        // took the return for a finished frame, saved it and ran hidden frames on
        // from it, past the stop and without reporting it. Debugging does without
        // run-ahead's latency gain. Nor may it take the rest of a frame already
        // split for a whole one, with the breakpoint cleared before going on or
        // after a single step: that frame is finished first, by itself.
        if self.nes.as_ref().is_some_and(|nes| {
            (nes.breakpoints_enabled() && !nes.breakpoints().is_empty())
                || nes.event_breakpoints() != 0
                || nes.is_mid_frame()
        }) {
            return 0;
        }
        // F21 — step DOWN, do not zero. `saturating_sub` bottoms out at 0, so a
        // host that cannot afford any depth still ends up there; it just takes
        // one median window per step instead of arriving in one jump.
        configured
            .min(MAX_RUN_AHEAD_DEPTH)
            .saturating_sub(self.runahead_throttle_steps)
    }

    /// v2.8.0 Phase 3 — run-ahead budget throttle with hysteresis, fed by
    /// the produce-cost **median** (which INCLUDES the run-ahead frames).
    /// Engages above `RUNAHEAD_THROTTLE_ENGAGE` of the frame budget (a plain
    /// code span, not an intra-doc link: the const is private and linking to it
    /// from public docs fails the `-D warnings` rustdoc gate), and releases a
    /// step when the PREDICTED cost one depth up falls below 70%.
    ///
    /// **The two arms are deliberately asymmetric (v2.3.3 F28).** Engaging may
    /// drop SEVERAL depths within one evaluation: it steps while the predicted
    /// cost at the reduced depth is still over the band, so it lands on the
    /// depth that fits rather than taking one window per step. Releasing gives
    /// back exactly one step and only after a full median window, because
    /// releasing on a stale median is what produced the F27 oscillation.
    /// Prediction is trusted only in the direction where being wrong is
    /// corrected by the other arm, within a window.
    ///
    /// This doc has twice described a contract the code no longer had — it said
    /// "releases below 40%" after the release test moved to predicting the
    /// re-enabled cost, and "engages one step at a time" after F28 made the
    /// engage arm cascade. Both were caught in review rather than by a gate;
    /// the contract and the code change together or the doc is a liability.
    ///
    /// **The hysteresis is known to be insufficient.** Measured at
    /// `run_ahead = 2`, the throttle changes depth ~3 times per 45 s — and each
    /// change displaces the displayed frame by the run-ahead depth, which the
    /// user sees as the picture jumping forward and back. Widening the band to
    /// 55% and debouncing the release over four windows was tried and measured
    /// WORSE on both counts (toggles unchanged, cadence 0.84% → 2.21-3.56% of
    /// frames held for the wrong duration), so it was reverted: the cause lies
    /// elsewhere. `runahead_throttle_toggles` is the metric to watch, and this
    /// is an open defect, not a solved one.
    ///
    /// v2.8.0 Phase 5 — keyed off the MEDIAN, not the p95. On the dedicated
    /// emulation thread the p95/p99 tail is dominated by occasional OS
    /// descheduling (the thread's priority is best-effort), NOT by
    /// run-ahead's compute cost — so a p95 gate threw the throttle on a
    /// machine with 4-5 ms steady-state produce and ~12 ms of headroom,
    /// needlessly disabling the latency feature. The median is the true
    /// steady-state budget signal; a genuinely heavy game (median produce
    /// approaching the budget with run-ahead's 2x) still throttles
    /// correctly, while a deschedule spike no longer does.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn update_runahead_throttle(&mut self, produce_p50_ms: f32, samples: usize, depth: u32) {
        // v3.8.2 — a movie or a race runs at depth 0 whatever is configured
        // (`effective_run_ahead`), so what its frames cost says nothing about what
        // run-ahead would. Counted, a long race could leave the game that follows
        // it without run-ahead on a machine that can afford it.
        if self.movie.status().mode != crate::movie_ui::MovieMode::Idle {
            // Nor do the ones the median still holds when it has ended: a whole
            // window has to go by first.
            self.throttle_frames_since_change = 0;
            return;
        }
        if samples < THROTTLE_MIN_SAMPLES {
            return;
        }
        // F24, corrected by F27 — one transition per median WINDOW, not per
        // frame. F24's reasoning was right and its constant was wrong: it gated
        // on 120 frames because 120 is the number of samples the ring needs
        // before it reports at all, and mistook that MINIMUM for the ring's
        // CAPACITY. The ring holds `perf::WINDOW` = 600. After 120 produced
        // frames, 480 of the 600 samples still predate the transition, and the
        // p50 sits at index 300 -- so the median remains DOMINATED by the old
        // regime, and where the two regimes separate cleanly (which is the case
        // that matters here: depth N and depth N-1 differ by a whole emulated
        // frame, ~4.3 ms) the reported p50 is still literally a pre-transition
        // sample. It is not that 20% turnover cannot move the median in general
        // -- overlapping distributions would shift it -- it is that it cannot
        // move it off the wrong regime in the case this gate exists to handle.
        // The gate waited a fifth of a window and called it one.
        //
        // Expressed in terms of the ring it reads, so the two cannot drift
        // again. That drift is the entire defect: a magic number here had no
        // stated relationship to the statistic it was supposed to be pacing.
        self.throttle_frames_since_change = self.throttle_frames_since_change.saturating_add(1);
        if self.throttle_frames_since_change < crate::perf::WINDOW {
            return;
        }
        let target = self.frame_duration.as_secs_f32() * 1000.0;
        // v2.3.3 F26 — per-EVALUATION logging of the release predicate.
        //
        // F22 and F23 record the last transition; three successive theories have
        // now died on inference from that single sample (an over-optimistic
        // predictor, stale medians, an unrepresentative dip -- each tested and
        // each falsified). What none of them could see is the SEQUENCE: how the
        // measured cost, the prediction and the band move across the windows
        // BETWEEN transitions, including every evaluation that decided to do
        // nothing.
        //
        // Emitted on stderr rather than through the perf log because it is one
        // line per median window (~0.5/s), gated on the same env var as the
        // frame trace, and needs no new plumbing on a path that already has
        // enough. Redirect stderr to capture it.
        let trace_throttle = crate::perf_log::frame_trace_requested();
        let bounded = depth.min(MAX_RUN_AHEAD_DEPTH);
        let running = bounded.saturating_sub(self.runahead_throttle_steps);
        // Evaluated ONCE and used by both the log and the branch. Raised by the
        // Antigravity reviewer on PR #369, and it is the right call for a reason
        // specific to this function: an instrument that recomputes the predicate
        // it reports can drift from the predicate that acts, and every wrong
        // turn in this campaign has come from a measurement that did not
        // describe the thing it was believed to describe.
        let engage_band = target * RUNAHEAD_THROTTLE_ENGAGE;
        let engage = running > 0 && produce_p50_ms > engage_band;
        if trace_throttle {
            eprintln!(
                "THR check depth={running} steps={} cost={produce_p50_ms:.3} \
                 engage_band={engage_band:.3} engage={engage}",
                self.runahead_throttle_steps,
            );
        }
        if engage {
            // F21 — one step, not all of them. Re-measured on the next median
            // window; if the reduced depth is still over budget this fires
            // again, so an unaffordable host converges to 0 without the cliff.
            self.runahead_throttle_steps += 1;
            self.runahead_throttled = true;
            self.runahead_throttle_toggles += 1;
            self.throttle_frames_since_change = 0;
            self.runahead_engages += 1;
            self.thr_engage_cost_ms = produce_p50_ms;
            // F28 `Predict` — keep stepping while the PREDICTED cost at the
            // reduced depth is still over the band, using F18's per-frame-linear
            // model (increments +4.491 and +4.213 ms, equal within 6%) that the
            // release arm already relies on. This is the whole asymmetry: the
            // engage direction stops waiting for the ring and computes what the
            // next depth costs instead, while the release direction still
            // demands a real measurement.
            //
            // It converges to the SAME depth a sequence of windowed engages
            // would reach — the cascade stops when the prediction fits, not at
            // zero — but reaches it inside one evaluation instead of one window
            // per step. A mispredicted overshoot is corrected by the release arm
            // within a window, and only ever in the safe direction.
            //
            // The arithmetic runs in `f64` so every conversion is BOTH infallible
            // and lossless: `f64: From<u32>` and `f64: From<f32>` are total, so
            // there is no fallible cast to swallow and no precision to lose on
            // values that are millisecond costs and depths of 0..=3. The obvious
            // `f32::from(u8::try_from(d).unwrap_or(0))` is worse than it looks --
            // the fallback is unreachable today, and if `MAX_RUN_AHEAD_DEPTH`
            // ever exceeded 255 it would substitute a depth of ZERO, which
            // predicts a cost of one frame and silently stops the cascade at the
            // most expensive depth. A fallback whose failure mode is "keep the
            // configuration that is over budget" is worse than no fallback.
            // Raised by both reviewers on PR #371.
            let band = f64::from(engage_band);
            let per_frame = per_frame_cost(produce_p50_ms, running);
            while self.runahead_throttle_steps < bounded {
                let from = bounded.saturating_sub(self.runahead_throttle_steps);
                let predicted = per_frame * (f64::from(from) + 1.0);
                if predicted <= band {
                    break;
                }
                self.runahead_throttle_steps += 1;
                self.runahead_throttle_toggles += 1;
                self.runahead_engages += 1;
                if trace_throttle {
                    // `predicted` describes the depth being LEFT, so the log names
                    // both ends rather than printing a post-increment step count
                    // beside a pre-increment prediction. An instrument that
                    // mislabels which depth a number belongs to is the exact
                    // failure this campaign has corrected twice.
                    let to = bounded.saturating_sub(self.runahead_throttle_steps);
                    eprintln!(
                        "THR cascade {from} -> {to}: predicted={predicted:.3} at depth {from} \
                         exceeds band={band:.3}"
                    );
                }
            }
            let now_at = bounded.saturating_sub(self.runahead_throttle_steps);
            eprintln!(
                "rustynes: median produce cost {produce_p50_ms:.2} ms is too close to the \
                 {target:.2} ms frame budget — run-ahead reduced to depth {now_at}."
            );
        } else if self.runahead_throttle_steps > 0 {
            // v2.3.3 F6 — the release test must be in the SAME units as the
            // engage test, i.e. cost *with run-ahead re-enabled*. Comparing the
            // throttled (run-ahead-off) cost against a fixed 40% band compares
            // two different quantities, and the 85%/40% gap does not span them
            // — it sits BETWEEN them. At depth 2, cost is ~3x base with
            // run-ahead on and 1x base with it off, so any ROM whose base cost
            // lands between ~28% and 40% of budget engages at 3x, immediately
            // reads under 40% at 1x, releases, and re-engages: a ~2 s
            // oscillation (the median window). Each toggle shifts the displayed
            // frame by the run-ahead depth, so the picture jumps forward N
            // frames and back again — measured on Bad Dudes at three toggles
            // per 45 s. Predicting the re-enabled cost makes the comparison
            // honest and the hysteresis real.
            // Clamped to the depth that will actually RUN. `effective_run_ahead`
            // caps at 3, but `run_ahead` is an unvalidated `u32` straight out of
            // serde — nothing in `config.rs` clamps it — so a config saying
            // `run_ahead = 10` reached here as 10 and predicted an 11x cost
            // against a 4x reality, leaving run-ahead throttled forever. The
            // comment this replaces asserted the value was "config-clamped",
            // which was simply not true. (PR #357 review, found post-merge.)
            // F21 — predict the cost of giving back ONE step, not of restoring
            // the full configured depth. The cost model is per-frame-linear
            // (F18: +4.49 and +4.21 ms per depth, equal within 6%), so one more
            // frame is `cost / (running + 1) * (running + 2)`.
            // `f64` for the same reason as the engage cascade: total, lossless
            // conversions with no fallible cast to swallow. This arm carried the
            // `u8::try_from(..).unwrap_or(0)` pattern first and the engage arm
            // inherited it; the fallback substitutes a depth of zero, which here
            // would predict the cost of a SINGLE frame and release into a
            // configuration that cannot afford it. Fixed in both places at once
            // rather than only in the code review happened to be looking at.
            let per_frame = per_frame_cost(produce_p50_ms, running);
            let predicted_one_more = per_frame * (f64::from(running) + 2.0);
            let release_band = f64::from(target) * f64::from(RUNAHEAD_THROTTLE_RELEASE);
            let release = predicted_one_more < release_band;
            if trace_throttle {
                eprintln!(
                    "THR eval depth={running} steps={} cost={produce_p50_ms:.3} \
                     per_frame={per_frame:.3} pred={predicted_one_more:.3} \
                     band={release_band:.3} release={release}",
                    self.runahead_throttle_steps,
                );
            }
            // v2.3.3 F21 — band left at 0.70 and NOT debounced. Widening it to
            // 0.55 with a 4-window debounce was tried to stop the oscillation
            // and MEASURED WORSE on both counts: toggles stayed at 3 per 45 s
            // capture (target was 1) and cadence regressed from 0.84% to
            // 2.21-3.56% of frames held for the wrong duration. Reverted rather
            // than kept on the strength of its reasoning. The oscillation is a
            // real, open defect — see `runahead_throttle_toggles` — but this was
            // not its cause, so a wider band only removed a release path the
            // build needed.
            if release {
                self.runahead_throttle_toggles += 1;
                self.throttle_frames_since_change = 0;
                self.runahead_releases += 1;
                self.thr_release_cost_ms = produce_p50_ms;
                // Narrowed only for the diagnostic snapshot: the DECISION above
                // is made in f64, and this field exists to be formatted to three
                // decimals in a CSV column. The value is a millisecond cost in
                // the low tens, so f32 holds it to far more precision than the
                // column prints.
                // On a `let`, not on the assignment: attributes on expressions
                // are still unstable (E0658), so `#[allow]` cannot sit directly
                // on `self.x = ...`. A binding takes it on stable and needs no
                // wrapper block.
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "diagnostic snapshot of a ~10 ms value printed to 3dp"
                )]
                let pred_ms = predicted_one_more as f32;
                self.thr_release_pred_ms = pred_ms;
                self.runahead_throttle_steps -= 1;
                self.runahead_throttled = self.runahead_throttle_steps > 0;
                let now_at = bounded.saturating_sub(self.runahead_throttle_steps);
                eprintln!(
                    "rustynes: produce cost recovered ({produce_p50_ms:.2} ms, ~{predicted_one_more:.2} ms \
                     one depth up) — run-ahead restored to depth {now_at}."
                );
            }
        }
    }

    /// v3.8.2 (S4.3) — the pack is gone: its music, and the tile capture with
    /// what it captured.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub fn drop_hd_pack(&mut self) {
        self.hd_audio = None;
        self.hd_watched.clear();
        self.hd_seen.watched = crate::hdpack::WatchedMemory::new();
        self.set_hd_capture(false);
    }

    /// Take every sample the console has finished into `buf`, which grows as
    /// needed and is kept from frame to frame; the count is how much is new.
    ///
    /// v3.8.2 (S4.6) — every produce path calls it, whether or not anything
    /// listens. The console keeps what is not drained, so without a sink
    /// (fast-forward, no audio device) it used to collect all the sound since:
    /// 10 MiB a minute, played back late once a sink returned.
    pub(crate) fn take_audio(nes: &mut Nes, buf: &mut Vec<f32>) -> usize {
        let mut n = 0;
        loop {
            if buf.len() == n {
                // The first call, or more than fits: a frame is under 4,000
                // samples up to a 192 kHz device.
                buf.resize((n * 2).max(4096), 0.0);
            }
            n += nes.drain_audio_into(&mut buf[n..]);
            if n < buf.len() {
                return n;
            }
        }
    }

    /// v1.8.9 — peek the HD-pack HD-audio register file `$4100..=$4106`
    /// (side-effect-free) into the array `apply_registers` expects.
    ///
    /// A register the cartridge does not answer at is 0, "not used" (v3.8.4). It was the byte
    /// the bus last carried, the same in all seven, which chose an album and a track.
    #[cfg(feature = "hd-pack")]
    pub fn peek_hd_audio_regs(nes: &mut Nes) -> [u8; 7] {
        core::array::from_fn(|i| {
            let addr = crate::hd_audio::HD_AUDIO_CONTROL + u16::try_from(i).unwrap_or(0);
            nes.cpu_bus_peek_driven(addr).unwrap_or(0)
        })
    }

    /// v1.8.9 — what an HD pack needs beside the picture, taken from the VISIBLE frame as
    /// it is made: run-ahead rolls `nes` back afterwards, and read at present time the
    /// tiles flickered. No-op unless a pack is loaded (`hd_capture`).
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub(crate) fn capture_hd(seen: &mut HdSeen, watched: &[u32], capture: bool, nes: &mut Nes) {
        if !capture {
            return;
        }
        seen.tiles.clear();
        seen.tiles.extend_from_slice(nes.hd_tile_source());
        seen.ids.clear();
        seen.ids.extend_from_slice(nes.hd_tile_content_ids());
        Self::peek_chr(&mut seen.chr, nes);
        Self::peek_watched(watched, &mut seen.watched, nes);
        seen.scroll = nes.hd_bg_scroll();
        seen.captured = true;
        seen.frame = nes.frame();
        seen.taken += 1;
    }

    /// Copy the bytes of the tiles the pixel records name; whether they were not what
    /// `chr` held.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub(crate) fn peek_chr(chr: &mut Vec<u8>, nes: &Nes) -> bool {
        let tiles = nes.hd_tile_contents().as_flattened();
        if chr == tiles {
            return false;
        }
        chr.clear();
        chr.extend_from_slice(tiles);
        true
    }

    /// Read a pack's watched addresses (Mesen's `WatchedAddressValues`). Bit 31
    /// (`PPU_MEMORY_MARKER`) selects PPU- vs CPU-space; every peek is free of side
    /// effects. Returns whether one was not what `mem` held.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub(crate) fn peek_watched(
        addresses: &[u32],
        mem: &mut crate::hdpack::WatchedMemory,
        nes: &mut Nes,
    ) -> bool {
        let mut new = false;
        for &tagged in addresses {
            let lo = (tagged & 0xFFFF) as u16;
            let val = if tagged & crate::hdpack::PPU_MEMORY_MARKER != 0 {
                nes.ppu_bus_peek(lo)
            } else {
                nes.cpu_bus_peek(lo)
            };
            new |= mem.get(tagged) != val;
            mem.set(tagged, val);
        }
        new
    }

    /// A pack is loaded: its music, and the memory its conditions watch. What was
    /// captured without them is dropped.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    pub fn set_hd_pack(&mut self, audio: Option<crate::hd_audio::HdAudioMixer>, watched: Vec<u32>) {
        self.drop_hd_pack();
        self.hd_audio = audio;
        self.hd_watched = watched;
        // Under the same lock, so that the very next frame is captured.
        self.set_hd_capture(true);
    }

    /// The samples of one frame, all of them silent, for a turn that runs none.
    #[cfg(not(target_arch = "wasm32"))]
    fn push_silent_frame(&mut self, audio: &mut dyn crate::audio::AudioSink) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few thousand
        let samples =
            (f64::from(audio.sample_rate()) * self.frame_duration.as_secs_f64()).round() as usize;
        self.audio_buf
            .resize(self.audio_buf.len().max(samples), 0.0);
        self.audio_buf[..samples].fill(0.0);
        audio.push_samples(&self.audio_buf[..samples]);
    }

    /// v3.8.0 — for a frame advance, which is one frame of the game: a ghost's
    /// head start is run first, all of it, rather than a step of it in its place.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(clippy::missing_const_for_fn, clippy::unused_self)
    )]
    pub fn finish_getting_ready(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.race.finish_getting_ready();
    }

    /// v3.8.2 — the race columns of a row of the performance log, and a fresh count for
    /// the next. `on` says whether a log is written; `row` that this is its row.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn race_perf_row(&mut self, on: bool, row: bool) -> crate::perf::RacePerf {
        self.race.measure(on);
        let mut perf = match (on, row) {
            (false, _) => {
                self.race_perf = None;
                crate::perf::RacePerf::default()
            }
            (true, true) => self
                .race_perf
                .replace(crate::perf::RacePerf::default())
                .unwrap_or_default(),
            (true, false) => *self.race_perf.get_or_insert_default(),
        };
        if on && row {
            self.race.fill_perf(&mut perf);
        }
        perf
    }

    /// v3.8.0 — turn the ghost off; the run goes on.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn race_ghost_off(&mut self) {
        self.race.ghost_off();
        self.show_player_picture();
    }

    /// v3.8.0 — end the run by hand.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn race_end(&mut self) {
        if let Some(nes) = self.nes.as_mut() {
            self.race.stop(nes, &mut self.movie);
        }
        self.show_player_picture();
    }

    /// Put the player's own picture on show, with no ghost and not dimmed.
    #[cfg(not(target_arch = "wasm32"))]
    fn show_player_picture(&mut self) {
        if let Some(nes) = self.nes.as_ref() {
            self.present_fb.clear();
            self.present_fb.extend_from_slice(nes.framebuffer());
        }
    }

    /// v3.8.0 — end the recording under way and hand it over for saving. If it
    /// was a race's, the race ends with it, at once: the game may be paused.
    pub fn finish_recording(&mut self) -> Option<rustynes_core::Movie> {
        let movie = self.movie.finish_recording();
        #[cfg(not(target_arch = "wasm32"))]
        if self.race.is_active() {
            self.race.abandon(
                self.nes.as_mut(),
                &mut self.movie,
                crate::race::RECORDING_ENDED,
            );
            self.show_player_picture();
        }
        movie
    }

    /// v3.6.2 (`CodeRabbit` on #640) — ready the console for a power-on
    /// recording: end any playback, which puts back the options the player had
    /// when it began, then apply the options configured NOW
    /// ([`Self::sync_idle_player_options`]). Without the second step those
    /// reach the console only at the top of the next frame produced, so a
    /// setting changed while paused and a recording started before another
    /// frame ran recorded (and replayed) the previous one.
    /// [`MovieUi::start_recording_power_on`](crate::movie_ui::MovieUi::start_recording_power_on)
    /// then captures what the console runs with.
    pub fn prepare_power_on_recording(&mut self) {
        let Some(nes) = self.nes.as_mut() else {
            return;
        };
        self.movie.stop_playback(Some(nes));
        self.sync_idle_player_options();
    }

    /// v3.6.2 (Antigravity on #640, round 6) — apply the player's configured
    /// options (the CPU overclock, the sprite limit, the per-game corrections)
    /// to the console now, as the top of every idle frame does, so a capture
    /// taken before the next frame (a branch recording, a netplay handshake's
    /// [`SessionIdentity`](rustynes_netplay::SessionIdentity)) sees what the
    /// player configured rather than the previous setting. Only while no movie
    /// is recording or playing: a playing movie holds the console to its own
    /// options, and a recording keeps the options it began with, exactly as
    /// the per-frame sync behaves. With no single console loaded it does
    /// nothing.
    pub fn sync_idle_player_options(&mut self) {
        if self.movie.mode() != crate::movie_ui::MovieMode::Idle {
            return;
        }
        let Some(nes) = self.nes.as_mut() else {
            return;
        };
        apply_player_options(
            nes,
            self.cpu_overclock,
            self.disable_sprite_limit,
            self.game_correction_default && !self.disable_game_corrections,
        );
    }

    /// v3.6.2 (Antigravity on #640, round 6) — the netplay handshake identity
    /// of the loaded console, taken after [`Self::sync_idle_player_options`]:
    /// the identity hashes the console's options, and netplay drives the core
    /// around [`Self::produce_one_frame`], so without the sync a setting
    /// changed while paused reached the peer (and the whole session) as the
    /// previous one. `None` with no single console loaded.
    pub fn netplay_identity(&mut self) -> Option<rustynes_netplay::SessionIdentity> {
        self.sync_idle_player_options();
        self.nes.as_ref().map(rustynes_netplay::SessionIdentity::of)
    }

    /// Advance the emulator by exactly one SINGLE-PLAYER frame and push the
    /// produced audio into the sink. Caller is responsible for the
    /// wall-clock schedule and for routing netplay AROUND this method.
    #[allow(clippy::too_many_lines)]
    // the verbatim produce path; splitting hurts auditability.
    // `sinks` is consumed by the native audio/RA paths only; on wasm the
    // audio sink is the thread-local Web Audio ring.
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    pub fn produce_one_frame(
        &mut self,
        inputs: &FrameInputs,
        sinks: &mut FrameSinks<'_>,
    ) -> ProduceFx {
        // `mut` is only exercised on the RA-feature build (fx stays default
        // otherwise).
        #[allow(unused_mut)]
        let mut fx = ProduceFx::default();
        // v3.4.0 — every produce path latches hardcore (the pacing reads it).
        self.hardcore = inputs.hardcore_blocked;
        // v2.9.7 "Tandem" — the browser reads a battery cartridge's stored save
        // asynchronously. Until it lands, produce nothing: a frame run now would
        // boot the game on power-on RAM, and a game that finds no save may
        // format a fresh one. The desktop loads its `.sav` synchronously, so it
        // never has this field outside tests.
        #[cfg(any(target_arch = "wasm32", test))]
        if self.web_battery.is_pending() {
            return fx;
        }
        // T-GHOST-RACE — the race begins when the ghost's thread has made its first
        // frames. It is asked once a frame and never waited for (v3.8.2).
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.race_held_frame = self.race.get_ready(&mut self.present_fb);
            if self.race_held_frame {
                // v3.8.2 — a frame of silence in its place, or the queue runs dry before
                // the race begins: it holds about 60 ms, and the ghost takes 160.
                if let Some(audio) = sinks.audio.as_mut() {
                    self.push_silent_frame(&mut **audio);
                }
                return fx;
            }
        }
        // v2.1.2 F2.1 — a loaded Vs. `DualSystem` cabinet takes a parallel, much
        // simpler produce path: step both consoles, harvest both framebuffers,
        // push the MAIN console's audio. The advanced single-`Nes` features
        // (TAS, breakpoints, HD-pack, A/V record) are scoped out in dual mode
        // (ADR 0032) — `dual` and `nes` are mutually exclusive, so the whole
        // single path below is dead when a cabinet is loaded. Rewind and
        // run-ahead are not, since v3.1.0 (the ADR's 2026-10-07 amendment).
        // v2.9.7 "Tandem" — the wasm-winit frontend takes this path too (it
        // builds the cabinet on its load path and presents both screens).
        if self.dual.is_some() {
            self.produce_dual_frame(inputs, sinks);
            return fx;
        }
        let hardcore_blocked = inputs.hardcore_blocked;
        // v2.8.0 Phase 3 — resolve the run-ahead depth before borrowing
        // `nes`. 0 = plain frame.
        #[cfg(not(target_arch = "wasm32"))]
        let run_ahead_n = self.effective_run_ahead(inputs.run_ahead);
        // v1.6.0 "Studio" Workstream G — count of audio samples drained into
        // `audio_buf` this frame, so the A/V recorder can tap the same samples
        // after the `nes` borrow ends (audio + video captured together at the
        // tail, keeping them synchronized). 0 = no audio this frame (rewind /
        // no audio sink).
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        let mut av_audio_n: usize = 0;
        // v2.9.7 — the overclock this frame runs with: the configured value, or
        // stock timing while a movie records or plays, because a movie is a
        // timeline someone else replays (see `effective_extra_scanlines`).
        // Resolved per frame rather than at movie start/stop, so no start or
        // stop path can forget it.
        //
        // v2.9.8: a PLAYING movie runs the overclock it recorded (its options
        // say so; it is 0 for every recording this frontend makes), not 0.
        let extra_lines = self.movie.session_extra_scanlines().unwrap_or_else(|| {
            effective_extra_scanlines(
                self.overclock_scanlines,
                self.movie.mode() != crate::movie_ui::MovieMode::Idle,
            )
        });
        let Some(nes) = self.nes.as_mut() else {
            return fx;
        };
        if nes.extra_scanlines() != extra_lines {
            nes.set_extra_scanlines(extra_lines);
        }
        // v3.4.0 (`T-RA-HARDCORE`) — the two hardcore rules that must hold on
        // the very frame hardcore takes effect, whatever route armed them, are
        // enforced here, before the frame runs, rather than only where the
        // player starts them:
        //
        // - **movie playback** ("scripting/TAS/recorded input playback are
        //   strictly prohibited"): a playing movie is stopped, its player
        //   options restored. Recording stays: RA allows it.
        // - **Game Genie codes** ("Cheats are disabled", mountable devices
        //   included): the core's code list is emptied. The Cheats panel and
        //   the per-ROM cheat file keep the player's list; leaving hardcore
        //   re-applies it (`App::handle_cheevos_request`). This one is done
        //   AFTER the movie hook below, not here: a recording re-applies the
        //   options it captured at its start, codes included, every frame
        //   (`MovieUi::before_frame`), so a clear made before the hook would be
        //   undone for the very frame it is meant to protect.
        //
        // The raw RAM cheats and the debugger pokes are refused after the
        // frame below, and rewind just after this block.
        // v3.8.4: a movie that ends in here leaves this frame to the player, whose input was
        // not latched while it played.
        let mut movie_over = self.movie.is_playing()
            && crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::MoviePlayback,
                hardcore_blocked,
            );
        if movie_over {
            self.movie.stop_playback(Some(nes));
        }
        // v3.8.0 — a ghost is a recording being played beside the game, and a
        // race may start from a save state, so the same rule ends a race.
        #[cfg(not(target_arch = "wasm32"))]
        if self.race.is_active()
            && crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::MoviePlayback,
                hardcore_blocked,
            )
        {
            self.race.cut_short(
                nes,
                &mut self.movie,
                "The race ended: hardcore mode does not allow ghosts",
            );
        }
        // v3.1.0 — the CPU overclock applies only outside a movie session: a
        // recording captures what the console runs with when it starts, and a
        // playing movie holds the console to its own options every frame.
        if self.movie.mode() == crate::movie_ui::MovieMode::Idle {
            apply_player_options(
                nes,
                self.cpu_overclock,
                self.disable_sprite_limit,
                self.game_correction_default && !self.disable_game_corrections,
            );
        }
        // v2.7.0 — RetroAchievements hardcore mode disables rewind. `App`
        // folds it into `inputs.rewind_held`; v3.4.0 refuses it here as well,
        // where the rewind happens, so no other producer of `FrameInputs` (the
        // emulation thread's published snapshot included) can rewind in
        // hardcore.
        let rewinding = inputs.rewind_held
            && !crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::Rewind,
                hardcore_blocked,
            );
        // v3.8.0 — a race is a recording that must stay on its own timeline.
        #[cfg(not(target_arch = "wasm32"))]
        let rewinding = rewinding && !self.race.is_active();
        if rewinding {
            // Rewind is a live-only gesture; it never advances a movie
            // cursor or captures a frame.
            // v2.3.2 "Lucid": a SUCCESSFUL rewind moves the emulator off the
            // timeline any in-progress attestation describes, while the input
            // log keeps its full prefix — so the frame counts stay consistent
            // and `Movie::verify` would report `Mismatch` on an honest
            // recording. Drop the attestation instead: "not attested" is the
            // truthful outcome. (Review catch on PR #356.)
            // v3.8.3 — an HD pack goes by the picture that is shown, and that is the one
            // the console draws from the state it is put back to. So it is looked at while
            // the console stands at that picture's end.
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            let stepped = nes.rewind_step_back_with(|nes| {
                Self::capture_hd(&mut self.hd_seen, &self.hd_watched, self.hd_capture, nes);
            });
            #[cfg(not(all(feature = "hd-pack", not(target_arch = "wasm32"))))]
            let stepped = nes.rewind_step_back();
            if stepped {
                self.movie.invalidate_attestation();
                // v3.8.2 — a frame a breakpoint split is left behind. (With nothing
                // to step back to, the machine is still in it.)
                self.split_frame = None;
                #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
                self.av_split_audio.clear();
                // v2.9.9 (NF-13) — and the history viewer's timeline, whose
                // input log no longer describes the machine's past.
                self.history.clear();
            }
            // v2.8.0 Phase 3 — refresh the presented framebuffer from the
            // restored state.
            self.present_fb.clear();
            self.present_fb.extend_from_slice(nes.framebuffer());
        } else {
            // v1.4.0 Sprint 4.2 — TAS movie hook, AFTER the live
            // `set_buttons` latch and BEFORE `run_frame`. When recording it
            // captures the held input; when playing it overrides the held
            // input with the movie's recorded input for this frame. A
            // `false` return means the movie is exhausted — stop playback
            // and fall through to a normal live frame.
            // v2.5.0 — Vs. System coin latch: a coin-insert (F10) holds the
            // acceptor signal for a few frames, then auto-clears. v3.5.0:
            // counted down BEFORE the movie hook, not after, because a
            // recording now reads the coin off the machine
            // (`ExtraInput::vs_coin`): released after the hook, the recording
            // claimed the coin held one frame longer than the frame ran with.
            // The live run is unchanged (the clear still lands before the
            // frame).
            // v3.8.2 — unless this finishes a frame a breakpoint split, which has
            // had all of this. A recording gained an input there and playback
            // skipped one. While a movie runs the frame also keeps the input it
            // began with, which is the one the movie holds for it.
            let resumed = self
                .split_frame
                .take()
                // `is_mid_frame` needs the core's `debug-hooks`, as every
                // breakpoint call in this file does. This crate's dependency on
                // the core always turns it on, whatever features are chosen.
                .filter(|(frame, _)| nes.is_mid_frame() && nes.frame() == *frame);
            // A recording branched off at the stop starts here, inside the frame,
            // and holds no input yet: the rest of the frame is its first. Its input
            // is the one the frame began with, not what is held now: the game may
            // have latched or read that already, and a movie has one input for a
            // frame. So it is applied before the hook below records it.
            let branched = resumed.is_some() && self.movie.is_recording_unstarted();
            if let Some((_, input)) = resumed {
                // Not its events (a swiped barcode): those have happened.
                let mut input = input;
                input.extra = input.extra.map(rustynes_core::ExtraInput::held);
                input.apply_to(nes);
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            if resumed.is_none() {
                self.av_split_audio.clear();
            }
            if resumed.is_none() && self.vs_coin_frames > 0 {
                self.vs_coin_frames -= 1;
                if self.vs_coin_frames == 0 {
                    nes.clear_coin();
                }
            }
            if resumed.is_none() {
                match self.script_held {
                    ScriptHeld::No => {}
                    ScriptHeld::ForOne => self.script_held = ScriptHeld::Over,
                    ScriptHeld::Over => {
                        self.script_held = ScriptHeld::No;
                        if !self.movie.is_playing() {
                            #[cfg(target_arch = "wasm32")]
                            let still = *inputs;
                            // The mouse has moved that far in the frame before.
                            #[cfg(not(target_arch = "wasm32"))]
                            let still = FrameInputs {
                                mouse_delta: (0, 0),
                                ..*inputs
                            };
                            hold_live_input(nes, &still, ScriptInput::default());
                        }
                    }
                }
            }
            if resumed.is_some() && !branched {
                // Its input is in; the movie's options hold for the rest of it too.
                self.movie.hold_options(nes);
            } else if !self.movie.before_frame(nes) {
                self.movie.stop_playback(Some(nes));
                movie_over = true;
                eprintln!("rustynes: movie playback finished");
            }
            if movie_over {
                let script = core::mem::take(&mut self.script_input_override);
                self.script_held = if script == [None; 2] {
                    ScriptHeld::No
                } else {
                    ScriptHeld::Over
                };
                hold_live_input(nes, inputs, script);
            }
            // v3.4.0 (`T-RA-HARDCORE`) — hardcore runs the frame without Game
            // Genie codes, whatever put them in the core: a cheat file, a
            // Reset or Power Cycle re-applying the panel's list, or the hook
            // just above restoring a recording's captured options (CodeRabbit
            // on #613). Placed after the hook and before the frame (and
            // run-ahead), so nothing re-adds them in between.
            if crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::Cheats,
                hardcore_blocked,
            ) && nes.genie_codes().next().is_some()
            {
                nes.clear_genie_codes();
            }
            // v1.7.0 "Forge" Workstream D1 — record this forward frame into the
            // HistoryViewer timeline, at the SAME point as the TAS movie hook
            // (after the input latch + any movie override, BEFORE `run_frame`),
            // mirroring `MovieRecorder::capture`: the captured `(state-before,
            // input-for-this-frame)` pair makes an exported clip replay
            // bit-identically. Disjoint borrow (`self.movie`/`self.history` vs
            // `self.nes`). Output-only — it reads the latched input + copies the
            // pre-frame save-state, so it never perturbs emulation. Skipped on
            // rewind (this branch is the non-rewind path).
            #[cfg(not(target_arch = "wasm32"))]
            let began = self.race_perf.is_some().then(Instant::now);
            if resumed.is_none() {
                self.history.record_frame(nes);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let (Some(perf), Some(began)) = (self.race_perf.as_mut(), began) {
                perf.history.add(began.elapsed());
            }
            #[cfg(not(target_arch = "wasm32"))]
            let began = (self.race_perf.is_some() && self.race.is_active()).then(Instant::now);
            // (No race is left to finish a split frame: a breakpoint ends it.)
            #[cfg(not(target_arch = "wasm32"))]
            if resumed.is_none() {
                self.race.before_frame(nes);
            }
            #[cfg(not(target_arch = "wasm32"))]
            let before = began.map(|began| began.elapsed());
            // v2.8.0 Phase 3 — run-ahead (native): run the persistent frame
            // + N hidden/visible frames, harvest the VISIBLE frame's
            // framebuffer + audio, then roll back to the persistent frame.
            #[cfg(not(target_arch = "wasm32"))]
            let ran_ahead = run_ahead_n > 0 && {
                self.runahead.run_frame_ahead(nes, run_ahead_n);
                self.present_fb.clear();
                self.present_fb.extend_from_slice(nes.framebuffer());
                // v1.8.9 — capture CHR from the VISIBLE frame BEFORE `finish()`
                // rolls back, so animated HD-pack tiles stay in sync (no flicker).
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                Self::capture_hd(&mut self.hd_seen, &self.hd_watched, self.hd_capture, nes);
                {
                    let n = Self::take_audio(nes, &mut self.audio_buf);
                    // v1.6.0 G — the A/V tap records the same samples (at the tail,
                    // after the `nes` borrow ends). v3.8.2 (S4.7): also when they
                    // are not played, or the sound after a muted stretch came early.
                    #[cfg(feature = "av-record")]
                    let recording = self.av_recorder.is_some();
                    #[cfg(not(feature = "av-record"))]
                    let recording = false;
                    #[cfg(feature = "av-record")]
                    {
                        av_audio_n = n;
                    }
                    // v1.6.0 H / v1.8.9 — HD-pack HD audio: peek the full
                    // `$4100..=$4106` register file (side-effect-free) and mix the
                    // selected OGG track into the drained buffer IN PLACE before it
                    // reaches the queue. Output-only (see `hd_audio` docs); skipped
                    // when no audio pack is loaded.
                    #[cfg(feature = "hd-pack")]
                    if (recording || sinks.audio.is_some())
                        && let Some(mixer) = self.hd_audio.as_mut()
                    {
                        let regs = Self::peek_hd_audio_regs(nes);
                        mixer.mix_registers(&mut self.audio_buf[..n], regs);
                    }
                    #[cfg(not(feature = "hd-pack"))]
                    let _ = recording;
                    // v2.8.0 Phase 1 — through the DRC resampler stage.
                    if let Some(audio) = sinks.audio.as_mut() {
                        audio.push_samples(&self.audio_buf[..n]);
                    }
                }
                self.runahead.finish(nes);
                true
            };
            #[cfg(target_arch = "wasm32")]
            let ran_ahead = false;

            if !ran_ahead {
                nes.run_frame();
                // v1.1.0 beta.2 (Workstream C) — surface a breakpoint hit so
                // `App` can pause + open the debugger. (Run-ahead is off while
                // one is armed, `effective_run_ahead`, so this is the only
                // place a frame can stop.)
                fx.breakpoint_hit = nes.take_break_hit();
                if fx.breakpoint_hit.is_some() {
                    // What is held is still what the frame began with.
                    self.split_frame = Some((nes.frame(), rustynes_core::FrameInput::held_on(nes)));
                }
                // v1.4.0 Workstream D (D2) — surface an event-breakpoint hit so
                // `App` can pause + open the debugger (reached whenever one is
                // armed, for the same reason as exec breakpoints).
                fx.event_break_hit = nes.take_event_break_hit();
                // v2.8.0 Phase 3 — harvest the presented framebuffer into a
                // reused buffer.
                self.present_fb.clear();
                self.present_fb.extend_from_slice(nes.framebuffer());
                // v1.8.9 — keep the HD-pack CHR snapshot in lock-step with the
                // presented frame (uniform with the run-ahead path above).
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                Self::capture_hd(&mut self.hd_seen, &self.hd_watched, self.hd_capture, nes);
                // v2.3.2 "Lucid" — fold this frame's output into the movie
                // attestation. Deliberately ONLY on this path: the run-ahead
                // branch above presents the frame N ahead of the persistent
                // timeline, and a verification replay (which has no run-ahead)
                // re-derives persistent frames — so attesting the presented image
                // would record a hash nobody can reproduce. Skipping those frames
                // leaves the attestation short, which `Movie::deserialize` detects
                // and discards the tail for: the failure mode is "no attestation",
                // never "a wrong one".
                // v3.8.2: a frame split by a breakpoint, once, when it is finished.
                if fx.breakpoint_hit.is_none() {
                    self.movie.after_frame(&self.present_fb);
                }

                #[cfg(not(target_arch = "wasm32"))]
                {
                    let n = Self::take_audio(nes, &mut self.audio_buf);
                    // v1.6.0 G — the A/V tap records the same samples (at the tail,
                    // after the `nes` borrow ends). v3.8.2 (S4.7): also when they
                    // are not played, or the sound after a muted stretch came early.
                    #[cfg(feature = "av-record")]
                    let recording = self.av_recorder.is_some();
                    #[cfg(not(feature = "av-record"))]
                    let recording = false;
                    #[cfg(feature = "av-record")]
                    {
                        av_audio_n = n;
                    }
                    // v1.6.0 H / v1.8.9 — HD-pack HD audio: peek the full
                    // `$4100..=$4106` register file (side-effect-free) and mix the
                    // selected OGG track into the drained buffer IN PLACE before it
                    // reaches the queue. Output-only (see `hd_audio` docs); skipped
                    // when no audio pack is loaded.
                    #[cfg(feature = "hd-pack")]
                    if (recording || sinks.audio.is_some())
                        && let Some(mixer) = self.hd_audio.as_mut()
                    {
                        let regs = Self::peek_hd_audio_regs(nes);
                        mixer.mix_registers(&mut self.audio_buf[..n], regs);
                    }
                    #[cfg(not(feature = "hd-pack"))]
                    let _ = recording;
                    // v2.8.0 Phase 1 — through the DRC resampler stage.
                    if let Some(audio) = sinks.audio.as_mut() {
                        audio.push_samples(&self.audio_buf[..n]);
                    }
                }
                // wasm32 (Sprint 1.4c): push this frame's APU samples into
                // the shared Web Audio ring.
                #[cfg(target_arch = "wasm32")]
                {
                    let n = Self::take_audio(nes, &mut self.audio_buf);
                    crate::wasm_audio::push_samples(&self.audio_buf[..n]);
                }
            }

            // v3.8.3 — what is done once a frame waits for the frame to end. At a
            // breakpoint inside it a split could be taken on a value the game had only
            // for a moment, a cheat was poked between two instructions of the game and
            // again at the end, and the frame counted as a lag frame if the stop came
            // before the game had read the pad.
            let finished = fx.breakpoint_hit.is_none();
            // v3.5.0 (`T-SPEEDRUN-MEMIF`) — time and publish the finished
            // persistent frame (both paths above end on it), before any
            // caller-side poke below changes RAM for the next one.
            #[cfg(not(target_arch = "wasm32"))]
            if finished
                && let Some(sr) = self.speedrun.as_mut()
                && let Some(event) = sr.after_frame(nes)
                && let Some(timer) = sr.timer()
            {
                eprintln!(
                    "rustynes speedrun: {}",
                    crate::speedrun_host::describe(event, timer, nes)
                );
            }
            // v3.8.0 (`T-GHOST-RACE`) — step and draw the ghost, last: the
            // frame's audio is out and its attestation folded, so the ghost
            // can change only what is shown.
            #[cfg(not(target_arch = "wasm32"))]
            {
                let began = before.is_some().then(Instant::now);
                self.race.after_frame(
                    nes,
                    &mut self.movie,
                    &mut self.present_fb,
                    fx.break_stop().is_some(),
                );
                if let (Some(perf), Some(before), Some(began)) =
                    (self.race_perf.as_mut(), before, began)
                {
                    perf.step.add(before + began.elapsed());
                }
            }

            // v1.7.0 — apply the enabled raw RAM cheats AFTER the frame,
            // caller-side. With run-ahead the pokes land on the PERSISTENT
            // state (post-rollback). Disabled under RA hardcore.
            // v2.9.8 — and not while a movie records or plays: raw RAM cheats
            // are frontend pokes a `.rnm` cannot carry, so a run that used one
            // could never be replayed. Game Genie codes are core state the
            // movie DOES record, so they stay.
            if !crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::Cheats,
                hardcore_blocked,
            ) && self.movie.mode() == crate::movie_ui::MovieMode::Idle
                && finished
            {
                for cheat in &self.raw_cheats {
                    match cheat.compare {
                        Some(c) if nes.bus_mut().debug_peek_cpu(cheat.address) != c => {}
                        _ => nes.poke_ram(cheat.address, cheat.value),
                    }
                }
            }
            // v1.7.0 "Forge" Workstream A1 — apply the queued debugger writeback
            // edits, AFTER the frame, in the same caller-side stage as the raw
            // cheats. Gated EXACTLY like `emu.write`: a no-op under netplay / TAS
            // replay/record (`writes_locked`) and under RA-hardcore
            // (`hardcore_blocked`). One-shot: drained, so a later replay/record
            // sees no residual perturbation. The empty (no-edit) queue keeps the
            // produce path byte-identical.
            //
            // v3.7.0 — a ROM write (`DebugPoke::Rom`) has its own, tighter gate,
            // `rom_write_refusal`, which also reads the movie state directly;
            // a refused one is drained like any locked poke and its reason
            // published. Every queued poke is drained either way, so nothing
            // is deferred to a later unlocked frame. At a breakpoint too: an edit made
            // while the game stands there is for the instruction it stands at.
            let hardcore_refuses = crate::session_policy::hardcore::refuses(
                crate::session_policy::hardcore::Feature::MemoryEditor,
                hardcore_blocked,
            );
            // The movie is asked itself as well: `writes_locked` is what it was at the
            // app's last look, and a race or a movie can have begun since (v3.8.2).
            let open = !self.writes_locked
                && self.movie.mode() == crate::movie_ui::MovieMode::Idle
                && !hardcore_refuses;
            let rom_refusal = rom_write_refusal(
                self.writes_locked,
                self.movie.mode() == crate::movie_ui::MovieMode::Idle && !self.tas_session_active,
                hardcore_refuses,
            );
            for poke in self.debug_pokes.drain(..) {
                match poke {
                    DebugPoke::RomReset => {
                        self.rom_write_status = Some(match rom_refusal {
                            Some(why) => Err(why.to_string()),
                            None => revert_rom_edits(nes, self.rom_patch.as_mut()).map(|n| {
                                self.rom_writes = 0;
                                format!("reset: {n} byte(s) back to the clean ROM")
                            }),
                        });
                    }
                    DebugPoke::Rom {
                        space,
                        offset,
                        value,
                    } => {
                        self.rom_write_status = Some(match rom_refusal {
                            Some(why) => Err(why.to_string()),
                            None => apply_rom_write(
                                nes,
                                self.rom_patch.as_mut(),
                                space,
                                offset as usize,
                                value,
                            )
                            .map(|()| {
                                self.rom_writes += 1;
                                format!("{} {offset:#06x} = ${value:02X}", space.label())
                            }),
                        });
                    }
                    // Locked / hardcore: drop the edit (locked = no-op, not
                    // deferred).
                    _ if !open => {}
                    DebugPoke::CpuRam { addr, value } => nes.poke_ram(addr, value),
                    DebugPoke::PpuBus { addr, value } => nes.debug_poke_ppu(addr, value),
                    DebugPoke::Oam { idx, value } => nes.poke_oam_byte(idx, value),
                }
            }
            // v1.7.0 "Forge" Workstream H4 — tally a lag frame when the program
            // polled no controller this forward frame. `was_input_polled_this_frame`
            // is the core's output-only `debug-hooks` telemetry (the frontend always
            // builds the core with `debug-hooks` on); reading it is a pure
            // observation — it neither advances the emulator nor alters the
            // per-frame output, so determinism is unaffected. Counted on forward
            // frames only (this is the non-rewind branch); a rewind step never
            // re-runs a frame, so it cannot create or undo a lag verdict.
            if finished && !nes.was_input_polled_this_frame() {
                self.lag_frames = self.lag_frames.saturating_add(1);
            }
        }

        // v2.7.0 — drive RetroAchievements after the frame. Only the
        // synchronous (winit-thread) drive passes a session; for the emulation
        // thread, which cannot, the frame's memory is kept (`ra_frames`).
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        {
            // Not a frame of the game yet when a breakpoint stopped inside it.
            let ran = !rewinding && fx.breakpoint_hit.is_none();
            if let Some(ra) = sinks.ra.as_deref_mut() {
                drive_ra(self.nes.as_mut(), ra, ran);
                fx.ra_polled = true;
            } else if ran && let Some(nes) = self.nes.as_mut() {
                self.ra_frames.finished(nes);
            }
        }
        // v1.6.0 "Studio" Workstream G — A/V recording tap. A read-only copy of
        // the framebuffer + the same audio samples this frame produced into the
        // recorder (audio then video, captured together here AFTER the `nes`
        // borrow ends so they stay synchronized). A broken pipe (ffmpeg died)
        // auto-stops + drops the recorder. This runs AFTER the emulator has
        // fully produced the frame, so it cannot perturb the emulation or the
        // per-frame output.
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        {
            if fx.breakpoint_hit.is_some() {
                // Part of a frame: its sound waits, and is recorded with the
                // picture when the frame is finished. Also with no recorder yet:
                // one started at the stop gets that picture, and so its sound.
                self.av_split_audio
                    .extend_from_slice(&self.audio_buf[..av_audio_n]);
            } else if !rewinding {
                // The waiting part first, also when the rest of the frame was too
                // short for a sample of its own.
                let first = core::mem::take(&mut self.av_split_audio);
                self.av_capture_audio(&first);
                self.av_split_audio = first;
                self.av_split_audio.clear();
                let audio = core::mem::take(&mut self.audio_buf);
                self.av_capture_audio(&audio[..av_audio_n]);
                self.audio_buf = audio;
            } else if let Some(rec) = self.av_recorder.as_mut() {
                // v3.8.2 (S4.7) — a rewind step is a picture without sound.
                if let Err(e) = rec.push_silent_frame() {
                    self.end_av_recording(Some(e.to_string()));
                }
            }
            if fx.breakpoint_hit.is_none() {
                self.av_capture_video();
            }
        }
        fx
    }

    /// v2.1.2 F2.1 — produce one frame of a Vs. `DualSystem` cabinet.
    ///
    /// Steps both cross-wired consoles (`VsDualSystem::run_frame`), harvests the
    /// MAIN framebuffer into [`Self::present_fb`] and the SUB framebuffer into
    /// [`Self::present_fb_sub`] (the present path composes them per the configured
    /// layout without holding the emu lock), and pushes the MAIN console's audio
    /// to the sink. The SUB console's audio is drained and discarded so its APU
    /// sample buffer cannot grow without bound. This path deliberately omits the
    /// single-`Nes` machinery (TAS / breakpoints / HD-pack / A/V record), which is
    /// scoped out in dual mode (ADR 0032).
    ///
    /// v3.1.0 (`T-PS-dual-runahead`, the ADR's 2026-10-07 amendment) — rewind
    /// and run-ahead work here too, on the whole cabinet. With the rewind key
    /// held, the cabinet steps back one frame through its own ring
    /// ([`rustynes_core::VsDualSystem::rewind_step_back`]) and presents both
    /// restored screens; no audio is pushed, as on the single path. With
    /// run-ahead on (native only, as on the single path), the cabinet runs
    /// the persistent frame plus `n` frames ahead
    /// ([`crate::runahead::RunAhead::run_cabinet_ahead`]), presents the
    /// visible frame's two screens and main audio, and rolls back.
    ///
    /// v2.9.7 "Tandem" — no longer native-only: the wasm-winit frontend runs a
    /// cabinet too. The only platform difference is the audio sink: native
    /// pushes to the `cpal` sink in `sinks`, wasm to the Web Audio ring, the
    /// same split the single-console path makes.
    // `sinks` carries the native audio sink; on wasm the audio goes to the
    // thread-local Web Audio ring instead, as on the single-console path.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(unused_variables, clippy::needless_pass_by_ref_mut)
    )]
    fn produce_dual_frame(&mut self, inputs: &FrameInputs, sinks: &mut FrameSinks<'_>) {
        // Resolved before `dual` is borrowed; 0 = a plain frame.
        #[cfg(not(target_arch = "wasm32"))]
        let run_ahead_n = self.effective_run_ahead(inputs.run_ahead);
        // RetroAchievements hardcore never reaches a cabinet (RA is scoped out
        // of dual mode), and `App` folds it into `rewind_held` regardless.
        if inputs.rewind_held {
            let Some(dual) = self.dual.as_mut() else {
                return;
            };
            // A failed step (empty ring, rewind off) leaves the cabinet where
            // it is; the screens are re-presented either way.
            let _ = dual.rewind_step_back();
            self.present_fb.clear();
            self.present_fb.extend_from_slice(dual.main_framebuffer());
            self.present_fb_sub.clear();
            self.present_fb_sub
                .extend_from_slice(dual.sub_framebuffer());
            return;
        }
        // v2.5.0 / F2.1 — Vs. System coin latch: a coin-insert holds the acceptor
        // for a few frames, then auto-clears (uniform with the single path).
        let clear_coin = self.vs_coin_frames > 0 && {
            self.vs_coin_frames -= 1;
            self.vs_coin_frames == 0
        };
        // v3.1.0 — the CPU overclock and the sprite-limit option reach BOTH
        // consoles, as `produce_frame` applies them to the one. The cabinet
        // locksteps its consoles by CPU cycle count (`VsDualSystem::run_frame`),
        // so the same multiplier on both keeps that gap meaningful. No movie
        // or netplay session runs on a cabinet (ADR 0032), so the single
        // path's movie-idle condition has no counterpart here.
        let want_cpu = self.cpu_overclock.max(1);
        let want_sprites = self.disable_sprite_limit;
        let Some(dual) = self.dual.as_mut() else {
            return;
        };
        let apply = |nes: &mut rustynes_core::Nes| {
            if nes.cpu_overclock() != want_cpu {
                nes.set_cpu_overclock(want_cpu);
            }
            if nes.sprite_limit_disabled() != want_sprites {
                nes.set_sprite_limit_disabled(want_sprites);
            }
        };
        apply(dual.main_mut());
        apply(dual.sub_mut());
        if clear_coin {
            dual.clear_coin();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let ran_ahead = run_ahead_n > 0 && {
            self.runahead.run_cabinet_ahead(dual, run_ahead_n);
            true
        };
        #[cfg(target_arch = "wasm32")]
        let ran_ahead = false;
        if !ran_ahead {
            dual.run_frame();
        }
        self.present_fb.clear();
        self.present_fb.extend_from_slice(dual.main_framebuffer());
        self.present_fb_sub.clear();
        self.present_fb_sub
            .extend_from_slice(dual.sub_framebuffer());
        // Push the MAIN console's audio; the frontend presents one audio stream.
        // Under run-ahead this is the visible frame's audio, harvested before
        // the rollback below, exactly as the single path does.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let n = Self::take_audio(dual.main_mut(), &mut self.audio_buf);
            if let Some(audio) = sinks.audio.as_mut() {
                audio.push_samples(&self.audio_buf[..n]);
            }
        }
        // The browser plays the MAIN console through the Web Audio ring, the
        // sink the single-console wasm path feeds.
        #[cfg(target_arch = "wasm32")]
        {
            let n = Self::take_audio(dual.main_mut(), &mut self.audio_buf);
            crate::wasm_audio::push_samples(&self.audio_buf[..n]);
        }
        // Bound the SUB console's APU buffer even though its audio is not played:
        // drain it into the reusable `audio_buf` scratch (never a fresh `Vec`).
        Self::take_audio(dual.sub_mut(), &mut self.audio_buf);
        #[cfg(not(target_arch = "wasm32"))]
        if ran_ahead {
            self.runahead.finish_cabinet(dual);
        }
    }

    /// v1.6.0 "Studio" Workstream G — feed this frame's produced framebuffer
    /// (`present_fb`, RGBA8 256x240) to the active A/V recorder, if any. A
    /// read-only copy of the already-produced output; on a broken video pipe
    /// (ffmpeg died / was killed) the recorder is dropped so emulation carries
    /// on untouched.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn av_capture_video(&mut self) {
        let Some(rec) = self.av_recorder.as_mut() else {
            return;
        };
        if let Err(e) = rec.push_video(&self.present_fb) {
            self.end_av_recording(Some(e.to_string()));
        }
    }

    /// v3.8.3 — the game was reset: the achievements start over, and have no use for the
    /// frames before it.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    pub fn forget_ra_frames(&mut self) {
        self.ra_frames.clear();
    }

    /// How many frames achievements have still to look at.
    #[cfg(all(test, feature = "retroachievements"))]
    pub const fn ra_frames_waiting(&self) -> usize {
        self.ra_frames.waiting()
    }

    /// v3.8.3 — the A/V recording ends here, because of `why` if a write failed. What was
    /// captured is kept for the app to finish ([`Self::take_ended_av_recording`]): until
    /// v3.8.3 a full disk threw a long take away, with a line on stderr.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn end_av_recording(&mut self, why: Option<String>) {
        if let Some(rec) = self.av_recorder.take() {
            if let Some(why) = &why {
                eprintln!("rustynes: A/V recording stopped: {why}");
            }
            self.av_ended.push((rec, why));
        }
    }

    /// v3.8.3 — the A/V recordings that ended by themselves, and why if a write failed.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    pub fn take_ended_av_recording(
        &mut self,
    ) -> Vec<(crate::av_record::AvRecorder, Option<String>)> {
        std::mem::take(&mut self.av_ended)
    }

    /// v1.6.0 "Studio" Workstream G — feed `samples`, a frame's drained audio
    /// (mono `f32`), to the active A/V recorder, if any: the SAME samples the audio
    /// sink gets, keeping A/V in sync. Read-only; a sidecar write failure drops the
    /// recorder.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn av_capture_audio(&mut self, samples: &[f32]) {
        let Some(rec) = self.av_recorder.as_mut() else {
            return;
        };
        if let Err(e) = rec.push_audio(samples) {
            self.end_av_recording(Some(e.to_string()));
        }
    }

    /// v1.0.0 — the pacing period after applying the emulation-speed factor:
    /// `frame_duration / speed`. 200% → half the period (2x frames/sec); 50%
    /// → double the period. The speed is clamped to a sane positive range so
    /// a degenerate value can't produce a zero / infinite period. At speed
    /// 1.0 this returns the console-rate `frame_duration` exactly.
    ///
    /// v3.4.0 — under RA hardcore a factor below 1.0 is paced as 1.0: RA
    /// forbids slowdown ("Slowdown and frame advance are disabled") but allows
    /// fast forward, so a factor above 1.0 is kept
    /// (`session_policy::hardcore::paced_speed`). This is the one place every
    /// pacing site reads the speed through, so the rule holds whichever
    /// route set the factor.
    #[must_use]
    pub fn effective_frame_duration(&self) -> Duration {
        let speed = crate::session_policy::hardcore::paced_speed(self.speed, self.hardcore);
        // Speed 1.0 returns the console-rate base EXACTLY (no float round-trip),
        // so the default pacing is bit-identical to the pre-v1.0.0 pacer.
        #[allow(clippy::float_cmp)] // 1.0 is the exact preset value.
        if speed == 1.0 {
            return self.frame_duration;
        }
        let speed = speed.clamp(0.05, 16.0);
        self.frame_duration.div_f32(speed)
    }

    /// Produce however many `frame_duration` slots have elapsed since
    /// `next` up to `now`, capped at [`MAX_CATCHUP_FRAMES`], and advance
    /// `next_frame_time`. Records perf samples per produced frame.
    pub fn produce_due_frames(
        &mut self,
        now: Instant,
        next: Instant,
        inputs: &FrameInputs,
        sinks: &mut FrameSinks<'_>,
    ) -> ProduceFx {
        // `mut` is only exercised on the RA-feature build.
        #[allow(unused_mut)]
        let mut fx = ProduceFx::default();
        // v3.4.0 — latch hardcore before the period is computed, so the very
        // first paced frame after hardcore takes effect is not slowed.
        self.hardcore = inputs.hardcore_blocked;
        // v1.0.0 — pace against the speed-scaled period (1.0 = console rate).
        let period = self.effective_frame_duration();
        // v1.5.0 "Lens" Workstream H2 — if the gap since the last scheduled
        // frame already exceeds the catch-up window, the system slipped on an
        // OS deschedule / UI stall rather than running behind cadence. Break
        // the produced/presented interval phase BEFORE the first
        // `record_produced` so the one-off stall gap is not logged as a frame
        // interval — otherwise a single transient stall dominates
        // `produced_max` and reads as sustained judder in the panel / perf log.
        // The MAX_CATCHUP_FRAMES cap below already bounds the snowball; this
        // only keeps the interval rings honest about steady-state cadence.
        let stall_threshold = period * MAX_CATCHUP_FRAMES;
        if now.saturating_duration_since(next) > stall_threshold {
            self.perf.break_phase();
        }
        let mut target = next;
        let mut produced = 0u32;
        while target <= now && produced < MAX_CATCHUP_FRAMES {
            let t0 = Instant::now();
            #[cfg(not(target_arch = "wasm32"))]
            if produced > 0 {
                // Before each and not the second alone: a movie that ends in between puts
                // in what is held, motion and all (v3.8.4).
                self.still_pointer(inputs);
            }
            fx.merge(self.produce_one_frame(inputs, sinks));
            self.perf.record_produce_cost(t0.elapsed());
            self.perf.record_produced(Instant::now());
            target += period;
            produced += 1;
            // A breakpoint stops the (partial) frame; don't run the rest of the
            // catch-up burst past it, or the core would advance beyond the stop
            // PC before the UI pauses (Copilot #41).
            if fx.break_stop().is_some() {
                break;
            }
        }
        // v2.8.0 Phase 0 — pacer anomaly counters.
        if produced >= 2 {
            self.perf.catchup_bursts += 1;
        }
        if target <= now {
            // Far behind — snap forward so we don't replay the catch-up
            // window indefinitely (the H2 phase-break at the top of this fn
            // already kept the stall gap out of the interval rings).
            self.perf.snap_forwards += 1;
            target = now + period;
        }
        self.next_frame_time = Some(target);
        fx
    }

    /// Measured wall-clock fps (derived from the produced-interval mean).
    #[must_use]
    pub fn current_fps(&self) -> f32 {
        let mean = self.perf.view_produced_mean_ms();
        if mean > 0.0 { 1000.0 / mean } else { 0.0 }
    }

    /// v2.9.9 (NF-16) — bind the FDS writable disk of the console being
    /// installed to its `.fds.sav`: `pristine` is the hash of the disk image as
    /// loaded (`None` for a cartridge or an NSF), the file is
    /// `<data_dir>/fds-saves/<pristine>.fds.sav`. Sets [`Self::fds_disk_sha256`]
    /// too, the game's save identity.
    ///
    /// Call at the install, AFTER [`Self::detach_battery`] wrote the outgoing
    /// disk: until v2.9.9 the load path set the key while the previous game
    /// was still running, so a flush in between would have written the old
    /// disk under the new game's name.
    ///
    /// The save itself is read once, by the loader: `App::build_fds_nes` says whether
    /// it may be written (`FdsBoot::keep_save`), and passes no `data_dir` here if not.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn bind_fds_save(
        &mut self,
        pristine: Option<[u8; 32]>,
        data_dir: Option<&std::path::Path>,
    ) {
        self.fds_disk_sha256 = pristine;
        self.fds_save = pristine.zip(data_dir).map(|(sha, dir)| FdsSave {
            path: dir
                .join("fds-saves")
                .join(format!("{}.fds.sav", crate::save_state::hex_sha256(&sha))),
            frames: 0,
            retry: false,
        });
    }

    /// v2.9.9 (NF-16) — the `.fds.sav` write that is due, if any, as a copy
    /// that can be written with the emulator lock released.
    ///
    /// Until v2.9.9 the disk was written whenever it was dirty, after every
    /// produced frame, with an `fsync` (`write_atomic`) under the emu lock --
    /// and a game writing a file dirties the disk on many consecutive frames,
    /// so a ~65 KiB-per-side copy and an `fsync` ran each frame while the
    /// emulation thread waited. Now, as the battery does (FE-01): without
    /// `force` the dirty check runs only every
    /// [`crate::battery_policy::CHECK_PERIOD_FRAMES`] calls (the battery's period),
    /// and the caller writes the copy with the lock dropped. `force` (a disk
    /// swap, the ROM going away, quit, a session start) checks now.
    ///
    /// The dirty latch is cleared when the copy is taken, so a write the game
    /// makes while the file is being written is caught by the next check; a
    /// failed write is retried at the next check ([`Self::fds_written`]).
    /// `None` when nothing is bound -- including for the rest of a sandboxed
    /// session, which is what keeps a movie's disk off the player's file.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn fds_due_write(&mut self, force: bool) -> Option<FdsWrite> {
        let (save, nes) = (self.fds_save.as_mut()?, self.nes.as_mut()?);
        if nes.disk_side_count() == 0 {
            return None;
        }
        if !force {
            save.frames += 1;
            if save.frames < crate::battery_policy::CHECK_PERIOD_FRAMES {
                return None;
            }
        }
        save.frames = 0;
        if let Some(why) = nes.take_disk_save_refusal() {
            eprintln!("rustynes: the last FDS disk write was not saved: {why}");
        }
        if !nes.disk_is_dirty() && !save.retry {
            return None;
        }
        let bytes = nes.disk_image_bytes();
        nes.clear_disk_dirty();
        Some(FdsWrite {
            path: save.path.clone(),
            bytes,
        })
    }

    /// v2.9.9 (NF-16) — record the outcome of a write taken by
    /// [`Self::fds_due_write`]: a failure is logged and retried at the next
    /// check, even though the disk's dirty latch was already cleared. v3.8.3: the first
    /// failure of a run has a message for the status bar, as
    /// [`Self::battery_written`] has.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn fds_written(
        &mut self,
        write: &FdsWrite,
        result: &std::io::Result<()>,
    ) -> Option<String> {
        let failed_before = self
            .fds_save
            .as_mut()
            .is_some_and(|save| std::mem::replace(&mut save.retry, result.is_err()));
        let e = result.as_ref().err()?;
        eprintln!(
            "rustynes: FDS disk save failed {}: {e}",
            write.path.display()
        );
        (!failed_before).then(|| crate::tf!(FdsNotSaved, e))
    }

    /// v2.9.9 (NF-16) — write the disk now, under the caller's lock, if it
    /// changed: the outgoing game's final write ([`Self::detach_battery`]) and
    /// the game's own progress before a session takes the console over
    /// ([`Self::flush_battery_now`]). One-off sites, so the lock-held `fsync`
    /// the periodic path avoids is acceptable here, as it is for the battery.
    ///
    /// `closing` when the game goes with this call. v3.8.2: its disk then ends here,
    /// perhaps with a write half done and the motor on (`T-FDS-REFUSAL-REPORT`), and
    /// that is told. A flush the game outlives says nothing: it may finish the write.
    #[cfg(not(target_arch = "wasm32"))]
    fn flush_fds_now(&mut self, closing: bool) -> std::io::Result<()> {
        if closing
            && self.fds_save.is_some()
            && let Some(why) = self.nes.as_mut().and_then(Nes::take_last_disk_save_refusal)
        {
            eprintln!("rustynes: the last FDS disk write was not saved: {why}");
        }
        let Some(write) = self.fds_due_write(true) else {
            return Ok(());
        };
        let result = write.write();
        let _told = self.fds_written(&write, &result);
        result
    }

    /// v3.8.3 — write what the game has saved and is not in its file yet, before the game
    /// goes. An error says why it could not be: then the console holds the only copy, and
    /// [`Self::detach_battery`] would let that go.
    ///
    /// # Errors
    ///
    /// The reason, for the player.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_save_now(&mut self) -> Result<(), String> {
        let battery = self.flush_battery(true);
        let disk = self.flush_fds_now(false);
        self.save_unwritten = battery.is_err() || disk.is_err();
        battery.and(disk).map_err(|e| e.to_string())
    }

    /// v2.7.3 (FE-01) — bind the just-installed cartridge's battery RAM to its
    /// `.sav`, loading the file first. Call AFTER [`Self::set_nes`] for a newly
    /// loaded ROM, and after [`Self::detach_battery`] released the previous one.
    /// A Vs. `DualSystem` cabinet is not persisted (it installs through
    /// [`Self::set_dual`], and the four `DualSystem` boards carry no battery).
    ///
    /// Returns the reason when an existing `.sav` could not be used (or, v3.8.3, the
    /// Datach's shared one: that session saves, but its own file only), so the
    /// caller can show it: that session's save is not written, and a player
    /// who only finds out from stderr loses progress without knowing why
    /// (review on #551).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn attach_battery(&mut self, data_dir: Option<&std::path::Path>) -> Option<String> {
        self.battery = None;
        self.save_let_go = None;
        let (Some(dir), Some(nes)) = (data_dir, self.nes.as_mut()) else {
            return None;
        };
        match crate::battery_save::BatterySave::attach(nes, dir) {
            Ok(Some(mut save)) => {
                eprintln!("rustynes: battery save -> {}", save.path().display());
                let trouble = save.take_trouble();
                if let Some(trouble) = &trouble {
                    eprintln!("rustynes: {trouble}");
                }
                self.battery = Some(save);
                trouble
            }
            Ok(None) => None,
            Err(e) => {
                eprintln!("rustynes: battery save not loaded, and will not be written: {e}");
                Some(format!(
                    "Battery save not loaded; this session will not save: {e}"
                ))
            }
        }
    }

    /// v2.7.3 (FE-01) — the periodic battery write that is due, if any, as a
    /// copy that can be written with the emulator lock released. Compares only
    /// every [`crate::battery_save::CHECK_PERIOD_FRAMES`] calls, or, with `now`, at this
    /// one. Report the outcome with [`Self::battery_written`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn battery_due_write(&mut self, now: bool) -> Option<crate::battery_save::BatteryWrite> {
        let (save, nes) = (self.battery.as_mut()?, self.nes.as_mut()?);
        save.due_write(nes, now)
    }

    /// v2.7.3 (FE-01) — record a write taken by [`Self::battery_due_write`].
    /// A failure is logged and retried at the next comparison. Returns a
    /// message for the status bar on the FIRST failure of a run, so a player
    /// whose disk is full learns of it once rather than never (stderr only)
    /// or every second (agy round 2 on #551).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn battery_written(
        &mut self,
        write: crate::battery_save::BatteryWrite,
        result: &std::io::Result<()>,
    ) -> Option<String> {
        let path = write.path().display().to_string();
        if let Err(e) = result {
            eprintln!("rustynes: battery save failed {path}: {e}");
        }
        let first = self
            .battery
            .as_mut()
            .is_some_and(|save| save.written(write));
        match result {
            Err(e) if first => Some(format!("Battery save failed ({e}); retrying")),
            _ => None,
        }
    }

    /// v2.9.0 — start a session whose save RAM is not the player's: a
    /// movie, `TAStudio`, or netplay. The session replaces the cartridge's
    /// battery RAM, and that RAM must not reach the `.sav`.
    ///
    /// A power-on movie and a netplay session start from CLEARED save RAM
    /// ([`rustynes_core::power_on_for_movie`]; netplay needs every peer to
    /// start equal, and each peer's own save would differ), and playing any
    /// movie loads the RAM the movie starts from. All of them change the live
    /// save RAM, and the periodic writer compares only "live vs last write",
    /// so the next comparison wrote the session's RAM -- zeros, for a power-on
    /// start -- over the player's save (Copilot and `CodeRabbit` on #561).
    ///
    /// So: write any pending change first (the game's own progress up to now
    /// is the player's), run `start`, and if it reports that the session
    /// began, stop persisting this cartridge. The `.sav` then keeps exactly
    /// what the game had written; reloading the ROM binds it again. If
    /// `start` reports failure (a movie for another ROM, a refused save
    /// state), the console is unchanged and saving continues.
    ///
    /// Returns what `start` returned, or false without calling it when the
    /// pending change could not be written ([`Self::save_is_unwritten`]): the
    /// session does not start, and saving goes on being tried. On wasm32 the same two steps drive the
    /// `IndexedDB` battery record (v2.9.7): the pending change is handed to the
    /// browser store, and the record is released.
    #[must_use = "the session may have been refused, to save the game"]
    pub fn start_sandboxed_session(&mut self, start: impl FnOnce(&mut Self) -> bool) -> bool {
        self.forget_script_input();
        // v3.8.0 (CodeRabbit on #783) — if the player's progress cannot be
        // written, the session would replace the only copy of it.
        if !self.flush_battery_now() {
            return false;
        }
        let before = self.before_session();
        let timeline = self.timeline();
        let began = start(self);
        if !began {
            self.history.came_back(timeline, self.timeline());
        }
        if began {
            // v3.8.2 — an edit still waiting for its frame was made to the game before,
            // and is not kept until after the session either. One to the ROM stays, to
            // be refused with its reason.
            self.debug_pokes
                .retain(|p| matches!(p, DebugPoke::Rom { .. } | DebugPoke::RomReset));
            self.release_battery_for_session(before);
        }
        began
    }

    /// v3.8.2 — what a session that is about to start will take from the game: see
    /// [`BeforeSession`]. Changes nothing, for the session may yet be refused.
    /// Taken after the save was written ([`Self::flush_battery_now`]) and before the
    /// console becomes the session's.
    // `const` and without `&mut` only in the browser, which has no disk to keep.
    #[allow(
        clippy::missing_const_for_fn,
        clippy::needless_pass_by_ref_mut,
        clippy::unused_self
    )]
    #[must_use = "to be handed to `release_battery_for_session`"]
    pub fn before_session(&mut self) -> BeforeSession {
        self.forget_script_input();
        #[cfg(not(target_arch = "wasm32"))]
        if self.fds_save.is_some()
            && let Some(nes) = self.nes.as_mut()
        {
            return BeforeSession::of(nes);
        }
        BeforeSession::default()
    }

    /// v2.9.0 — write the battery RAM now if it changed. The first half of
    /// [`Self::start_sandboxed_session`], for a session whose start happens
    /// somewhere else: netplay's power-on happens inside the netplay tick once
    /// the handshake completes, so the app calls this on every connecting tick
    /// (no emulation runs then, so only the first call can find a change).
    ///
    /// v2.9.7 "Tandem" — on wasm32 this hands the change to the `IndexedDB`
    /// store (asynchronously; the bytes are copied now, so the session that
    /// follows cannot change what is written).
    ///
    /// Returns whether the save is safe: written, or nothing to write.
    #[must_use = "false means the save is only in memory"]
    pub fn flush_battery_now(&mut self) -> bool {
        // v2.9.9 (NF-16) — the FDS disk is the game's save too.
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.write_save_now();
        #[cfg(target_arch = "wasm32")]
        for write in self.web_battery_due(true) {
            crate::wasm_idb::spawn_battery_write(write);
        }
        !self.save_unwritten
    }

    /// v3.8.0 — the last [`Self::flush_battery_now`] could not write the
    /// game's save, so the session asked for did not start.
    #[must_use]
    pub const fn save_is_unwritten(&self) -> bool {
        self.save_unwritten
    }

    /// v3.8.2 — whether the last produce ended inside a frame, at a breakpoint.
    #[must_use]
    pub const fn stopped_in_a_frame(&self) -> bool {
        self.split_frame.is_some()
    }

    /// The machine leaves the frame a breakpoint split (a reset, a loaded state,
    /// another game): what comes next is no rest of it.
    // `const` only in a build without `av-record`.
    #[allow(clippy::missing_const_for_fn)]
    pub(crate) fn leave_split_frame(&mut self) {
        self.split_frame = None;
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        self.av_split_audio.clear();
    }

    /// v3.8.3 — a seek of a movie ran the machine without a capture, so its tiles are not
    /// those an HD pack's inputs were captured with: the next redraw reads both anew. (A
    /// loaded state leaves the tiles as they were, and the capture with them.)
    // `const` and `self` only in a build without `hd-pack`.
    #[allow(
        clippy::missing_const_for_fn,
        clippy::needless_pass_by_ref_mut,
        clippy::unused_self
    )]
    pub(crate) fn seeked(&mut self) {
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        {
            self.hd_seen.captured = false;
        }
    }

    /// v3.8.0 — how many consoles have been installed or closed.
    #[must_use]
    pub const fn installs(&self) -> u32 {
        self.installs
    }

    /// v3.8.0 (`T-GHOST-RACE`) — start a ghost race. The game's save is written
    /// first, and then left alone: the run starts from cleared save RAM.
    ///
    /// # Errors
    ///
    /// Why it did not start. The game, its save and a race already running are
    /// then as they were.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start_race(&mut self, setup: crate::race::RaceSetup) -> Result<(), String> {
        if let Some(why) = self.race_start_refusal() {
            return Err(why.to_string());
        }
        self.begin_race(crate::race::Prepared::new(std::sync::Arc::new(setup))?)
    }

    /// v3.8.2 — [`Self::start_race`] for one that is ready. The app gets it ready before
    /// it takes the emulator lock.
    ///
    /// # Errors
    ///
    /// As [`Self::start_race`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn begin_race(&mut self, race: crate::race::Prepared) -> Result<(), String> {
        if let Some(why) = self.race_start_refusal() {
            return Err(why.to_string());
        }
        let mut result = Err(SAVE_UNWRITTEN.to_string());
        let began = self.start_sandboxed_session(|emu| {
            emu.sync_idle_player_options();
            result = match emu.nes.as_mut() {
                Some(nes) => {
                    let begun = emu.race.begin(nes, &mut emu.movie, race);
                    // From its first frame, not from the next turn that looks at the log.
                    emu.race.measure(emu.race_perf.is_some());
                    begun
                }
                None => Err("no cartridge game is loaded".to_string()),
            };
            result.is_ok()
        });
        debug_assert_eq!(began, result.is_ok());
        result
    }

    /// v3.8.2 — whether `race` would begin once the recording under way is ended: all that
    /// [`Self::begin_race`] can refuse, asked while the recording can still go on.
    ///
    /// # Errors
    ///
    /// Why it would not. Nothing has been ended.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn race_may_end_recording(&mut self, race: &crate::race::Prepared) -> Result<(), String> {
        if let Some(why) = self.why_no_race(true) {
            return Err(why.to_string());
        }
        let nes = self.nes.as_ref().ok_or("no cartridge game is loaded")?;
        race.fits(nes)?;
        if self.flush_battery_now() {
            Ok(())
        } else {
            Err(SAVE_UNWRITTEN.to_string())
        }
    }

    /// v3.8.0 — why no race may start on this console now, or `None`: something
    /// else owns its timeline. A race under way does not count, because another
    /// one takes its place.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn race_start_refusal(&self) -> Option<&'static str> {
        self.why_no_race(false)
    }

    /// [`Self::race_start_refusal`]; `over_recording`: a recording under way would be ended
    /// for the race, and is no reason.
    #[cfg(not(target_arch = "wasm32"))]
    fn why_no_race(&self, over_recording: bool) -> Option<&'static str> {
        use crate::movie_ui::MovieMode;
        if self.tas_session_active {
            // A project seeks, edits and loads branches on this console, from
            // its panel and from Lua. Its own start asks `recording_refusal`.
            return Some("close TAStudio before racing");
        }
        match self.movie.mode() {
            MovieMode::Playing => Some("stop the movie before racing"),
            MovieMode::Recording if !self.race.is_active() && !over_recording => {
                Some("stop the recording before racing")
            }
            MovieMode::Recording | MovieMode::Idle => self
                .has_rom_edits()
                .then_some(SESSION_REFUSED_FOR_ROM_EDITS),
        }
    }

    /// v2.9.0 — stop persisting the cartridge's battery RAM for the rest of
    /// this ROM session, WITHOUT writing it: the live RAM now belongs to a
    /// session. The second half of [`Self::start_sandboxed_session`]. `before` is
    /// from [`Self::before_session`], as this session began: handed over and not
    /// kept, so that nothing of an attempt that was refused can be put back later.
    // In the browser there is nothing in it.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(unused_variables, clippy::needless_pass_by_value)
    )]
    pub fn release_battery_for_session(&mut self, before: BeforeSession) {
        // v2.9.9 (NF-16) — and the FDS disk's `.fds.sav`, which v2.9.0 missed:
        // a movie replayed on a disk game wrote the movie's saves over the
        // player's file. `fds_disk_sha256` stays: it is the save identity.
        #[cfg(not(target_arch = "wasm32"))]
        let released = {
            let battery = self.battery.take();
            // Without the snapshot the disk cannot be given back, and only a load
            // does it.
            let bound = self.fds_save.take();
            let released = battery.is_some() || bound.is_some();
            if released {
                if bound.is_some()
                    && let Some(why) = before.lost
                {
                    eprintln!("rustynes: the last FDS disk write was not saved: {why}");
                }
                let disk = bound.zip(before.disk);
                self.save_let_go = Some(SaveLetGo { battery, disk });
            }
            released
        };
        // v2.9.7 — the browser record likewise. A read still in flight is
        // discarded when it lands, so it cannot overwrite the session's RAM.
        #[cfg(target_arch = "wasm32")]
        let released = self.web_battery.release();
        if released {
            #[cfg(not(target_arch = "wasm32"))]
            let note = "rustynes: battery saving paused for this session (movie, TAStudio \
                        or netplay); once it has ended, Power Cycle or reload the ROM to resume";
            #[cfg(not(target_arch = "wasm32"))]
            eprintln!("{note}");
            // A browser's netplay loads the game again by itself when it ends.
            #[cfg(target_arch = "wasm32")]
            let note = "rustynes: battery saving paused for this session; it resumes by itself \
                        after netplay, and after a movie with Power Cycle or when the game is \
                        loaded again";
            #[cfg(target_arch = "wasm32")]
            crate::wasm_io::log(note);
        }
    }

    /// v3.8.2 — whether a session still has the console: a movie, a race,
    /// `TAStudio`, or, as the caller says, netplay.
    const fn session_has_console(&self, netplay: bool) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let racing = self.race.is_active();
        #[cfg(target_arch = "wasm32")]
        let racing = false;
        let movie = self.movie.is_playing() || self.movie.is_recording();
        netplay || racing || movie || self.tas_session_active
    }

    /// v3.8.2 — power-cycle the console, and give the game its own save back if
    /// a session that has ended left it with another's
    /// ([`Self::saving_is_off`]). Returns whether it did, so saving is on again.
    ///
    /// # Why here, and nowhere sooner
    ///
    /// When a movie ends, the game runs on in the movie's progress: its work RAM
    /// holds the movie's score, items and place. Binding the player's file at
    /// that moment, even with the player's bytes put back into the save RAM,
    /// would have the game's next save write that progress over the player's
    /// own. A soft reset is no cure, since work RAM outlives it. Only a console
    /// that starts from nothing holds nothing of the movie, which until v3.8.2
    /// meant loading the game again. A power cycle is the same start, so it may
    /// do the same: the save RAM as it was written when the session began, the
    /// disk as it was then, and the rewind buffer emptied, because a step back
    /// into the movie would bring its save RAM with it.
    ///
    /// A cabinet has no save (`Self::attach_battery`), and nothing here.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn power_cycle_console(&mut self, netplay: bool) -> bool {
        let taken = if self.session_has_console(netplay) {
            None
        } else {
            self.save_let_go.take()
        };
        let Some(nes) = self.nes.as_mut() else {
            return false;
        };
        let Some(SaveLetGo { battery, disk }) = taken else {
            nes.power_cycle();
            return false;
        };
        // The disk, first: a power cycle leaves it in the drive as it is.
        let had_disk = nes.disk_side_count() != 0;
        let disk_back = match &disk {
            Some((_, before)) => nes.restore(before).is_ok(),
            None => !had_disk,
        };
        if disk_back {
            // The file has had it since the session began, or `retry` says that it has not.
            nes.clear_disk_dirty();
        }
        nes.power_cycle();
        // The battery, second: a power cycle keeps the RAM it finds.
        let ram_back = battery
            .as_ref()
            .is_none_or(|save| nes.load_save_data(save.baseline()));
        if !(disk_back && ram_back) {
            // Neither can fail for this console's own bytes. If one does, the
            // save stays let go and the status bar goes on saying so.
            self.save_let_go = Some(SaveLetGo { battery, disk });
            return false;
        }
        nes.clear_save_data_dirty();
        nes.rewind_clear();
        self.battery = battery;
        self.fds_save = disk.map(|(save, _)| save);
        true
    }

    /// v3.8.2 — [`Self::power_cycle_console`] in the browser, where the save is
    /// read back from its record as after a load: returns the ROM hash to read
    /// when there is one, and production waits until
    /// [`Self::restore_web_battery`] delivers it.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn web_power_cycle_console(&mut self, netplay: bool) -> Option<[u8; 32]> {
        let back = self.web_saving_is_off() && !self.session_has_console(netplay);
        let nes = self.nes.as_mut()?;
        nes.power_cycle();
        if !back {
            return None;
        }
        // The cycle kept the session's save RAM. With no record in the store
        // the game starts as one never saved to, as a load has it.
        nes.clear_save_data();
        nes.rewind_clear();
        self.web_battery.begin(nes)
    }

    /// v3.8.0 — nothing the game saves is being kept, until it is loaded again (or,
    /// v3.8.2, power-cycled once the session is over): a session (a movie, `TAStudio`, netplay, a race) took its save RAM. It
    /// outlasts the session, as a movie that has played to its end leaves its own
    /// save RAM behind. The status bar says so for as long as it holds.
    // Not const in the browser, so not here either.
    #[allow(clippy::missing_const_for_fn)]
    #[must_use]
    pub fn saving_is_off(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.save_let_go.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.web_saving_is_off()
        }
    }

    /// v3.8.0 — [`Self::saving_is_off`] in the browser, read off the record and not
    /// remembered beside it: a cartridge that has a save, and no record bound or on
    /// its way. So it agrees with `App::netplay_holds_save` by itself: a netplay
    /// session sets that on a cartridge with a save once it has let the record go,
    /// and both end with the next console. The two are not one, since this is true
    /// after a movie too, where leaving the lobby must not load the game again. It
    /// is true as well when the record could not be read, as nothing is stored then.
    #[cfg(any(target_arch = "wasm32", test))]
    fn web_saving_is_off(&self) -> bool {
        self.nes
            .as_ref()
            .is_some_and(crate::battery_policy::persists)
            && !self.web_battery.is_armed()
            && !self.web_battery.is_pending()
    }

    /// v2.7.3 (FE-01) — write the battery RAM now if it changed, under the
    /// caller's lock. Used by [`Self::detach_battery`], where the write must
    /// land before the `Nes` it copies from is replaced, and by
    /// [`Self::start_sandboxed_session`], before a movie replaces it.
    #[cfg(not(target_arch = "wasm32"))]
    fn flush_battery(&mut self, force: bool) -> std::io::Result<()> {
        let (Some(save), Some(nes)) = (self.battery.as_mut(), self.nes.as_mut()) else {
            return Ok(());
        };
        save.flush(nes, force).map(|_| ()).inspect_err(|e| {
            eprintln!(
                "rustynes: battery save failed {}: {e}",
                save.path().display()
            );
        })
    }

    /// v2.7.3 (FE-01) — final write for the outgoing cartridge, then unbind it.
    /// Call BEFORE a new ROM replaces the `Nes`, on close, and on exit. What cannot be
    /// written is gone after this: the app asks [`Self::write_save_now`] first.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn detach_battery(&mut self) {
        // (Each has said on stderr what went wrong.)
        let _told = self.flush_battery(true);
        self.battery = None;
        // v2.9.9 (NF-16) — the outgoing FDS disk's final write. The periodic
        // check is throttled, so up to a second of writes can be pending.
        let _told = self.flush_fds_now(true);
        self.fds_save = None;
    }

    /// v2.9.7 "Tandem" — bind the just-installed cartridge's battery RAM to
    /// its browser record. Returns the ROM hash to read when the cartridge
    /// persists; production is then gated until
    /// [`Self::restore_web_battery`] delivers the read. `None` for a cartridge
    /// without a battery, for a Vs. `DualSystem` cabinet (its four boards
    /// carry none), and before any ROM.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn begin_web_battery(&mut self) -> Option<[u8; 32]> {
        if let Some(nes) = self.nes.as_ref() {
            self.web_battery.begin(nes)
        } else {
            // Only the binding ends (v3.8.3). A new state machine here would forget
            // the last save of the game before the cabinet, which the browser may
            // not have stored yet.
            self.web_battery.release();
            None
        }
    }

    /// v2.9.7 "Tandem" — deliver the outcome of reading `sha`'s browser
    /// record (see [`crate::web_battery::WebBattery::restore`]). Returns whether the game
    /// goes on from this read (v3.8.3: not one that another was faster than, whose finding
    /// about the two stores must then not count either), and a status-bar message when a record exists but could not be used, so the
    /// player learns this session will not save rather than finding out later.
    #[cfg(any(target_arch = "wasm32", test))]
    #[must_use]
    pub fn restore_web_battery(
        &mut self,
        sha: [u8; 32],
        records: crate::web_battery::Records,
    ) -> (bool, Option<String>) {
        use crate::web_battery::Restored;
        let Some(nes) = self.nes.as_mut() else {
            return (false, None);
        };
        match self.web_battery.restore(nes, sha, records) {
            Restored::Refused(e) => (
                false,
                Some(format!(
                    "Battery save not loaded; this session will not save: {e}"
                )),
            ),
            Restored::Loaded | Restored::Empty => (true, self.web_battery.take_trouble()),
            Restored::Stale => (false, None),
        }
    }

    /// v2.9.7 "Tandem" — the browser battery write that is due, if any (the
    /// shared period and dirty rule; forced writes for page hide and ROM
    /// switch). Store it, then report with [`Self::web_battery_written`].
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn web_battery_due(&mut self, force: bool) -> Vec<crate::web_battery::WebBatteryWrite> {
        let Some(nes) = self.nes.as_mut() else {
            return Vec::new();
        };
        self.web_battery.due(nes, force)
    }

    /// v3.8.0 — a game's last save to write again, when the browser refused it
    /// after the game had gone or a session had taken its save RAM
    /// ([`crate::web_battery::WebBattery::retry`]).
    #[cfg(target_arch = "wasm32")]
    pub fn web_battery_retry(&mut self, force: bool) -> Vec<crate::web_battery::WebBatteryWrite> {
        self.web_battery.retry(force)
    }

    /// v3.8.3 — every save of an earlier game that the browser has not stored, at
    /// once ([`crate::web_battery::WebBattery::retry_all`]).
    #[cfg(target_arch = "wasm32")]
    pub fn web_battery_retry_all(&mut self) -> Vec<crate::web_battery::WebBatteryWrite> {
        self.web_battery.retry_all()
    }

    /// v3.8.0 — whether the browser holds the save as it is now
    /// ([`crate::web_battery::WebBattery::is_stored`]): a netplay session may
    /// not clear it before.
    #[cfg(any(target_arch = "wasm32", test))]
    #[must_use]
    pub fn web_save_is_stored(&self) -> bool {
        self.nes
            .as_ref()
            .is_none_or(|nes| self.web_battery.is_stored(nes))
    }

    /// v2.9.7 "Tandem" — record a finished browser battery write. Returns a
    /// status-bar message on the first failure of a run (a full quota is
    /// shown once, not every second).
    #[cfg(any(target_arch = "wasm32", test))]
    #[must_use]
    pub fn web_battery_written(
        &mut self,
        write: crate::web_battery::WebBatteryWrite,
        ok: bool,
    ) -> Option<String> {
        // True of a game that is gone too ([`Self::web_battery_retry`]).
        self.web_battery
            .written(write, ok)
            .then(|| "Battery save failed (browser storage); retrying".to_string())
    }

    /// v2.9.7 "Tandem" — the final browser battery write for the outgoing
    /// cartridge, then unbind. Call before a new ROM replaces the `Nes`.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn detach_web_battery(&mut self) -> Vec<crate::web_battery::WebBatteryWrite> {
        self.web_battery.detach(self.nes.as_mut())
    }
}

impl Default for EmuCore {
    fn default() -> Self {
        Self::new()
    }
}

/// v2.7.0 — advance the `RetroAchievements` session by one tick. On a produced (non-rewind) frame it runs `do_frame`; otherwise it `idle`s. A
/// `Reset` event resets the emulator.
#[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
pub(crate) fn drive_ra(
    nes: Option<&mut Nes>,
    ra: &mut rustynes_ra::RaSession,
    produced_frame: bool,
) {
    match nes {
        Some(nes) => {
            let reset = if produced_frame {
                ra.do_frame(&mut |a| nes.cpu_bus_peek(a))
            } else {
                ra.idle(&mut |a| nes.cpu_bus_peek(a))
            };
            if reset {
                nes.reset();
                ra.reset(&mut |a| nes.cpu_bus_peek(a));
            }
        }
        None => {
            let _ = ra.idle(&mut |_| 0);
        }
    }
    ra.refresh_views();
    ra.expire_toasts();
}

/// v3.8.3 — [`drive_ra`] for a game that runs on the emulation thread: evaluate each frame
/// it has finished since the last call, in order and on the memory the frame left, or
/// `idle` if there is none.
#[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
pub(crate) fn drive_ra_frames(core: &mut EmuCore, ra: &mut rustynes_ra::RaSession) {
    let any = core.nes.as_mut().is_some_and(|nes| {
        core.ra_frames.each(nes, |nes, read| {
            let reset = ra.do_frame(&mut |a| read(nes, a));
            if reset {
                nes.reset();
                ra.reset(&mut |a| nes.cpu_bus_peek(a));
            }
            reset
        })
    });
    if any {
        ra.refresh_views();
        ra.expire_toasts();
    } else {
        drive_ra(core.nes.as_mut(), ra, false);
    }
    core.ra_frames.want(ra.game_loaded);
}

/// Apply the player's configured console options to `nes` (only those that
/// differ, so an unchanged frame writes nothing): the CPU overclock (`cpu`,
/// clamped to 1), the sprite limit, and the per-game coherent mid-line copy
/// correction (`corrections`, already folded with the ROM's default). Shared
/// by the top of every idle frame and [`EmuCore::sync_idle_player_options`].
fn apply_player_options(nes: &mut Nes, cpu: u8, sprites_unlimited: bool, corrections: bool) {
    let cpu = cpu.max(1);
    if nes.cpu_overclock() != cpu {
        nes.set_cpu_overclock(cpu);
    }
    if nes.sprite_limit_disabled() != sprites_unlimited {
        nes.set_sprite_limit_disabled(sprites_unlimited);
    }
    if nes.coherent_midline_copy() != corrections {
        nes.set_coherent_midline_copy(corrections);
    }
}

#[cfg(test)]
#[allow(clippy::suboptimal_flops)] // readability over FMA in assertions.
pub(crate) mod tests {
    use super::*;

    /// v3.2.0: `try_lock` is `None` only while another thread holds the core;
    /// a poisoned lock is recovered as `lock` recovers it. Treating poison as
    /// "held" made the netplay tick skip every frame forever after one panic.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn try_lock_recovers_a_poisoned_core_and_refuses_only_a_held_one() {
        let handle = EmuHandle::new(EmuCore::new());
        assert!(handle.try_lock().is_some(), "free: taken");

        let held = handle.lock();
        let other = handle.clone();
        let busy = std::thread::spawn(move || other.try_lock().is_none())
            .join()
            .unwrap();
        assert!(busy, "held by another thread: None");
        drop(held);

        let poisoner = handle.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poisoner.lock();
            panic!("poison the core lock");
        })
        .join();
        assert!(handle.inner.is_poisoned(), "fixture: the lock is poisoned");
        assert!(handle.try_lock().is_some(), "poisoned: recovered, not None");
    }

    /// The emulation thread's hand-over with the collision forced (v3.8.2,
    /// `T-TOOLS-PUBLIC-HARNESSES`). Each round holds the lock until the other
    /// thread is known to wait for it, lets go, and takes it back at once, as
    /// the thread does between two frames: only `let_waiters_in` decides who is
    /// first. The test in `emu_thread.rs` that runs the real loop samples it at
    /// random moments; this one needs no moment to be lucky.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_waiter_gets_the_lock_before_it_is_taken_back() {
        const ROUNDS: u32 = 40;
        let emu = EmuHandle::new(EmuCore::new());
        let mut first = 0;
        for _ in 0..ROUNDS {
            let held = emu.lock();
            let had_it = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let waiter = {
                let (emu, had_it) = (emu.clone(), had_it.clone());
                std::thread::spawn(move || {
                    let _guard = emu.lock();
                    had_it.store(true, Ordering::Release);
                })
            };
            while !emu.is_awaited() {
                std::thread::yield_now();
            }
            drop(held);
            emu.let_waiters_in();
            let back = emu.lock();
            first += u32::from(had_it.load(Ordering::Acquire));
            drop(back);
            waiter.join().expect("the waiter ran");
        }
        // Not every round: the hand-over gives up after 5 ms, and a loaded machine
        // may leave a woken thread standing longer. Without it the lock goes back
        // to the thread that has just let go nearly every time.
        assert!(
            first >= ROUNDS / 2,
            "the waiter was first in {first} of {ROUNDS} rounds"
        );
    }

    /// The shared cost model divides the measured cost over `running + 1`
    /// frames: depth 0 is one frame, depth 2 is three.
    #[test]
    fn per_frame_cost_divides_over_running_plus_one() {
        assert!((per_frame_cost(9.0, 0) - 9.0).abs() < 1e-12);
        assert!((per_frame_cost(9.0, 2) - 3.0).abs() < 1e-12);
        assert!((per_frame_cost(12.0, 3) - 3.0).abs() < 1e-12);
    }

    // ---- v2.3.3 F21: the run-ahead budget throttle state machine ----------
    //
    // It had no tests at all, through an all-or-nothing implementation and a
    // step-down rewrite. Raised in review on PR #368, and the gap is why an
    // oscillation regression reached a capture run rather than a test: the
    // aggregate hold-duration metrics cannot see a toggle, so nothing but a
    // direct assertion on this state machine would have caught it.
    //
    // `EmuCore` is expensive to build, so these drive the throttle fields
    // directly through the same predicates production uses.

    /// A budget-sized fixture: 16.639 ms NTSC frame. Callers pass a sample count
    /// above `THROTTLE_MIN_SAMPLES` so the minimum-to-report guard does not
    /// swallow the call.
    #[cfg(not(target_arch = "wasm32"))]
    fn throttle_fixture() -> EmuCore {
        let mut c = EmuCore::new();
        c.frame_duration = std::time::Duration::from_secs_f32(16.639 / 1000.0);
        c
    }

    /// A race runs at depth 0 whatever is configured, so frames that cost two
    /// budgets say nothing about run-ahead, and the game after it keeps its depth.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_race_does_not_train_the_throttle() {
        let mut core = crate::race::waiting();
        for _ in 0..3 * crate::perf::WINDOW {
            core.update_runahead_throttle(33.0, crate::perf::WINDOW, 2);
        }
        assert_eq!(core.runahead_throttle_steps, 0);
        core.race_end();
        for _ in 1..crate::perf::WINDOW {
            core.update_runahead_throttle(33.0, crate::perf::WINDOW, 2);
        }
        assert_eq!(
            core.runahead_throttle_steps, 0,
            "its frames are still counted"
        );
        core.update_runahead_throttle(33.0, crate::perf::WINDOW, 2);
        assert_ne!(core.runahead_throttle_steps, 0, "play still does");
    }

    /// v2.3.3 F27 — the regression test for the defect itself, stated in the
    /// terms the bug was actually in: a transition may not be decided on a
    /// median that predates the previous transition.
    ///
    /// This reproduces the sequence the F26 per-evaluation log captured live.
    /// At two throttle steps (depth 0) a cost of 4.994 ms predicts 9.988 ms one
    /// depth up, under the 11.647 ms band, so it releases to depth 1. The ring
    /// cannot have noticed yet — the very next produced frame still reports the
    /// same 4.994 ms median — and the old gate let that stale value drive a
    /// second release straight to depth 2, which is half of the observed
    /// oscillation. Exactly one transition may come out of one median.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_will_not_act_twice_on_one_median() {
        let mut c = throttle_fixture();
        c.runahead_throttle_steps = 2;
        c.runahead_throttled = true;
        // The depth-0 cost, fed for a whole window and then some. The first
        // evaluation releases; every later one sees an unchanged median and must
        // decline, however long it is offered.
        for _ in 0..(crate::perf::WINDOW * 2) {
            c.update_runahead_throttle(4.994, 200, 2);
        }
        assert_eq!(
            c.runahead_releases, 2,
            "two windows of an unchanged median may release at most once per window"
        );
        assert_eq!(c.runahead_throttle_steps, 0);
    }

    /// v2.3.3 F28 — the cascade converges to the depth that FITS, not to zero.
    ///
    /// This is the test that makes the arm worth having. At depth 3 a cost of
    /// 17.2 ms exceeds the 12.48 ms engage band at every depth, so a gate that
    /// merely engaged on less evidence would walk 3 -> 2 -> 1 -> 0 and throw the
    /// whole feature away. The cascade stops where the PREDICTED cost fits:
    /// per-frame is 17.2/4 = 4.3 ms, so depth 2 predicts 12.9 (over), depth 1
    /// predicts 8.6 (under) -- it stops at 1, in one evaluation.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn predict_cascade_stops_at_the_depth_that_fits() {
        let mut c = throttle_fixture();
        c.update_runahead_throttle(17.2, 200, 3);
        assert_eq!(
            c.effective_run_ahead(3),
            1,
            "must land on the depth the prediction fits, not 0"
        );
        assert_eq!(c.runahead_throttle_steps, 2, "3 -> 1 is two steps");
    }

    /// A cascade must never overshoot past zero or wrap the step counter.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn predict_cascade_bottoms_out_at_zero() {
        let mut c = throttle_fixture();
        // Absurdly over budget at every depth: per-frame alone exceeds the band.
        c.update_runahead_throttle(400.0, 200, 3);
        assert_eq!(c.effective_run_ahead(3), 0);
        assert_eq!(c.runahead_throttle_steps, 3, "never more steps than depth");
    }

    /// v2.3.3 F27 — the gate must be the turnover period of the statistic it
    /// paces. Asserting the relationship rather than a literal is the point: the
    /// defect was a `120` here with no stated connection to the `600` there, and
    /// a test pinning `120` would have passed throughout.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_window_is_the_ring_that_feeds_it() {
        let mut c = throttle_fixture();
        // The counter is pre-seeded to one window (see the initializer), so the
        // very first evaluation transitions and resets it to zero. Count from
        // there, exactly, rather than in loop-sized lumps.
        c.update_runahead_throttle(15.0, 200, 2);
        assert_eq!(c.runahead_throttle_toggles, 1, "the first call acts");
        for _ in 0..(crate::perf::WINDOW - 1) {
            c.update_runahead_throttle(15.0, 200, 2);
        }
        assert_eq!(
            c.runahead_throttle_toggles, 1,
            "a window minus one frame is not a window"
        );
        c.update_runahead_throttle(15.0, 200, 2);
        assert_eq!(c.runahead_throttle_toggles, 2, "the window completes here");
    }

    /// Engage takes ONE depth, not all of them — the whole point of the
    /// step-down change. At depth 2 costing 77% of budget, the next frame runs
    /// at depth 1, not 0.
    /// v2.3.3 F24 — one transition per median WINDOW. Repeated calls against an
    /// unchanged median must produce exactly one depth change, or the throttle
    /// walks 2 -> 1 -> 0 without ever measuring depth 1 and the toggle counter
    /// reports stale-median re-evaluation as oscillation.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_allows_one_transition_per_median_window() {
        let mut c = throttle_fixture();
        // Exactly one window's worth of frames: exactly one change. An earlier
        // version of this test used a literal 600 against a gate of 120 and
        // expected 1 -- that was five windows, so five legitimate opportunities,
        // and it failed against then-correct behaviour (left: 2). The literals
        // are gone: both the gate and the loop are now `perf::WINDOW`, which is
        // what made that mismatch possible to write in the first place (F27).
        for _ in 0..crate::perf::WINDOW {
            c.update_runahead_throttle(12.884, 200, 2);
        }
        assert_eq!(c.runahead_throttle_toggles, 1, "one window, one change");
        assert_eq!(c.runahead_throttle_steps, 1);
        // A second full window with the cost still over budget takes the next
        // step -- that is the convergence path, not oscillation.
        for _ in 0..crate::perf::WINDOW {
            c.update_runahead_throttle(12.884, 200, 2);
        }
        assert_eq!(c.runahead_throttle_toggles, 2, "second window, second step");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_engages_one_step_at_a_time() {
        let mut c = throttle_fixture();
        for _ in 0..crate::perf::WINDOW {
            c.update_runahead_throttle(12.884, 200, 2);
        }
        assert_eq!(c.runahead_throttle_steps, 1);
        assert_eq!(c.effective_run_ahead(2), 1, "2 -> 1, not 2 -> 0");
        assert!(c.runahead_throttled);
    }

    /// A host that genuinely cannot afford any depth still converges to 0 — it
    /// just takes one median window per step instead of arriving in one jump.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_converges_to_zero_when_nothing_is_affordable() {
        let mut c = throttle_fixture();
        // Two full median windows: two steps, 2 -> 1 -> 0.
        for _ in 0..(crate::perf::WINDOW * 2) {
            c.update_runahead_throttle(15.0, 200, 2);
        }
        assert_eq!(c.effective_run_ahead(2), 0);
        // ...and keeps taking that cost without the step counter growing past
        // the depth. `engage` requires `running > 0`, so once the depth is
        // exhausted the arm cannot fire at all -- but an unbounded counter would
        // need many releases to climb back out of, so the bound is asserted
        // rather than left to inspection. Raised in review on PR #371.
        for _ in 0..(crate::perf::WINDOW * 3) {
            c.update_runahead_throttle(15.0, 200, 2);
        }
        assert_eq!(
            c.runahead_throttle_steps, 2,
            "steps must never exceed the configured depth, however long it stays over budget"
        );
    }

    /// The oscillation guard. NOTE: this asserts the CURRENT 0.70 band holds a
    /// steady depth-1 cost without releasing — it does not prove the build is
    /// oscillation-free, and measurement says it is not (3 toggles per 45 s).
    /// A wider band plus a debounce was tried and measured WORSE on both toggles
    /// and cadence, so the defect is elsewhere and this test pins only what the
    /// shipped code actually guarantees. A cost that sits between the
    /// release band and the engage band must NOT produce a release: that is the
    /// oscillation that displaces the displayed frame by the run-ahead depth,
    /// which the user sees as the picture jumping forward and back. Measured at
    /// 3 toggles per 45 s before the band was widened.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn throttle_does_not_oscillate_in_the_hysteresis_gap() {
        let mut c = throttle_fixture();
        for _ in 0..crate::perf::WINDOW {
            c.update_runahead_throttle(12.884, 200, 2); // engage: 2 -> 1
        }
        let toggles_after_engage = c.runahead_throttle_toggles;
        // Now running at depth 1, ~8.56 ms. Giving back a step predicts ~12.8 ms
        // — under the OLD 0.70 band (11.65 ms)? No; but a dip cleared it. Feed
        // the steady depth-1 cost for many windows and require no release.
        for _ in 0..(crate::perf::WINDOW * 5) {
            c.update_runahead_throttle(8.556, 200, 2);
        }
        assert_eq!(c.runahead_throttle_steps, 1, "must stay at one step");
        assert_eq!(
            c.runahead_throttle_toggles, toggles_after_engage,
            "no toggle may occur while cost sits in the hysteresis gap"
        );
    }

    /// v3.8.2 (S3.1) — the console's HD telemetry follows the capture switch, on
    /// the console in the machine and on every one installed after it.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn the_hd_telemetry_follows_the_capture_switch() {
        let rom = synth_nrom();
        let mut core = EmuCore::new();
        let armed = |core: &EmuCore| core.nes.as_ref().unwrap().hd_tile_telemetry();
        assert!(
            Nes::from_rom(&rom).unwrap().hd_tile_telemetry(),
            "the core's own default is on"
        );
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(!armed(&core), "off with no pack");
        core.set_hd_capture(true);
        assert!(armed(&core), "a pack loaded in the middle of a game");
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(armed(&core), "a console installed under a loaded pack");
        core.hd_seen.chr.resize(0x2000, 1);
        core.set_hd_capture(false);
        assert!(!armed(&core), "the pack removed");
        assert_eq!(core.hd_seen.chr, [0u8; 0]);

        // A cabinet, whatever the switch says: no pack is drawn over one.
        core.set_hd_capture(true);
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&rom).unwrap(),
        ));
        let cabinet = core.dual.as_ref().unwrap();
        assert!(!cabinet.main().hd_tile_telemetry());
        assert!(!cabinet.sub().hd_tile_telemetry());
    }

    /// v3.8.2 (S3.1) — run-ahead rolls the console back after the frame it
    /// shows, and `App` reads the telemetry after that: it must still be the
    /// shown frame's, and the console still armed.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn run_ahead_keeps_the_shown_frames_hd_telemetry() {
        let rom = include_bytes!("../../../tests/roms/ghost/ghost_demo.nes");
        let mut nes = Nes::from_rom(rom).unwrap();
        nes.set_hd_tile_telemetry(true);
        for _ in 0..30 {
            nes.run_frame();
        }
        let mut ahead = crate::runahead::RunAhead::default();
        ahead.run_frame_ahead(&mut nes, 1);
        let shown = nes.hd_tile_source().to_vec();
        ahead.finish(&mut nes);
        assert!(nes.hd_tile_telemetry());
        assert_eq!(nes.hd_tile_source(), shown);
        assert!(shown.iter().any(|t| t.is_sprite), "a frame worth keeping");
    }

    /// v1.7.0 "Forge" Workstream A1 — a minimal NES 2.0 NROM (16 KiB PRG / 8 KiB
    /// CHR) whose reset vector loops on itself, so `run_frame` advances without
    /// touching work RAM — leaving the queued-poke effect cleanly observable.
    #[cfg(not(target_arch = "wasm32"))]
    /// Closing the ROM unbinds the speedrun host (and so publishes "no
    /// game" on the memory-export block). Mutation-checked by removing the
    /// `no_game` call from `clear_rom`.
    #[test]
    fn closing_the_rom_tells_the_speedrun_host() {
        let mut core = EmuCore::new();
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        let mut host = crate::speedrun_host::SpeedrunHost::new(
            &crate::speedrun_host::SpeedrunOptions::default(),
        )
        .unwrap();
        let _ = host.after_frame(&mut nes);
        assert!(host.game_bound());
        core.nes = Some(nes);
        core.speedrun = Some(host);
        core.clear_rom();
        assert!(!core.speedrun.as_ref().unwrap().game_bound());
    }

    /// v3.8.4: a script holds a button and pauses; the player opens another game.
    #[cfg(feature = "scripting")]
    #[test]
    fn what_a_script_holds_is_not_for_the_next_game() {
        let mut core = EmuCore::new();
        let nes = || Nes::from_rom(&synth_nrom()).expect("synth NROM parses");
        for change in [
            |core: &mut EmuCore, nes: Nes| core.set_nes(nes),
            |core: &mut EmuCore, _| core.clear_rom(),
        ] {
            core.set_nes(nes());
            core.script_input_override = [Some(1), Some(2)];
            change(&mut core, nes());
            assert_eq!(core.script_input_override, [None, None]);
        }
    }

    fn synth_nrom() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
        rom[0..4].copy_from_slice(b"NES\x1A");
        rom[4] = 1; // 1x16 KiB PRG
        rom[5] = 1; // 1x8 KiB CHR
        // Reset vector ($FFFC/$FFFD) → $C000; opcode at $C000 is a JMP $C000.
        let prg = 16;
        rom[prg] = 0x4C; // JMP abs
        rom[prg + 1] = 0x00;
        rom[prg + 2] = 0xC0;
        let reset_lo = 16 + (0xFFFC - 0xC000);
        rom[reset_lo] = 0x00;
        rom[reset_lo + 1] = 0xC0;
        rom
    }

    /// What can be left on a port: nothing, and each device.
    #[cfg(not(target_arch = "wasm32"))]
    fn every_device() -> Vec<Option<rustynes_core::InputDevice>> {
        use rustynes_core::{InputDevice, ZapperState};
        let set: [fn(&mut Nes); 10] = [
            |nes| nes.set_paddle(1, 7, true),
            |nes| nes.set_power_pad(1, 0x0F0),
            |nes| nes.set_family_trainer(1, 0x0F0),
            |nes| nes.set_snes_mouse(1, 3, 4, true, true, 1),
            |nes| nes.set_family_keyboard(1, [1; 9]),
            |nes| nes.set_subor_keyboard(1, [1; 9]),
            |nes| nes.set_konami_hyper_shot(1, 5),
            |nes| nes.set_bandai_hyper_shot(1, 5),
            |nes| nes.set_hori_track(1, 5, 3, -3, true, true),
            |nes| nes.set_network_controller(1, 0x0012_3456),
        ];
        let guns = [ZapperState::new(), ZapperState::new_vs()].map(|mut gun| {
            gun.set(5, 6, true);
            Some(InputDevice::Zapper(gun))
        });
        let mut all = vec![None];
        all.extend(guns);
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        for set in set {
            set(&mut nes);
            all.push(*nes.expansion_device(1));
        }
        all
    }

    /// Where each setting has its device, said and not reckoned: the table below compares the
    /// first live frame with a console that was just opened, both by this function.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn each_setting_has_its_device_on_its_port() {
        use ExpansionDevice as Set;
        let mut inputs = quiet_inputs();
        inputs.buttons[0] = Buttons::A;
        inputs.mouse_nes = (200, 100);
        inputs.mouse_pressed = true;
        inputs.mouse_delta = (8, -4);
        inputs.mouse_right = true;
        inputs.mouse_sensitivity = 1;
        inputs.power_pad = 0x0F0;
        inputs.family_keyboard = [3; 9];
        inputs.konami_hyper_shot = 5;
        inputs.bandai_hyper_shot = 6;
        inputs.network_keys = 0x1234;
        let none = DeviceInput::None;
        let gun = DeviceInput::Zapper {
            x: 200,
            y: 100,
            trigger: true,
        };
        let vaus = DeviceInput::Vaus {
            position: 200,
            fire: true,
        };
        let mouse = DeviceInput::SnesMouse {
            dx: 8,
            dy: -4,
            left: true,
            right: true,
            sensitivity: 1,
        };
        // A and B by the mouse's buttons, and the left axis points left.
        let track = DeviceInput::HoriTrack {
            buttons: (Buttons::A | Buttons::B).bits(),
            axis1: -2,
            axis2: -1,
            speed_lo: false,
            rotation_l: false,
        };
        let keys = u32::from(Buttons::A.bits()) | 0x1234 << 8;
        let nes = Nes::from_rom(&synth_nrom()).unwrap();
        for (setting, held) in [
            (Set::None, [none, none]),
            (Set::Zapper, [none, gun]),
            (Set::Vaus, [none, vaus]),
            (Set::PowerPad, [none, DeviceInput::PowerPad(0x0F0)]),
            (Set::SnesMouse, [none, mouse]),
            (
                Set::FamilyKeyboard,
                [none, DeviceInput::FamilyKeyboard([3; 9])],
            ),
            (
                Set::FamilyTrainer,
                [none, DeviceInput::FamilyTrainer(0x0F0)],
            ),
            (
                Set::SuborKeyboard,
                [none, DeviceInput::SuborKeyboard([3; 9])],
            ),
            (
                Set::KonamiHyperShot,
                [none, DeviceInput::KonamiHyperShot(5)],
            ),
            (
                Set::BandaiHyperShot,
                [none, DeviceInput::BandaiHyperShot(6)],
            ),
            (Set::HoriTrack, [none, track]),
            (
                Set::NetworkController,
                [DeviceInput::NetworkController(keys), none],
            ),
        ] {
            inputs.expansion = setting;
            assert_eq!(held_devices(&nes, &inputs), held, "{setting:?}");
        }
    }

    /// A script's `setInput` stands in the place of the pads for one frame, and it is the
    /// same way in after a movie.
    #[cfg(feature = "scripting")]
    #[test]
    fn a_scripts_buttons_are_held_for_one_live_frame() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        let mut inputs = quiet_inputs();
        inputs.buttons = [Buttons::A, Buttons::A, Buttons::empty(), Buttons::empty()];
        let held = |core: &EmuCore| {
            let input = rustynes_core::FrameInput::held_on(core.nes.as_ref().unwrap());
            (input.p1, input.p2)
        };
        core.script_input_override = [Some(Buttons::B.bits()), None];
        core.latch(&inputs);
        assert_eq!(held(&core), (Buttons::B, Buttons::A));
        core.latch(&inputs);
        assert_eq!(held(&core), (Buttons::A, Buttons::A));
        // A movie of no frames: the first is live at once.
        let EmuCore { nes, movie, .. } = &mut core;
        let nes = nes.as_mut().unwrap();
        let empty = rustynes_core::MovieRecorder::power_on(nes).finish();
        movie.start_playback(nes, empty).unwrap();
        core.script_input_override = [None, Some(Buttons::B.bits())];
        core.latch(&inputs);
        core.produce_one_frame(&inputs, &mut no_sinks());
        assert!(!core.movie.is_playing());
        assert_eq!(held(&core), (Buttons::A, Buttons::B));
    }

    /// One press is for one frame, also where a turn runs several with one latch: to catch up,
    /// or in fast-forward (v3.8.4).
    #[cfg(feature = "scripting")]
    #[test]
    fn a_scripts_buttons_are_held_for_one_frame_of_a_burst() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        let mut inputs = quiet_inputs();
        inputs.buttons[0] = Buttons::A;
        let held =
            |core: &EmuCore| rustynes_core::FrameInput::held_on(core.nes.as_ref().unwrap()).p1;
        core.script_input_override = [Some(Buttons::B.bits()), None];
        core.latch(&inputs);
        for frame in [Buttons::B, Buttons::A, Buttons::A] {
            core.produce_one_frame(&inputs, &mut no_sinks());
            assert_eq!(held(&core), frame);
        }
    }

    /// What a script asked for before it paused is not for a recording that was begun since,
    /// or for hardcore: neither takes a script's input (v3.8.4).
    #[cfg(feature = "scripting")]
    #[test]
    fn a_scripts_buttons_are_not_for_what_takes_none() {
        let held =
            |core: &EmuCore| rustynes_core::FrameInput::held_on(core.nes.as_ref().unwrap()).p1;
        for hardcore in [false, true] {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
            let mut inputs = quiet_inputs();
            core.script_input_override = [Some(Buttons::B.bits()), None];
            inputs.hardcore_blocked = hardcore;
            if !hardcore {
                let EmuCore { nes, movie, .. } = &mut core;
                movie.start_recording_power_on(nes.as_mut().unwrap(), false);
            }
            core.latch(&inputs);
            assert_eq!(held(&core), Buttons::empty(), "hardcore: {hardcore}");
            assert_eq!(core.script_input_override, [None, None], "nor for later");
        }
    }

    /// With the cabinet's gun in the place of the right stick the buttons are on `$4017`, and
    /// player 1's pad presses them as well as player 2's: one player has both. What is
    /// recorded is what the console read, so the movie plays the same without this rule.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn one_player_has_the_cabinets_buttons_beside_the_gun() {
        let rom = include_bytes!("../../../tests/roms/vs/gun.nes");
        let held =
            |core: &EmuCore| rustynes_core::FrameInput::held_on(core.nes.as_ref().unwrap()).p2;
        let mut inputs = quiet_inputs();
        inputs.buttons[0] = Buttons::A;
        inputs.buttons[1] = Buttons::START;
        for (asks, both) in [(7, Buttons::A | Buttons::START), (0, Buttons::START)] {
            let mut rom = rom.to_vec();
            rom[15] = asks;
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&rom).unwrap());
            core.latch(&inputs);
            assert_eq!(held(&core), both, "device {asks}");
            let EmuCore { nes, movie, .. } = &mut core;
            movie.start_recording_power_on(nes.as_mut().unwrap(), false);
            for _ in 0..12 {
                core.latch(&inputs);
                core.produce_one_frame(&inputs, &mut no_sinks());
            }
            // `$600F` is the button A that the ROM read on `$4017`.
            let read = core.nes.as_mut().unwrap().cpu_bus_peek(0x600F);
            assert_eq!(read, u8::from(asks == 7));
            let movie = core.movie.finish_recording().unwrap();
            assert_eq!(movie.frames.last().unwrap().p2, both);
            let mut alone = Nes::from_rom(&rom).unwrap();
            movie.seek_to_start(&mut alone).unwrap();
            let mut player = rustynes_core::MoviePlayer::new(&movie);
            while player.apply_next(&mut alone) {
                alone.run_frame();
            }
            assert_eq!(alone.cpu_bus_peek(0x600F), read, "replayed");
        }
    }

    /// The pads are cleaned of opposite directions one by one, and two clean ones joined can
    /// hold them again (seventh review on #871). The option that allows them does so here too,
    /// and a script's buttons are its own.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_two_pads_beside_the_gun_cannot_hold_opposite_directions() {
        let rom = include_bytes!("../../../tests/roms/vs/gun.nes");
        let mut nes = Nes::from_rom(rom).unwrap();
        let (up, down) = (Buttons::UP | Buttons::A, Buttons::DOWN | Buttons::LEFT);
        let (all, clean) = (up | down, Buttons::A | Buttons::LEFT);
        let mut inputs = quiet_inputs();
        for (pads, allowed, script, read) in [
            ([up, down], false, [None; 2], clean),
            ([up, down], true, [None; 2], all),
            ([up, Buttons::empty()], false, [None; 2], up),
            ([down, up], false, [Some(up.bits()), Some(down.bits())], all),
            ([up, up], false, [None, Some(down.bits())], all),
        ] {
            inputs.buttons[..2].copy_from_slice(&pads);
            inputs.opposing_directions = allowed;
            hold_live_input(&mut nes, &inputs, script);
            let held = rustynes_core::FrameInput::held_on(&nes).p2;
            assert_eq!(held, read, "{pads:?}, allowed {allowed}, {script:?}");
        }
    }

    /// Hardcore ends a movie before the frame, which is the player's then: with the devices
    /// of the setting, as after a movie that ends by itself (sixth review on #871).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_frame_in_which_hardcore_ends_a_movie_is_the_players() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        let EmuCore { nes, movie, .. } = &mut core;
        let nes = nes.as_mut().unwrap();
        let mut playing = rustynes_core::MovieRecorder::power_on(nes).finish();
        playing.frames = vec![rustynes_core::FrameInput::new(Buttons::B, Buttons::B); 9];
        movie.start_playback(nes, playing).unwrap();
        let mut inputs = quiet_inputs();
        inputs.expansion = ExpansionDevice::Vaus;
        inputs.buttons[0] = Buttons::A;
        inputs.hardcore_blocked = true;
        core.latch(&inputs);
        core.produce_one_frame(&inputs, &mut no_sinks());
        assert!(!core.movie.is_playing());
        let nes = core.nes.as_ref().unwrap();
        assert!(matches!(
            DeviceInput::capture(nes.expansion_device(1)),
            DeviceInput::Vaus { .. }
        ));
        let held = rustynes_core::FrameInput::held_on(nes);
        assert_eq!((held.p1, held.p2), (Buttons::A, Buttons::empty()));
    }

    /// The one rule of what is plugged in (fifth review on #871): on the first live frame
    /// after a state, a movie's end, a reset or a change of the setting, both ports of every
    /// console hold what the setting gives a console that was just opened. Whole: every
    /// device that can be left over, on either port or both, under every setting, on a home
    /// console, a Vs. System with and without a gun in its header, and two consoles.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_lines)] // one table, with what makes its cells
    #[test]
    fn the_first_live_frame_has_what_the_setting_says() {
        use ExpansionDevice as Set;
        use rustynes_core::{ExtraInput, FrameInput, InputDevice, MovieRecorder, VsDualSystem};
        type Ports = [Option<InputDevice>; 2];
        let settings = [
            Set::None,
            Set::Zapper,
            Set::Vaus,
            Set::PowerPad,
            Set::SnesMouse,
            Set::FamilyKeyboard,
            Set::FamilyTrainer,
            Set::SuborKeyboard,
            Set::KonamiHyperShot,
            Set::BandaiHyperShot,
            Set::HoriTrack,
            Set::NetworkController,
        ];
        let gun = include_bytes!("../../../tests/roms/vs/gun.nes");
        let vs = |kind: u8, device: u8| {
            let mut rom = gun.to_vec();
            (rom[13], rom[15]) = (rom[13] | kind << 4, device);
            rom
        };
        let consoles = [
            ("home", synth_nrom()),
            ("Vs.", vs(0, 0)),
            ("Vs. with a gun", vs(0, 7)),
            ("two consoles", vs(5, 7)),
        ];
        let plug = |nes: &mut Nes, ports: Ports| {
            for (port, device) in ports.into_iter().enumerate() {
                nes.set_expansion_device(port, device);
            }
        };
        let open = |rom: &[u8], two: bool| {
            let mut core = EmuCore::new();
            if two {
                core.set_dual(Box::new(VsDualSystem::from_rom(rom).unwrap()));
            } else {
                core.set_nes(Nes::from_rom(rom).unwrap());
            }
            core
        };
        // Both consoles' ports; of one console its own twice.
        let held = |core: &EmuCore| match (&core.dual, &core.nes) {
            (Some(dual), _) => [dual.main(), dual.sub()].map(|n| ExtraInput::capture(n).devices),
            (_, Some(nes)) => [ExtraInput::capture(nes).devices; 2],
            _ => unreachable!(),
        };
        let devices = every_device();
        let mut wrong = std::collections::BTreeMap::<String, Vec<String>>::new();
        let mut cells = 0;
        for (console, rom) in &consoles {
            let two = *console == "two consoles";
            for setting in settings {
                let mut inputs = quiet_inputs();
                inputs.expansion = setting;
                let mut fresh = open(rom, two);
                fresh.latch(&inputs);
                let wanted = held(&fresh);
                let mut core = open(rom, two);
                let bare = match (&core.dual, &core.nes) {
                    (Some(dual), _) => dual.snapshot(),
                    (_, Some(nes)) => nes.snapshot(),
                    _ => unreachable!(),
                };
                let movie =
                    (!two).then(|| MovieRecorder::power_on(core.nes.as_ref().unwrap()).finish());
                for first in &devices {
                    for second in &devices {
                        let left = [*first, *second];
                        for event in ["state", "movie", "reset", "setting"] {
                            if two && event == "movie" {
                                continue; // a cabinet plays none
                            }
                            if let Some(dual) = core.dual.as_mut() {
                                dual.restore(&bare).unwrap();
                                plug(dual.main_mut(), left);
                                plug(dual.sub_mut(), left);
                                match event {
                                    "state" => {
                                        let state = dual.snapshot();
                                        plug(dual.main_mut(), [None; 2]);
                                        plug(dual.sub_mut(), [None; 2]);
                                        dual.restore(&state).unwrap();
                                    }
                                    "reset" => {
                                        dual.main_mut().reset();
                                        dual.sub_mut().reset();
                                    }
                                    _ => {}
                                }
                                core.latch(&inputs);
                            } else {
                                let EmuCore { nes, movie: ui, .. } = &mut core;
                                let nes = nes.as_mut().unwrap();
                                nes.restore(&bare).unwrap();
                                plug(nes, left);
                                match event {
                                    "state" => {
                                        let state = nes.snapshot();
                                        plug(nes, [None; 2]);
                                        nes.restore(&state).unwrap();
                                    }
                                    "reset" => nes.reset(),
                                    "movie" => {
                                        let mut movie = movie.clone().unwrap();
                                        let mut input = FrameInput::default();
                                        input.extra = Some(ExtraInput::capture(nes));
                                        movie.frames = vec![input];
                                        ui.start_playback(nes, movie).unwrap();
                                    }
                                    _ => {}
                                }
                                core.latch(&inputs);
                                if event == "movie" {
                                    for _ in 0..2 {
                                        core.produce_one_frame(&inputs, &mut no_sinks());
                                    }
                                    assert!(!core.movie.is_playing());
                                }
                            }
                            cells += 1;
                            if held(&core) != wanted {
                                let name = |d: &Option<InputDevice>| {
                                    let d = format!("{d:?}");
                                    if d.contains("vs: Some") {
                                        return "VsGun".to_owned();
                                    }
                                    let d = d.trim_start_matches("Some(");
                                    d.split('(').next().unwrap().to_owned()
                                };
                                wrong
                                    .entry(format!("{console} / {event} / {setting:?}"))
                                    .or_default()
                                    .push(format!("{}+{}", name(first), name(second)));
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(cells, 12 * 13 * 13 * (3 * 4 + 3), "the whole table");
        let red: usize = wrong.values().map(Vec::len).sum();
        for (row, left) in &wrong {
            eprintln!(
                "{row}: {} {}",
                left.len(),
                left.iter().take(4).cloned().collect::<Vec<_>>().join(" ")
            );
        }
        assert_eq!(red, 0, "of {cells} cells");
    }

    /// v1.7.0 "Forge" Workstream A1 — default-quiet [`FrameInputs`] for a
    /// produce-path test (no input, no rewind, not hardcore-blocked).
    #[cfg(not(target_arch = "wasm32"))]
    const fn quiet_inputs() -> FrameInputs {
        FrameInputs::at_rest(ExpansionDevice::None)
    }

    /// v3.8.2 (S4.2) — a frame the debugger stops is never the base of hidden
    /// frames. With a breakpoint or an event breakpoint armed, every configured
    /// run-ahead depth stops at the same instruction and cycle, and reports it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn run_ahead_never_runs_on_from_a_stopped_frame() {
        let stop = |depth: u32, event: bool| {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&battery_rom()).unwrap());
            let mut inputs = quiet_inputs();
            inputs.run_ahead = depth;
            core.produce_one_frame(&inputs, &mut no_sinks());
            let nes = core.nes.as_mut().unwrap();
            if event {
                nes.set_event_breakpoints(rustynes_core::EventBpKind::MapperRead.bit());
            } else {
                nes.add_breakpoint(0xC005);
            }
            let fx = core.produce_one_frame(&inputs, &mut no_sinks());
            let nes = core.nes.as_ref().unwrap();
            (
                fx.breakpoint_hit,
                fx.event_break_hit,
                nes.cpu().pc,
                nes.cycle(),
            )
        };
        for event in [false, true] {
            let plain = stop(0, event);
            assert!(plain.0.is_some() || plain.1.is_some(), "it stops");
            for depth in 1..=3 {
                assert_eq!(stop(depth, event), plain, "depth {depth}, event {event}");
            }
        }
        // Nor once nothing is armed: the breakpoint cleared before going on, or a
        // single step into a frame. That frame is finished first, by itself.
        for step in [false, true] {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&battery_rom()).unwrap());
            let mut inputs = quiet_inputs();
            inputs.run_ahead = 1;
            core.produce_one_frame(&inputs, &mut no_sinks());
            if step {
                core.nes.as_mut().unwrap().step_instruction();
            } else {
                core.nes.as_mut().unwrap().add_breakpoint(0xC005);
                core.produce_one_frame(&inputs, &mut no_sinks());
                core.nes.as_mut().unwrap().clear_breakpoints();
            }
            assert!(core.nes.as_ref().unwrap().is_mid_frame());
            assert_eq!(core.effective_run_ahead(1), 0, "stepped: {step}");
            core.produce_one_frame(&inputs, &mut no_sinks());
            assert_eq!(core.effective_run_ahead(1), 1, "stepped: {step}");
        }
    }

    /// A sink that counts what each push hands it.
    #[cfg(not(target_arch = "wasm32"))]
    struct CountingSink(Vec<usize>);

    #[cfg(not(target_arch = "wasm32"))]
    impl crate::audio::AudioSink for CountingSink {
        fn sample_rate(&self) -> u32 {
            44_100
        }
        fn push_samples(&mut self, samples: &[f32]) {
            self.0.push(samples.len());
        }
    }

    /// v3.8.2 (S4.6) — with no audio sink (fast-forward, no device) the sound of
    /// a frame goes with the frame: nothing piles up, the first push after a sink
    /// comes back is that frame's own sound, and the console is none the wiser.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sound_nobody_plays_does_not_pile_up() {
        let with_sink = |core: &mut EmuCore, inputs: &FrameInputs| {
            let mut sink = CountingSink(Vec::new());
            let mut sinks = no_sinks();
            sinks.audio = Some(&mut sink);
            core.produce_one_frame(inputs, &mut sinks);
            assert_eq!(sink.0.len(), 1);
            sink.0[0]
        };
        // 44,100 / 60.0988 = 733.8 samples a frame.
        let one_frame = 730..=738;
        for run_ahead in [0, 1] {
            let mut inputs = quiet_inputs();
            inputs.run_ahead = run_ahead;
            let start = || {
                let mut core = EmuCore::new();
                core.nes = Some(Nes::from_rom(&battery_rom()).unwrap());
                // Past the power-on call and its short frame.
                for _ in 0..3 {
                    with_sink(&mut core, &inputs);
                }
                core
            };
            let (mut muted, mut heard) = (start(), start());
            for _ in 0..200 {
                muted.produce_one_frame(&inputs, &mut no_sinks());
                with_sink(&mut heard, &inputs);
            }
            let n = with_sink(&mut muted, &inputs);
            assert!(one_frame.contains(&n), "run-ahead {run_ahead}: {n} pushed");
            let left = muted.nes.as_mut().unwrap().drain_audio().len();
            assert_eq!(left, 0, "run-ahead {run_ahead}: left behind");
            with_sink(&mut heard, &inputs);
            assert_eq!(
                muted.nes.as_ref().unwrap().snapshot(),
                heard.nes.as_ref().unwrap().snapshot(),
                "run-ahead {run_ahead}: the same machine"
            );
        }
        let mut core = EmuCore::new();
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&crate::runahead::tests::flashing_cabinet())
                .unwrap(),
        ));
        for _ in 0..200 {
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        }
        let dual = core.dual.as_mut().unwrap();
        assert_eq!(dual.main_mut().drain_audio().len(), 0, "the cabinet");
        assert_eq!(dual.sub_mut().drain_audio().len(), 0);
    }

    /// v3.8.2 (S4.5) — a pack's conditions read the memory of the frame shown.
    /// With run-ahead that is a frame the console has gone back from.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn hd_conditions_read_the_frame_shown() {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        // C000: BIT $2002 / BPL C000 / INC $10 / JMP C000: one count a frame.
        prg[..10].copy_from_slice(&[0x2C, 0x02, 0x20, 0x10, 0xFB, 0xE6, 0x10, 0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let shown = |run_ahead: u32, frames: usize| {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&rom).unwrap());
            core.set_hd_pack(None, vec![0x10]);
            core.set_hd_capture(true);
            let mut inputs = quiet_inputs();
            inputs.run_ahead = run_ahead;
            for _ in 0..frames {
                core.produce_one_frame(&inputs, &mut no_sinks());
            }
            core.hd_seen.watched.get(0x10)
        };
        assert_ne!(shown(0, 20), shown(0, 21), "it counts frames");
        for ahead in 1..=3 {
            assert_eq!(
                shown(u32::try_from(ahead).unwrap(), 20),
                shown(0, 20 + ahead)
            );
        }
        // Loading the pack captures at once, and a rewound picture goes by its own
        // moment, as a played one does: the console is back at the frame's start by then
        // (v3.8.3; v3.8.2 read the console).
        let mut core = EmuCore::new();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.enable_rewind();
        core.nes = Some(nes);
        core.set_hd_pack(None, vec![0x10]);
        for _ in 0..20 {
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        }
        let played = core.hd_seen.watched.get(0x10);
        assert_ne!(played, 0, "captured");
        let mut rewind = quiet_inputs();
        rewind.rewind_held = true;
        for _ in 0..5 {
            core.produce_one_frame(&rewind, &mut no_sinks());
            let now = core.nes.as_mut().unwrap().cpu_bus_peek(0x10);
            assert_eq!(core.hd_seen.watched.get(0x10), now + 1, "rewound");
        }
        assert!(core.hd_seen.watched.get(0x10) < played);
        core.drop_hd_pack();
        assert_eq!(core.hd_seen.watched.get(0x10), 0, "gone with the pack");
    }

    /// A recorder at the NTSC rate, writing into `dir`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn recorder_in(dir: &std::path::Path) -> crate::av_record::AvRecorder {
        let params = crate::av_record::AvParams::new(
            dir.join("out.mp4"),
            44_100,
            60_099,
            1_000,
            crate::av_record::AvRecordOptions::default(),
        );
        crate::av_record::AvRecorder::open(params).unwrap()
    }

    /// v3.8.2 (S4.7) — a recording's sound is as long as its picture, whatever is
    /// done while it runs: rewinding, a muted stretch, a stop at a breakpoint.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    #[test]
    fn a_recording_keeps_its_sound_and_picture_together() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = EmuCore::new();
        // Wait for the vertical blank, count down 10,000 cycles, reach C00F: once a
        // frame, a third of the way through it.
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..19].copy_from_slice(&[
            0x2C, 0x02, 0x20, 0x10, 0xFB, 0xA0, 0x08, 0xA2, 0x00, 0xCA, 0xD0, 0xFD, 0x88, 0xD0,
            0xFA, 0xEA, 0x4C, 0x00, 0xC0,
        ]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.enable_rewind();
        core.nes = Some(nes);
        let mut rewind = quiet_inputs();
        rewind.rewind_held = true;
        for _ in 0..60 {
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        }
        core.av_recorder = Some(recorder_in(dir.path()));
        let mut frames = 0;
        for (what, inputs, heard, count) in [
            ("played", quiet_inputs(), true, 30),
            ("rewound", rewind, true, 40),
            ("muted", quiet_inputs(), false, 40),
            ("played again", quiet_inputs(), true, 30),
        ] {
            for _ in 0..count {
                let mut sink = CountingSink(Vec::new());
                let mut sinks = no_sinks();
                if heard {
                    sinks.audio = Some(&mut sink);
                }
                core.produce_one_frame(&inputs, &mut sinks);
            }
            frames += count;
            let rec = core.av_recorder.as_ref().expect("recording");
            assert_eq!(rec.frames(), frames, "{what}");
            let due = frames * 44_100 * 1_000 / 60_099;
            assert!(
                rec.samples().abs_diff(due) <= 8,
                "{what}: {} samples for {frames} frames, {due} due",
                rec.samples()
            );
        }
        // Stop inside a frame. Now and then the wait reads the flag in the very
        // cycle it is set and misses that blank; such a frame runs to its end.
        let split = |core: &mut EmuCore, inputs: &FrameInputs, frames: &mut u64| {
            core.nes.as_mut().unwrap().add_breakpoint(0xC00F);
            while core
                .produce_one_frame(inputs, &mut no_sinks())
                .break_stop()
                .is_none()
            {
                *frames += 1;
            }
            core.nes.as_mut().unwrap().clear_breakpoints();
        };
        // A frame a breakpoint splits is one frame; with run-ahead on too, though
        // the breakpoint is cleared before going on.
        let mut ahead = quiet_inputs();
        ahead.run_ahead = 1;
        for inputs in [quiet_inputs(), ahead] {
            for _ in 0..10 {
                split(&mut core, &inputs, &mut frames);
                core.produce_one_frame(&inputs, &mut no_sinks());
                frames += 1;
            }
        }
        // And one given up half-way: its sound goes with it.
        let here = core.nes.as_ref().unwrap().snapshot();
        for _ in 0..10 {
            split(&mut core, &ahead, &mut frames);
            core.nes.as_mut().unwrap().restore(&here).unwrap();
            core.produce_one_frame(&ahead, &mut no_sinks());
            frames += 1;
        }
        // And one left by rewinding, first with nothing to go back to: then the
        // machine is still in that frame.
        let mut back = quiet_inputs();
        back.rewind_held = true;
        let mut left_behind = 0;
        for step in 0..20 {
            if step == 10 {
                core.nes.as_mut().unwrap().enable_rewind();
            }
            split(&mut core, &ahead, &mut frames);
            let stays = core.nes.as_ref().unwrap().rewind_len() == 0;
            core.produce_one_frame(&back, &mut no_sinks());
            assert_eq!(core.stopped_in_a_frame(), stays, "step {step}");
            assert_eq!(core.av_split_audio.is_empty(), !stays, "step {step}");
            left_behind += u32::from(!stays);
            frames += 1;
        }
        assert!(
            (1..20).contains(&left_behind),
            "{left_behind} steps went back"
        );
        let rec = core.av_recorder.as_ref().expect("recording");
        assert_eq!(rec.frames(), frames, "split under run-ahead");
        let due = frames * 44_100 * 1_000 / 60_099;
        assert!(
            rec.samples().abs_diff(due) <= 30,
            "{} samples, {due} due",
            rec.samples()
        );
    }

    /// v3.8.3 — a breakpoint inside a frame is not the end of it: no cheat is poked, the
    /// timer sees nothing, no lag frame is counted and achievements get nothing. They all
    /// come once, when the frame ends.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_frame_is_over_once() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&pad_reading_rom()).unwrap());
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        core.reset_lag_frames();
        core.speedrun = Some(
            crate::speedrun_host::SpeedrunHost::new(
                &crate::speedrun_host::SpeedrunOptions::default(),
            )
            .unwrap(),
        );
        core.raw_cheats = vec![RawCheat {
            address: 0x20,
            value: 7,
            compare: None,
            enabled: true,
        }];
        #[cfg(feature = "retroachievements")]
        core.ra_frames.want(true);
        let run = |core: &mut EmuCore| core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        for frame in 0..5 {
            let nes = core.nes.as_mut().unwrap();
            nes.wram_mut()[0x20] = 0;
            nes.add_breakpoint(0xC00A);
            assert!(run(&mut core).break_stop().is_some(), "frame {frame}");
            let nes = core.nes.as_mut().unwrap();
            assert_eq!(
                nes.wram()[0x20],
                0,
                "frame {frame}: between two instructions"
            );
            nes.clear_breakpoints();
            assert_eq!(core.speedrun.as_ref().unwrap().game_bound(), frame > 0);
            assert!(run(&mut core).break_stop().is_none());
            assert_eq!(core.nes.as_ref().unwrap().wram()[0x20], 7);
            assert!(core.speedrun.as_ref().unwrap().game_bound());
        }
        assert_eq!(core.lag_frames(), 0, "it reads the pad in every frame");
        #[cfg(feature = "retroachievements")]
        {
            // A rewind step is no frame played.
            core.nes.as_mut().unwrap().enable_rewind();
            run(&mut core);
            let mut back = quiet_inputs();
            back.rewind_held = true;
            for _ in 0..3 {
                core.produce_one_frame(&back, &mut no_sinks());
            }
            let mut seen = 0;
            let nes = core.nes.as_mut().unwrap();
            core.ra_frames.each(nes, |_, _| {
                seen += 1;
                false
            });
            assert_eq!(seen, 6);
        }
    }

    /// The same when a movie ends in the middle of the turn: its own frames do not move the
    /// mouse, the player's first does, and the rest do not (sixth review on #871).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_mouse_moves_once_after_a_movie_in_a_turn_that_catches_up() {
        for frames in 1..=3_u32 {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
            let EmuCore { nes, movie, .. } = &mut core;
            let nes = nes.as_mut().unwrap();
            let mut playing = rustynes_core::MovieRecorder::power_on(nes).finish();
            playing.frames = vec![rustynes_core::FrameInput::default()];
            movie.start_playback(nes, playing).unwrap();
            let mut inputs = quiet_inputs();
            inputs.expansion = ExpansionDevice::SnesMouse;
            inputs.mouse_delta = (9, -4);
            core.latch(&inputs);
            let next = Instant::now();
            let now = next + core.frame_duration * (frames - 1);
            core.produce_due_frames(now, next, &inputs, &mut no_sinks());
            let device = DeviceInput::capture(core.nes.as_ref().unwrap().expansion_device(1));
            let moved = match device {
                DeviceInput::None => None,
                DeviceInput::SnesMouse { dx, .. } => Some(dx),
                other => panic!("{other:?}"),
            };
            assert_eq!(
                moved,
                [None, Some(9), Some(0)][frames as usize - 1],
                "{frames}"
            );
        }
    }

    /// v3.8.3 — in a turn that catches up the mouse moves once.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_mouse_moves_once_in_a_turn_that_catches_up() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        let mut inputs = quiet_inputs();
        inputs.expansion = ExpansionDevice::SnesMouse;
        inputs.mouse_delta = (9, -4);
        for _ in 0..2 {
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        }
        let device =
            |core: &EmuCore| format!("{:?}", core.nes.as_ref().unwrap().expansion_device(1));
        for (frames, dx) in [(1, "dx: 9"), (3, "dx: 0")] {
            core.latch(&inputs);
            let before = core.nes.as_ref().unwrap().frame();
            let next = Instant::now();
            let now = next + core.frame_duration * (frames - 1);
            core.produce_due_frames(now, next, &inputs, &mut no_sinks());
            assert_eq!(
                core.nes.as_ref().unwrap().frame() - before,
                u64::from(frames)
            );
            assert!(device(&core).contains(dx), "{frames}: {}", device(&core));
        }
    }

    /// A game that reads the pad and nothing else, stopped at C00A between the
    /// latch and the read.
    #[cfg(not(target_arch = "wasm32"))]
    fn pad_reading_rom() -> Vec<u8> {
        // C000: strobe the pad, read it once, add A to $10, again.
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..23].copy_from_slice(&[
            0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40, 0xAD, 0x16, 0x40, 0x29,
            0x01, 0x18, 0x65, 0x10, 0x85, 0x10, 0x4C, 0x00, 0xC0,
        ]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        rom
    }

    /// Without a movie, too, the rest of a split frame runs with the input the frame
    /// began with: the history viewer holds one input for it, and a clip taken from
    /// there has to come out as the game was played.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_frame_keeps_its_input() {
        let play = |split: bool| {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&pad_reading_rom()).unwrap());
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            let mut inputs = quiet_inputs();
            inputs.buttons[0] = Buttons::A;
            core.latch(&inputs);
            if split {
                core.nes.as_mut().unwrap().add_breakpoint(0xC00A);
                let fx = core.produce_one_frame(&inputs, &mut no_sinks());
                assert!(fx.break_stop().is_some());
                core.nes.as_mut().unwrap().clear_breakpoints();
                inputs.buttons[0] = Buttons::empty();
                core.latch(&inputs);
            }
            core.produce_one_frame(&inputs, &mut no_sinks());
            core.nes.as_mut().unwrap().cpu_bus_peek(0x10)
        };
        assert_ne!(play(false), 0, "the game counts the presses");
        assert_eq!(play(true), play(false));
    }

    /// v3.8.2 — a frame that a breakpoint splits in two calls is one frame of a
    /// movie: a recording holds one input for it, the one it began with, and
    /// playback uses one. Recorded and played with and without a stop, the movie
    /// and the machine come out the same.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_frame_is_one_frame_of_a_movie() {
        let rom = pad_reading_rom();
        // One frame, held `buttons`; with `split`, stopped in it and resumed with
        // other buttons held, as a player at the debugger may.
        let frame = |core: &mut EmuCore, buttons: Buttons, split: bool| {
            let mut inputs = quiet_inputs();
            inputs.buttons[0] = buttons;
            core.latch(&inputs);
            if split {
                core.nes.as_mut().unwrap().add_breakpoint(0xC00A);
                let fx = core.produce_one_frame(&inputs, &mut no_sinks());
                assert!(fx.break_stop().is_some());
                core.nes.as_mut().unwrap().clear_breakpoints();
                inputs.buttons[0] = !buttons;
                core.latch(&inputs);
            }
            core.produce_one_frame(&inputs, &mut no_sinks());
        };
        let record = |split_at: Option<u32>| {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&rom).unwrap());
            let EmuCore { movie, nes, .. } = &mut core;
            movie.start_recording_power_on(nes.as_mut().unwrap(), true);
            for n in 0..20 {
                let a = if n % 3 == 0 { Buttons::A } else { Buttons::B };
                frame(&mut core, a, split_at == Some(n));
            }
            let movie = core.movie.finish_recording().expect("recorded");
            (movie, core.nes.as_ref().unwrap().snapshot())
        };
        let (plain, end) = record(None);
        assert_eq!(plain.len(), 20);
        for n in [5, 6, 19] {
            let (movie, machine) = record(Some(n));
            assert_eq!(movie.frames, plain.frames, "split in frame {n}");
            assert!(machine == end, "split in frame {n}: the machine");
            assert_eq!(movie.serialize(), plain.serialize(), "the attestation too");
        }
        for split_at in [None, Some(5), Some(6)] {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&rom).unwrap());
            let EmuCore { movie, nes, .. } = &mut core;
            movie
                .start_playback(nes.as_mut().unwrap(), plain.clone())
                .expect("plays");
            for n in 0..20 {
                frame(&mut core, Buttons::empty(), split_at == Some(n));
            }
            assert!(
                core.nes.as_ref().unwrap().snapshot() == end,
                "played, split in {split_at:?}"
            );
        }
    }

    /// v3.8.2 — a netplay session runs whole frames: its tick begins by switching
    /// breakpoints off, and the player's list stays.
    #[test]
    fn a_netplay_tick_runs_past_a_breakpoint() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.run_frame();
        nes.add_breakpoint(0xC000);
        force_stock_timing(&mut nes);
        let before = nes.frame();
        nes.run_frame();
        assert_eq!(nes.frame(), before + 1);
        assert_eq!(nes.breakpoints(), [0xC000]);
        assert!(!nes.breakpoints_enabled());
    }

    /// A breakpoint so late in a frame that the rest of it is over before the next
    /// sample: the sound of the frame is still recorded with its picture.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    #[test]
    fn a_stop_at_the_very_end_of_a_frame_keeps_its_sound() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = EmuCore::new();
        // Two instructions, no more: every cycle is near one of them.
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..4].copy_from_slice(&[0xEA, 0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        core.nes = Some(Nes::from_rom(&rom).unwrap());
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        core.av_recorder = Some(recorder_in(dir.path()));
        let mut whole = Nes::from_rom(&rom).unwrap();
        whole
            .restore(&core.nes.as_ref().unwrap().snapshot())
            .unwrap();
        let mut due = 0;
        for frames in 1..=3 {
            // Up to a few instructions before the end, in one go: a step at a time
            // on a copy says how many cycles that is.
            let nes = core.nes.as_mut().unwrap();
            let mut copy = Nes::from_rom(&rom).unwrap();
            copy.restore(&nes.snapshot()).unwrap();
            copy.run_frame();
            let end = copy.cycle();
            nes.add_breakpoint(0xC000);
            // Every pass stops; go on until the last one.
            loop {
                let fx = core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
                assert!(fx.break_stop().is_some());
                if core.nes.as_ref().unwrap().cycle() + 12 > end {
                    break;
                }
            }
            core.nes.as_mut().unwrap().clear_breakpoints();
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            let rec = core.av_recorder.as_ref().expect("recording");
            assert_eq!(rec.frames(), frames);
            // What the same frames give without a stop (the first one is short).
            whole.run_frame();
            due += whole.drain_audio().len() as u64;
            assert_eq!(rec.samples(), due, "{frames} frames");
        }
    }

    #[test]
    fn a_replay_runs_with_every_breakpoint_off() {
        let mut nes = Nes::from_rom(&battery_rom()).unwrap();
        nes.set_event_breakpoints(3);
        let armed = |nes: &Nes| (nes.breakpoints_enabled(), nes.event_breakpoints());
        assert_eq!(without_breakpoints(&mut nes, |nes| armed(nes)), (false, 0));
        assert_eq!(armed(&nes), (true, 3));
    }

    /// A setting changed while the game stands inside a frame of a movie waits, as it
    /// does between frames: the movie holds its own options for the rest too.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_movie_frame_keeps_its_options() {
        use rustynes_core::ConsoleModel;
        for play in [false, true] {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&pad_reading_rom()).unwrap());
            let EmuCore { movie, nes, .. } = &mut core;
            let nes = nes.as_mut().unwrap();
            let own = nes.console_model();
            movie.start_recording_power_on(nes, true);
            for _ in 0..3 {
                core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            }
            if play {
                let EmuCore { movie, nes, .. } = &mut core;
                let recorded = movie.finish_recording().expect("recorded");
                movie
                    .start_playback(nes.as_mut().unwrap(), recorded)
                    .unwrap();
                core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            }
            core.nes.as_mut().unwrap().add_breakpoint(0xC00A);
            let fx = core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            assert!(fx.break_stop().is_some());
            let nes = core.nes.as_mut().unwrap();
            nes.clear_breakpoints();
            let other = match own {
                ConsoleModel::Famicom => ConsoleModel::Nes,
                ConsoleModel::Nes => ConsoleModel::Famicom,
            };
            nes.set_console_model(other);
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            assert!(core.nes.as_ref().unwrap().console_model() == own, "{play}");
        }
    }

    /// A loaded state, a reset or another game ends the frame a breakpoint split,
    /// also if the console stands inside a frame of the same number again.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_frame_ends_with_a_loaded_state_or_another_game() {
        type Leave = fn(&mut EmuCore, &[u8]);
        let ways: [(&str, Leave); 3] = [
            ("a state", |c, state| c.restore_state_blob(state).unwrap()),
            ("a game", |c, _| {
                c.set_nes(Nes::from_rom(&pad_reading_rom()).unwrap());
            }),
            ("no game", |c, _| c.clear_rom()),
        ];
        for (what, leave) in ways {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&pad_reading_rom()).unwrap());
            let (_, state) = core.save_state_blob().unwrap();
            core.nes.as_mut().unwrap().add_breakpoint(0xC00A);
            // The first call after power-on runs nothing.
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            assert!(core.stopped_in_a_frame());
            leave(&mut core, &state);
            assert!(!core.stopped_in_a_frame(), "{what}");
        }
    }

    /// A recording branched off at a breakpoint starts inside the frame: the rest
    /// of that frame is its first, with an input of its own.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_movie_branched_at_a_breakpoint_has_its_first_frame() {
        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&pad_reading_rom()).unwrap());
        // The player holds A as the frame begins and B from the stop on.
        let mut inputs = quiet_inputs();
        inputs.buttons[0] = Buttons::A;
        for _ in 0..3 {
            core.latch(&inputs);
            core.produce_one_frame(&inputs, &mut no_sinks());
        }
        core.nes.as_mut().unwrap().add_breakpoint(0xC00A);
        core.latch(&inputs);
        let fx = core.produce_one_frame(&inputs, &mut no_sinks());
        assert!(fx.break_stop().is_some());
        core.nes.as_mut().unwrap().clear_breakpoints();
        let EmuCore { movie, nes, .. } = &mut core;
        movie.start_recording_branch(nes.as_mut().unwrap(), true);
        inputs.buttons[0] = Buttons::B;
        for _ in 0..5 {
            core.latch(&inputs);
            core.produce_one_frame(&inputs, &mut no_sinks());
        }
        let movie = core.movie.finish_recording().expect("recorded");
        let held: Vec<Buttons> = movie.frames.iter().map(|f| f.p1).collect();
        assert_eq!(held[0], Buttons::A, "the frame's own");
        assert_eq!(held[1..], [Buttons::B; 4]);
        let end = core.nes.as_ref().unwrap().snapshot();
        let EmuCore { movie: ui, nes, .. } = &mut core;
        ui.start_playback(nes.as_mut().unwrap(), movie)
            .expect("plays");
        for _ in 0..5 {
            core.produce_one_frame(&inputs, &mut no_sinks());
        }
        assert!(core.nes.as_ref().unwrap().snapshot() == end);
    }

    /// v2.9.7 — the Settings overclock reaches the core, clamped, and a movie
    /// forces stock timing for as long as it records. Before v2.9.7 the field
    /// was saved and nothing read it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn overclock_reaches_the_core_and_a_movie_forces_stock_timing() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&rom).unwrap());
        let lines = |core: &EmuCore| core.nes.as_ref().unwrap().extra_scanlines();

        core.overclock_scanlines = 20;
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(lines(&core), 20, "the configured value reaches the core");

        core.overclock_scanlines = 500;
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(lines(&core), MAX_OVERCLOCK_SCANLINES, "clamped at the core");

        let EmuCore { movie, nes, .. } = &mut core;
        movie.start_recording_power_on(nes.as_mut().unwrap(), false);
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(lines(&core), 0, "a recording runs on stock timing");

        let _ = core.movie.finish_recording();
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(
            lines(&core),
            MAX_OVERCLOCK_SCANLINES,
            "restored after the movie"
        );
    }

    /// v3.5.0 (`T-MOVIE-INPUT-STREAM`) — a coin inserted while a movie
    /// records is recorded for exactly the frames it was held, and the movie
    /// replays to the live machine.
    ///
    /// The hold countdown used to run AFTER the movie hook, so a recording
    /// that reads the coin off the machine (`ExtraInput::vs_coin`) claimed it
    /// held one frame longer than the frame ran with, and the replay diverges
    /// on that frame: with the countdown moved back, this test fails both on
    /// the recorded frames and (its assertion removed) on the replay.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recorded_coin_replays_to_the_live_machine() {
        // An NES 2.0 Vs. System NROM that ORs `$4016` (coin bits 5 and 6)
        // into `$10` on every pass of its loop, all frame long, and at each
        // vblank copies the accumulation to the backdrop and clears it. So
        // a coin held during ANY part of a frame reaches RAM and the picture;
        // a loop that read `$4016` only at vblank never saw the extra frame
        // (measured: with such a loop the replay half of this test passed
        // the mutant below).
        let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0x09];
        rom.extend_from_slice(&[0u8; 8]);
        let mut prg = vec![0u8; 16 * 1024];
        let code: &[u8] = &[
            0x78, 0xA9, 0x00, 0x8D, 0x00, 0x20, 0x8D, 0x01,
            0x20, // SEI; NMI and rendering off
            0xAD, 0x16, 0x40, 0x05, 0x10, 0x85, 0x10, // $C009: LDA $4016; ORA $10; STA $10
            0x2C, 0x02, 0x20, 0x10, 0xF4, // BIT $2002; BPL $C009
            0xA5, 0x10, 0x4A, 0x29, 0x3F, 0xAA, // LDA $10; LSR; AND #$3F; TAX
            0xA9, 0x00, 0x85, 0x10, // LDA #0; STA $10
            0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20, // $2006 = $3F00
            0x8E, 0x07, 0x20, // STX $2007
            0xA9, 0x00, 0x8D, 0x06, 0x20, 0x8D, 0x06, 0x20, // $2006 = $0000
            0x4C, 0x09, 0xC0, // JMP $C009
        ];
        prg[..code.len()].copy_from_slice(code);
        for v in [0x3FFA, 0x3FFC, 0x3FFE] {
            prg[v + 1] = 0xC0;
        }
        rom.extend_from_slice(&prg);
        rom.extend_from_slice(&[0u8; 8 * 1024]);

        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&rom).unwrap());
        assert!(core.nes.as_ref().unwrap().is_vs_system());
        let EmuCore { movie, nes, .. } = &mut core;
        movie.start_recording_power_on(nes.as_mut().unwrap(), false);
        let mut live = Vec::new();
        for i in 0..20 {
            if i == 6 {
                // What the F10 handler does (`App::insert_vs_coin`).
                core.nes.as_mut().unwrap().insert_coin(0);
                core.vs_coin_frames = 3;
            }
            core.produce_one_frame(&inputs, &mut sinks);
            live.push(core.nes.as_ref().unwrap().snapshot());
        }
        let movie = core.movie.finish_recording().expect("a recording");
        let held: Vec<usize> = (0..movie.len())
            .filter(|&i| movie.frames[i].extra.is_some_and(|e| e.vs_coin != 0))
            .collect();
        assert_eq!(held, [6, 7], "held for the frames it was latched before");

        let mut replay = Nes::from_rom(&rom).unwrap();
        movie.seek_to_start(&mut replay).expect("seek");
        let mut player = rustynes_core::MoviePlayer::new(&movie);
        let mut frame = 0;
        while player.apply_next(&mut replay) {
            replay.run_frame();
            assert!(
                replay.snapshot() == live[frame],
                "the replay diverges from the live run at frame {frame}"
            );
            frame += 1;
        }
        assert_eq!(frame, live.len());
    }

    /// v3.8.3 — a cartridge's last save is still with the browser when a Vs.
    /// `DualSystem` cabinet is loaded, and the browser then refuses it. The cabinet
    /// has no save of its own; that must not make the page forget this one.
    #[test]
    fn a_save_that_fails_behind_a_cabinet_is_written_again() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&crate::web_battery::tests::rom(true)).unwrap());
        let sha = core.begin_web_battery().expect("a battery cart persists");
        let none = crate::web_battery::tests::just(Ok(None));
        assert_eq!(core.restore_web_battery(sha, none), (true, None));
        core.nes.as_mut().unwrap().save_data_mut()[0] = 7;
        let last = core.detach_web_battery().pop().expect("unsaved progress");
        let cabinet = crate::runahead::tests::flashing_cabinet();
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&cabinet).unwrap(),
        ));
        assert!(core.begin_web_battery().is_none());
        assert!(core.web_battery_written(last.clone(), false).is_some());
        assert_eq!(core.web_battery.retry(true), [last]);
    }

    /// v3.1.0 (`T-PS-dual-runahead`) — rewind and run-ahead reach a cabinet
    /// through the real produce path, not only through `VsDualSystem` and
    /// `RunAhead` directly. Holding rewind steps the cabinet back and presents
    /// BOTH restored screens; a frame with run-ahead 1 leaves the cabinet one
    /// frame on and presents the screens of the frame after that. Until
    /// v3.1.0 `produce_dual_frame` ignored both inputs.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_cabinet_rewinds_and_runs_ahead_through_the_produce_path() {
        let rom = crate::runahead::tests::flashing_cabinet();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let plain = quiet_inputs();
        let mut core = EmuCore::new();
        let mut cabinet = rustynes_core::VsDualSystem::from_rom(&rom).unwrap();
        cabinet.enable_rewind();
        core.set_dual(Box::new(cabinet));
        let presented = |core: &EmuCore| (core.present_fb.clone(), core.present_fb_sub.clone());
        let mut shown = Vec::new();
        for _ in 0..12 {
            core.produce_one_frame(&plain, &mut sinks);
            shown.push(presented(&core));
        }
        assert_ne!(shown[10], shown[11], "the stimulus changes every frame");

        let mut rewind = quiet_inputs();
        rewind.rewind_held = true;
        // The newest entry is the frame on screen; each further step goes back one.
        core.produce_one_frame(&rewind, &mut sinks);
        assert_eq!(presented(&core), shown[11]);
        core.produce_one_frame(&rewind, &mut sinks);
        assert_eq!(
            presented(&core),
            shown[10],
            "both screens of the frame before"
        );
        core.produce_one_frame(&rewind, &mut sinks);
        assert_eq!(presented(&core), shown[9]);

        let mut ahead = quiet_inputs();
        ahead.run_ahead = 1;
        let before = core.dual.as_ref().unwrap().snapshot();
        core.produce_one_frame(&ahead, &mut sinks);
        let mut probe = rustynes_core::VsDualSystem::from_rom(&rom).unwrap();
        probe.restore(&before).unwrap();
        probe.run_frame();
        assert_eq!(
            core.dual.as_ref().unwrap().snapshot(),
            probe.snapshot(),
            "the cabinet itself advanced exactly one frame"
        );
        probe.run_frame();
        assert_eq!(
            presented(&core),
            (
                probe.main_framebuffer().to_vec(),
                probe.sub_framebuffer().to_vec()
            ),
            "the presented screens are the frame after"
        );
    }

    /// v3.1.0 (PR #594 review) — the CPU overclock and the sprite-limit option
    /// reach BOTH cabinet consoles. `produce_dual_frame` applied neither, so on
    /// a Vs. `DualSystem` cabinet both settings silently did nothing.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_cabinet_runs_both_consoles_with_the_enhancement_options() {
        let rom = crate::runahead::tests::flashing_cabinet();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let mut core = EmuCore::new();
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&rom).unwrap(),
        ));
        core.cpu_overclock = 3;
        core.disable_sprite_limit = true;
        core.produce_one_frame(&quiet_inputs(), &mut sinks);
        let dual = core.dual.as_ref().unwrap();
        for (name, nes) in [("main", dual.main()), ("sub", dual.sub())] {
            assert_eq!(nes.cpu_overclock(), 3, "{name} console overclock");
            assert!(nes.sprite_limit_disabled(), "{name} console sprite limit");
        }
        // Back to stock: `0` and `1` both mean x1.
        core.cpu_overclock = 0;
        core.disable_sprite_limit = false;
        core.produce_one_frame(&quiet_inputs(), &mut sinks);
        let dual = core.dual.as_ref().unwrap();
        for nes in [dual.main(), dual.sub()] {
            assert_eq!(nes.cpu_overclock(), 1);
            assert!(!nes.sprite_limit_disabled());
        }
    }

    /// v3.8.3 (S5.4) — a cabinet is a loaded game to whoever asks, with the facts of its
    /// main console and a picture of both screens.
    #[test]
    fn a_dual_cabinet_is_a_loaded_game() {
        let rom = synth_nrom();
        let mut core = EmuCore::new();
        let side = crate::gfx::DualLayout::from_config("side_by_side");
        assert!(!core.is_loaded() && core.game_facts().is_none() && core.picture(side).is_none());
        core.set_nes(Nes::from_rom(&rom).unwrap());
        let facts = core.game_facts().unwrap();
        assert!(core.is_loaded() && !facts.cabinet && !facts.vs_system);
        let (one, w, h) = core.picture(side).unwrap();
        assert_eq!((w, h, one.len()), (256, 240, 256 * 240 * 4));
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&rom).unwrap(),
        ));
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        let facts = core.game_facts().unwrap();
        assert!(core.is_loaded() && facts.cabinet && facts.vs_system);
        assert_eq!(facts.region, "NTSC");
        let (both, w, h) = core.picture(side).unwrap();
        assert!(w * h >= 2 * 256 * 240, "both screens: {w}x{h}");
        let stacked = crate::gfx::DualLayout::from_config("stacked");
        let (_, w2, h2) = core.picture(stacked).unwrap();
        assert!(w2 < w && h2 > h, "as the layout says: {w2}x{h2}");
        assert_eq!(both.len(), (w * h * 4) as usize);
    }

    /// v2.9.7 (`T-PS-dual-savestate`) — a Vs. `DualSystem` cabinet saves and
    /// restores both consoles, byte for byte. A single-console blob and a
    /// cabinet blob are each refused by the other kind, and nothing restores
    /// with no ROM loaded. Before v2.9.7 the desktop saved nothing for a
    /// cabinet.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_dual_cabinet_save_state_round_trips_both_consoles() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = EmuCore::new();
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&rom).unwrap(),
        ));
        for _ in 0..3 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        let (key, blob) = core.save_state_blob().expect("a cabinet saves");
        let dual = |core: &EmuCore| core.dual.as_ref().unwrap().main().frame();
        assert_eq!(key, *core.dual.as_ref().unwrap().main().rom_sha256());
        assert_eq!(core.loaded_rom_sha256(), Some(key));
        let saved_frame = dual(&core);
        for _ in 0..5 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert_ne!(dual(&core), saved_frame, "the cabinet ran on");
        core.restore_state_blob(&blob).unwrap();
        assert_eq!(dual(&core), saved_frame);
        assert_eq!(
            core.save_state_blob().unwrap().1,
            blob,
            "both consoles are back exactly where they were"
        );

        let single = Nes::from_rom(&rom).unwrap().snapshot();
        assert!(
            core.restore_state_blob(&single).is_err(),
            "a single-console blob"
        );
        assert_eq!(
            core.save_state_blob().unwrap().1,
            blob,
            "refusal changed nothing"
        );
        let mut one = EmuCore::new();
        one.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(one.restore_state_blob(&blob).is_err(), "a cabinet blob");
        assert!(matches!(
            EmuCore::new().restore_state_blob(&blob),
            Err(RestoreStateError::NoRom)
        ));
    }

    /// v2.9.7 — the rule itself, and the netplay helper.
    #[test]
    fn effective_extra_scanlines_and_netplay_stock_timing() {
        assert_eq!(effective_extra_scanlines(0, false), 0);
        assert_eq!(effective_extra_scanlines(40, false), 40);
        assert_eq!(
            effective_extra_scanlines(81, false),
            MAX_OVERCLOCK_SCANLINES
        );
        assert_eq!(effective_extra_scanlines(40, true), 0);
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.set_extra_scanlines(30);
        force_stock_timing(&mut nes);
        assert_eq!(nes.extra_scanlines(), 0);
    }

    /// v2.9.7 "Tandem" (plan item 4) — the browser battery restore gate. A
    /// battery cartridge's stored save is read asynchronously in the browser;
    /// until the read lands, `produce_one_frame` must not run the console, or
    /// the game boots on power-on RAM and its save is not there. Tested here
    /// natively because the gate is `EmuCore` logic; the `IndexedDB` read that
    /// releases it cannot run headless.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_pending_browser_battery_read_holds_the_first_frame() {
        let rom = crate::web_battery::tests::rom(true);
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).unwrap());
        let sha = core.begin_web_battery().expect("a battery cart persists");
        let before = core.nes.as_ref().unwrap().frame();
        for _ in 0..3 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        let held = core.nes.as_ref().unwrap();
        assert_eq!(held.frame(), before, "no frame completes while held");
        assert_eq!(
            held.save_data()[0],
            0,
            "and the program has not run: its first store never happened"
        );
        let mut stored = vec![0u8; core.nes.as_ref().unwrap().save_data().len()];
        stored[2] = 0x77; // a byte the program never touches
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(Ok(Some(stored)))),
            (true, None)
        );
        for _ in 0..3 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        let nes = core.nes.as_ref().unwrap();
        assert!(nes.frame() > before, "the read released the gate");
        assert_eq!(nes.save_data()[0], 0xA5, "the program ran");
        assert_eq!(
            nes.save_data()[2],
            0x77,
            "on the restored save, which was in place before its first frame"
        );
    }

    /// v3.8.0 — browser netplay clears the save RAM to start every player alike.
    /// The record was never let go, so a second later the session's empty save
    /// was stored over the player's. The steps here are the ones the browser
    /// takes (`App::produce_one_frame_browser_netplay`): the save is written, the
    /// record let go, and loading the game again brings the player's save back
    /// and binds it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_browser_session_leaves_the_players_record_alone() {
        // The first frame after power-on ends before the program writes.
        fn boot(core: &mut EmuCore) {
            for _ in 0..3 {
                core.nes.as_mut().unwrap().run_frame();
            }
        }
        let rom = crate::web_battery::tests::rom(true);
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).unwrap());
        let sha = core.begin_web_battery().expect("a battery cart persists");
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(Ok(None))),
            (true, None)
        );
        boot(&mut core);

        // The last change is stored before the session clears it, and a write
        // the browser refuses does not count.
        let store = core.web_battery_due(true).pop().expect("unsaved progress");
        assert_eq!(store.bytes()[0], 0xA5);
        assert!(!core.web_save_is_stored(), "in flight");
        assert!(core.web_battery_written(store, false).is_some(), "refused");
        assert!(!core.web_save_is_stored(), "refused");
        let store = core.web_battery_due(true).pop().expect("written again");
        assert!(core.web_battery_written(store.clone(), true).is_none());
        assert!(core.web_save_is_stored());
        rustynes_core::power_on_for_movie(core.nes.as_mut().unwrap());
        assert!(!core.web_saving_is_off(), "bound until here");
        assert!(core.web_battery.release(), "the record was bound");
        // What `App::netplay_holds_save` is set by, and what the status bar says.
        // It stays so if the game is never loaded again.
        let holds = |core: &EmuCore| crate::battery_policy::persists(core.nes.as_ref().unwrap());
        assert!(holds(&core) && core.web_saving_is_off());
        // It was stored, so nothing is held for another try. (One that is refused
        // only now: `a_save_that_failed_behind_its_game_is_not_lost`.)
        assert_eq!(core.web_battery.retry(true), []);
        for _ in 0..crate::battery_policy::CHECK_PERIOD_FRAMES * 2 {
            core.nes.as_mut().unwrap().run_frame();
            assert!(core.web_battery_due(false).is_empty(), "periodic write");
        }
        assert!(core.web_battery_due(true).is_empty(), "page hidden");

        // A second session on the same console finds nothing bound: a reconnect
        // without a Leave, or netplay after a movie. It may begin at once, and the
        // RAM is still not the player's.
        assert!(core.web_save_is_stored());
        rustynes_core::power_on_for_movie(core.nes.as_mut().unwrap());
        assert!(!core.web_battery.release(), "nothing was bound");
        assert!(holds(&core) && core.web_saving_is_off());
        assert_ne!(core.nes.as_ref().unwrap().save_data(), store.bytes());
        boot(&mut core);
        assert_eq!(core.web_battery_due(true), []);

        // The game loaded again, as when the session ends.
        assert!(core.detach_web_battery().is_empty(), "the outgoing write");
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert_eq!(core.begin_web_battery(), Some(sha));
        assert!(!core.web_save_is_stored(), "a session waits for the read");
        assert!(!core.web_saving_is_off(), "its save is on the way");
        let record = Ok(Some(store.bytes().to_vec()));
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(record)),
            (true, None)
        );
        // A second read of the same game that comes later is not this session's.
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(Ok(None))),
            (false, None)
        );
        assert_eq!(core.nes.as_ref().unwrap().save_data(), store.bytes());
        boot(&mut core);
        assert!(!core.web_battery_due(true).is_empty(), "saving goes on");
        // "Your own save is back" is said when the record is bound.
        assert!(core.web_battery.is_armed() && !core.web_saving_is_off());

        // A record that could not be read is not bound: nothing is stored, and a
        // session on that console is no different.
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert_eq!(core.begin_web_battery(), Some(sha));
        let (accepted, notice) =
            core.restore_web_battery(sha, crate::web_battery::tests::just(Err("denied".into())));
        assert!(!accepted && notice.is_some());
        assert!(!core.web_battery.is_armed() && core.web_saving_is_off());
        assert!(!core.web_battery.release());
        assert!(holds(&core) && core.web_saving_is_off());
        core.clear_rom();
        assert!(!core.web_saving_is_off(), "closed");
    }

    /// v2.9.7 — a cartridge without a battery is never gated.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_cart_without_a_battery_is_never_held() {
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&crate::web_battery::tests::rom(false)).unwrap());
        assert!(core.begin_web_battery().is_none());
        for _ in 0..3 {
            core.produce_one_frame(&quiet_inputs(), &mut sinks);
        }
        assert_eq!(core.nes.as_ref().unwrap().sram()[0], 0xA5, "it ran");
    }

    /// v1.7.0 "Forge" Workstream A1 — the gated-writeback contract: a queued
    /// `DebugPoke` applies after a frame when UNLOCKED, but is a no-op (and the
    /// queue is cleared) when `writes_locked` (TAS replay / netplay) — proving
    /// "locked = no-op = byte-identical" against the same poke applied unlocked.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn debug_poke_is_gated_by_writes_locked() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();

        // UNLOCKED: the queued work-RAM poke lands after the frame.
        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&rom).unwrap());
        core.writes_locked = false;
        core.debug_pokes.push(DebugPoke::CpuRam {
            addr: 0x0040,
            value: 0xAB,
        });
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(
            core.nes.as_mut().unwrap().peek(0x0040),
            0xAB,
            "unlocked poke must apply"
        );
        assert!(core.debug_pokes.is_empty(), "queue is drained after apply");

        // LOCKED: an identical poke is a no-op AND the queue is cleared, so a
        // later unlocked frame sees no residual edit (byte-identical timeline).
        let mut locked = EmuCore::new();
        locked.nes = Some(Nes::from_rom(&rom).unwrap());
        locked.writes_locked = true;
        locked.debug_pokes.push(DebugPoke::CpuRam {
            addr: 0x0040,
            value: 0xAB,
        });
        locked.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(
            locked.nes.as_mut().unwrap().peek(0x0040),
            0x00,
            "locked poke must be a no-op"
        );
        assert!(
            locked.debug_pokes.is_empty(),
            "locked queue is cleared (not deferred)"
        );

        // RA-hardcore (hardcore_blocked) is gated the same way.
        let mut hc = EmuCore::new();
        hc.nes = Some(Nes::from_rom(&rom).unwrap());
        hc.writes_locked = false;
        hc.debug_pokes.push(DebugPoke::CpuRam {
            addr: 0x0040,
            value: 0xAB,
        });
        let mut hc_inputs = quiet_inputs();
        hc_inputs.hardcore_blocked = true;
        hc.produce_one_frame(&hc_inputs, &mut sinks);
        assert_eq!(
            hc.nes.as_mut().unwrap().peek(0x0040),
            0x00,
            "hardcore-blocked poke must be a no-op"
        );
    }

    /// v3.7.0 — a console built from `rom`, its recorder started, as every
    /// ROM-load path installs one.
    #[cfg(not(target_arch = "wasm32"))]
    fn rom_patch_core(rom: &[u8]) -> EmuCore {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(rom).unwrap());
        core.start_rom_patch(rom);
        assert!(core.rom_patch.is_some(), "an iNES image is recorded");
        core
    }

    /// v3.7.0 — the edit the gate tests queue: `synth_nrom`'s `JMP $C000`
    /// operand (PRG offset 1) becomes `$03`, so a write that lands sends the
    /// CPU to `$C003` (a `BRK`) and changes the machine on the next frame.
    #[cfg(not(target_arch = "wasm32"))]
    const ROM_EDIT: DebugPoke = DebugPoke::Rom {
        space: rustynes_core::RomSpace::Prg,
        offset: 1,
        value: 0x03,
    };

    /// v3.7.0 — run four frames of `rom` under `setup` (the gate to test),
    /// queueing [`ROM_EDIT`] before the first when `write` is set. Returns the
    /// whole-machine snapshot, the framebuffer, PRG offset 1 as the console
    /// reads it, whether the recorder holds an edit, the writes counted, the
    /// status, and whether the queue drained.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::type_complexity)]
    fn run_rom_case(
        rom: &[u8],
        write: bool,
        setup: impl Fn(&mut EmuCore, &mut FrameInputs),
    ) -> (
        Vec<u8>,
        Vec<u8>,
        Option<u8>,
        bool,
        usize,
        Option<Result<String, String>>,
        bool,
    ) {
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let mut core = rom_patch_core(rom);
        let mut inputs = quiet_inputs();
        setup(&mut core, &mut inputs);
        if write {
            core.debug_pokes.push(ROM_EDIT);
        }
        for _ in 0..4 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        let drained = core.debug_pokes.is_empty();
        let edits = core
            .rom_patch
            .as_ref()
            .is_some_and(crate::patch_recorder::PatchRecorder::has_edits);
        let status = core.rom_write_status.clone();
        let writes = core.rom_writes;
        let nes = core.nes.as_mut().unwrap();
        (
            nes.snapshot(),
            nes.framebuffer().to_vec(),
            nes.debug_peek_rom(rustynes_core::RomSpace::Prg, 1),
            edits,
            writes,
            status,
            drained,
        )
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — the ROM-write gate. A queued ROM write
    /// is a no-op while `writes_locked` (netplay / TAS replay), while a movie
    /// RECORDS (set on the movie only, with `writes_locked` left clear, so the
    /// movie check is what refuses it), and under `RetroAchievements` hardcore:
    /// the console's ROM byte, the recorder, the whole-machine snapshot and
    /// the frame are byte-identical to the same run with no write, the queue
    /// is drained (not deferred), and the refusal's reason is published. With
    /// no gate the same write lands, is recorded, and changes the machine.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_rom_write_is_refused_while_locked_recording_or_hardcore() {
        type Setup = fn(&mut EmuCore, &mut FrameInputs);
        let rom = synth_nrom();
        let cases: [(&str, Setup, &str); 3] = [
            ("locked", |c, _| c.writes_locked = true, "netplay"),
            (
                "recording",
                |c, _| {
                    let nes = c.nes.as_mut().unwrap();
                    c.movie.start_recording_power_on(nes, false);
                },
                "movie",
            ),
            ("hardcore", |_, i| i.hardcore_blocked = true, "hardcore"),
        ];
        for (name, setup, reason) in cases {
            let without = run_rom_case(&rom, false, setup);
            let with = run_rom_case(&rom, true, setup);
            assert_eq!(with.2, Some(0x00), "{name}: the ROM byte is unchanged");
            assert!(!with.3, "{name}: nothing was recorded");
            assert_eq!(with.4, 0, "{name}: no write counted");
            assert!(with.6, "{name}: the queue is drained, not deferred");
            assert!(
                with.5
                    .as_ref()
                    .is_some_and(|s| s.as_ref().is_err_and(|why| why.contains(reason))),
                "{name}: refusal published, got {:?}",
                with.5
            );
            assert!(with.0 == without.0, "{name}: the machine is byte-identical");
            assert!(with.1 == without.1, "{name}: the frame is byte-identical");
        }
        // Open: the same write lands, is recorded and changes the machine.
        let without = run_rom_case(&rom, false, |_, _| {});
        let with = run_rom_case(&rom, true, |_, _| {});
        assert_eq!(with.2, Some(0x03), "the ROM byte is written");
        assert!(with.3, "and recorded");
        assert_eq!(with.4, 1);
        assert!(matches!(with.5, Some(Ok(_))), "{:?}", with.5);
        assert!(with.0 != without.0, "the CPU now runs the edited code");
    }

    /// v3.7.0 — the gate on its own, in the order the reasons are reported.
    #[test]
    fn rom_write_refusal_names_the_first_gate_that_holds() {
        assert_eq!(rom_write_refusal(false, true, false), None);
        assert!(rom_write_refusal(false, true, true).is_some_and(|s| s.contains("hardcore")));
        assert!(rom_write_refusal(false, false, false).is_some_and(|s| s.contains("movie")));
        assert!(rom_write_refusal(true, true, false).is_some_and(|s| s.contains("netplay")));
        assert!(rom_write_refusal(true, false, true).is_some_and(|s| s.contains("hardcore")));
    }

    /// v3.7.0 — with no ROM write queued, a session with the recorder is
    /// byte-identical to one without it (and so to every earlier release):
    /// the recorder and the ROM gate add nothing to the run loop, so
    /// `EMULATION_EPOCH` does not move.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_rom_write_means_a_byte_identical_session() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let mut plain = EmuCore::new();
        plain.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(plain.rom_patch.is_none());
        let mut recorded = rom_patch_core(&rom);
        let inputs = quiet_inputs();
        for _ in 0..8 {
            plain.produce_one_frame(&inputs, &mut sinks);
            recorded.produce_one_frame(&inputs, &mut sinks);
            let (a, b) = (plain.nes.as_ref().unwrap(), recorded.nes.as_ref().unwrap());
            assert!(
                a.snapshot() == b.snapshot(),
                "the machine is byte-identical"
            );
            assert!(
                a.framebuffer() == b.framebuffer(),
                "the frame is byte-identical"
            );
        }
        assert!(!recorded.rom_patch.as_ref().unwrap().has_edits());
        assert_eq!(recorded.rom_write_status, None);
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — end to end: PRG and CHR edits applied
    /// through the queued, gated path over several frames (one refused past
    /// the end, which must not reach the patch either), then "Save patch..."
    /// (`write_patch_files`) with a RAM pin, then the saved BPS applied to the
    /// clean ROM by the v1.2.0 applier: the result is the live console's ROM
    /// byte for byte, and the recorder's edited image; the sidecar verifies
    /// against the patch's metadata.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn queued_rom_edits_save_a_patch_that_rebuilds_the_live_rom() {
        use rustynes_core::RomSpace;
        let mut rom = synth_nrom();
        // Distinct CHR so a CHR edit is visible in the image.
        for (i, b) in rom[16 + 16 * 1024..].iter_mut().enumerate() {
            *b = u8::try_from(i % 251).unwrap();
        }
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let mut core = rom_patch_core(&rom);
        let inputs = quiet_inputs();
        let edits: &[(RomSpace, u32, u8)] = &[
            (RomSpace::Prg, 0x0100, 0xA9),
            (RomSpace::Prg, 0x0101, 0x42),
            (RomSpace::Prg, 0x3FFF, 0x77),
            (RomSpace::Chr, 0x0000, 0xFF),
            (RomSpace::Chr, 0x1FFF, 0x01),
            (RomSpace::Prg, 0x0100, 0xEA), // a second write of one byte
        ];
        for chunk in edits.chunks(2) {
            for &(space, offset, value) in chunk {
                core.debug_pokes.push(DebugPoke::Rom {
                    space,
                    offset,
                    value,
                });
            }
            core.produce_one_frame(&inputs, &mut sinks);
        }
        // Past the end of PRG: refused, and not recorded.
        core.debug_pokes.push(DebugPoke::Rom {
            space: RomSpace::Prg,
            offset: 0x4000,
            value: 1,
        });
        core.produce_one_frame(&inputs, &mut sinks);
        assert!(matches!(core.rom_write_status, Some(Err(_))));
        assert_eq!(core.rom_writes, edits.len());

        let rec = core.rom_patch.clone().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hack.bps");
        let pins = [RawCheat {
            address: 0x0055,
            value: 9,
            compare: None,
            enabled: true,
        }];
        let written = crate::patch_recorder::write_patch_files(&rec, &pins, &path).unwrap();
        assert_eq!(written, [path.clone(), dir.path().join("hack.pins.toml")]);
        let bps = std::fs::read(&path).unwrap();
        let patched = crate::patch::apply_bps(&rom, &bps).expect("the saved patch applies");
        assert_eq!(patched, rec.edited(), "the recorder's image");
        // The live console's ROM, byte for byte.
        let nes = core.nes.as_mut().unwrap();
        let live_prg: Vec<u8> = (0..0x4000)
            .map(|o| nes.debug_peek_rom(RomSpace::Prg, o).unwrap())
            .collect();
        let live_chr: Vec<u8> = (0..0x2000)
            .map(|o| nes.debug_peek_rom(RomSpace::Chr, o).unwrap())
            .collect();
        assert_eq!(&patched[16..16 + 0x4000], &live_prg[..]);
        assert_eq!(&patched[16 + 0x4000..], &live_chr[..]);
        assert_eq!(&patched[..16], &rom[..16], "the header is untouched");
        assert_eq!(patched[16 + 0x100], 0xEA, "the last write of a byte wins");
        // The sidecar is the one the patch names.
        let meta = String::from_utf8(crate::patch::bps_metadata(&bps).unwrap().to_vec()).unwrap();
        let text = std::fs::read_to_string(&written[1]).unwrap();
        let got = crate::patch_recorder::verify_sidecar(&meta, "hack.pins.toml", &text).unwrap();
        assert_eq!(got, pins);
    }

    /// v3.7.0 (maintainer decision 2026-11-08) — a movie recording (and a
    /// `TAStudio` session) is refused while the session's ROM carries a live
    /// edit, and allowed again after "Reset edits", which also puts the clean
    /// bytes back into the console. RAM pins alone (raw cheats) do not refuse
    /// it. The entry points' use of `recording_refusal` is pinned by
    /// `app::tests::every_recording_entry_point_refuses_live_rom_edits`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn recording_is_refused_over_live_rom_edits_until_they_are_reset() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = rom_patch_core(&rom);
        assert_eq!(core.recording_refusal(), None, "a clean session records");
        // RAM pins only: still allowed.
        core.raw_cheats = vec![RawCheat {
            address: 0x0010,
            value: 1,
            compare: None,
            enabled: true,
        }];
        core.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(core.recording_refusal(), None, "pins are not ROM edits");
        assert_eq!(core.session_refusal(), None, "pins do not refuse a session");
        // A ROM edit lands: recording is refused, naming the way out.
        core.debug_pokes.push(DebugPoke::Rom {
            space: rustynes_core::RomSpace::Chr,
            offset: 0x20,
            value: 0x5A,
        });
        core.produce_one_frame(&inputs, &mut sinks);
        let why = core.recording_refusal().expect("refused with an edit");
        assert!(
            why.contains("save the patch") && why.contains("reset the edits"),
            "{why}"
        );
        // v3.7.0 (#646 review): playback and netplay are refused too.
        let why = core
            .session_refusal()
            .expect("a session is refused with an edit");
        assert!(
            why.contains("movie") && why.contains("netplay") && why.contains("reset the edits"),
            "{why}"
        );
        // A TAStudio session refuses the reset (and any edit) like a movie.
        core.tas_session_active = true;
        core.debug_pokes.push(DebugPoke::RomReset);
        core.produce_one_frame(&inputs, &mut sinks);
        assert!(matches!(&core.rom_write_status, Some(Err(w)) if w.contains("TAStudio")));
        assert!(
            core.recording_refusal().is_some(),
            "the refused reset changed nothing"
        );
        core.tas_session_active = false;
        // Reset: the clean byte is back in the console and recording is allowed.
        core.debug_pokes.push(DebugPoke::RomReset);
        core.produce_one_frame(&inputs, &mut sinks);
        assert!(matches!(&core.rom_write_status, Some(Ok(m)) if m.contains("1 byte")));
        assert_eq!(core.recording_refusal(), None, "allowed after reset");
        assert_eq!(core.rom_writes, 0);
        let nes = core.nes.as_mut().unwrap();
        assert_eq!(
            nes.debug_peek_rom(rustynes_core::RomSpace::Chr, 0x20),
            Some(rom[16 + 0x4000 + 0x20]),
            "the clean byte is back"
        );
    }

    /// v3.7.0 — reinstalling the same image (netplay start, movie load)
    /// restarts the recorder clean, since the new console has no edit; a
    /// console of another image drops it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reinstalling_a_console_restarts_or_drops_the_recorder() {
        let rom = synth_nrom();
        let mut core = rom_patch_core(&rom);
        core.rom_patch.as_mut().unwrap().set_prg(5, 0x99).unwrap();
        core.rom_writes = 1;
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(
            !core.rom_patch.as_ref().unwrap().has_edits(),
            "restarted clean"
        );
        assert_eq!(core.rom_writes, 0);
        let mut other = rom;
        other[16 + 5] = 0x42;
        core.set_nes(Nes::from_rom(&other).unwrap());
        assert!(core.rom_patch.is_none(), "another image is not recorded");
    }

    /// v1.7.0 "Forge" Workstream H4 — the lag-frame tally. The synth NROM loops
    /// `JMP self` and never reads `$4016`/`$4017`, so every produced forward
    /// frame is a lag frame; a rewind step never re-runs a frame so it cannot
    /// add to the tally; and `reset_lag_frames` clears it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lag_frames_count_unpolled_forward_frames() {
        let rom = synth_nrom();
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();

        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&rom).unwrap());
        assert_eq!(core.lag_frames(), 0, "fresh core starts at 0");

        // Three forward frames of a never-polling program → three lag frames.
        for _ in 0..3 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert_eq!(core.lag_frames(), 3, "every unpolled forward frame counts");

        // A rewind step re-presents a prior frame without re-running one, so the
        // tally is unchanged (rewind needs the ring enabled to actually step,
        // but the counter is only touched on the non-rewind branch regardless).
        let mut rewind = inputs;
        rewind.rewind_held = true;
        core.produce_one_frame(&rewind, &mut sinks);
        assert_eq!(core.lag_frames(), 3, "a rewind step adds no lag frame");

        // Reset clears the tally (a fresh session).
        core.reset_lag_frames();
        assert_eq!(core.lag_frames(), 0, "reset_lag_frames zeroes the counter");
    }

    #[test]
    fn turbo_strobes_only_masked_buttons() {
        let mask = Buttons::A | Buttons::B;
        let held = Buttons::A | Buttons::RIGHT; // A is turbo, RIGHT is not.
        // period 1: on at even frames, off at odd.
        assert_eq!(apply_turbo(held, 0, mask, 1), Buttons::A | Buttons::RIGHT);
        assert_eq!(apply_turbo(held, 1, mask, 1), Buttons::RIGHT); // A suppressed
        assert_eq!(apply_turbo(held, 2, mask, 1), Buttons::A | Buttons::RIGHT);
        // RIGHT (non-turbo) is never suppressed.
        for f in 0..8 {
            assert!(apply_turbo(held, f, mask, 1).contains(Buttons::RIGHT));
        }
    }

    #[test]
    fn turbo_period_widens_the_strobe() {
        let mask = Buttons::A;
        let held = Buttons::A;
        // period 2: on for frames 0,1 then off for 2,3 (a 4-frame cycle).
        assert!(apply_turbo(held, 0, mask, 2).contains(Buttons::A));
        assert!(apply_turbo(held, 1, mask, 2).contains(Buttons::A));
        assert!(!apply_turbo(held, 2, mask, 2).contains(Buttons::A));
        assert!(!apply_turbo(held, 3, mask, 2).contains(Buttons::A));
        assert!(apply_turbo(held, 4, mask, 2).contains(Buttons::A));
    }

    #[test]
    fn turbo_off_is_identity() {
        let held = Buttons::A | Buttons::B | Buttons::START;
        // Empty mask = byte-identical regardless of frame/period.
        for f in 0..10 {
            assert_eq!(apply_turbo(held, f, Buttons::empty(), 2), held);
        }
        // Period 0 is clamped to 1 (no divide-by-zero), still identity for an
        // empty mask and a deterministic strobe for a non-empty one.
        assert_eq!(apply_turbo(held, 0, Buttons::A, 0), held);
        assert_eq!(apply_turbo(held, 1, Buttons::A, 0), held & !Buttons::A);
    }

    #[test]
    fn effective_frame_duration_scales_inversely_with_speed() {
        let mut core = EmuCore::new();
        let base = core.frame_duration;
        // Speed 1.0 is the console rate exactly (the determinism-safe default).
        core.speed = 1.0;
        assert_eq!(core.effective_frame_duration(), base);
        // 200% halves the period (twice the frames/sec). The `div_f32` runs in
        // f32, so allow ~1 us of rounding (far below any pacing concern).
        core.speed = 2.0;
        let half = core.effective_frame_duration();
        assert!(
            (half.as_secs_f64() - base.as_secs_f64() / 2.0).abs() < 1e-6,
            "200% should halve the period"
        );
        // 50% doubles it.
        core.speed = 0.5;
        let twice = core.effective_frame_duration();
        assert!(
            (twice.as_secs_f64() - base.as_secs_f64() * 2.0).abs() < 1e-6,
            "50% should double the period"
        );
    }

    #[test]
    fn effective_frame_duration_clamps_degenerate_speed() {
        let mut core = EmuCore::new();
        // A zero / negative speed cannot produce a zero / infinite period.
        core.speed = 0.0;
        assert!(core.effective_frame_duration() > Duration::ZERO);
        core.speed = -1.0;
        assert!(core.effective_frame_duration() > Duration::ZERO);
        // An absurdly high speed is capped (period stays non-trivial).
        core.speed = 1_000.0;
        assert!(core.effective_frame_duration() > Duration::ZERO);
    }

    // ---- v2.9.0: a movie session must not write its RAM over the .sav ------

    /// NROM with the battery bit: writes `$A5` to `$6000`, then loops.
    #[cfg(not(target_arch = "wasm32"))]
    fn battery_rom() -> Vec<u8> {
        let mut v = b"NES\x1A".to_vec();
        v.extend_from_slice(&[1, 1, 0x02, 0]);
        v.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x4000];
        // C000: LDA #$A5 / STA $6000 / JMP $C005
        prg[..8].copy_from_slice(&[0xA9, 0xA5, 0x8D, 0x00, 0x60, 0x4C, 0x05, 0xC0]);
        prg[0x3FFC] = 0x00;
        prg[0x3FFD] = 0xC0;
        v.extend_from_slice(&prg);
        v.extend(core::iter::repeat_n(0u8, 0x2000));
        v
    }

    /// v3.6.2, `CodeRabbit` on #640 (round 5): a setting changed while paused
    /// reaches the console only at the top of the next frame produced, so a
    /// power-on recording started before that frame captured the previous
    /// one. `prepare_power_on_recording` applies the configured options
    /// first; the recording then captures them.
    #[test]
    fn a_power_on_recording_captures_the_options_configured_now() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&battery_rom()).unwrap());
        // As for a dump the correction is on by default for.
        core.game_correction_default = true;
        core.nes.as_mut().unwrap().set_coherent_midline_copy(true);
        // Changed in Settings while paused: no frame has run since.
        core.disable_game_corrections = true;
        core.disable_sprite_limit = true;
        core.cpu_overclock = 2;
        core.prepare_power_on_recording();
        let nes = core.nes.as_mut().unwrap();
        assert!(!nes.coherent_midline_copy(), "the corrections turned off");
        assert!(nes.sprite_limit_disabled(), "the sprite limit removed");
        assert_eq!(nes.cpu_overclock(), 2, "the overclock applied");
        core.movie.start_recording_power_on(nes, false);
        let movie = core.movie.finish_recording().unwrap();
        assert!(
            !movie.options.coherent_midline_copy,
            "the movie records it off"
        );
    }

    /// v3.6.2, Antigravity on #640 (round 6): a branch recording and a
    /// netplay handshake taken while paused saw the options of the last frame
    /// produced. Idle, the sync applies the configured ones; under a playing
    /// movie it leaves the movie's options alone.
    #[test]
    fn captures_while_paused_see_the_configured_options_only_when_idle() {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&battery_rom()).unwrap());
        let before = core.netplay_identity().unwrap();
        core.disable_sprite_limit = true;
        let after = core.netplay_identity().unwrap();
        assert!(
            core.nes.as_ref().unwrap().sprite_limit_disabled(),
            "the handshake syncs the option first"
        );
        assert_ne!(before, after, "and the identity carries it");
        core.movie
            .start_recording_branch(core.nes.as_mut().unwrap(), false);
        assert!(
            core.movie
                .finish_recording()
                .unwrap()
                .options
                .sprite_limit_disabled,
            "a branch after the sync records the configured option"
        );

        // A playing movie keeps its own options.
        let mut player = EmuCore::new();
        player.set_nes(Nes::from_rom(&battery_rom()).unwrap());
        let movie = rustynes_core::MovieRecorder::power_on(player.nes.as_ref().unwrap()).finish();
        player
            .movie
            .start_playback(player.nes.as_mut().unwrap(), movie)
            .unwrap();
        player.disable_sprite_limit = true;
        player.sync_idle_player_options();
        assert!(
            !player.nes.as_ref().unwrap().sprite_limit_disabled(),
            "not under playback"
        );
    }

    /// v3.6.2, Antigravity on #640 (round 9): a movie started while paused
    /// captures the player's options, and puts them back when it stops. The
    /// app's three playback entry points sync first, as here, so what comes
    /// back is the configured setting rather than the last frame's. Without
    /// the sync the stale setting is what playback restores.
    #[test]
    fn playback_started_after_the_sync_gives_back_the_configured_options() {
        for synced in [false, true] {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&battery_rom()).unwrap());
            let movie = rustynes_core::MovieRecorder::power_on(core.nes.as_ref().unwrap()).finish();
            core.disable_sprite_limit = true;
            if synced {
                core.sync_idle_player_options();
            }
            core.movie
                .start_playback(core.nes.as_mut().unwrap(), movie)
                .unwrap();
            assert!(
                !core.nes.as_ref().unwrap().sprite_limit_disabled(),
                "synced {synced}: the movie runs under its own options"
            );
            core.movie.stop_playback(core.nes.as_mut());
            assert_eq!(
                core.nes.as_ref().unwrap().sprite_limit_disabled(),
                synced,
                "synced {synced}: what playback gives back"
            );
        }
    }

    /// Copilot on #561: starting a power-on movie cleared the live save RAM,
    /// and the next periodic comparison wrote those zeros over the `.sav`.
    /// Through [`EmuCore::start_sandboxed_session`] the file keeps the game's
    /// save, and no later comparison has anything to write.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_power_on_movie_does_not_overwrite_the_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&battery_rom()).unwrap());
        assert!(core.attach_battery(Some(dir.path())).is_none());
        let path = core.battery.as_ref().unwrap().path().to_path_buf();
        for _ in 0..3 {
            core.nes.as_mut().unwrap().run_frame();
        }
        // Not yet flushed: the session start must write it first.
        assert!(!path.exists());

        let began = core.start_sandboxed_session(|core| {
            rustynes_core::power_on_for_movie(core.nes.as_mut().unwrap());
            true
        });
        assert!(began);
        assert_eq!(
            core.nes.as_ref().unwrap().sram()[0],
            0,
            "the movie starts cleared"
        );
        assert_eq!(
            std::fs::read(&path).unwrap()[0],
            0xA5,
            "the game's save was written first"
        );
        for _ in 0..crate::battery_save::CHECK_PERIOD_FRAMES * 2 {
            assert!(
                core.battery_due_write(false).is_none(),
                "nothing may reach the .sav"
            );
        }
        assert_eq!(std::fs::read(&path).unwrap()[0], 0xA5, "the save survived");
    }

    /// A movie that plays to its own end leaves the game running on the movie's
    /// save RAM with nothing kept, which has to be said for as long as it is so:
    /// from the start of the movie, past its end, until the game is loaded again.
    /// Not for a game with no battery.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn saving_stays_marked_off_after_a_movie_has_ended() {
        let dir = tempfile::tempdir().unwrap();
        let load = |core: &mut EmuCore, rom: &[u8]| {
            core.detach_battery();
            core.set_nes(Nes::from_rom(rom).unwrap());
            assert!(core.attach_battery(Some(dir.path())).is_none());
            assert!(!core.saving_is_off(), "loaded");
        };
        for (rom, battery) in [(battery_rom(), true), (synth_nrom(), false)] {
            let mut core = EmuCore::new();
            load(&mut core, &rom);
            let mut movie =
                rustynes_core::MovieRecorder::power_on(core.nes.as_ref().unwrap()).finish();
            movie.frames = vec![rustynes_core::FrameInput::default(); 3];
            assert!(core.start_sandboxed_session(|core| {
                let nes = core.nes.as_mut().unwrap();
                core.movie.start_playback(nes, movie).is_ok()
            }));
            assert_eq!(core.saving_is_off(), battery, "while it plays");
            for _ in 0..6 {
                core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            }
            assert!(!core.movie.is_playing(), "it has ended by itself");
            assert_eq!(core.saving_is_off(), battery, "after its end");
            load(&mut core, &rom);
            core.save_let_go = Some(SaveLetGo {
                battery: None,
                disk: None,
            });
            core.clear_rom();
            assert!(!core.saving_is_off(), "closed");
        }
    }

    /// v3.8.2: after a movie, a power cycle gives the game its own save back and
    /// saving goes on. Not while the movie plays, nor while `TAStudio` or netplay
    /// has the console, and no movie byte reaches the file by any of it: not the
    /// movie's save RAM, and not a step back into the movie.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_power_cycle_after_a_movie_brings_saving_back() {
        let dir = tempfile::tempdir().unwrap();
        let rom = battery_rom();
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).unwrap());
        assert!(core.attach_battery(Some(dir.path())).is_none());
        let path = core.battery.as_ref().unwrap().path().to_path_buf();
        let nes = core.nes.as_mut().unwrap();
        nes.enable_rewind();
        nes.sram_mut()[0x10] = 0x77; // the player's; the program never writes it
        let mut movie = rustynes_core::MovieRecorder::power_on(nes).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 3];
        assert!(core.start_sandboxed_session(|core| {
            let nes = core.nes.as_mut().unwrap();
            core.movie.start_playback(nes, movie).is_ok()
        }));
        let players = std::fs::read(&path).unwrap();
        assert_eq!(players[0x10], 0x77);
        let live = |core: &EmuCore| core.nes.as_ref().unwrap().sram()[0x10];

        assert!(!core.power_cycle_console(false), "the movie plays");
        assert!(core.saving_is_off());
        for _ in 0..6 {
            core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        }
        assert!(!core.movie.is_playing(), "it has ended by itself");
        core.nes.as_mut().unwrap().sram_mut()[0x10] = 0x11; // the movie's
        assert!(!core.power_cycle_console(true), "netplay has the console");
        core.tas_session_active = true;
        assert!(!core.power_cycle_console(false), "TAStudio has it");
        core.tas_session_active = false;
        assert!(core.saving_is_off() && core.battery_due_write(false).is_none());
        assert_eq!(live(&core), 0x11, "a cycle keeps the RAM it finds");
        assert_ne!(core.nes.as_ref().unwrap().rewind_len(), 0, "fixture");

        assert!(core.power_cycle_console(false));
        assert!(!core.saving_is_off());
        assert_eq!(live(&core), 0x77, "the player's save");
        assert_eq!(core.nes.as_ref().unwrap().rewind_len(), 0);
        assert!(core.flush_battery_now());
        assert_eq!(std::fs::read(&path).unwrap(), players, "and the file's");
        core.nes.as_mut().unwrap().sram_mut()[0x10] = 0x78;
        assert!(core.flush_battery_now());
        assert_eq!(std::fs::read(&path).unwrap()[0x10], 0x78, "saving goes on");
        // Nothing was let go, so another cycle is a plain one.
        assert!(!core.power_cycle_console(false));
        assert_eq!(live(&core), 0x78);
    }

    /// v3.8.2: the same for a disk game, whose save is the disk.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_power_cycle_after_a_session_brings_the_disk_back() {
        let dir = tempfile::tempdir().unwrap();
        let nes = Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
        let pristine = *nes.rom_sha256();
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));
        run_until_disk_dirty(core.nes.as_mut().unwrap());
        let players = core.nes.as_ref().unwrap().disk_image_bytes();
        assert!(core.start_sandboxed_session(|_| true));
        let path = core
            .save_let_go
            .as_ref()
            .unwrap()
            .disk
            .as_ref()
            .unwrap()
            .0
            .path
            .clone();
        // The session's disk: a movie brings one in its start state.
        let mut other = synthetic_fds_disk();
        *other.last_mut().unwrap() = 0x5A;
        let mut theirs = Nes::from_disk(&other, &disk_writing_fds_bios()).unwrap();
        theirs.set_rom_identity(pristine);
        core.nes
            .as_mut()
            .unwrap()
            .restore(&theirs.snapshot())
            .unwrap();
        // Not `assert_eq!` on a disk: a failure would print all of it.
        let live = |core: &EmuCore| core.nes.as_ref().unwrap().disk_image_bytes();
        assert!(live(&core) != players, "fixture: the session's own disk");

        assert!(core.power_cycle_console(false));
        assert!(!core.saving_is_off());
        assert!(live(&core) == players, "the player's disk");
        // Work the panels queued for this game (`after_ui::For::Game`) is still its own.
        assert_eq!(*core.nes.as_ref().unwrap().rom_sha256(), pristine);
        assert!(
            core.fds_due_write(true).is_none(),
            "the file has it already"
        );
        assert!(core.flush_battery_now());
        assert!(std::fs::read(&path).unwrap() == players);
        run_until_disk_dirty(core.nes.as_mut().unwrap());
        assert!(core.fds_due_write(true).is_some(), "saving goes on");
    }

    /// A loaded state can put another disk in the drive than the file holds. The file follows
    /// it, as the battery's does (v3.8.3): it kept the one from before.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_disk_file_follows_a_loaded_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut disk = synthetic_fds_disk();
        let nes = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
        let pristine = *nes.rom_sha256();
        *disk.last_mut().unwrap() = 0x5A;
        let mut other = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
        other.set_rom_identity(pristine);
        let states = [nes.snapshot(), other.snapshot()];
        let disks = [nes.disk_image_bytes(), other.disk_image_bytes()];
        assert!(disks[0] != disks[1], "fixture");
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));
        core.restore_state_blob(&states[0]).unwrap();
        assert!(core.fds_due_write(true).is_none(), "nothing new");
        for n in [1, 0] {
            core.restore_state_blob(&states[n]).unwrap();
            let write = core.fds_due_write(true).expect("the state's disk");
            assert!(write.bytes == disks[n]);
            assert!(core.fds_due_write(true).is_none());
        }
    }

    /// v3.8.2 (review on #838): what is put back after a session is the disk as it
    /// was when THAT session began. A start that was refused, a flush with no session
    /// after it and one that failed each came before newer progress, and must not
    /// bring theirs back.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_session_gives_back_the_disk_it_found() {
        // The game's progress `n`: a disk that differs, and a write of the game's.
        let progress = |core: &mut EmuCore, n: u8| {
            let mut disk = synthetic_fds_disk();
            *disk.last_mut().unwrap() = n;
            let mut nes = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
            let live = core.nes.as_mut().unwrap();
            nes.set_rom_identity(*live.rom_sha256());
            live.restore(&nes.snapshot()).unwrap();
            live.clear_disk_dirty();
            run_until_disk_dirty(live);
        };
        let last = |disk: &[u8]| *disk.last().unwrap();
        let connect = |core: &mut EmuCore, session: bool| {
            if core.flush_battery_now() {
                let before = core.before_session();
                if session {
                    progress(core, 9); // the session's
                    core.release_battery_for_session(before);
                }
            }
        };
        for attempt in [
            "a refused movie",
            "a refused netplay",
            "a flush",
            "a failed flush",
        ] {
            for netplay in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let nes = Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
                let pristine = *nes.rom_sha256();
                let mut core = EmuCore::new();
                core.set_nes(nes);
                core.bind_fds_save(Some(pristine), Some(dir.path()));
                let path = core.fds_save.as_ref().unwrap().path.clone();
                progress(&mut core, 1);
                match attempt {
                    "a refused movie" => assert!(!core.start_sandboxed_session(|_| false)),
                    "a refused netplay" => connect(&mut core, false),
                    "a flush" => assert!(core.flush_battery_now()),
                    _ => {
                        // A directory where the file goes: the write fails.
                        std::fs::create_dir_all(path.join("in the way")).unwrap();
                        assert!(!core.start_sandboxed_session(|_| true));
                        std::fs::remove_dir_all(&path).unwrap();
                    }
                }
                assert!(!core.saving_is_off(), "{attempt}: no session");

                progress(&mut core, 2);
                assert!(core.flush_battery_now());
                assert_eq!(last(&std::fs::read(&path).unwrap()), 2, "fixture");
                progress(&mut core, 3);
                if netplay {
                    connect(&mut core, true);
                } else {
                    assert!(core.start_sandboxed_session(|core| {
                        progress(core, 9); // the session's
                        true
                    }));
                }
                assert!(core.power_cycle_console(false), "{attempt}");
                let live = core.nes.as_ref().unwrap().disk_image_bytes();
                assert_eq!(last(&live), 3, "{attempt}: the newest progress");
                assert!(core.flush_battery_now());
                assert_eq!(last(&std::fs::read(&path).unwrap()), 3, "{attempt}");
            }
        }
    }

    /// v3.8.2 (review on #838): netplay powers the console on inside the tick that
    /// completes the handshake, and hands over the game as it was right then: once,
    /// and not on any connecting tick before it, for each would cost a snapshot.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_netplay_session_hands_over_the_game_it_begins_on() {
        use crate::netplay_ui::{NetplayPhase, NetplayUi};
        use rustynes_core::Buttons;
        use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

        let boot = || Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
        // The game's progress `n`, written to its disk.
        let progress = |live: &mut Nes, n: u8| {
            let mut disk = synthetic_fds_disk();
            *disk.last_mut().unwrap() = n;
            let mut nes = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
            nes.set_rom_identity(*live.rom_sha256());
            live.restore(&nes.snapshot()).unwrap();
            live.clear_disk_dirty();
            run_until_disk_dirty(live);
        };
        let identity = rustynes_netplay::SessionIdentity::of(&boot());
        let probe = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let address = probe.local_addr().unwrap();
        drop(probe);

        let dir = tempfile::tempdir().unwrap();
        let mut core = EmuCore::new();
        let nes = boot();
        let pristine = *nes.rom_sha256();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));
        let mut host = NetplayUi::default();
        host.start_host(address.port(), 2, identity);
        for n in 1..=3 {
            // More than the app allows: whatever changes while it waits counts.
            progress(core.nes.as_mut().unwrap(), n);
            assert!(core.flush_battery_now());
            host.tick(core.nes.as_mut().unwrap(), Buttons::empty());
            assert_eq!(host.phase(), NetplayPhase::Connecting);
            assert!(host.take_before_session().is_none(), "no session yet");
        }

        let mut guest = NetplayUi::default();
        guest.start_join(address, identity);
        let mut theirs = boot();
        let before = (0..500)
            .find_map(|_| {
                guest.tick(&mut theirs, Buttons::empty());
                host.tick(core.nes.as_mut().unwrap(), Buttons::empty());
                std::thread::sleep(std::time::Duration::from_millis(1));
                let before = host.take_before_session();
                assert_eq!(before.is_some(), host.phase() == NetplayPhase::InGame);
                before
            })
            .expect("the session began");
        host.tick(core.nes.as_mut().unwrap(), Buttons::empty());
        assert!(host.take_before_session().is_none(), "once");
        assert!(before.lost.is_some(), "the write that the power-on cut off");
        core.release_battery_for_session(before);

        // The session's own writes, which the Power Cycle after it takes away.
        progress(core.nes.as_mut().unwrap(), 9);
        assert!(core.fds_due_write(true).is_none(), "not the player's");
        host.leave();
        core.power_cycle_console(false);
        let disk = core.nes.as_ref().unwrap().disk_image_bytes();
        assert_eq!(*disk.last().unwrap(), 3);
    }

    /// v3.8.2 (review on #838): a write under way when a session is refused is not
    /// lost. Nothing is reported, and the game may finish it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_refused_session_reports_no_lost_disk_write() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
        // Stop inside a write: the wire is not a whole disk, and the drive turns.
        let half = |nes: &mut Nes| {
            let at = nes.disk_refusal();
            let why = nes.take_last_disk_save_refusal();
            nes.set_disk_refusal(at);
            why.is_some()
        };
        assert!((0..4_000_000).any(|_| {
            nes.step_instruction();
            half(&mut nes)
        }));
        let pristine = *nes.rom_sha256();
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));
        let before = core.nes.as_ref().unwrap().disk_refusal();
        assert!(!core.start_sandboxed_session(|_| false));
        assert_eq!(core.nes.as_ref().unwrap().disk_refusal(), before);
        assert!(half(core.nes.as_mut().unwrap()), "still to be told");
    }

    /// v3.8.2: a disk save that must be left as it is (`FdsBoot::keep_save`) is not
    /// bound, and the Power Cycle that follows a session does not bind it either.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_power_cycle_does_not_bind_a_save_that_is_kept_as_it_is() {
        let nes = Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
        let pristine = *nes.rom_sha256();
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), None);
        assert!(core.start_sandboxed_session(|_| true));
        assert!(!core.power_cycle_console(false), "nothing to give back");
        run_until_disk_dirty(core.nes.as_mut().unwrap());
        assert!(core.fds_due_write(true).is_none());
    }

    /// v3.8.2: and in the browser, where the save is read back from its record
    /// and the game waits for it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_power_cycle_after_a_session_reads_the_browser_save_again() {
        let rom = crate::web_battery::tests::rom(true);
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).unwrap());
        let sha = core.begin_web_battery().expect("persists");
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(Ok(None))),
            (true, None)
        );
        assert_eq!(core.web_power_cycle_console(false), None, "bound");
        core.nes.as_mut().unwrap().sram_mut()[0x10] = 0x77;
        let store = core.web_battery_due(true).pop().expect("unsaved");
        let stored = store.bytes().to_vec();
        assert!(core.web_battery_written(store, true).is_none());
        assert!(core.web_battery.release());
        core.nes.as_mut().unwrap().sram_mut()[0x10] = 0x11; // the session's

        assert_eq!(core.web_power_cycle_console(true), None, "netplay");
        assert!(core.web_saving_is_off());
        assert_eq!(core.web_power_cycle_console(false), Some(sha));
        assert!(core.web_battery.is_pending(), "the game waits for the read");
        assert_eq!(
            core.nes.as_ref().unwrap().sram()[0x10],
            0,
            "never the session's"
        );
        assert_eq!(
            core.restore_web_battery(sha, crate::web_battery::tests::just(Ok(Some(stored)))),
            (true, None)
        );
        assert_eq!(core.nes.as_ref().unwrap().sram()[0x10], 0x77);
        assert!(!core.web_saving_is_off());
    }

    /// A session that fails to start (a movie for another ROM) changes nothing,
    /// so the cartridge keeps saving.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_movie_that_does_not_start_leaves_saving_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&battery_rom()).unwrap());
        assert!(core.attach_battery(Some(dir.path())).is_none());
        assert!(!core.start_sandboxed_session(|_| false));
        assert!(core.battery.is_some());
    }

    /// v2.9.9 (NF-12) — installing a new game ends the movie session.
    ///
    /// A `.rnm` belongs to the ROM it was recorded on, and both halves of a
    /// session hold that game's options against the console every frame
    /// (`MovieUi::before_frame` -> `apply_live`). Before v2.9.9 no install
    /// touched `emu.movie`, so after Open ROM the old game's mirroring
    /// override and Game Genie codes were forced onto the new one -- and stayed
    /// after the movie ended, since `stop_playback` then "restored" the old
    /// game's player options -- while a recording kept saving the new game's
    /// input under the old game's identity. The re-audit's probe showed an
    /// MMC3 game left with a forced Horizontal override and a foreign code.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn installing_a_new_game_ends_the_movie_session() {
        use rustynes_core::rustynes_mappers::Mirroring;
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let rom_a = synth_nrom();
        // Same program, another image: a distinct identity.
        let mut rom_b = synth_nrom();
        rom_b[16 + 0x100] = 0xEA;

        // Game A carries an override and a code into its movie options.
        let game_a = || {
            let mut a = Nes::from_rom(&rom_a).unwrap();
            a.set_mirroring_override(Some(Mirroring::Horizontal));
            a.add_genie_code("SXIOPO").unwrap();
            a
        };
        let a_sha = *game_a().rom_sha256();

        for record in [true, false] {
            let mut core = EmuCore::new();
            core.set_nes(game_a());
            if record {
                core.movie
                    .start_recording_branch(core.nes.as_mut().unwrap(), false);
            } else {
                let mut probe = game_a();
                let mut rec = rustynes_core::MovieRecorder::from_current_state(&probe);
                for _ in 0..30 {
                    rec.capture(&probe);
                    probe.run_frame();
                }
                let movie = rec.finish();
                core.movie
                    .start_playback(core.nes.as_mut().unwrap(), movie)
                    .unwrap();
            }
            core.produce_one_frame(&inputs, &mut sinks);

            core.set_nes(Nes::from_rom(&rom_b).unwrap());
            assert!(
                !core.movie.is_recording() && !core.movie.is_playing(),
                "record={record}: the movie survived the ROM install"
            );
            for _ in 0..3 {
                core.produce_one_frame(&inputs, &mut sinks);
            }
            let b = core.nes.as_ref().unwrap();
            assert_eq!(b.mirroring_override(), None, "record={record}");
            assert_eq!(b.genie_codes().count(), 0, "record={record}");
            // A recording is handed back for the caller to offer for saving,
            // under the game it was recorded on.
            let handed = core.take_interrupted_recording();
            if record {
                let m = handed.expect("the interrupted recording is kept");
                assert_eq!(m.rom_sha256, a_sha);
            } else {
                assert!(handed.is_none(), "playback has nothing to save");
            }
        }
    }

    /// A synthetic 8 KiB FDS BIOS: a `JMP $E000` idle loop at the reset vector
    /// and an `RTI` for NMI / IRQ (the mobile bridge's test fixture). Enough
    /// for the core to build the disk system; the real `disksys.rom` is
    /// Nintendo IP and is never committed.
    #[cfg(not(target_arch = "wasm32"))]
    fn synthetic_fds_bios() -> Vec<u8> {
        let mut bios = vec![0u8; 8 * 1024];
        bios[..3].copy_from_slice(&[0x4C, 0x00, 0xE0]); // $E000: JMP $E000
        bios[0x80] = 0x40; // $E080: RTI
        bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
        bios
    }

    /// A one-sided fwNES-headed disk image: the disk-info block signature is
    /// all the container parser needs.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn synthetic_fds_disk() -> Vec<u8> {
        let mut disk = vec![0u8; 16 + 65_500];
        disk[..4].copy_from_slice(b"FDS\x1A");
        disk[4] = 1;
        disk[16] = 0x01;
        disk[17..31].copy_from_slice(b"*NINTENDO-HVC*");
        disk
    }

    /// v2.9.9 (NF-17) — an FDS game keeps one save identity across its own
    /// disk saves.
    ///
    /// The desktop boots the `.fds.sav` image when one exists, and
    /// `Nes::from_disk*` hashes the bytes it is given, so after the game's
    /// first disk save every launch reported a DIFFERENT `rom_sha256`: the
    /// save-state slots and the cheat file, both keyed on it, were not found
    /// ("slot 1 is empty and the cheat list is gone"). The identity is the
    /// image as loaded before any disk write -- the hash the app already
    /// keeps in `fds_disk_sha256` to key the `.fds.sav` itself.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_fds_game_keeps_its_identity_after_a_disk_save() {
        let bios = synthetic_fds_bios();
        let pristine = synthetic_fds_disk();
        let pristine_sha = *Nes::from_disk(&pristine, &bios).unwrap().rom_sha256();
        // The game wrote to its disk; the next launch boots this image.
        let mut saved = pristine;
        saved[16 + 0x40] = 0x5A;
        let booted = Nes::from_disk(&saved, &bios).unwrap();
        assert_ne!(*booted.rom_sha256(), pristine_sha, "fixture: images differ");

        // The load path's key for the cheat file, and the core's slot key.
        assert_eq!(save_identity(&booted, Some(pristine_sha)), pristine_sha);
        let mut core = EmuCore::new();
        core.set_nes(booted);
        core.fds_disk_sha256 = Some(pristine_sha);
        assert_eq!(core.loaded_rom_sha256(), Some(pristine_sha));
        let (key, _) = core.save_state_blob().unwrap();
        assert_eq!(key, pristine_sha, "the slot key moved with the disk save");

        // v2.9.9 (NF-17, core half) — the load path's boot of the saved image
        // reports the pristine identity from the core itself, so the keys that
        // read `rom_sha256` directly (movies, netplay, per-game, RA) agree.
        let restored = boot_saved_disk(&saved, &bios, 44_100, pristine_sha).unwrap();
        assert_eq!(
            *restored.rom_sha256(),
            pristine_sha,
            "the saved-disk boot kept the written disk's identity"
        );
        assert_eq!(save_identity(&restored, None), pristine_sha);

        // A cartridge ignores a stale FDS key (the load path clears it, but
        // the identity must not depend on that ordering).
        let cart = Nes::from_rom(&synth_nrom()).unwrap();
        let cart_sha = *cart.rom_sha256();
        assert_eq!(save_identity(&cart, Some(pristine_sha)), cart_sha);
        core.set_nes(cart);
        assert_eq!(core.loaded_rom_sha256(), Some(cart_sha));
    }

    /// A synthetic BIOS that writes to the disk: enable disk I/O (`$4023`),
    /// put the drive in write mode with the motor on (`$4025 = $60`, the
    /// core's own drive tests' value), then store `$AB` to `$4024` forever.
    /// Every byte the drive stores marks the image dirty, which is the only
    /// effect the save tests below need from it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn disk_writing_fds_bios() -> Vec<u8> {
        let mut bios = synthetic_fds_bios();
        bios[..18].copy_from_slice(&[
            0xA9, 0x01, 0x8D, 0x23, 0x40, // LDA #$01; STA $4023
            0xA9, 0x60, 0x8D, 0x25, 0x40, // LDA #$60; STA $4025
            0xA9, 0xAB, 0x8D, 0x24, 0x40, // LDA #$AB; STA $4024
            0x4C, 0x0A, 0xE0, // JMP $E00A
        ]);
        bios
    }

    /// Run `nes` until its disk is dirty (the drive spins up first).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn run_until_disk_dirty(nes: &mut Nes) {
        for _ in 0..600 {
            if nes.disk_is_dirty() {
                return;
            }
            nes.run_frame();
        }
        panic!("fixture: the synthetic BIOS never wrote to the disk");
    }

    /// v2.9.9 (NF-16) — a movie, `TAStudio` or netplay session's disk writes
    /// never reach the player's `.fds.sav`.
    ///
    /// v2.9.0 sandboxed the cartridge battery for these sessions, and the FDS
    /// writable disk -- the FDS game's save -- had no counterpart: the
    /// per-frame flush wrote whatever the session's disk held over the
    /// player's file. A player watching a TAS of an FDS game lost their own
    /// disk save to the movie's progress.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_sandboxed_session_never_writes_the_fds_save() {
        let dir = tempfile::tempdir().unwrap();
        let disk = synthetic_fds_disk();
        let mut nes = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
        let pristine = *nes.rom_sha256();
        let path = dir.path().join("fds-saves").join(format!(
            "{}.fds.sav",
            crate::save_state::hex_sha256(&pristine)
        ));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"the player's disk").unwrap();
        run_until_disk_dirty(&mut nes);
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));
        // The game's own writes before the session are the player's: the
        // session start persists them first.
        let players = core.nes.as_ref().unwrap().disk_image_bytes();

        assert!(core.start_sandboxed_session(|_| true));
        assert_eq!(std::fs::read(&path).unwrap(), players, "pre-session flush");
        // The session overwrites the disk; none of it may reach the file,
        // periodic or forced.
        let nes = core.nes.as_mut().unwrap();
        nes.clear_disk_dirty();
        let len = nes.disk_image_bytes().len();
        for _ in 0..30 {
            nes.run_frame();
        }
        assert!(nes.disk_is_dirty(), "fixture: the session wrote");
        for _ in 0..crate::battery_policy::CHECK_PERIOD_FRAMES * 2 {
            assert!(core.fds_due_write(false).is_none(), "periodic write");
        }
        assert!(core.fds_due_write(true).is_none(), "forced write");
        core.detach_battery();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            players,
            "the session's disk reached the player's .fds.sav"
        );
        assert_eq!(players.len(), len);
    }

    /// v3.8.2 (`T-FDS-REFUSAL-REPORT`): run-ahead steps back once a frame, and the
    /// host asks once a second, so a reason lost by the step back was never read.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn run_ahead_keeps_the_reason_a_disk_write_was_not_saved() {
        let mut nes = Nes::from_disk(&synthetic_fds_disk(), &disk_writing_fds_bios()).unwrap();
        run_until_disk_dirty(&mut nes);
        nes.set_disk_side(None);
        let mut ahead = crate::runahead::RunAhead::default();
        ahead.run_frame_ahead(&mut nes, 1);
        ahead.finish(&mut nes);
        assert!(nes.take_disk_save_refusal().is_some());
        // Read once, it is not told again by the next step back.
        ahead.run_frame_ahead(&mut nes, 1);
        ahead.finish(&mut nes);
        assert_eq!(nes.take_disk_save_refusal(), None);
    }

    /// v2.9.9 (NF-16) — the periodic `.fds.sav` check runs once per
    /// `CHECK_PERIOD_FRAMES` calls, not after every frame, and a failed write
    /// is retried although the disk's dirty latch was cleared when the copy
    /// was taken. (The write itself happens with the emu lock released; that
    /// half is `App::flush_fds_save`, which only calls these two.)
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_fds_save_is_checked_once_a_period_and_retried_after_a_failure() {
        let period = crate::battery_policy::CHECK_PERIOD_FRAMES;
        let dir = tempfile::tempdir().unwrap();
        // A FILE where the `fds-saves` directory belongs: every write fails.
        std::fs::write(dir.path().join("fds-saves"), b"").unwrap();
        let disk = synthetic_fds_disk();
        let mut nes = Nes::from_disk(&disk, &disk_writing_fds_bios()).unwrap();
        let pristine = *nes.rom_sha256();
        run_until_disk_dirty(&mut nes);
        let mut core = EmuCore::new();
        core.set_nes(nes);
        core.bind_fds_save(Some(pristine), Some(dir.path()));

        for _ in 1..period {
            assert!(core.fds_due_write(false).is_none(), "checked early");
        }
        let write = core.fds_due_write(false).expect("due at the period");
        let result = write.write();
        assert!(result.is_err(), "fixture: the write fails");
        core.fds_written(&write, &result);
        // The game stops writing (dirty cleared, and nothing re-dirties it
        // here), yet the failed write comes back at the next check.
        assert!(!core.nes.as_ref().unwrap().disk_is_dirty());
        assert!(
            core.fds_due_write(true).is_some(),
            "the failed write retries"
        );
    }

    /// v2.9.9 (NF-13) — a state load or a rewind step clears the history
    /// viewer's timeline.
    ///
    /// Its record index keeps counting across a discontinuity, so an exported
    /// clip paired an anchor from before it with input from both sides and
    /// did not replay (the re-audit's probe: 12,531 differing bytes after a
    /// Reset or a 30-frame rewind). Power Cycle and ROM load already cleared
    /// it; a state load, a rewind step and a Reset (`App::do_reset`) now do.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_state_load_or_a_rewind_clears_the_history_timeline() {
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let mut core = EmuCore::new();
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.enable_rewind_with(rustynes_core::REWIND_DEFAULT_MAX_BYTES, 1);
        core.set_nes(nes);
        for _ in 0..10 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert!(!core.history.is_empty(), "fixture: frames recorded");
        let (_, blob) = core.save_state_blob().unwrap();
        core.restore_state_blob(&blob).unwrap();
        assert!(core.history.is_empty(), "a state load left the timeline");

        for _ in 0..10 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert!(!core.history.is_empty());
        let mut rewind = inputs;
        rewind.rewind_held = true;
        core.produce_one_frame(&rewind, &mut sinks);
        assert!(core.history.is_empty(), "a rewind step left the timeline");
    }

    /// v3.5.0 (`T-MOVIE-INPUT-STREAM`) — an FDS disk swap no longer clears
    /// the history timeline (`T-HISTORY-DISK-SWAP` did, v3.3.0 to v3.4.x,
    /// while a `.rnm` could not record one): the viewer captures the inserted
    /// side with every frame, so a clip spanning a swap replays it, to the
    /// same machine. A refused swap (past the last side, or no FDS game)
    /// changes nothing.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_history_clip_spanning_a_disk_swap_replays_it() {
        let mut sinks = FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        let inputs = quiet_inputs();
        let (disk, bios) = (synthetic_fds_disk(), synthetic_fds_bios());
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_disk(&disk, &bios).unwrap());
        for _ in 0..5 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert!(!core.history.is_empty(), "fixture: frames recorded");
        assert_eq!(
            core.swap_disk(Some(1)),
            None,
            "a one-sided disk has no side 1"
        );
        let before = core.history.len();
        assert_eq!(core.swap_disk(None), Some(1), "eject");
        for _ in 0..4 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert_eq!(core.swap_disk(Some(0)), Some(1), "re-insert side A");
        for _ in 0..4 {
            core.produce_one_frame(&inputs, &mut sinks);
        }
        assert_eq!(
            core.history.len(),
            before + 8,
            "the swaps kept the timeline"
        );
        let live = core.nes.as_ref().unwrap().snapshot();

        let clip = core
            .history
            .export_last_seconds(10.0, 60.0)
            .expect("export");
        assert!(
            clip.frames
                .iter()
                .any(|f| f.extra.is_some_and(|e| e.disk_side.is_none())),
            "the clip spans the eject"
        );
        let clip = rustynes_core::Movie::deserialize(&clip.serialize()).expect("round-trips");
        let mut replay = Nes::from_disk(&disk, &bios).unwrap();
        clip.seek_to_start(&mut replay).expect("seek");
        let mut player = rustynes_core::MoviePlayer::new(&clip);
        while player.apply_next(&mut replay) {
            replay.run_frame();
        }
        assert!(
            replay.snapshot() == live,
            "the clip replays the swap to the live machine"
        );

        let mut nrom = EmuCore::new();
        nrom.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        nrom.produce_one_frame(&inputs, &mut sinks);
        assert_eq!(nrom.next_disk_side(), None);
        assert_eq!(nrom.swap_disk(None), None);
        assert!(!nrom.history.is_empty(), "no disk, nothing changed");
    }

    /// v2.9.9 (NF-22) — `for_each_console` visits both consoles of a cabinet
    /// and the single console otherwise.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn for_each_console_reaches_both_cabinet_consoles() {
        let mut core = EmuCore::new();
        let mut seen = 0;
        core.for_each_console(|_| seen += 1);
        assert_eq!(seen, 0, "no ROM, no console");
        core.set_nes(Nes::from_rom(&synth_nrom()).unwrap());
        core.for_each_console(|nes| nes.set_oam_decay(true));
        assert!(core.nes.as_ref().unwrap().oam_decay_enabled());
        core.set_dual(Box::new(
            rustynes_core::VsDualSystem::from_rom(&synth_nrom()).unwrap(),
        ));
        core.for_each_console(|nes| nes.set_oam_decay(true));
        let dual = core.dual.as_ref().unwrap();
        assert!(dual.main().oam_decay_enabled() && dual.sub().oam_decay_enabled());
    }

    // ---- v3.4.0 (`T-RA-HARDCORE`): hardcore enforced where the frame runs ----

    /// A sinks value with no audio and no RA session.
    #[cfg(not(target_arch = "wasm32"))]
    fn no_sinks<'a>() -> FrameSinks<'a> {
        FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        }
    }

    /// RA forbids slowdown ("Slowdown and frame advance are disabled") but
    /// allows fast forward: under hardcore a speed below 1.0 is paced at the
    /// console rate, a speed above it keeps its period, and the latch comes
    /// from the frame inputs (so no route that set the speed can keep it).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_paces_slowdown_at_full_speed_and_keeps_fast_forward() {
        let mut core = EmuCore::new();
        core.nes = Some(Nes::from_rom(&synth_nrom()).unwrap());
        let base = core.frame_duration;
        let mut hc = quiet_inputs();
        hc.hardcore_blocked = true;
        core.speed = 0.5;
        core.produce_one_frame(&hc, &mut no_sinks());
        assert!(core.hardcore, "the produce path latches hardcore");
        assert_eq!(core.effective_frame_duration(), base, "50% runs at 100%");
        core.speed = 2.0;
        let ff = core.effective_frame_duration();
        assert!(
            (ff.as_secs_f64() - base.as_secs_f64() / 2.0).abs() < 1e-6,
            "fast forward is kept in hardcore"
        );
        core.speed = 0.5;
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        assert!(!core.hardcore);
        let slow = core.effective_frame_duration();
        assert!(
            (slow.as_secs_f64() - base.as_secs_f64() * 2.0).abs() < 1e-6,
            "casual keeps its slowdown"
        );
    }

    /// Movie PLAYBACK is prohibited in hardcore ("scripting/TAS/recorded input
    /// playback"); recording is not. A movie already playing when hardcore
    /// takes effect is stopped on the next frame, whatever started it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_stops_movie_playback_and_keeps_a_recording() {
        let rom = synth_nrom();
        let mut hc = quiet_inputs();
        hc.hardcore_blocked = true;

        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).unwrap());
        let mut probe = Nes::from_rom(&rom).unwrap();
        let mut rec = rustynes_core::MovieRecorder::from_current_state(&probe);
        for _ in 0..30 {
            rec.capture(&probe);
            probe.run_frame();
        }
        core.movie
            .start_playback(core.nes.as_mut().unwrap(), rec.finish())
            .unwrap();
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        assert!(core.movie.is_playing(), "casual: the movie plays");
        core.produce_one_frame(&hc, &mut no_sinks());
        assert!(!core.movie.is_playing(), "hardcore: playback stopped");

        let mut recording = EmuCore::new();
        recording.set_nes(Nes::from_rom(&rom).unwrap());
        recording
            .movie
            .start_recording_branch(recording.nes.as_mut().unwrap(), false);
        recording.produce_one_frame(&hc, &mut no_sinks());
        assert!(
            recording.movie.is_recording(),
            "hardcore: recording allowed"
        );
    }

    /// Game Genie codes are cheats ("mountable cheat devices (`GameShark`, Game
    /// Genie, etc.)"): under hardcore the core runs with none, however they
    /// were added (cheat file, panel, script, a code added mid-session).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_runs_the_frame_without_game_genie_codes() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.add_genie_code("SXIOPO").unwrap();
        let mut core = EmuCore::new();
        core.nes = Some(nes);
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        assert_eq!(
            core.nes.as_ref().unwrap().genie_codes().count(),
            1,
            "casual keeps it"
        );
        let mut hc = quiet_inputs();
        hc.hardcore_blocked = true;
        core.produce_one_frame(&hc, &mut no_sinks());
        assert_eq!(
            core.nes.as_ref().unwrap().genie_codes().count(),
            0,
            "hardcore drops it"
        );
    }

    /// A recording holds the options it captured at its start, Game Genie
    /// codes included, by re-applying them in the movie hook every frame
    /// (`MovieUi::before_frame` -> `HardwareOptions::apply_live`). A recording
    /// that captured a code must therefore not put it back for a hardcore
    /// frame: the codes are removed after the hook, not only before it
    /// (`CodeRabbit` on #613). The recording itself stays, as RA allows.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_runs_a_recording_frame_without_its_captured_codes() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.add_genie_code("SXIOPO").unwrap();
        let mut core = EmuCore::new();
        core.nes = Some(nes);
        core.movie
            .start_recording_branch(core.nes.as_mut().unwrap(), false);
        core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
        assert_eq!(
            core.nes.as_ref().unwrap().genie_codes().count(),
            1,
            "casual: the recording keeps its code"
        );
        let mut hc = quiet_inputs();
        hc.hardcore_blocked = true;
        for _ in 0..2 {
            core.produce_one_frame(&hc, &mut no_sinks());
            assert_eq!(
                core.nes.as_ref().unwrap().genie_codes().count(),
                0,
                "hardcore: the movie hook put the recording's code back"
            );
        }
        assert!(core.movie.is_recording(), "hardcore: recording allowed");
    }

    /// Raw RAM cheats are refused in hardcore (they were since v2.7.0; v3.4.0
    /// pins it): the same enabled cheat that writes RAM in casual writes
    /// nothing in hardcore.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_applies_no_raw_ram_cheat() {
        let cheat = crate::cheats::RawCheat {
            address: 0x0041,
            value: 0x5A,
            compare: None,
            enabled: true,
        };
        for (hardcore, want) in [(false, 0x5A), (true, 0x00)] {
            let mut core = EmuCore::new();
            core.nes = Some(Nes::from_rom(&synth_nrom()).unwrap());
            core.raw_cheats = vec![cheat.clone()];
            let mut inputs = quiet_inputs();
            inputs.hardcore_blocked = hardcore;
            core.produce_one_frame(&inputs, &mut no_sinks());
            assert_eq!(
                core.nes.as_mut().unwrap().peek(0x0041),
                want,
                "hardcore={hardcore}"
            );
        }
    }

    /// Rewind is refused where it happens, not only where `App` folds the
    /// gesture: a held rewind in hardcore runs a forward frame instead.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hardcore_refuses_a_held_rewind() {
        // A rewind step re-presents an earlier frame and runs none, so the
        // frame counter does not advance; a refused rewind runs a frame.
        for (hardcore, runs_forward) in [(false, false), (true, true)] {
            let mut core = EmuCore::new();
            let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
            nes.enable_rewind();
            core.nes = Some(nes);
            for _ in 0..10 {
                core.produce_one_frame(&quiet_inputs(), &mut no_sinks());
            }
            let before = core.nes.as_ref().unwrap().frame();
            let mut rewind = quiet_inputs();
            rewind.rewind_held = true;
            rewind.hardcore_blocked = hardcore;
            core.produce_one_frame(&rewind, &mut no_sinks());
            let after = core.nes.as_ref().unwrap().frame();
            assert_eq!(
                after > before,
                runs_forward,
                "hardcore={hardcore}: {before} -> {after}"
            );
        }
    }

    /// v3.8.4: a cartridge with nothing at `$4100-$4106` has no HD-audio registers, whatever
    /// the bus carries.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn a_floating_bus_is_no_hd_audio_register() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.run_frame();
        assert_ne!(nes.cpu_bus_peek(0x4100), 0, "the bus carries something");
        assert_eq!(EmuCore::peek_hd_audio_regs(&mut nes), [0; 7]);
        // Mapper 132 answers at $4100 (32 KiB of PRG-ROM, 8 KiB of CHR-ROM).
        let mut rom = vec![0xEA; 16 + 0x8000 + 0x2000];
        rom[..16].fill(0);
        rom[..6].copy_from_slice(b"NES\x1A\x02\x01");
        rom[6] = 0x40;
        rom[7] = 0x80;
        let mut nes = Nes::from_rom(&rom).unwrap();
        assert!(nes.cpu_bus_peek_driven(0x4100).is_some());
    }
}
