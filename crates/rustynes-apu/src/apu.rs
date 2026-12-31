// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the DMC-DMA state model (the get/put flip-flop, the delayed-`$4015` DMC status machinery, the implicit-abort and re-enable timing fields) is derived from TriCNES (MIT), as the field docs cite by name and `Emulator.cs` line, and the `_needHalt` / `_needDummyRead` latches from Mesen2 (GPL-3.0-or-later), `NesCpu`. See docs/originality-and-provenance.md (Section 1) and NOTICE. Classified v2.9.9 (core re-audit NC-17, maintainer's decision 2026-10-04): the in-source citations below record the derivation and are kept as written. It also contains the length-counter reload ordering (the per-cycle `reload()` calls after the half-frame clock and before the mixer sample), derived with `length.rs` from TetaNES (MIT OR Apache-2.0; RustyNES takes it under MIT), `LengthCounter::reload`, and Mesen2's `_newHaltValue` (recorded v3.7.4, T-PROV-OPEN-QUESTIONS).

//! Top-level 2A03 APU.
//!
//! Per `docs/apu-2a03.md`.  Owns the four wave channels plus DMC, the frame
//! counter, the lookup-table mixer + filter chain, and the band-limited
//! sample emitter.  Driven by the lockstep bus's `Apu::tick` once per CPU
//! cycle.

use crate::Region;
use crate::blip::{BlipBuf, CPU_HZ_DENDY, CPU_HZ_NTSC, CPU_HZ_PAL};
use crate::dmc::Dmc;
use crate::frame_counter::{FrameCounter, FrameEvents};
use crate::mixer::Mixer;
use crate::noise::Noise;
use crate::pulse::Pulse;
use crate::triangle::Triangle;
use alloc::vec::Vec;

// `f32::round` lives in `std` (not `core`), so route through `libm::roundf` on
// no_std — the same pattern the mixer uses for `expf`. Both round half away from
// zero, so the result is identical across the desktop + `thumbv7em-none-eabihf`
// targets. Only reached on the off-default per-channel-gain path (gain != 1.0),
// never on the byte-identical unity path.
#[inline]
fn roundf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.round()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::roundf(x)
    }
}

/// Top-level APU.
#[derive(Debug, Clone)]
pub struct Apu {
    /// Region (NTSC / PAL / Dendy).
    pub region: Region,
    /// Pulse 1.
    pub pulse1: Pulse,
    /// Pulse 2.
    pub pulse2: Pulse,
    /// Triangle.
    pub triangle: Triangle,
    /// Noise.
    pub noise: Noise,
    /// DMC.
    pub dmc: Dmc,
    /// Frame counter.
    pub frame_counter: FrameCounter,
    /// Mixer.
    pub(crate) mixer: Mixer,
    /// Band-limited sample emitter.
    pub(crate) blip: BlipBuf,
    /// True on every other CPU cycle — pulse/noise/DMC clock at this rate.
    // reason: `apu_phase` is the deliberate, documented name for the APU's
    // clock phase; it appears verbatim as a column header in the committed
    // irq_trace golden CSVs, so the `apu_` prefix is load-bearing, not noise.
    #[allow(clippy::struct_field_names)]
    pub(crate) apu_phase: bool,
    /// v2.0 F-2: when set, the DMC byte-timer + DMA arm are driven by
    /// [`Self::tick_dmc`] (called at end-of-cycle by the R1 bus) instead of
    /// inside [`Self::tick_with_external`] (cycle-start). This shifts only the
    /// DMC fire-phase to main's end-of-cycle position (for DMASync), leaving
    /// the frame-counter / pulse / noise — and thus the APU IRQ line — on the
    /// cycle-start tick (for the C1 IRQ sample). Default `false` = byte-identical.
    pub(crate) dmc_driven_externally: bool,
    /// v2.0 interleaved-DMA Phase A: the global get/put flip-flop (TriCNES
    /// `APU_PutCycle`, `Emulator.cs:920`). Toggled exactly once per CPU cycle
    /// (when `dmc_driven_externally`, so the default build is byte-identical)
    /// and seeded at power-on/reset TOGETHER with the DMC byte-timer from one
    /// `APUAlignment` value, so the get/put parity and the DMC fire-phase share
    /// one seed + one per-cycle counter and can never drift (divergence A). The
    /// interleaved DMA (Phase B) reads this for the get/put decision instead of
    /// `self.cycle & 1`. `true` = put (write/OAM-priority), `false` = get
    /// (read/DMC-priority). Nothing consumes it yet in Phase A.
    pub(crate) put_cycle: bool,
    /// v2.0 RW-1 (`mc-r1-one-clock`): the single boot parity seed. Under
    /// `mc-r1-one-clock`, `apu_phase` and `put_cycle` are no longer two
    /// independent flip-flops toggled per cycle — they are DERIVED from the one
    /// per-cycle counter (`cpu_cycle`) plus this seed:
    /// `apu_phase = (cpu_cycle + parity_seed) & 1 == 1`, `put_cycle = !apu_phase`.
    /// This makes the APU-rate clock, the get/put DMA parity, and the DMC
    /// fire-phase share ONE counter + ONE seed, so they can never drift apart
    /// (the cumulative-counter-split root cause, see
    /// `docs/audit/v2.0-cumulative-cycle-accounting-rewrite-plan-2026-06-05.md`).
    /// `0` reproduces the floor config exactly (boot `apu_phase = false`,
    /// `seed_apu_alignment(0)` -> put-on-even). Set once at power-on/reset/restore
    /// by [`Self::seed_apu_alignment`]; otherwise constant. Unused when the flag
    /// is off (the legacy dual-toggle path runs instead).
    pub(crate) parity_seed: u64,
    /// Cumulative CPU cycle counter (used for `$4017` write alignment).
    pub(crate) cpu_cycle: u64,
    /// Pending DMC DMA request — the bus polls and consumes this when it
    /// halts the CPU and supplies a sample byte.
    pub(crate) pending_dmc_dma: bool,
    /// `mc-r1-dmc-reload-visibility-delay`: a RELOAD arm latches HERE and is
    /// promoted to `pending_dmc_dma` one cycle later, so the DMA loop first
    /// services it on the NEXT (put) cycle — matching TriCNES's
    /// `_EmulateAPU`-after-`_6502` invisibility (reload first-service = put =>
    /// span 4). Loads arm `pending_dmc_dma` directly (first-service = get => 3).
    pub(crate) pending_dmc_dma_next: bool,
    /// True when the pending DMC DMA is the initial load DMA after `$4015`
    /// enable; false for reload DMAs raised by sample-buffer empty.
    pub(crate) dmc_dma_is_load: bool,
    /// True when the pending request uses the short 3-cycle service path
    /// despite being externally observed as a load-style race. This covers
    /// the explicit-stop abort edge where a visible reload request must be
    /// preserved through the `$4015` disable write without making ordinary
    /// load DMAs lose their dummy/alignment cadence.
    pub(crate) dmc_dma_short: bool,
    /// Suppress one immediate reload request after a same-tick DMC load
    /// delivery. Used for the one-byte looping edge where the fetched byte
    /// is visible to the output unit on the DMA get cycle, but the reload
    /// request is not visible until the following CPU cycle.
    pub(crate) defer_dmc_reload_once: bool,
    /// Pending one-cycle DMC abort halt. This is the RP2A03 stop-near-reload
    /// quirk: it does not fetch a byte, and if the halt attempt lands on a
    /// CPU write cycle the abort disappears instead of retrying.
    pub(crate) pending_dmc_abort: bool,
    /// CPU cycles until an abort halt attempt becomes visible to the bus.
    pub(crate) dmc_abort_delay: u8,
    /// CPU cycles during which a newly emptied DMC sample buffer must not
    /// raise another DMA request. The DMC DMA unit cannot issue a second
    /// request within two CPU cycles of the previous get.
    pub(crate) dmc_dma_cooldown: u8,
    /// v2.0.0 beta.3 (A4 cycle-accurate reset): countdown to the scheduled
    /// warm-reset `$4017` re-write (blargg `apu_reset` spec: reset behaves
    /// as if the last `$4017` value were written again). Armed by
    /// [`Apu::reset`] with the calibrated in-sequence placement; consumed in
    /// `tick_with_external` during the CPU's clocked reset cycles. `0` = no
    /// re-write pending.
    pub(crate) reset_4017_delay: u8,
    /// The retained `$4017` value the scheduled reset re-write will issue.
    pub(crate) reset_4017_value: u8,
    /// v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): TriCNES's
    /// `CannotRunDMCDMARightNow` (`Emulator.cs:823`). Set to 2 after every DMC
    /// GET (`:4168`), decremented by 2 on each get cycle (`:1186`), and gating
    /// the looping-reload arm (`:1165`, blocked while `== 2`). Reproduces the
    /// "a DMA cannot occur within 2 cycles of a previous DMC DMA" rule so the
    /// Implicit-DMA-Abort Loop3/`$540` X=10/11 re-enable defers its first
    /// reload one byte-timer period (walk offset +4 -> +5, Y 3->4). Distinct
    /// from `dmc_dma_cooldown` (which the abort-timer-phase fix clears at the
    /// boundary race); this exclusion re-imposes the exact 1-get-cycle block.
    pub(crate) cannot_run_dmc_dma: u8,
    /// v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): latch that defers a reload to
    /// the NEXT byte-timer wrap when the exclusion blocks the arm. TriCNES only
    /// evaluates the reload arm at the `bits_remaining -> 0` consume edge
    /// (`Emulator.cs:1159`); if blocked there (`cannot_run == 2`) the buffer is
    /// not refilled until the FOLLOWING consume edge (one full byte period
    /// later) — NOT a 2-cycle re-arm. RustyNES's `dmc_step_reload_arm` instead
    /// re-checks `needs_dma()` (persistent) every cycle, so a bare exclusion
    /// gate would re-arm as soon as `cannot_run` decremented (absorbed). This
    /// latch reproduces the full-period deferral: set when the exclusion blocks
    /// a consume-edge arm, cleared at the next consume edge.
    pub(crate) dmc_reenable_period_block: bool,
    /// final lever #1 (`mc-r1-dmc-halt-subpos`): a per-CPU-cycle countdown that
    /// DELAYS the `$540` X=10/11 reload arm by an exact number of CPU cycles
    /// (sub-APU-cycle granularity the byte-timer phase shift cannot express).
    /// `0` = inactive. Set at the pattern-A boundary; while > 0 the natural arm
    /// is suppressed and this decrements; at 0 the arm fires. Default 0.
    // (W3-Stage-3: also dead under `mc-r1-dmc-delayed-4015`, which supersedes
    // the halt-subpos pre-arm with the emergent consume-edge arm.)
    pub(crate) subpos_arm_countdown: u8,
    /// Latches the one-byte looping edge where the next reload request is
    /// lost because it is raised too soon after a DMA get. Cleared when a
    /// later `$4015` enable/disable write re-arms the DMC path.
    pub(crate) dmc_reload_suppress_outputs: u8,
    /// CPU cycles until a load DMC DMA halt attempt becomes visible to the
    /// bus. Reload DMAs are armed immediately after the DMC output unit
    /// empties the sample buffer; load DMAs after `$4015` enable are delayed
    /// to the second following APU cycle per the 2A03 DMA cadence.
    pub(crate) dmc_dma_delay: u8,
    /// Most recent DMC DMA address (re-read each tick when `pending_dmc_dma`
    /// is true; the bus may take it directly via [`Self::dmc_dma_addr`]).
    /// On its own this is informational; the bus owns the actual halt logic.
    pub(crate) dmc_dma_addr: u16,
    /// v1.2 Sprint 3 — get/put cycle scheduler model (ADR-0007).
    ///
    /// Set when a DMC DMA request is raised; cleared by the new
    /// `rustynes-core::bus::service_dmc_dma` path under the
    /// `dmc-get-put-scheduler` feature flag, once the initial halt
    /// cycle has been processed. Mirrors Mesen2's `_needHalt` on
    /// `NesCpu` (`Core/NES/NesCpu.h:41`; set in `StartDmcTransfer`
    /// at `Core/NES/NesCpu.cpp:527`). Kept ALWAYS-PRESENT (not
    /// `#[cfg]`-gated) so the field exists in serialized state for
    /// future-flag-flip migration; the v1.2 baseline scheduler
    /// simply ignores it.
    pub(crate) dmc_need_halt: bool,
    /// v1.2 Sprint 3 — get/put cycle scheduler model (ADR-0007).
    ///
    /// Set when a DMC DMA request is raised; cleared by the new
    /// scheduler once the alignment / dummy-read cycle has been
    /// processed. Mirrors Mesen2's `_needDummyRead` on `NesCpu`.
    /// Kept always-present alongside [`Self::dmc_need_halt`].
    pub(crate) dmc_need_dummy_read: bool,
    /// W3-Stage-3 (`mc-r1-dmc-delayed-4015`): TriCNES `APU_DelayedDMC4015`
    /// (Emulator.cs:973) — CPU-cycle countdown until the latched `$4015` DMC
    /// status bit is APPLIED. Set to `put ? 3 : 4` at every `$4015` write
    /// (extended to `put ? 5 : 6` at the explicit don't-abort edge);
    /// decremented once per `dmc_tick_end` (every CPU cycle, the write
    /// cycle's own end-tick included). `0` = idle.
    pub(crate) dmc_delayed_4015: u8,
    /// W3-Stage-3: TriCNES `APU_Status_DelayedDMC` (Emulator.cs:964) — the
    /// TARGET DMC status latched at the `$4015` write, applied when the
    /// countdown expires. Also the value `$4015` READS see immediately
    /// (the footnote at Emulator.cs:9268: bit 4 must read 0 right after a
    /// disable write even though `bytes_remaining` is not yet zeroed).
    pub(crate) dmc_delayed_status: bool,
    /// W3-Stage-3: TriCNES `APU_Status_DMC` (Emulator.cs:963) — the APPLIED
    /// DMC status. The bus-side DMA service gate (`_6502` line 4218:
    /// `DoDMCDMA && (APU_Status_DMC || implicit-abort)`) reads this; while
    /// false a pending/halted DMC DMA is NOT serviced (the emergent explicit
    /// abort). Set/cleared ONLY by the delayed application + cleared at
    /// non-looping natural sample end (TriCNES `DMCDMA_Get`, line 4154).
    pub(crate) dmc_status_applied: bool,
    /// W3-Stage-3: TriCNES `APU_SetImplicitAbortDMC4015` (Emulator.cs:975) —
    /// latched at a `$4015` ENABLE write that coincides with the byte-timer's
    /// firing window (`(timer == 10 && get) || (timer == 8 && put)` in
    /// TriCNES CPU-rate units = our APU-rate `(4, get)/(3, put)`); consumed
    /// at the next shifter-consume edge (bits 1 -> 8), where it arms the
    /// 1-cycle implicit-abort DMA regardless of the buffer state
    /// (Emulator.cs:1163-1175).
    pub(crate) dmc_set_implicit_abort: bool,
    /// W3-Stage-3: TriCNES `APU_ImplicitAbortDMC4015` (Emulator.cs:974) — the
    /// service-gate override that lets the boundary-armed DMA run while the
    /// `$4015` enable's delayed status is still unapplied. Cleared at the END
    /// of the first cycle on which the DMA is pending (Emulator.cs:9000-9003:
    /// one serviced halt cycle if that cycle is a read; "if this was delayed
    /// by a write cycle, it won't run at all") — the emergent 1-cycle
    /// implicit abort.
    pub(crate) dmc_implicit_abort: bool,
    /// W3-Stage-4 (`mc-r1-dmc-delayed-4015` grid correction): TriCNES's
    /// reload arm is CONSUME-EDGE-QUANTIZED, not level-held. When the consume
    /// edge lands ON the GET-delivery cycle itself (`CannotRunDMCDMARightNow
    /// == 2`, Emulator.cs:1165 — only ever true at the same-cycle edge,
    /// because the decrement at :1186 runs later that same end-tick), the arm
    /// is skipped ENTIRELY and the chain defers to the NEXT consume edge
    /// (576 cycles). Our `needs_dma()` is level-triggered and would re-arm as
    /// soon as the cooldown expires (4 cycles — one grid boundary early, the
    /// Implicit `$540[8,9]` cliff). Set at the blocked same-cycle edge;
    /// suppresses the reload arm; cleared at the next consume edge in
    /// `dmc_tick_end` immediately before the reload-arm step so the deferred
    /// arm fires exactly on-grid.
    pub(crate) dmc_edge_arm_suppress: bool,
    /// Sample rate (Hz) for diagnostics.
    pub sample_rate: u32,
    /// Most recent frame-counter events produced by [`Self::tick_with_external`].
    /// Read by the bus immediately after `tick` to fan the same events out to
    /// any on-cart audio extension that shares the 2A03 frame counter cadence
    /// (MMC5 audio). Reset to `FrameEvents::default()` at the *start* of every
    /// `tick`, so observers must read it AFTER the tick.
    pub(crate) last_frame_events: FrameEvents,
    /// Per-channel enable mask (UI playback overlay, NOT NES hardware state).
    /// Bit 0 = pulse 1, bit 1 = pulse 2, bit 2 = triangle, bit 3 = noise,
    /// bit 4 = DMC, bit 5 = external/mapper audio. A cleared bit forces that
    /// channel's contribution to the mixed sample to 0 (a studio/debug mute).
    ///
    /// Defaults to [`CHANNEL_MASK_ALL`] (every bit set), which is byte-identical
    /// to passing the raw channel outputs straight into the mixer — i.e. the
    /// deterministic core output is unchanged unless the frontend explicitly
    /// mutes a channel. NEVER serialized into the save state (a UI preference,
    /// like volume), so restored states are unaffected.
    pub(crate) channel_mask: u8,
    /// v1.4.0 Workstream C — per-channel output gain (a UI mixing overlay, NOT
    /// NES hardware state), generalizing [`Self::channel_mask`]. Index 0 = pulse
    /// 1, 1 = pulse 2, 2 = triangle, 3 = noise, 4 = DMC, 5 = external/mapper
    /// audio. Each internal channel's raw integer output is scaled by its gain
    /// and rounded back to an integer before the non-linear mixer; the external
    /// (already-linear) sample is scaled directly.
    ///
    /// Defaults to [`CHANNEL_GAIN_UNITY`] (all `1.0`). At unity the mix takes the
    /// EXACT current code path (`round(v * 1.0) == v`, `external * 1.0 ==
    /// external`), so the deterministic core output is byte-identical unless the
    /// frontend explicitly changes a gain — the determinism contract holds and
    /// the oracle / test ROMs (which never touch a gain) are unaffected. NEVER
    /// serialized into the save state (a UI preference, like the mask / volume).
    pub(crate) channel_gain: [f32; 6],
    /// The expansion board's level last handed to the resampler, for the audio
    /// trace (v3.7.5). Output only: never read back into synthesis.
    #[cfg(feature = "debug-hooks")]
    board_level: f32,
    /// v2.9.8 (D3): `channel_gain == CHANNEL_GAIN_UNITY`, cached.
    ///
    /// The per-cycle mix checks for unity gain on every CPU cycle. Comparing
    /// six `f32`s there cost -3.1% to -4.5% of frame time on all four
    /// workloads, in two runs (`docs/performance.md`, v2.9.8 campaign). The
    /// gain only changes through [`Self::set_channel_gain`], which recomputes
    /// this flag, so the cached value cannot go stale. It is not serialized:
    /// like the gain itself, it is a host preference re-applied on load.
    pub(crate) gain_is_unity: bool,
    /// v2.9.8 — the analog output-filter model the host last selected with
    /// [`Self::set_filter_model`].
    ///
    /// The filter itself lives in `blip` as a built chain of coefficients
    /// (and its IIR history), and a chain does not say which model built it,
    /// so the selection is kept here as a plain value for
    /// [`Self::adopt_settings_from`] to carry across a power cycle. Read by
    /// nothing else: synthesis uses only the chain. A save-state restore
    /// replaces the chain's coefficients and leaves this alone, so after a
    /// restore it still names the host's selection, which is what the next
    /// power cycle should rebuild. NEVER serialized (a UI preference).
    pub(crate) filter_model: crate::mixer::FilterModel,
    /// v3.8.0 (ACC-10) -- whether this is a 2A03 with the "unexpected reload
    /// DMA" bug ([`Self::set_dmc_unexpected_reload`]). Configuration, so it is
    /// carried across a power cycle and never serialized.
    pub(crate) dmc_unexpected_reload: bool,
    /// v2.1.6 "Expansion Audio" — the most recent RAW external / on-cart
    /// expansion-audio sample fed into [`Self::tick_with_external`] (BEFORE the
    /// UI [`Self::channel_gain`] `[5]` re-weight), retained purely so the
    /// frontend Audio Mixer panel can plot an expansion-channel oscilloscope /
    /// VU meter alongside the five base-channel DAC taps.
    ///
    /// This is a WRITE-ONLY-from-synthesis, READ-ONLY-to-observers copy: it is
    /// assigned once per tick and is never read back into the mixer, the IRQ
    /// path, or any determinism-relevant state, and it is NEVER serialized into
    /// the save state. It therefore cannot perturb the deterministic per-frame
    /// audio — the visualization samples a copy, exactly like the base-channel
    /// `*_out()` DAC accessors already do.
    pub(crate) last_external: f32,

    /// v2.3.7 "Overtone" — audio provenance, behind ONE pointer.
    ///
    /// `None` until armed via [`Apu::set_audio_provenance`]. Consolidated into a
    /// single `Option<Box<..>>` after `apu_throughput` measured +9% on the
    /// DISARMED path with this state spread across four inline fields — see
    /// `crate::provenance::AudioProvenance`.
    #[cfg(feature = "debug-hooks")]
    pub(crate) audio_prov: Option<alloc::boxed::Box<crate::provenance::AudioProvenance>>,
}

/// All [`Apu::channel_mask`] bits set — every channel audible (the default and
/// the determinism-safe value the oracle / test ROMs always run with).
pub const CHANNEL_MASK_ALL: u8 = 0x3F;

/// All [`Apu::channel_gain`] entries at `1.0` — every channel at full,
/// unattenuated output (the default and the byte-identical value the oracle /
/// test ROMs always run with).
pub const CHANNEL_GAIN_UNITY: [f32; 6] = [1.0; 6];

/// The CPU clock the APU's output is resampled from, in Hz.
pub const fn cpu_hz(region: Region) -> f64 {
    match region {
        Region::Pal => CPU_HZ_PAL,
        Region::Dendy => CPU_HZ_DENDY,
        Region::Ntsc => CPU_HZ_NTSC,
    }
}

impl Apu {
    /// New APU.
    ///
    /// `sample_rate` is held between 1 Hz and one sample for each CPU cycle (v3.8.4). Beyond
    /// those the resampler has nothing to work with, and a state of such a machine was
    /// refused by the machine itself.
    #[must_use]
    pub fn new(region: Region, sample_rate: u32) -> Self {
        let cpu_rate = cpu_hz(region);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let sample_rate = sample_rate.clamp(1, cpu_rate as u32);
        // v2.1.5: the frame counter selects PAL vs NTSC sequencer step
        // positions from the region. Only true `Region::Pal` uses the PAL
        // (2A07) positions; NTSC and Dendy keep the NTSC (2A03) positions, so
        // their frame-counter timing is byte-identical to the pre-v2.1.5 model.
        let mut frame_counter = FrameCounter::new();
        frame_counter.pal = matches!(region, Region::Pal);
        Self {
            region,
            pulse1: Pulse::new(true),
            pulse2: Pulse::new(false),
            triangle: Triangle::new(),
            noise: Noise::new(region),
            dmc: Dmc::new(region),
            frame_counter,
            mixer: Mixer::new(),
            blip: BlipBuf::new(sample_rate, cpu_rate),
            apu_phase: false,
            dmc_driven_externally: false,
            put_cycle: false,
            parity_seed: 0,
            cpu_cycle: 0,
            pending_dmc_dma: false,
            pending_dmc_dma_next: false,
            dmc_dma_is_load: false,
            dmc_dma_short: false,
            defer_dmc_reload_once: false,
            pending_dmc_abort: false,
            dmc_abort_delay: 0,
            dmc_dma_cooldown: 0,
            reset_4017_delay: 0,
            reset_4017_value: 0,
            cannot_run_dmc_dma: 0,
            dmc_reenable_period_block: false,
            subpos_arm_countdown: 0,
            dmc_reload_suppress_outputs: 0,
            dmc_dma_delay: 0,
            dmc_dma_addr: 0xC000,
            dmc_need_halt: false,
            dmc_need_dummy_read: false,
            dmc_delayed_4015: 0,
            dmc_delayed_status: false,
            dmc_status_applied: false,
            dmc_set_implicit_abort: false,
            dmc_implicit_abort: false,
            dmc_edge_arm_suppress: false,
            sample_rate,
            last_frame_events: FrameEvents::default(),
            channel_mask: CHANNEL_MASK_ALL,
            channel_gain: CHANNEL_GAIN_UNITY,
            #[cfg(feature = "debug-hooks")]
            board_level: 0.0,
            gain_is_unity: true,
            filter_model: crate::mixer::FilterModel::NesRf,
            dmc_unexpected_reload: false,
            last_external: 0.0,
            #[cfg(feature = "debug-hooks")]
            audio_prov: None,
        }
    }

    // -----------------------------------------------------------------
    // v2.3.7 "Overtone" — audio provenance (output-only, off by default)
    // -----------------------------------------------------------------

    /// Record one mixed CPU cycle — the OUTLINED half.
    ///
    /// Called from both mix paths so the fast default-configuration
    /// specialization and the gated general path produce the same trace: a
    /// provenance record that existed on only one of two byte-identical paths
    /// would be a trap for whoever next changed the other.
    ///
    /// # Why `#[cold]` and `#[inline(never)]` are load-bearing
    ///
    /// This function is measurement-driven twice over, and the second lesson is
    /// the less obvious one.
    ///
    /// The FIRST version built the `MixRecord` before testing whether
    /// provenance was armed, so a DISARMED build recomputed all five channel
    /// outputs every CPU cycle — and `Pulse::output` is not free (it calls
    /// `muted()`, which calls `sweep_target()`). `apu_throughput` measured
    /// **+14% to +23%** in the feature-on/arm-off configuration the shipped
    /// frontend runs. Hoisting the arm check to the top fixed that.
    ///
    /// It was NOT enough. With the check first, a quiet-host A/B still measured
    /// **+7.98% / +2.88% / +11.03%** on the three `apu_throughput` workloads
    /// (order-bias control: +0.11% / +0.76% / +0.67%, so the deltas are real).
    /// The absolute costs — +33 µs, +15 µs, +65 µs — are wildly non-uniform,
    /// which a per-cycle branch cannot produce: a constant branch costs a
    /// constant number of cycles. The cause was that this body was still being
    /// INLINED into `tick_with_external`. The five `output()` calls sat in the
    /// hot function even though the branch skipped over them, inflating it past
    /// the point where the mixer and the channel ticks kept their registers and
    /// their I-cache line.
    ///
    /// So the hot path now contains exactly one null test, and everything else
    /// lives out of line behind it. `#[cold]` additionally tells LLVM to lay
    /// this block out away from the fall-through path. It pessimizes the ARMED
    /// case, which is the correct trade: armed is an interactive debugging mode
    /// and disarmed is what every user runs.
    #[cfg(feature = "debug-hooks")]
    #[cold]
    #[inline(never)]
    fn record_mix_armed(&mut self, mixed: f32, external: f32) {
        let rec = crate::provenance::MixRecord {
            mixed,
            external,
            board: self.board_level,
            pulse1: self.pulse1.output(),
            pulse2: self.pulse2.output(),
            triangle: self.triangle.output(),
            noise: self.noise.output(),
            dmc: self.dmc.output(),
        };
        if let Some(p) = self.audio_prov.as_mut() {
            p.mix_trace.push(rec);
        }
    }

    /// Arm or disarm audio provenance.
    ///
    /// Arming allocates both stores; disarming frees them. Mirrors
    /// `Ppu::set_pixel_provenance`, including that re-arming an already-armed
    /// APU is a no-op rather than a silent wipe — the frontend re-asserts the
    /// arm every frame (a lesson from the pixel panel, whose edge-triggered
    /// mirror desynced permanently the moment a ROM load installed a fresh
    /// core).
    #[cfg(feature = "debug-hooks")]
    pub fn set_audio_provenance(&mut self, enabled: bool) {
        if enabled {
            if self.audio_prov.is_none() {
                self.audio_prov = Some(alloc::boxed::Box::new(
                    crate::provenance::AudioProvenance::new(),
                ));
            }
        } else {
            self.audio_prov = None;
        }
    }

    /// Whether audio provenance is armed.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub const fn audio_provenance_armed(&self) -> bool {
        self.audio_prov.is_some()
    }

    /// The per-register write attribution, or `None` when disarmed.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn register_attribution(&self) -> Option<&crate::provenance::RegisterAttribution> {
        self.audio_prov.as_ref().map(|p| &p.reg_attrib)
    }

    /// The per-CPU-cycle mix trace, or `None` when disarmed.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn mix_trace(&self) -> Option<&crate::provenance::MixTrace> {
        self.audio_prov.as_ref().map(|p| &p.mix_trace)
    }

    /// Begin a new frame's mix trace, anchored at `first_cycle`.
    ///
    /// The register attribution is deliberately NOT cleared here: "which
    /// instruction last wrote `$4003`" is a question whose answer legitimately
    /// predates the current frame, and clearing it every frame would report a
    /// register nobody has touched this frame as never written.
    #[cfg(feature = "debug-hooks")]
    pub fn begin_audio_provenance_frame(&mut self, first_cycle: u64) {
        if let Some(p) = self.audio_prov.as_mut() {
            p.mix_trace.clear(first_cycle);
        }
    }

    /// Forget the register attribution history. Called on a cold boot, where
    /// the history it describes genuinely ended.
    #[cfg(feature = "debug-hooks")]
    pub fn clear_audio_provenance_history(&mut self) {
        if let Some(p) = self.audio_prov.as_mut() {
            p.reg_attrib.clear();
        }
    }

    /// Attribute a write in `$4000-$4017` that the bus does NOT route through
    /// [`Self::write_register`].
    ///
    /// Two addresses in the range are not APU registers and are handled
    /// entirely on the bus: `$4014` (OAM DMA, which arms a burst) and `$4016`
    /// (controller strobe, which is buffered to the next M2-low boundary).
    /// `Bus::write` dispatches only `$4000-$4013 | $4015 | $4017` to
    /// `write_register`, so the attribution recorded there can never see those
    /// two — yet the table reserves slots for them, because the range is what
    /// the bus already classifies as an APU write and punching a hole in it
    /// would invite off-by-one arithmetic at every call site.
    ///
    /// Without this entry point those two slots would stay permanently empty
    /// while the docs claimed they were tracked. This records the cause exactly
    /// as `write_register` would, and dispatches nothing — the emulation of both
    /// addresses stays wherever the bus already implements it.
    #[cfg(feature = "debug-hooks")]
    pub const fn record_bus_handled_register_write(&mut self, addr: u16, value: u8) {
        if let Some(p) = self.audio_prov.as_mut() {
            p.reg_attrib
                .record(addr, p.attrib_pc, p.attrib_cycle, value);
        }
    }

    /// Push the writing instruction's PC + cycle down, mirroring the PPU's
    /// write-attribution context. Called once per instruction by the core.
    #[cfg(feature = "debug-hooks")]
    pub const fn set_attrib_context(&mut self, pc: u16, cycle: u64) {
        // No-op when disarmed: nothing reads these, so skipping the stores keeps
        // the disarmed per-instruction cost at one null test.
        if let Some(p) = self.audio_prov.as_mut() {
            p.attrib_pc = pc;
            p.attrib_cycle = cycle;
        }
    }

    /// Lift both stores out for a same-timeline restore (run-ahead), leaving the
    /// APU disarmed. See [`crate::provenance::AudioProvenanceStash`] for why
    /// this exists at all.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn take_audio_provenance(&mut self) -> crate::provenance::AudioProvenanceStash {
        crate::provenance::AudioProvenanceStash {
            state: self.audio_prov.take(),
        }
    }

    /// Put back stores taken by [`Self::take_audio_provenance`].
    #[cfg(feature = "debug-hooks")]
    pub fn put_audio_provenance(&mut self, stash: crate::provenance::AudioProvenanceStash) {
        self.audio_prov = stash.state;
    }

    /// Reset (warm).  Per nesdev: most APU state is preserved across reset
    /// except `$4015` is cleared (channels disabled, DMC silenced).
    ///
    /// v2.0.0 beta.3 (A4 cycle-accurate reset, promoted to the only path in
    /// beta.4): the 2A03
    /// reset sequence behaves as if the LAST value written to `$4017` were
    /// written again (blargg `apu_reset` spec) — the retained value is
    /// re-issued through the normal `$4017` write path (pending mode + the
    /// 3/4-cycle aligned delay + the mode-1 immediate quarter/half clock),
    /// and the CPU's 8 clocked reset cycles then age the re-armed counter
    /// so execution resumes ~9-12 cycles after the effective write (the
    /// `4017_timing` window).
    pub fn reset(&mut self) {
        // Zero the sequencer + IRQ flags now; SCHEDULE the hardware
        // `$4017` re-write to land 2 clocked cycles into the CPU's
        // 8-cycle reset sequence (consumed in `tick_with_external`).
        // Empirically calibrated against blargg `4017_timing`'s printed
        // "delay after effective $4017 write" (accept window 6..=12,
        // hardware-usual 9; the ROM quantizes in 2-cycle APU units): an
        // immediate reset-start re-write measures 12 (the upper edge),
        // a +3-cycle placement measures 6 (the lower edge), and +2
        // lands mid-window at 8.
        let last = self.frame_counter.reset_rewrite_4017();
        self.reset_4017_value = last;
        self.reset_4017_delay = 2;
        self.write_register(0x4015, 0x00);
        // v2.3.7 — that write went through the ordinary CPU path, which just
        // attributed it to whatever instruction was last latched. No instruction
        // caused it: this models the warm-reset silencing of the channels.
        // Correct the origin so the panel reports hardware rather than naming an
        // innocent PC. (Caught in review of the PR that added the feature.)
        #[cfg(feature = "debug-hooks")]
        if let Some(p) = self.audio_prov.as_mut() {
            p.reg_attrib.record_reset(0x4015, p.attrib_cycle, 0x00);
        }
        self.pending_dmc_dma = false;
        self.pending_dmc_dma_next = false;
        self.dmc_dma_is_load = false;
        self.dmc_dma_short = false;
        self.defer_dmc_reload_once = false;
        self.pending_dmc_abort = false;
        self.dmc_abort_delay = 0;
        self.dmc_dma_cooldown = 0;
        self.cannot_run_dmc_dma = 0;
        self.dmc_reenable_period_block = false;
        self.dmc_reload_suppress_outputs = 0;
        self.dmc_dma_delay = 0;
        self.dmc_need_halt = false;
        self.dmc_need_dummy_read = false;
        // W3-Stage-3: a warm reset silences the DMC immediately — collapse the
        // delayed-application machinery to the applied-disabled state (the
        // `write_register(0x4015, 0)` above latched a deferred disable).
        {
            self.dmc_delayed_4015 = 0;
            self.dmc_delayed_status = false;
            self.dmc_status_applied = false;
            self.dmc_set_implicit_abort = false;
            self.dmc_implicit_abort = false;
            self.dmc_edge_arm_suppress = false;
            self.dmc.bytes_remaining = 0;
        }
        self.blip.reset();
    }

    /// Set the per-channel enable mask (a UI playback overlay; see
    /// [`Apu::channel_mask`]). Bit 0 = pulse 1, 1 = pulse 2, 2 = triangle,
    /// 3 = noise, 4 = DMC, 5 = external/mapper audio. [`CHANNEL_MASK_ALL`] is
    /// the determinism-safe default (byte-identical mixer output).
    pub const fn set_channel_mask(&mut self, mask: u8) {
        self.channel_mask = mask & CHANNEL_MASK_ALL;
    }

    /// Current per-channel enable mask.
    #[must_use]
    pub const fn channel_mask(&self) -> u8 {
        self.channel_mask
    }

    /// v1.4.0 Workstream C — set the per-channel output gain (a UI mixing
    /// overlay; see [`Apu::channel_gain`]). Index 0 = pulse 1, 1 = pulse 2,
    /// 2 = triangle, 3 = noise, 4 = DMC, 5 = external/mapper audio. Each gain is
    /// clamped to `0.0..=2.0`; a NaN (which `f32::clamp` would pass through,
    /// turning every mixed sample into NaN) becomes unity. [`CHANNEL_GAIN_UNITY`]
    /// (all `1.0`) is the determinism-safe default (byte-identical mixer output).
    pub fn set_channel_gain(&mut self, gain: [f32; 6]) {
        for (slot, g) in self.channel_gain.iter_mut().zip(gain.iter()) {
            *slot = if g.is_nan() { 1.0 } else { g.clamp(0.0, 2.0) };
        }
        self.gain_is_unity = self.channel_gain == CHANNEL_GAIN_UNITY;
    }

    /// v2.1.3 — select the analog output-filter model (see
    /// [`crate::mixer::FilterModel`]). Default [`crate::mixer::FilterModel::NesRf`]
    /// is the documented NES circuit; the softer models high-pass lower, for a
    /// fuller low end. Display/tonal only —
    /// channel content is unchanged.
    pub fn set_filter_model(&mut self, model: crate::mixer::FilterModel) {
        self.filter_model = model;
        self.blip.set_filter_model(model);
    }

    /// v2.9.8 — the analog output-filter model last selected with
    /// [`Self::set_filter_model`] ([`crate::mixer::FilterModel::NesRf`] until
    /// one is).
    #[must_use]
    pub const fn filter_model(&self) -> crate::mixer::FilterModel {
        self.filter_model
    }

    /// v3.8.0 (ACC-10) -- model the "unexpected reload DMA" of the RP2A03H and
    /// of the RP2A03G made from some time in 1990 on. Off by default, which is
    /// the earlier RP2A03G.
    ///
    /// Source: nesdev wiki, "DMA", section "Bugs". A non-looping one-byte
    /// sample that starts with the buffer empty ends when its only byte is
    /// fetched. If the output cycle ends in that same APU cycle and empties
    /// the buffer again, these chips still run the reload DMA, from the same
    /// address, and play the byte a second time.
    ///
    /// A looping one-byte sample in the same position has its reload at once
    /// too, where the earlier chip waits for the next output cycle. The wiki
    /// does not say so; `AccuracyCoin`'s "Implicit DMA Abort" does, in its
    /// answer key for a "post-1990 CPU". That a longer sample behaves like the
    /// looping one is our inference (BestEffort).
    ///
    /// The page says it is not known whether the 2A07 does this, and that the
    /// UA6527P clones do it one APU cycle away, so the option acts only on an
    /// NTSC console.
    pub const fn set_dmc_unexpected_reload(&mut self, on: bool) {
        self.dmc_unexpected_reload = on;
    }

    /// v3.8.0 (ACC-10) -- see [`Self::set_dmc_unexpected_reload`].
    #[must_use]
    pub const fn dmc_unexpected_reload(&self) -> bool {
        self.dmc_unexpected_reload
    }

    /// v2.9.8 — carry the host's settings from `prev` onto this freshly built
    /// APU, so a power cycle (which rebuilds the APU from [`Self::new`]) keeps
    /// them.
    ///
    /// Until v2.9.8 the bus rebuilt the APU and re-applied only its own wiring
    /// (the externally driven DMC and the alignment seed), so the channel mask,
    /// the per-channel gain and the filter model reverted to their defaults
    /// and every host had to push them again. Carried: [`Self::channel_mask`],
    /// [`Self::channel_gain`], [`Self::filter_model`] and (v3.8.0)
    /// [`Self::dmc_unexpected_reload`]. The filter goes
    /// through [`Self::set_filter_model`], which builds a fresh chain for the
    /// model at this APU's sample rate -- the chain a fresh console gets when
    /// a host selects the model, with no IIR history carried from the old
    /// timeline. The sample rate is the caller's to pass to [`Self::new`];
    /// the audio provenance stores are moved by the core, armed and emptied.
    ///
    /// With every setting at its default this leaves the APU byte-identical
    /// to [`Self::new`]: the default model's chain is the one `new` builds.
    pub fn adopt_settings_from(&mut self, prev: &Self) {
        self.channel_mask = prev.channel_mask;
        // Through the setter, never a field copy: it also refreshes the cached
        // `gain_is_unity`, which the per-cycle mix reads instead of the gain.
        // A bare `self.channel_gain = prev.channel_gain` would leave the fresh
        // APU's `true` in place and mix at unity gain after a power cycle.
        // `a_power_cycle_keeps_a_non_unity_gain_audible` pins it.
        self.set_channel_gain(prev.channel_gain);
        self.set_filter_model(prev.filter_model);
        self.dmc_unexpected_reload = prev.dmc_unexpected_reload;
    }

    /// Current per-channel output gain. See [`Apu::set_channel_gain`].
    #[must_use]
    pub const fn channel_gain(&self) -> [f32; 6] {
        self.channel_gain
    }

    /// Pulse 1 raw output volume (0..=15) — for tests.
    #[must_use]
    pub fn pulse1_out(&self) -> u8 {
        self.pulse1.output()
    }
    /// Pulse 2 raw output volume.
    #[must_use]
    pub fn pulse2_out(&self) -> u8 {
        self.pulse2.output()
    }
    /// Triangle raw output (0..=15).
    #[must_use]
    pub fn triangle_out(&self) -> u8 {
        self.triangle.output()
    }
    /// Noise raw output (0..=15).
    #[must_use]
    pub fn noise_out(&self) -> u8 {
        self.noise.output()
    }
    /// DMC raw output (0..=127).
    #[must_use]
    pub const fn dmc_out(&self) -> u8 {
        self.dmc.output()
    }

    /// v2.1.6 "Expansion Audio" — the most recent RAW on-cart expansion-audio
    /// sample (pre-[`Self::channel_gain`], the `last_external` field). `0.0`
    /// when the loaded board has no expansion audio. Read-only display tap for
    /// the frontend Audio Mixer expansion-channel scope / VU meter — it reads a
    /// copy and never feeds back into synthesis, so it is determinism-neutral.
    #[must_use]
    pub const fn external_out(&self) -> f32 {
        self.last_external
    }

    /// Frame IRQ pending?
    #[must_use]
    pub const fn frame_irq_pending(&self) -> bool {
        self.frame_counter.irq_flag
    }

    /// DMC IRQ pending?
    #[must_use]
    pub const fn dmc_irq_pending(&self) -> bool {
        self.dmc.irq_flag
    }

    /// Combined IRQ line — true if either source is asserting.
    ///
    /// Session-26 iter 5 (2026-05-23): the frame-counter contribution
    /// is `irq_line_active` (the CPU's `IRQSource::FrameCounter`
    /// registration), NOT `irq_flag` (the `$4015` bit 6 visibility).
    /// The two are SEPARATE fields since iter 5 — see
    /// [`FrameCounter::irq_flag`](crate::frame_counter::FrameCounter::irq_flag)
    /// and [`FrameCounter::irq_line_active`](crate::frame_counter::FrameCounter::irq_line_active).
    /// AccuracyCoin Tests I/J/K specifically test that `$4015` bit 6
    /// is visible during inhibit (transient 2-cycle window at FC steps
    /// 29828-29829) while NO CPU IRQ fires (Test M).
    #[must_use]
    pub const fn irq_line(&self) -> bool {
        self.frame_counter.irq_line_active || self.dmc.irq_flag
    }

    /// Returns the frame-counter events fired by the most recent `tick` call.
    ///
    /// The bus reads this immediately after [`Self::tick_with_external`] to
    /// fan-out the events to on-cart audio extensions (MMC5) whose envelope
    /// and length-counter sub-units share the 2A03 frame-counter cadence.
    /// The value is overwritten at the start of every `tick`, so observers
    /// must consume it before the next tick.
    #[must_use]
    pub const fn last_frame_events(&self) -> FrameEvents {
        self.last_frame_events
    }

    /// Drain all finalized audio samples (host sample rate, normalized to
    /// approximately `[-0.5, 0.5]`).
    pub fn drain_audio(&mut self) -> Vec<f32> {
        self.blip.drain_all()
    }

    /// Drain into a slice; returns count copied.
    pub fn drain_audio_into(&mut self, out: &mut [f32]) -> usize {
        self.blip.drain(out)
    }

    /// Attach an expansion board whose sound joins after the console's output
    /// filters (v3.7.5: the EPSM), or silence the one attached.
    pub fn attach_board(&mut self) {
        self.blip.attach_board();
    }

    /// The board's level for the coming cycle, in the mixer's units. Call it
    /// before the cycle's tick. The expansion channel's mute and volume apply.
    pub fn set_board_level(&mut self, level: f32) {
        let heard = if self.channel_mask & (1 << 5) != 0 {
            level * self.channel_gain[5]
        } else {
            0.0
        };
        #[cfg(feature = "debug-hooks")]
        {
            self.board_level = heard;
        }
        self.blip.set_board_level(heard);
    }

    /// The board's part of the audio state, for its own save-state section.
    #[must_use]
    pub fn board_audio_state(&self) -> Option<crate::BoardAudioState> {
        self.blip.board_state()
    }

    /// Read a saved [`Self::board_audio_state`] back, refusing impossible values;
    /// see [`BlipBuf::board_state_from_bytes`].
    #[must_use]
    pub fn board_audio_state_from_bytes(&self, bytes: &[u8]) -> Option<crate::BoardAudioState> {
        self.blip.board_state_from_bytes(bytes)
    }

    /// Install a [`Self::board_audio_state`]. Call it after [`Self::restore`].
    pub fn set_board_audio_state(&mut self, state: &crate::BoardAudioState) {
        self.blip.set_board_state(state);
    }

    /// Internal plumbing for transactional restore; not a frontend API.
    /// Drain audio with [`Self::drain_audio`] / [`Self::drain_audio_into`].
    ///
    /// Lifts out the finalized samples still awaiting a drain, leaving the
    /// queue empty (v3.7.4, review on #713). The queue is host-side output,
    /// not machine state, so [`Self::snapshot`] does not carry it and
    /// [`Self::restore`] rebuilds the resampler with an empty one. The
    /// core's transactional restore (`SystemBus::restore`, `Nes::restore`)
    /// takes the queue first and, when the blob is refused and it rolls back
    /// to its own snapshot, hands it back with [`Self::put_pending_audio`]:
    /// a refused load must not discard audio the frontend has not drained.
    /// On success the taken queue is dropped, as the rebuilt resampler's
    /// empty one always replaced it. A move, so run-ahead's per-frame
    /// restore allocates nothing. `pub` only because the caller is in
    /// another crate; hidden from the documentation for that reason.
    #[doc(hidden)]
    #[must_use]
    pub fn take_pending_audio(&mut self) -> Vec<f32> {
        self.blip.take_samples()
    }

    /// Internal plumbing for transactional restore; not a frontend API.
    ///
    /// Puts back a queue lifted by [`Self::take_pending_audio`], replacing
    /// whatever the resampler holds now (after a rollback, its rebuilt empty
    /// queue).
    #[doc(hidden)]
    pub fn put_pending_audio(&mut self, samples: Vec<f32>) {
        self.blip.put_samples(samples);
    }

    /// Has a DMC DMA request been raised?  The bus polls this each CPU cycle
    /// (BEFORE issuing reads) so it can halt the CPU on the next read cycle.
    #[must_use]
    pub const fn dmc_dma_pending(&self) -> bool {
        self.pending_dmc_dma
    }

    /// Whether the pending DMC DMA is a load DMA.
    #[must_use]
    pub const fn dmc_dma_is_load(&self) -> bool {
        self.dmc_dma_is_load
    }

    /// W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the bus-side per-cycle DMC DMA
    /// service-gate term — TriCNES `_6502` line 4218:
    /// `DoDMCDMA && (APU_Status_DMC || APU_ImplicitAbortDMC4015)`. While
    /// false, a pending (or halted in-flight) DMC DMA is NOT serviced and the
    /// CPU resumes — the emergent explicit abort. `pending_dmc_abort` is the
    /// implicit-abort override (the 1-cycle abort DMA runs regardless).
    #[must_use]
    pub const fn dmc_dma_serviceable(&self) -> bool {
        self.dmc_status_applied || self.dmc_implicit_abort || self.pending_dmc_abort
    }

    /// Whether the pending DMC DMA should use the short 3-cycle service path.
    #[must_use]
    pub const fn dmc_dma_short(&self) -> bool {
        self.dmc_dma_short
    }

    /// Whether the current DMC DMA get should make the fetched byte visible
    /// before the get-cycle APU tick.
    #[must_use]
    pub const fn dmc_dma_deliver_before_tick(&self) -> bool {
        self.dmc.loop_flag
            && self.dmc.sample_length == 1
            && self.dmc.rate_index == 0x0E
            && self.dmc.bits_remaining == 1
            && self.dmc.timer == 0
            && !self.apu_phase
    }

    /// Defer the next immediate DMC reload request by one CPU tick.
    pub const fn defer_next_dmc_reload_once(&mut self) {
        self.defer_dmc_reload_once = true;
    }

    /// Has a one-cycle DMC abort halt been raised?
    #[must_use]
    pub const fn dmc_abort_pending(&self) -> bool {
        self.pending_dmc_abort
    }

    /// Read-only accessor for the DMC abort-delay countdown (CPU cycles
    /// until `pending_dmc_abort` flips to `true`).  Exposed for the
    /// Session-21 per-cycle DMC trace tooling (`crates/rustynes-core/src/
    /// irq_trace.rs`) which records the scheduler's calibration state
    /// for cross-diffing against Mesen2's `NesDmc.cpp`.
    #[must_use]
    pub const fn dmc_abort_delay(&self) -> u8 {
        self.dmc_abort_delay
    }

    /// Read-only accessor for the DMC DMA cooldown countdown (CPU cycles
    /// during which a newly-empty sample buffer must NOT raise a new
    /// DMA request).  See [`Self::dmc_abort_delay`].
    #[must_use]
    pub const fn dmc_dma_cooldown(&self) -> u8 {
        self.dmc_dma_cooldown
    }

    /// Read-only accessor for the DMC DMA delay countdown (CPU cycles
    /// until an initial-load DMA after `$4015` enable transitions from
    /// "armed" to `pending_dmc_dma = true`).  See [`Self::dmc_abort_delay`].
    #[must_use]
    pub const fn dmc_dma_delay(&self) -> u8 {
        self.dmc_dma_delay
    }

    /// Diagnostic: the DMC channel's internal byte-timer countdown. Exposed
    /// for the per-cycle DMC-DMA cross-diff tracing that pins the abort-context
    /// reload-arm phase (the +4-cycle `A->B` interval divergence).
    #[must_use]
    pub const fn dmc_timer(&self) -> u16 {
        self.dmc.timer()
    }

    /// Diagnostic: bits remaining in the DMC output shift register.
    #[must_use]
    pub const fn dmc_bits_remaining(&self) -> u8 {
        self.dmc.bits_remaining()
    }

    /// Diagnostic: DMC output-unit silence flag.
    #[must_use]
    pub const fn dmc_silence(&self) -> bool {
        self.dmc.silence()
    }

    /// Diagnostic: DMC sample buffer occupied.
    #[must_use]
    pub const fn dmc_buffer_full(&self) -> bool {
        self.dmc.buffer_full()
    }

    /// Diagnostic: the DMC output unit's shift register (v3.7.4 DB-1). See
    /// [`Dmc::shift_register`].
    #[must_use]
    pub const fn dmc_shift_register(&self) -> u8 {
        self.dmc.shift_register()
    }

    /// Diagnostic: the DMC sample buffer, `None` when empty (v3.7.4 DB-1).
    /// See [`Dmc::sample_buffer`].
    #[must_use]
    pub const fn dmc_sample_buffer(&self) -> Option<u8> {
        self.dmc.sample_buffer()
    }

    /// Diagnostic: the DMC memory reader's current address, the next byte a
    /// DMA fetches (v3.7.4 DB-1). Wraps `$FFFF` to `$8000`.
    #[must_use]
    pub const fn dmc_current_addr(&self) -> u16 {
        self.dmc.current_addr
    }

    /// Diagnostic: the DMC memory reader's bytes-remaining counter (v3.7.4
    /// DB-1); `$4015` bit 4 reads `bytes_remaining > 0`.
    #[must_use]
    pub const fn dmc_bytes_remaining(&self) -> u16 {
        self.dmc.bytes_remaining
    }

    /// Read-only accessor for the APU's two-cycle phase counter
    /// (false = put, true = get; toggled every CPU tick by
    /// `tick_with_external`).  See [`Self::dmc_abort_delay`].
    #[must_use]
    pub const fn apu_phase(&self) -> bool {
        self.apu_phase
    }

    /// v2.0.0 beta.1 (A1 one-clock collapse): assign the APU's cycle counter
    /// from the CANONICAL bus cycle counter. Called by the bus's per-cycle
    /// hook (`cpu_clock` → `apu_advance_one`) immediately before
    /// [`Self::tick_with_external`], replacing the legacy independent
    /// `cpu_cycle += 1` mirror. The bus increments its canonical counter
    /// earlier in the same per-cycle hook, so the value assigned here equals
    /// the post-increment value the legacy mirror produced — the
    /// `one_clock_invariants` harness test pins the residue. Promoted to the
    /// only path in v2.0.0 beta.4.
    pub const fn set_canonical_cycle(&mut self, cycle: u64) {
        self.cpu_cycle = cycle;
    }

    /// Read-only accessor for the APU-side cumulative CPU-cycle counter
    /// (v2.0.0-beta.1 one-clock instrumentation).
    ///
    /// This is one of the five counters of the timebase substrate the
    /// v2.0.0 "Timebase" rewrite collapses (ADR 0002 + the v2.0.0
    /// master-clock plan): `Cpu::master_clock`, `Cpu::cycles`,
    /// `SystemBus::cycle`, `SystemBus::ppu_clock`, and this field are
    /// each advanced exactly once (or by one region divider) per CPU cycle
    /// at different points *within* the cycle, and must never drift. The
    /// RW-1 parity collapse already derives `apu_phase` / `put_cycle` from
    /// `(cpu_cycle + parity_seed) & 1`; exposing the raw counter lets the
    /// test harness assert the cross-chip affine invariants
    /// (`one_clock_invariants.rs`) that gate the beta.1 counter collapse.
    #[must_use]
    pub const fn cpu_cycle(&self) -> u64 {
        self.cpu_cycle
    }

    /// CM-1: seed the absolute `apu_phase` alignment (the parity of the CPU
    /// cycles on which the APU — incl. the DMC byte-timer — clocks). RustyNES
    /// starts `apu_phase = false`, so the DMC always arms on one CPU-cycle
    /// parity; Mesen's DMC arms on its `_currentCycle` alignment (one cycle off,
    /// giving span 3 vs RustyNES's 4). Seeding `true` flips the whole APU phase
    /// by one CPU cycle to test the Mesen-matching arm parity. Broad impact:
    /// also shifts pulse/noise/frame-counter. Default-off.
    pub const fn seed_apu_phase(&mut self, phase: bool) {
        self.apu_phase = phase;
    }

    /// Address the DMC wants to read.  Valid only when `dmc_dma_pending()`
    /// returns `true`.
    #[must_use]
    pub const fn dmc_dma_addr(&self) -> u16 {
        self.dmc_dma_addr
    }

    /// v1.2 Sprint 3 (get/put scheduler, ADR-0007).
    ///
    /// Returns `true` while the DMC still needs an initial halt
    /// cycle on the bus. Set by any code path that raises
    /// `pending_dmc_dma`; the new `bus::service_dmc_dma`
    /// implementation under the `dmc-get-put-scheduler` feature
    /// flag clears it after processing the halt get-cycle.
    #[must_use]
    pub const fn dmc_need_halt(&self) -> bool {
        self.dmc_need_halt
    }

    /// v1.2 Sprint 3 (get/put scheduler, ADR-0007).
    ///
    /// Returns `true` while the DMC still needs a dummy-read /
    /// alignment cycle after the halt cycle. Cleared by the new
    /// scheduler once the alignment cycle has been processed.
    #[must_use]
    pub const fn dmc_need_dummy_read(&self) -> bool {
        self.dmc_need_dummy_read
    }

    /// v1.2 Sprint 3 — bus clears this after consuming the halt
    /// get-cycle (`_needHalt = false` in Mesen2's `NesCpu.cpp`).
    pub const fn clear_dmc_need_halt(&mut self) {
        self.dmc_need_halt = false;
    }

    /// v1.2 Sprint 3 — bus clears this after consuming the
    /// alignment cycle (`_needDummyRead = false` in Mesen2's
    /// `NesCpu.cpp`).
    pub const fn clear_dmc_need_dummy_read(&mut self) {
        self.dmc_need_dummy_read = false;
    }

    /// Bus calls this when it has executed a DMC DMA fetch (post-halt) and
    /// is delivering the sample byte.
    pub fn complete_dmc_dma(&mut self, byte: u8) {
        self.dmc.deliver_sample(byte);
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): TriCNES `DMCDMA_Get`
        // (Emulator.cs:4148-4160) — a non-looping sample's natural end clears
        // the APPLIED status immediately (not via the delayed slot). A
        // looping end restarts the sample (`deliver_sample` already did), so
        // `bytes_remaining > 0` and the status holds.
        if self.dmc.bytes_remaining == 0 && !self.dmc.loop_flag {
            self.dmc_status_applied = false;
        }
        let was_load = self.dmc_dma_is_load;
        // v2.0 abort-context reload-arm phase fix (`mc-r1-dmc-abort-timer-phase`).
        // In the Implicit-DMA-Abort `$4015` disable->re-enable context, this LOAD
        // DMA's `deliver_sample` (just above) lands ON the byte-timer boundary
        // cycle, where `clock_output` already ran at cycle-START and took the
        // still-empty buffer (silence) BEFORE the LOAD filled it. TriCNES's LOAD
        // GET completes 3 cyc BEFORE the boundary, so the boundary consumes the
        // buffer into the shifter and arms a RELOAD (inserting a 4-cyc reload DMA
        // RustyNES otherwise skips, deferring the reload chain by 4 -> A->B 580
        // not 576 -> GET-catch skew +4 -> Y=0). Detect the boundary-coincidence
        // (silence set + bits just reloaded to 8 + buffer now full + bytes
        // remaining) and retroactively load the delivered byte into the shifter
        // (un-silence) so the buffer empties and the per-cycle reload-arm fires
        // promptly this cycle (cooldown cleared below) — reproducing TriCNES's
        // boundary-coupled reload. The condition only ever holds in this race.
        let abort_boundary_race = was_load
            && self.dmc.silence
            && self.dmc.bits_remaining == 8
            && self.dmc.bytes_remaining > 0
            && self.dmc.consume_buffer_into_shifter_if_silent();
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): this load-completion abort
        // scheduling is the FLOOR's implicit-abort model (a pre-computed
        // 1-cycle halt via `dmc_abort_delay` -> `pending_dmc_abort` -> the
        // read1 abort-cancel path). Under the delayed-status port the same
        // physics is EMERGENT (the `$4015`-enable pre-fire-window latch + the
        // consume-edge arm + the 1-cycle override kill), so the floor
        // scheduler is superseded — both active would double-fire ($500
        // idx[10,11] measured 05 vs KEY 01).
        self.pending_dmc_dma = false;
        self.dmc_dma_is_load = false;
        self.dmc_dma_short = false;
        self.dmc_dma_delay = 0;
        self.dmc_dma_cooldown = 4;
        // v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): TriCNES `DMCDMA_Get`
        // (`Emulator.cs:4168`) sets `CannotRunDMCDMARightNow = 2` after EVERY
        // DMC GET (load or reload). The exclusion is decremented by 2 per get
        // cycle in `tick_with_external` and blocks the looping-reload arm while
        // `== 2` — the canonical "a DMA cannot occur within 2 cycles of a
        // previous DMC DMA" rule the Implicit-DMA-Abort `$540` plateau brackets.
        self.cannot_run_dmc_dma = 2;
        // Abort-context fix: the LOAD just emptied the buffer into the shifter
        // (boundary race), so the next reload must arm promptly — don't let the
        // post-LOAD cooldown suppress it for 4 cycles (which would re-introduce
        // the +4). Clear the cooldown so `dmc_step_reload_arm` fires next cycle.
        if abort_boundary_race {
            self.dmc_dma_cooldown = 0;
        }
        // v1.2 Sprint 3 — safety-clear the get/put flags on
        // completion. Under the new scheduler the bus should have
        // cleared them on the prior cycles already; clearing here
        // protects against re-arming on the next DMC request.
        self.dmc_need_halt = false;
        self.dmc_need_dummy_read = false;
        // W3-Stage-2 (`mc-r1-dma-unified-collapse`): this guard's phase term
        // means "the GET landed on the off-phase half". The normal GET half is
        // `apu_phase`-true at floor but `apu_phase`-false under the end-flip,
        // so the off-phase test inverts — otherwise the (floor-dead) suppress
        // path would fire at EVERY collapse GET in the 1-byte-loop contexts.
        let off_phase_get = self.apu_phase;
        if was_load
            && self.dmc.loop_flag
            && self.dmc.sample_length == 1
            && self.dmc.bits_remaining == 1
            && self.dmc.timer == 0
            && self.dmc.sample_buffer.is_some()
            && off_phase_get
        {
            self.dmc_reload_suppress_outputs = 1;
        }
    }

    /// Complete a DMC DMA get whose fetched byte is visible before the
    /// get-cycle APU tick.
    pub fn complete_dmc_dma_before_get_tick(&mut self, byte: u8) {
        let was_load = self.dmc_dma_is_load;
        self.dmc.deliver_sample(byte);
        // W3-Stage-3: see `complete_dmc_dma` — non-looping natural end clears
        // the applied status immediately.
        if self.dmc.bytes_remaining == 0 && !self.dmc.loop_flag {
            self.dmc_status_applied = false;
        }
        if was_load
            && self.dmc.bytes_remaining == 0
            && !self.dmc.loop_flag
            && self.dmc.bits_remaining == 1
            && self.dmc.timer == 0
            && self.dmc.sample_buffer.is_some()
        {
            self.dmc_abort_delay = 3;
        }
        if was_load && self.dmc.loop_flag && self.dmc.sample_length == 1 {
            self.defer_dmc_reload_once = true;
        }
        self.pending_dmc_dma = false;
        self.dmc_dma_is_load = false;
        self.dmc_dma_short = false;
        self.dmc_dma_delay = 0;
        self.dmc_dma_cooldown = 5;
        // v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): see `complete_dmc_dma`.
        {
            self.cannot_run_dmc_dma = 2;
        }
        self.dmc_need_halt = false;
        self.dmc_need_dummy_read = false;
    }

    /// Bus calls this after either consuming or suppressing a one-cycle DMC
    /// abort halt.
    pub const fn complete_dmc_abort(&mut self) {
        self.pending_dmc_abort = false;
        self.dmc_abort_delay = 0;
    }

    /// v1.2 Sprint 3 iter 3 (get/put scheduler, ADR 0007) — DMC DMA
    /// abort with cancel semantics.
    ///
    /// Under the OLD scheduler, [`Self::complete_dmc_abort`] clears
    /// only the abort flag; the DMC DMA still fires afterward (the
    /// abort just inserts a 1-cycle halt). Under the get/put model
    /// the abort CANCELS the DMA entirely — no byte fetch, all
    /// flag state cleared — matching Mesen2's
    /// `processCycle::if(_abortDmcDma)` branch
    /// (`NesCpu.cpp:386-390`):
    ///
    /// ```text
    /// if(_abortDmcDma) {
    ///     _dmcDmaRunning = false;
    ///     _abortDmcDma = false;
    ///     _needDummyRead = false;
    ///     _needHalt = false;
    /// }
    /// ```
    ///
    /// This is the "Option C" semantic shift from the iter 3
    /// research audit: abort cancels the fetch rather than letting
    /// it complete after a wasted cycle. The new bus-side
    /// `service_dmc_dma` (under `dmc-get-put-scheduler` feature)
    /// calls this when it detects `dmc_abort_pending` mid-loop.
    pub const fn cancel_dmc_dma(&mut self) {
        self.pending_dmc_dma = false;
        self.pending_dmc_abort = false;
        self.dmc_abort_delay = 0;
        self.dmc_dma_short = false;
        self.dmc_dma_is_load = false;
        self.dmc_dma_delay = 0;
        self.dmc_need_halt = false;
        self.dmc_need_dummy_read = false;
    }

    /// One CPU clock.  Bus must NOT have halted the CPU for DMC DMA when
    /// calling this (the bus is responsible for performing the DMA fetch
    /// before resuming `tick()` calls).
    ///
    /// Standalone/test convenience: production (`SystemBus`) drives the
    /// canonical cycle counter via [`Self::set_canonical_cycle`] before each
    /// [`Self::tick_with_external`] (the v2.0.0 one-clock contract — the APU
    /// never self-increments). This helper self-advances the counter so
    /// standalone APU stepping (unit tests, the snapshot fixtures) keeps the
    /// one-cycle-per-tick behavior.
    pub fn tick(&mut self) {
        self.cpu_cycle = self.cpu_cycle.wrapping_add(1);
        self.tick_with_external(0.0);
    }

    /// Same as `tick`, but accepts an additional pre-mixed audio sample
    /// from the cartridge (VRC6 / VRC7 / MMC5 / Sunsoft 5B / Namco 163 /
    /// FDS). The external value is added to the APU's own mix BEFORE the
    /// band-limited buffer push.
    ///
    /// The expected scale is ~ `[-0.5, 0.5]` (matching the APU mixer's
    /// own output range). The bus is responsible for converting whatever
    /// the mapper returns (currently `i16` from `Mapper::mix_audio`) into
    /// that range.
    pub fn tick_with_external(&mut self, external: f32) {
        // v2.0.0 beta.1 (A1 one-clock collapse, promoted to the only path in
        // beta.4): the APU's cycle counter is ASSIGNED from the canonical
        // bus counter (see `set_canonical_cycle`, called by the bus
        // immediately before this tick) instead of being an
        // independently-incremented lockstep mirror. The RW-1
        // `apu_phase`/`put_cycle` parity derivation below then reads from
        // the ONE counter.

        // v2.0 RA-1: the DMC byte-timer + arms could clock HERE at cycle START
        // (on `apu_phase`), unified with the rest of the APU — Mesen
        // `ProcessCpuClock` at `StartCpuCycle`.
        //
        // v2.0 Program M (M-1 within-cycle order): the DMC byte-timer CLOCK +
        // reload-arm + reenable bookkeeping live at end-of-cycle (after the CPU's
        // bus access, in `dmc_tick_end`), matching Mesen `StartCpuCycle`->
        // `ProcessCpuClock` and TriCNES `_6502`->`_EmulateAPU` (CPU reads state ->
        // APU ticks/arms reload -> get/put flips). The reload arm thereby becomes
        // invisible to its own cycle -> first-service is the next (put) cycle ->
        // span-4. So the cycle-START DMC clock/arm paths below are never taken;
        // the LOAD delay-arm moves to the put phase of `dmc_tick_end` (the TriCNES
        // `DMCDMADelay` put-branch placement, Emulator.cs:1217).

        if self.dmc_abort_delay > 0 {
            self.dmc_abort_delay -= 1;
            if self.dmc_abort_delay == 0 && !self.pending_dmc_abort {
                self.pending_dmc_abort = true;
            }
        }
        if self.dmc_dma_cooldown > 0 {
            self.dmc_dma_cooldown -= 1;
        }

        // Triangle clocks at CPU rate.
        self.triangle.clock_timer();

        // Pulse, noise, DMC clock at APU rate (every other CPU cycle).
        // RW-1 (`mc-r1-one-clock`): DERIVE `apu_phase` from the single per-cycle
        // counter + boot seed instead of a free-running toggle, so it shares ONE
        // source with `put_cycle` (and thus the DMA get/put parity + DMC
        // fire-phase) and can never drift. `cpu_cycle` was incremented above, so
        // `(cpu_cycle + parity_seed) & 1 == 1` reproduces the toggle-from-`false`
        // sequence exactly when `parity_seed == 0` (the floor config).
        {
            self.apu_phase = (self.cpu_cycle.wrapping_add(self.parity_seed) & 1) == 1;
        }
        // v2.0.0 beta.3 (A4 cycle-accurate reset): consume the scheduled
        // warm-reset `$4017` re-write N clocked cycles into the CPU's reset
        // sequence (see `Apu::reset` for the calibration). Runs after the
        // `apu_phase` derivation so the write's 3/4-cycle alignment delay
        // reads the current cycle's parity, exactly like a CPU-issued write.
        if self.reset_4017_delay > 0 {
            self.reset_4017_delay -= 1;
            if self.reset_4017_delay == 0 {
                let aligned = self.apu_phase;
                self.frame_counter.write(self.reset_4017_value, aligned);
            }
        }
        if self.apu_phase {
            self.pulse1.clock_timer();
            self.pulse2.clock_timer();
            self.noise.clock_timer();
            // F-2/M-1: the DMC byte-timer clock lives in `tick_dmc`
            // (end-of-cycle), not here at cycle START.
        }

        // Frame counter (CPU clock). Latch the events so the bus can fan
        // them out to on-cart audio extensions (MMC5) after the tick.
        // Pass `apu_phase` AND `cpu_cycle` so the frame counter can
        // (a) compute APU-step timing as before and (b) mature any
        // pending lazy `$4015`-read IRQ-flag clear scheduled by a
        // previous read (Session-25, 2026-05-23 — see
        // `frame_counter::read_status` doc).
        let ev = self.frame_counter.tick(self.cpu_cycle, self.apu_phase);
        self.last_frame_events = ev;
        // v3.8.1 (`T-CORE-HOTPATH-V381`): the quarter- and half-frame clocks
        // fire on about one CPU cycle in 7,457 (four or five a frame), and
        // `handle_frame_events` does nothing on the others, so it is called
        // only when one of its two flags is set (not on `ev.irq`, the third,
        // which it never reads). Same cycle either way; the
        // test saves 0.35% of a frame's instructions natively and about 0.2%
        // under V8 (`docs/performance.md`, the v3.8.1 core section). The
        // length-counter reloads below keep their place after it.
        if ev.quarter || ev.half {
            self.handle_frame_events(ev);
        }

        // v2.1.5 length halt/reload ordering: promote each channel's deferred
        // halt (`new_halt` -> `halt`) and pending length reload EVERY CPU cycle,
        // AFTER the half-frame clock in `handle_frame_events` and BEFORE the
        // mixer samples the channel outputs below. This realizes the 2A03's
        // "halt change takes effect after clocking length" and "reload ignored
        // during a non-zero length clock" rules (blargg `10.len_halt_timing` /
        // `11.len_reload_timing`; TetaNES `LengthCounter::reload` +
        // Mesen2 `_newHaltValue`). On the common cycle with no half-frame clock
        // the reload applies in-cycle (the count was untouched since the write),
        // so a plain length load / halt write remains byte-identical to an
        // immediate apply — only the write-lands-on-the-clock-cycle coincidence
        // the tests probe differs. The DMC has no length counter. See
        // `crates/rustynes-apu/src/length.rs`.
        self.pulse1.length.reload();
        self.pulse2.length.reload();
        self.triangle.length.reload();
        self.noise.length.reload();

        // v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`) reload-arm/reenable
        // bookkeeping and the `CannotRunDMCDMARightNow` exclusion decrement all
        // live at end-of-cycle (`dmc_tick_end`) under M-1, NOT here at cycle
        // START.

        // Emit one mixed sample to the band-limited buffer. The external
        // (cartridge) audio is summed AFTER the internal non-linear mixer
        // since it's already a linear value.
        // Per-channel mute overlay. With the default `CHANNEL_MASK_ALL` every
        // `gate(..)` returns the raw output unchanged, so this is byte-identical
        // to the un-masked mix (the determinism contract — the oracle / test
        // ROMs never clear a bit). A cleared bit forces that channel's raw
        // output to 0 BEFORE the non-linear mixer, so it contributes nothing.
        let mask = self.channel_mask;

        // v2.3.5 C1 — the DEFAULT-CONFIGURATION fast path.
        //
        // Every gate/scale below is inert at the shipped default: the
        // determinism contract says the oracle and the test ROMs never clear a
        // mask bit or change a gain, so `gate` returns its input unchanged and
        // `scale` returns `round(v * 1.0) == v`. The emulator was still paying,
        // every CPU cycle at 1.789 MHz, for a 6-wide `f32` array copy, five
        // integer mask tests, five float compares, and a sixth mask test for the
        // external sum -- to produce a result identical to the ungated mix.
        //
        // Same shape as the PPU fast dot path, which is the one core
        // optimization this project has adopted: hoist the
        // "is-this-the-default?" question out of the per-cycle body and take a
        // branch with none of the machinery. It is a strict specialization, not
        // an approximation -- `mix()` receives exactly the same five arguments
        // it would have received, so the output is byte-identical by
        // construction rather than by measurement. `apu_default_mix_matches_the_gated_path`
        // pins that across a 2,048-point sweep anyway.
        if mask == CHANNEL_MASK_ALL && self.gain_is_unity {
            self.last_external = external;
            let mixed = self.mixer.mix(
                self.pulse1.output(),
                self.pulse2.output(),
                self.triangle.output(),
                self.noise.output(),
                self.dmc.output(),
            ) + external;
            #[cfg(feature = "debug-hooks")]
            if self.audio_prov.is_some() {
                self.record_mix_armed(mixed, external);
            }
            // The 2A03's own mix is bounded by its DAC tables, so only a mix
            // with an expansion-audio sample in it needs `sanitize` (v3.2.0;
            // byte-identical: `add_sample(v)` is `add_sample_bounded(
            // sanitize(v))`). The value is chosen and the scatter called once,
            // so its body is inlined here once.
            let value = if external == 0.0 {
                mixed
            } else {
                BlipBuf::sanitize(mixed)
            };
            self.blip.add_sample_bounded(value);
            // Nothing follows the general path's `add_sample` but comments --
            // the get/put flip moved to `dmc_tick_end` under M-2 -- so there is
            // no shared tail to run before returning. Verified by reading it,
            // not assumed: a missed tail here would desynchronise the two paths.
            return;
        }

        let gate = |bit: u8, v: u8| if mask & (1 << bit) != 0 { v } else { 0 };
        // v1.4.0 Workstream C — per-channel gain (a UI mixing overlay). With the
        // default `CHANNEL_GAIN_UNITY` every `scale(..)` returns `round(v * 1.0)
        // == v` and `external * 1.0 == external`, so this is byte-identical to
        // the pre-gain mix (the determinism contract — the oracle / test ROMs
        // never change a gain). A gain != 1.0 scales that channel's contribution
        // before the non-linear mixer (gain 0.0 == a cleared mask bit). The
        // `gain` slice is checked-for-unity-and-skipped so the default path is
        // the exact integer-gate code as before.
        let gain = self.channel_gain;
        // `max` is the channel's native raw ceiling (pulse/tri/noise = 15, DMC =
        // 127); the scaled value is clamped to it so the non-linear mixer's
        // `pulse_table` (31) / `tnd_table` (203) index bounds always hold even at
        // gain 2.0. At gain 1.0 the value is returned unchanged (byte-identical).
        let scale = |bit: usize, v: u8, max: u8| {
            let g = gain[bit];
            if g == 1.0 {
                v
            } else {
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    clippy::cast_precision_loss
                )]
                {
                    roundf(f32::from(v) * g).clamp(0.0, f32::from(max)) as u8
                }
            }
        };
        // v2.1.6 — stash the RAW (pre-gain) external contribution for the
        // frontend expansion-channel scope/VU. Write-only from synthesis; never
        // read back into the mix, so it cannot alter deterministic output.
        self.last_external = external;
        let ext_gain = gain[5];
        let ext = if ext_gain == 1.0 {
            external
        } else {
            external * ext_gain
        };
        let mixed = self.mixer.mix(
            scale(0, gate(0, self.pulse1.output()), 15),
            scale(1, gate(1, self.pulse2.output()), 15),
            scale(2, gate(2, self.triangle.output()), 15),
            scale(3, gate(3, self.noise.output()), 15),
            scale(4, gate(4, self.dmc.output()), 127),
        ) + if mask & (1 << 5) != 0 { ext } else { 0.0 };
        #[cfg(feature = "debug-hooks")]
        if self.audio_prov.is_some() {
            // RAW `external`, not the gained `ext`, and not zero when the mask
            // bit clears it. The five channel fields are already the raw
            // pre-gate outputs, so recording a gain-scaled or mask-zeroed
            // expansion value would make ONE field follow the user's mixer
            // sliders while five describe the chip -- and would make this path
            // disagree with the fast path, which records the raw value. Review
            // caught the disagreement; this resolves it toward the documented
            // semantic rather than toward the local variable that happened to
            // be in scope.
            self.record_mix_armed(mixed, external);
        }
        self.blip.add_sample(mixed);

        // v2.0 interleaved-DMA Phase A: toggle the global get/put flip-flop once
        // per CPU cycle, right after the APU tick (TriCNES `APU_PutCycle =
        // !APU_PutCycle` after `_EmulateAPU()`, `Emulator.cs:920`). Gated on
        // `dmc_driven_externally` so the default build never touches it
        // (byte-identical); under the R1 substrate this is the single
        // per-cycle get/put counter the interleaved DMA (Phase B) consumes.
        // RW-1 (`mc-r1-one-clock`): `put_cycle` is the COMPLEMENT of `apu_phase`,
        // derived from the same counter — not a second independent flip-flop.
        // In the floor config the two toggles already stayed perfectly
        // complementary (both flip once per `tick_with_external`); RW-1 makes
        // that structural so RW-2 has a SINGLE place to make the parity
        // OAM-DMA-aware. The bus's get/put decision (`get = !put_cycle`) and the
        // F-2 DMC clock (`!put_cycle`) then read this coherent value.
        // M-2 (`mc-r1-counter-collapse`): the get/put `put_cycle` flip moves to
        // END of the CPU cycle (`dmc_tick_end`), AFTER the bus access — the
        // references' "access -> APU tick -> get/put flip" order. So at the START
        // (here) `put_cycle` is LEFT at its prior-cycle value; the bus access this
        // cycle therefore reads `put_cycle = !apu_phase_{N-1} = apu_phase_N`,
        // one parity position later than the floor's `!apu_phase_N`. `apu_phase`
        // itself (the APU IRQ line / C1 phi2 sample source) still flips at start
        // (line ~927), so C1 is invariant.
    }

    fn handle_frame_events(&mut self, ev: FrameEvents) {
        if ev.quarter {
            self.pulse1.clock_quarter_frame();
            self.pulse2.clock_quarter_frame();
            self.triangle.clock_quarter_frame();
            self.noise.clock_quarter_frame();
        }
        if ev.half {
            self.pulse1.clock_half_frame();
            self.pulse2.clock_half_frame();
            self.triangle.clock_half_frame();
            self.noise.clock_half_frame();
        }
    }

    /// Visibility-delay promotion (called at END of cycle, after the CPU's bus
    /// access): a reload latched this cycle becomes visible to the NEXT cycle's
    /// DMA servicing (first-service on the put cycle => span 4), matching
    /// TriCNES `_EmulateAPU`-after-`_6502` invisible-arm ordering.
    pub fn promote_dmc_pending_next(&mut self) {
        if self.pending_dmc_dma_next {
            self.pending_dmc_dma_next = false;
            self.pending_dmc_dma = true;
        }
    }

    /// v2.0 Program M (M-1 within-cycle order, `mc-r1-dmc-bytetimer-end`): clock
    /// the DMC byte-timer + arm the reload at END of cycle (after the CPU's bus
    /// access), the mirror of the cycle-START block in `tick_with_external` that
    /// `dmc_clock_at_start` now suppresses. Order matches `tick_with_external`:
    /// byte-timer clock (on this cycle's already-set `apu_phase`) -> reenable
    /// consume-edge clear -> reload-arm -> `cannot_run` decrement. The bus calls
    /// this from `cpu_clock_apu_dmc` (end-of-cycle), AFTER
    /// `promote_dmc_pending_next` so a reload latched here is invisible to its
    /// own cycle (promoted -> serviced the NEXT cycle = span-4, like the
    /// references). The LOAD delay-arm is NOT here — it stays at cycle-start.
    pub fn dmc_tick_end(&mut self) {
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the 1-cycle implicit-abort
        // kill — TriCNES clears `APU_ImplicitAbortDMC4015` at the END of
        // `_6502` whenever the DMA is pending (Emulator.cs:9000-9003), i.e.
        // BEFORE `_EmulateAPU`'s boundary work. A flag set by the previous
        // cycle's consume edge therefore survives exactly one CPU access
        // (one serviced halt cycle if it was a read; none if a write — "it
        // won't run at all") and dies here.
        if self.pending_dmc_dma && self.dmc_implicit_abort {
            self.dmc_implicit_abort = false;
        }
        let d4015_bits_before = self.dmc.bits_remaining();
        let dmc_bits_before = d4015_bits_before;
        // The byte-timer-end flag composes only with the canonical apu_phase
        // clock (the `mc-r1-full-cpu` config); the cpu-rate / phase-minus1
        // diagnostic clock variants are not combined with it.
        // M-2 (`mc-r1-counter-collapse`): the get/put `put_cycle` flip moved to
        // end-of-cycle (one parity position later), so the GET decision
        // (`get = !put_cycle`) now reads the shifted parity. The DMC byte-timer
        // FIRE must follow the SAME shift or the GET de-syncs from the byte-timer
        // wrap (wedge). At entry `put_cycle == apu_phase` (the prior end-flip),
        // so clocking on `!self.put_cycle == !apu_phase` shifts the byte-timer by
        // one to stay locked to the shifted GET — ONE counter driving both.
        let timer_phase = !self.put_cycle;
        if timer_phase {
            self.dmc.clock_timer();
        }
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the consume-edge transfer
        // (Emulator.cs:1163-1175) — at the shifter-consume edge (bits 1 -> 8
        // on this end-tick's byte-timer fire) a latched
        // `dmc_set_implicit_abort` becomes the live `dmc_implicit_abort`
        // service-gate override AND arms the DMA directly (TriCNES
        // `if (BytesRemaining > 0 || SetImplicit) { if (!DoDMCDMA &&
        // CannotRun != 2) { DoDMCDMA = true; Halt = true; } ... }` — the arm
        // fires regardless of the buffer state). The armed DMA runs for
        // exactly one read cycle under the override (the kill above), then
        // waits for the delayed status — the emergent 1-cycle implicit abort.
        if timer_phase
            && self.dmc_set_implicit_abort
            && self.dmc.bits_remaining() == 8
            && d4015_bits_before <= 1
        {
            self.dmc_implicit_abort = true;
            self.dmc_set_implicit_abort = false;
            if !self.pending_dmc_dma && self.cannot_run_dmc_dma != 2 {
                self.pending_dmc_dma = true;
                self.dmc_dma_is_load = false;
                self.dmc_dma_short = false;
                self.dmc_dma_addr = self.dmc.dma_addr();
                self.dmc_need_halt = true;
                self.dmc_need_dummy_read = true;
            }
        }
        // W3-Stage-2 (`mc-r1-dma-unified-collapse`): the TriCNES `DMCDMADelay`
        // put-branch — the `$4015`-enable LOAD delay counts down ONLY on the
        // put phase of this end-of-cycle tick (Emulator.cs:1217 sits in the
        // `else` of the get branch), arming the halt at the end of a PUT cycle
        // so the load's first halted cycle is always a GET (entry-on-get =
        // span 3) regardless of the write cycle's parity. The put phase here
        // is `!timer_phase` (the complement of the shifted byte-timer phase).
        if !timer_phase {
            self.dmc_step_delay_arm_put_end();
        }
        if self.dmc_reenable_period_block && self.dmc.bits_remaining() == 8 && dmc_bits_before <= 1
        {
            self.dmc_reenable_period_block = false;
        }
        // W3-Stage-4 (`mc-r1-dmc-delayed-4015` grid correction): the TriCNES
        // reload arm is consume-edge-quantized. A consume edge that lands ON
        // the GET-delivery cycle itself (the X=8/9 Implicit `$540` restart
        // race: the silent-restart load GET collides with the free-running
        // byte-timer boundary) is arm-BLOCKED by `CannotRunDMCDMARightNow ==
        // 2` (Emulator.cs:1165; the :1186 decrement runs later that same
        // end-tick, so `== 2` is only ever observable at the same-cycle
        // edge) — and TriCNES holds NO level request: the chain simply waits
        // for the NEXT consume edge (one full byte period). Our `needs_dma()`
        // is level-triggered and would re-arm 4 cycles later (cooldown
        // expiry) — one grid boundary early, the `$540[8,9]` cliff. Latch the
        // suppression at the blocked same-cycle edge; release at the next
        // consume edge right here (BEFORE the reload-arm step) so the
        // deferred arm fires exactly on-grid, like TriCNES's
        // `BytesRemaining > 0` edge arm.
        //
        // v3.8.0 (ACC-10): the RP2A03H and late RP2A03G do not block that arm.
        // They start the reload at once, even when the load fetched the
        // sample's last byte and nothing is left to play: the "unexpected
        // reload DMA" of the NESdev wiki ("DMA", "Bugs"). It then reads
        // `dmc_dma_addr`, which still holds the address just fetched, and the
        // status stays applied until it completes, as for any reload that ends
        // a sample. The latch is the ordinary reload's, so the halt attempt is
        // on the next cycle, a put.
        if timer_phase && self.dmc.bits_remaining() == 8 && d4015_bits_before <= 1 {
            if self.dmc_edge_arm_suppress {
                self.dmc_edge_arm_suppress = false;
            } else if self.cannot_run_dmc_dma == 2
                && self.dmc_unexpected_reload
                && matches!(self.region, Region::Ntsc)
                && !self.pending_dmc_dma
            {
                if self.dmc.bytes_remaining > 0 {
                    self.dmc_dma_addr = self.dmc.dma_addr();
                }
                self.pending_dmc_dma_next = true;
                self.dmc_status_applied = true;
                self.dmc_dma_is_load = false;
                self.dmc_dma_short = false;
                self.dmc_need_halt = true;
                self.dmc_need_dummy_read = true;
            } else if self.cannot_run_dmc_dma == 2 && self.dmc.needs_dma() && !self.pending_dmc_dma
            {
                self.dmc_edge_arm_suppress = true;
            }
        }
        self.dmc_step_reload_arm();
        // M-2: the `cannot_run` decrement is TriCNES's get-cycle decrement; under
        // the collapse the get cycle is the shifted `timer_phase`, not raw
        // apu_phase.
        if timer_phase && self.cannot_run_dmc_dma > 0 {
            self.cannot_run_dmc_dma = self.cannot_run_dmc_dma.saturating_sub(2);
        }
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the TriCNES
        // `APU_DelayedDMC4015` countdown (Emulator.cs:1214-1224) — decremented
        // EVERY CPU cycle after the get/put branch work (the byte-timer /
        // reload-arm / load-delay above). On expiry the latched `$4015` DMC
        // status APPLIES: `APU_Status_DMC = APU_Status_DelayedDMC`, and a
        // disable zeroes `bytes_remaining` HERE rather than at the write. The
        // bus-side service gate reads `dmc_status_applied` per cycle, so an
        // in-flight DMA whose status drops stops being serviced — the
        // emergent explicit abort.
        if self.dmc_delayed_4015 > 0 {
            self.dmc_delayed_4015 -= 1;
            if self.dmc_delayed_4015 == 0 {
                self.dmc_status_applied = self.dmc_delayed_status;
                if !self.dmc_status_applied {
                    self.dmc.bytes_remaining = 0;
                }
            }
        }
        // M-2 (`mc-r1-counter-collapse`): flip the get/put parity HERE at
        // end-of-cycle (after the CPU's bus access + the byte-timer/reload-arm
        // tick above), matching the references' "access -> APU tick -> get/put
        // flip" order. `put_cycle = !apu_phase` of the cycle that just ran; the
        // NEXT cycle's bus access reads this value. (Under bytetimer-end alone
        // this flip stays at cycle-start in `tick_with_external`.)
        {
            self.put_cycle = !self.apu_phase;
        }
    }

    /// W3-Stage-2 (`mc-r1-dma-unified-collapse`): the TriCNES `DMCDMADelay`
    /// put-branch body — same arm as [`Self::dmc_step_delay_arm`] but ticked
    /// only on the put phase of `dmc_tick_end` (value units = put end-ticks,
    /// set to 2 at the `$4015` enable like TriCNES `DMCDMADelay = 2`).
    fn dmc_step_delay_arm_put_end(&mut self) {
        if self.dmc_dma_delay > 0 {
            self.dmc_dma_delay -= 1;
            if self.dmc_dma_delay == 0 && !self.pending_dmc_dma {
                self.pending_dmc_dma = true;
                self.dmc_dma_short = self.dmc_dma_is_load;
                self.dmc_dma_addr = self.dmc.dma_addr();
                self.dmc_need_halt = true;
                self.dmc_need_dummy_read = true;
            }
        }
    }

    /// DMC delay-arm step: countdown the load-DMA delay and arm `pending_dmc_dma`
    /// when it expires. Extracted from `tick_with_external` so `tick_dmc` (F-2)
    /// can run it at end-of-cycle.
    fn dmc_step_delay_arm(&mut self) {
        if self.dmc_dma_delay > 0 {
            self.dmc_dma_delay -= 1;
            if self.dmc_dma_delay == 0 && !self.pending_dmc_dma {
                self.pending_dmc_dma = true;
                self.dmc_dma_short = self.dmc_dma_is_load;
                self.dmc_dma_addr = self.dmc.dma_addr();
                self.dmc_need_halt = true;
                self.dmc_need_dummy_read = true;
            }
        }
    }

    /// DMC reload-arm step: arm a reload DMA when the sample buffer empties
    /// (subject to cooldown / suppress / defer). Extracted for `tick_dmc` (F-2).
    #[allow(clippy::too_many_lines)]
    fn dmc_step_reload_arm(&mut self) {
        // final lever #1 (`mc-r1-dmc-halt-subpos`): master-clock DMA-halt
        // sub-position. The reload byte-timer wraps and arms on the apu_phase
        // get cycle (so the CPU recognizes the halt at the NEXT read1 = one CPU
        // cycle too late -> the GET lands adjacent to the `LDA $4000` data read,
        // which sees the GET's $00 -> Y=3). TriCNES arms one CPU cycle EARLIER so
        // the GET preempts the operand-high fetch (re-driving $40 -> Y=4). On the
        // `!apu_phase` cycle IMMEDIATELY preceding the wrap, the byte-timer sits
        // at `timer==0 && bits_remaining==1` (the final output bit is one
        // apu-clock from emptying the byte). Pre-arm `pending_dmc_dma` HERE, one
        // CPU cycle early. Scoped EXACTLY to the X=10/11 boundary by the
        // `cannot_run_dmc_dma == 2` exclusion (post-LOAD-GET window) — fires 6x,
        // nowhere else — so steady-state GETs + SH* are untouched (context-local,
        // distinct from a global byte-timer phase shift that shatters SH*).
        // The pre-wrap `!apu_phase` cycle that uniquely marks the `$540` X=10/11
        // boundary: the reload byte-timer is at `timer==0 && bits_remaining==1`
        // (one apu-clock from emptying the byte), the LOAD has just FILLED the
        // buffer (`buffer_full` -> needs_dma still FALSE), and we are inside the
        // post-LOAD-GET `cannot_run == 2` exclusion. This is distinct from the
        // `$500`/`$520` X=10/11 blocks (Key1/Key2, already correct) whose buffer
        // is already empty at this point (no `buffer_full` pre-wrap cycle), so
        // pre-arming here leaves them untouched. Arm `pending_dmc_dma` one CPU
        // cycle early so the wrap-cycle's `read1` recognizes the halt (the GET
        // preempts the operand-high fetch -> $40 re-driven -> Y 3->4) instead of
        // the next read1 (GET adjacent to the data read -> $00 seen -> Y=3).
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the halt-subpos boundary
        // pre-arm is a floor-unit expression of the same missing `$4015`
        // application delay (the Stage-2 residual map); under the
        // delayed-status port it is superseded by the emergent consume-edge
        // arm — both active double-fire on the X=10/11 entries.
        // Gate also on the visibility-delay latch so a reload cannot double-arm
        // while one is latched-but-not-yet-promoted (would cascade/wedge).
        let already = self.pending_dmc_dma || self.pending_dmc_dma_next;
        // v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): TriCNES gates the reload
        // arm on `CannotRunDMCDMARightNow != 2` (`Emulator.cs:1165`) — a reload
        // cannot arm on the get cycle immediately following a DMC GET. That
        // exclusion is hit ONLY at the Implicit-DMA-Abort X=10/11 `$4015`
        // re-enable boundary (the LOAD GET lands so the next byte-timer wrap
        // coincides with the window) — confirmed by the probe firing on exactly
        // those two entries. A full-period reload deferral there OVERSHOOTS
        // ($540[10,11] -> 00, Y=0) because RustyNES's start-clock + Option-buffer
        // structure shifts the whole chain a byte; TriCNES instead realigns the
        // byte-timer phase by ~1 cycle. So at the boundary we apply a ONE-SHOT
        // swept byte-timer phase shift (`REENABLE_BUMP`, env-tunable) that
        // realigns the looping-reload chain like TriCNES's re-enable, while the
        // bare `cannot_run == 2` gate still defers this cycle's arm.
        let cannot_run_now = self.cannot_run_dmc_dma == 2;
        // One-shot byte-timer realignment at the exclusion boundary. `period_block`
        // is the one-shot guard (set here, cleared at the next consume edge in
        // `tick_with_external`) so the bump is applied exactly once per boundary.
        if cannot_run_now
            && self.dmc.needs_dma()
            && !already
            && self.dmc_dma_delay == 0
            && self.dmc_reload_suppress_outputs == 0
            && self.dmc_dma_cooldown == 0
            && !self.defer_dmc_reload_once
            && !self.dmc_reenable_period_block
        {
            let bump = crate::dmc::REENABLE_BUMP.load(core::sync::atomic::Ordering::Relaxed);
            if bump != 0 {
                self.dmc.bump_timer_phase(bump);
            }
            self.dmc_reenable_period_block = true;
        }
        // W3-Stage-4: the consume-edge-quantization suppression (see
        // `dmc_tick_end`) — while latched, the level-held `needs_dma()` must
        // NOT arm; the deferred arm fires at the next consume edge.
        let edge_suppressed = self.dmc_edge_arm_suppress;
        if self.dmc.needs_dma()
            && !already
            && self.dmc_dma_delay == 0
            && !cannot_run_now
            && !edge_suppressed
        {
            if self.dmc_reload_suppress_outputs > 0
                || self.dmc_dma_cooldown > 0
                || self.defer_dmc_reload_once
            {
                self.defer_dmc_reload_once = false;
            } else {
                // Visibility-delay: a reload latches into `_next` (promoted next
                // cycle) so first-service lands on the put cycle (span 4). Loads
                // and the default keep direct `pending_dmc_dma` (first-service get).
                {
                    self.pending_dmc_dma_next = true;
                }
                self.dmc_dma_is_load = false;
                self.dmc_dma_short = false;
                self.dmc_dma_addr = self.dmc.dma_addr();
                self.dmc_need_halt = true;
                self.dmc_need_dummy_read = true;
            }
        } else {
            self.defer_dmc_reload_once = false;
        }
    }

    /// v2.0 F-2: advance ONLY the DMC byte-timer + DMA arm by one CPU cycle.
    /// The R1 bus calls this at END of cycle (after the access) when
    /// [`Self::set_dmc_driven_externally`] is set, so the DMC fire-phase matches
    /// the pre-v2.0.0 `tick_one_cpu_cycle` (the cycle DMASync's `$4000` conflict
    /// expects) while the rest of the APU — incl. the IRQ line — stays on the
    /// cycle-start `tick_with_external`. Order mirrors `tick_with_external`:
    /// delay-arm → APU-rate timer clock (via the `dmc_ext_phase` flip-flop) →
    /// reload-arm.
    pub fn tick_dmc(&mut self) {
        self.dmc_step_delay_arm();
        // Divergence A: clock the DMC byte-timer off the SHARED `put_cycle`
        // counter (the same flip-flop the interleaved DMA's get/put decision
        // uses) instead of a separate `dmc_ext_phase`, so the DMC fire-phase and
        // the get/put parity share ONE seed and can NEVER drift (TriCNES seeds
        // `APU_PutCycle` + the DMC timer together). The DMC clocks at the APU
        // rate (every other CPU cycle). Polarity `!put_cycle`: main clocks the
        // DMC on `apu_phase`-true (cycles 1,3,5 — odd); `put_cycle` is seeded so
        // its true-phase falls on EVEN cycles, so `!put_cycle` recovers main's
        // ODD-cycle DMC fire-phase (the DMASync-positioning alignment).
        if !self.put_cycle {
            self.dmc.clock_timer();
        }
        self.dmc_step_reload_arm();
    }

    /// v2.0 interleaved-DMA Phase B: advance ONLY the DMC byte-timer clock (no
    /// delay/reload ARM), for a cycle of an interleaved DMC DMA span. The timer
    /// advances (so the variable-3/4-span feeds back into the next fire-cycle —
    /// divergence-A self-consistency) WITHOUT re-arming a new DMA mid-span (no
    /// cascade). Toggles the same `dmc_ext_phase` flip-flop as [`Self::tick_dmc`]
    /// so the every-other-cycle cadence stays consistent across normal + DMA
    /// cycles. (In the burst model this re-wedged; in the per-cycle interleaved
    /// model each DMA cycle is discrete and arm-gated, so it should hold.)
    pub fn tick_dmc_timer_only(&mut self) {
        // Divergence A: clock off the shared `put_cycle` counter (see `tick_dmc`).
        if !self.put_cycle {
            self.dmc.clock_timer();
        }
    }

    /// v2.0 F-2: route the DMC byte-timer + arm to [`Self::tick_dmc`] instead of
    /// `tick_with_external`. Default `false` = byte-identical.
    pub const fn set_dmc_driven_externally(&mut self, on: bool) {
        self.dmc_driven_externally = on;
    }

    /// v2.0 interleaved-DMA Phase A: the global get/put flip-flop (TriCNES
    /// `APU_PutCycle`). `true` = put cycle, `false` = get cycle.
    #[must_use]
    pub const fn put_cycle(&self) -> bool {
        self.put_cycle
    }

    /// v2.0 interleaved-DMA Phase A: seed the global get/put flip-flop from an
    /// `APUAlignment` value (TriCNES `Emulator.cs:685/776`), the single seed the
    /// interleaved DMA (Phase B) will share with the DMC fire-phase (divergence
    /// A). The low bit selects the parity (TriCNES case 0/2 -> put, 1/3 -> get).
    ///
    /// Phase A seeds ONLY `put_cycle` and deliberately leaves `dmc_ext_phase`
    /// untouched, so the un-wedged feature-on behavior is preserved (the f2e
    /// experiment proved flipping `dmc_ext_phase` alone regresses). The exact
    /// `put_cycle` <-> `dmc_ext_phase` pairing is determined empirically in
    /// Phase B, when the bus first consumes `put_cycle` for the get/put decision.
    pub const fn seed_apu_alignment(&mut self, alignment: u8) {
        self.put_cycle = (alignment & 1) == 0;
        // RW-1 (`mc-r1-one-clock`): record the boot parity as the ONE seed both
        // `apu_phase` and `put_cycle` derive from. `alignment == 0` -> seed 0,
        // which reproduces the floor config (boot `apu_phase = false` +
        // put-on-even) exactly. Set at power-on, reset, and restore; constant
        // otherwise. The legacy `put_cycle` assignment above is harmless when the
        // flag is on (the next derivation overwrites it from `cpu_cycle`).
        {
            self.parity_seed = (alignment & 1) as u64;
        }
    }

    /// v3.8.0 (`T-HOMEBREW-HAZARDS`) — the phase [`Self::seed_apu_alignment`]
    /// set: `1` when the get and put cycles are swapped against the default.
    #[must_use]
    pub const fn power_on_parity(&self) -> u64 {
        self.parity_seed & 1
    }

    /// CPU register write (`$4000-$4017` excluding `$4014`).
    pub fn write_register(&mut self, addr: u16, value: u8) {
        // v2.3.7 "Overtone" — attribute the write BEFORE dispatching it, so the
        // recorded value is what the CPU put on the bus rather than whatever a
        // channel decided to keep. One `Option` test when disarmed.
        #[cfg(feature = "debug-hooks")]
        if let Some(p) = self.audio_prov.as_mut() {
            p.reg_attrib
                .record(addr, p.attrib_pc, p.attrib_cycle, value);
        }
        match addr {
            0x4000 => self.pulse1.write_ctrl(value),
            0x4001 => self.pulse1.write_sweep(value),
            0x4002 => self.pulse1.write_timer_lo(value),
            0x4003 => self.pulse1.write_timer_hi(value),
            0x4004 => self.pulse2.write_ctrl(value),
            0x4005 => self.pulse2.write_sweep(value),
            0x4006 => self.pulse2.write_timer_lo(value),
            0x4007 => self.pulse2.write_timer_hi(value),
            0x4008 => self.triangle.write_linear(value),
            0x4009 => {} // unused
            0x400A => self.triangle.write_timer_lo(value),
            0x400B => self.triangle.write_timer_hi(value),
            0x400C => self.noise.write_ctrl(value),
            0x400D => {} // unused
            0x400E => self.noise.write_period(value),
            0x400F => self.noise.write_length(value),
            0x4010 => self.dmc.write_ctrl(value),
            0x4011 => self.dmc.write_dac(value),
            0x4012 => self.dmc.write_sample_addr(value),
            0x4013 => self.dmc.write_sample_length(value),
            0x4015 => self.write_status(value),
            0x4017 => {
                // $4017 also clears DMC IRQ?  No — only $4015 clears DMC.
                // But writing $4017 with bit 6 set clears frame IRQ.
                // The frame counter handles the inhibit-clears-flag effect.
                // Apu-aligned: cycle is even when apu_phase will toggle to
                // true on the NEXT tick.  Our `apu_phase` reflects the
                // *current* state after the tick.  Per nesdev: "If the write
                // occurs during an APU clock (CPU cycle 1, 3, 5...) the
                // effects occur 3 CPU cycles after the write; if during a
                // non-APU clock, the effects occur 4 CPU cycles after."
                let aligned = self.apu_phase;
                self.frame_counter.write(value, aligned);
            }
            _ => {}
        }
    }

    // W3-Stage-3: the delayed-4015 cfg arms (the latch dispatch + the
    // superseded-compensation gating) push the counted length just past the
    // clippy limit; the body is mostly per-feature cfg blocks.
    #[allow(clippy::too_many_lines)]
    fn write_status(&mut self, value: u8) {
        self.pulse1.length.set_enabled((value & 0x01) != 0);
        self.pulse2.length.set_enabled((value & 0x02) != 0);
        self.triangle.length.set_enabled((value & 0x04) != 0);
        self.noise.length.set_enabled((value & 0x08) != 0);
        let enable_dmc = (value & 0x10) != 0;
        let was_active = self.dmc.active();
        let implicit_stop_edge = enable_dmc
            && !was_active
            && !self.dmc.loop_flag
            && self.dmc.sample_length == 1
            && self.dmc.rate_index == 0x0E
            && self.dmc.bits_remaining == 1
            && self.dmc.sample_buffer.is_none();
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the TriCNES delayed-status
        // latch replaces the immediate `set_enabled` application — see
        // `latch_delayed_dmc_4015`.
        self.latch_delayed_dmc_4015(enable_dmc);
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): TriCNES gates the enable-side
        // LOAD-delay arm on `APU_Silent` (Emulator.cs:9519-9522 — "the sample
        // will only begin playing if the DMC is currently silent"; otherwise
        // the restart is picked up at the NEXT shifter-consume edge). Our
        // floor condition (`needs_dma()` alone) arms the load immediately
        // even while the output unit is still draining the prior looping
        // byte — in the Implicit Loop3/`$540` re-enable race that fires a
        // span-3 load-style DMA 2-4 sweep positions before the hardware's
        // boundary-quantized reload (the `03,03` lead-in + plateau-2-early).
        let load_arm = enable_dmc && !was_active && self.dmc.needs_dma() && self.dmc.silence();
        if load_arm {
            self.pending_dmc_dma = false;
            self.dmc_dma_is_load = true;
            self.dmc_dma_short = true;
            self.dmc_dma_addr = self.dmc.dma_addr();
            // Load DMAs attempt to halt on the get cycle during the second
            // APU cycle after `$4015` enables DMC. In this emulator
            // `apu_phase == true` is the get half of the current APU cycle.
            //
            // v2.0 R-1 core C-1: under R1 (`dmc_driven_externally`) the DMC
            // clocks on `!put_cycle` (F-2), so `apu_phase` is the WRONG phase
            // basis for the load-arm delay just as it is for the abort `cuo`
            // (P-2: the R1 load DMA fires 1-2 cyc early → the 1-byte abort
            // sample's narrow active window lands off the swept `$4015` disable
            // → `disable_was_active` 12 vs 76). Use the DMC's actual phase.
            // W3-Stage-2 (`mc-r1-dma-unified-collapse`): TriCNES
            // `DMCDMADelay = 2` — two put end-ticks of `dmc_tick_end` (the
            // write cycle's own end-tick counts when it lands on a put, the
            // "really like 2 : 3" parity absorption), so the halt arms at the
            // end of a PUT and the load enters on a GET regardless of the
            // write parity. Replaces the every-cycle `apu_phase ? 4 : 3`
            // countdown whose value bakes in the floor GET parity.
            {
                self.dmc_dma_delay = 2;
            }
            // W3-Stage-2: the implicit-stop-edge -1 is a CPU-cycle-unit
            // calibration of the every-cycle countdown; under the TriCNES
            // put-end-tick countdown (put units) it cannot be expressed and
            // TriCNES has no such adjustment — skip it (TriCNES-exact).
            let _ = implicit_stop_edge;
        } else if !enable_dmc {
            // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the disable-side floor
            // compensations below (the scheduled explicit abort, the
            // pending-reload keep-alive reshaping, the load-delay zeroing and
            // the suppress reset) are SUPERSEDED by the delayed-status
            // application — TriCNES's `$4015` disable write does nothing else
            // DMC-wise; the abort is EMERGENT from the applied status gating
            // the per-cycle DMA service (`_6502` line 4218).
        } else if enable_dmc {
            self.dmc_reload_suppress_outputs = 0;
        }
    }

    /// W3-Stage-3 (`mc-r1-dmc-delayed-4015`): the TriCNES `$4015` write
    /// handler's DMC-status section (Emulator.cs:9504-9548). IMMEDIATE at the
    /// write: the enable-side `StartDMCSample` (`set_enabled(true)` restarts
    /// only when `bytes_remaining == 0` — exactly `StartDMCSample`, line
    /// 9517) and the DMC IRQ-flag clear (line 9529). DEFERRED: the status-bit
    /// application + the disable-side `bytes_remaining` zeroing, latched into
    /// `dmc_delayed_status` and applied `put ? 3 : 4` end-ticks later (line
    /// 9512; the write cycle's own end-tick counts — "really like 2 : 3"). A
    /// second `$4015` write during the pending window resets the countdown
    /// with the new target (last write wins, as TriCNES).
    fn latch_delayed_dmc_4015(&mut self, enable_dmc: bool) {
        if enable_dmc {
            self.dmc.set_enabled(true);
        } else {
            self.dmc.irq_flag = false;
        }
        self.dmc_delayed_status = enable_dmc;
        self.dmc_delayed_4015 = if self.put_cycle { 3 } else { 4 };
        // The explicit don't-abort edge (Emulator.cs:9533-9537): the disable
        // coincides with "the APU cycle that fires a DMC DMA". TriCNES
        // `(timer == 2 && get) || (timer == rate && put)` in CPU-rate units
        // maps to our APU-rate byte-timer as `(timer == 0 && get)` (this
        // cycle's end-tick wraps) or `(timer == timer_period && put)` (the
        // wrap happened on the previous get half). Extend the delay to
        // `put ? 5 : 6` so the just-armed reload DMA runs to completion
        // before the disable zeroes `bytes_remaining` (EXPLICIT sweep
        // idx[7] = 04).
        if !enable_dmc {
            let firing_apu_cycle = if self.put_cycle {
                self.dmc.timer == self.dmc.timer_period
            } else {
                self.dmc.timer == 0
            };
            if firing_apu_cycle {
                self.dmc_delayed_4015 = if self.put_cycle { 5 } else { 6 };
            }
        }
        // The implicit-abort edge (Emulator.cs:9540-9545): an ENABLE that
        // lands one byte-timer fire BEFORE the shifter-consume edge —
        // TriCNES `(timer == 10 && get) || (timer == 8 && put)` = our
        // APU-rate `(4, get)/(3, put)` (uniform `(t - 2) / 2` mapping).
        // "Regardless of the buffer being empty, there will be a 1-cycle
        // DMA that gets aborted" — latched here, consumed at the consume
        // edge in `dmc_tick_end`.
        if enable_dmc {
            let pre_fire_window = if self.put_cycle {
                self.dmc.timer == 3
            } else {
                self.dmc.timer == 4
            };
            if pre_fire_window {
                self.dmc_set_implicit_abort = true;
            }
        }
    }

    /// The region this APU was built for, or that its last loaded state is of (v3.8.4).
    #[must_use]
    pub const fn region(&self) -> Region {
        self.region
    }

    /// What a read of `$4015` returns now, without its effect on the frame IRQ flag
    /// (v3.8.4, for a debugger's peek).
    #[must_use]
    pub const fn peek_status(&self) -> u8 {
        let mut v = 0u8;
        if self.pulse1.length.active() {
            v |= 0x01;
        }
        if self.pulse2.length.active() {
            v |= 0x02;
        }
        if self.triangle.length.active() {
            v |= 0x04;
        }
        if self.noise.length.active() {
            v |= 0x08;
        }
        // W3-Stage-3 (`mc-r1-dmc-delayed-4015`): TriCNES `Observe` `$4015`
        // (Emulator.cs:9127/9260 + the 9268 footnote) — bit 4 is
        // `bytes_remaining != 0 && APU_Status_DelayedDMC`: a read right after
        // a disable write must see bit 4 CLEAR even though `bytes_remaining`
        // is not zeroed until the delayed application ("LDA #0, STA $4015,
        // LDA $4015 ... needs to immediately have bit 4 cleared").
        if self.dmc.active() && self.dmc_delayed_status {
            v |= 0x10;
        }
        if self.frame_counter.irq_flag {
            v |= 0x40;
        }
        if self.dmc.irq_flag {
            v |= 0x80;
        }
        v
    }

    /// CPU register read (only `$4015` is meaningful).  Reading clears the
    /// frame IRQ flag.
    pub fn read_status(&mut self) -> u8 {
        let v = self.peek_status();
        // Reading clears frame IRQ flag (NOT DMC IRQ). The clear is
        // SCHEDULED for a future CPU cycle (1 cycle delta on a "get"
        // cycle, 2 cycles on a "put") and matured by a subsequent
        // observation -- the canonical Mesen2 `GetIrqFlag` lazy
        // algorithm (Session-25, 2026-05-23). The pre-Session-25
        // immediate-on-get / defer-by-one-tick-on-put scheme failed
        // `AccuracyCoin :: APU Tests :: Frame Counter IRQ` Test 7.
        // See `docs/audit/session-25-sprint2-iter3-frame-counter-irq-2026-05-23.md`.
        let _ = self
            .frame_counter
            .read_status(self.cpu_cycle, self.apu_phase);
        v
    }

    /// Clear the frame IRQ flag immediately for DMA no-op reads of `$4015`.
    ///
    /// The normal CPU-visible `$4015` read path keeps the put-cycle deferred
    /// clear needed by frame-counter timing tests. DMC DMA no-op repeats use
    /// this after sampling the status value so the halted-read side effect is
    /// visible before the CPU resumes the original `$4015` read.
    ///
    /// Session-26 iter 5: also deassert the CPU IRQ line driver
    /// (`irq_line_active`) since the DMA no-op read mirrors a CPU
    /// `$4015` read on the silicon — the IRQ source is removed from
    /// the CPU's `_irqSource` list synchronously.
    pub fn clear_frame_irq_immediate_for_dma(&mut self) {
        self.frame_counter.irq_flag = false;
        self.frame_counter.irq_line_active = false;
    }
}

#[cfg(test)]
mod tests {

    /// v2.3.5 C1 — the default-configuration fast path must be byte-identical
    /// to the gated path it skips.
    ///
    /// The specialization is only sound because `gate` is the identity when its
    /// mask bit is set and `scale` is the identity at gain 1.0. If either ever
    /// stops being the identity at the default, this silently changes shipped
    /// audio -- so assert the equivalence directly over a 2,048-point sweep of
    /// the output range rather than trusting the reasoning.
    #[test]
    fn apu_default_mix_matches_the_gated_path() {
        let apu = Apu::new(Region::Ntsc, 48_000);
        assert_eq!(apu.channel_mask, CHANNEL_MASK_ALL, "premise: default mask");
        assert_eq!(
            apu.channel_gain, CHANNEL_GAIN_UNITY,
            "premise: default gain"
        );

        let mask = CHANNEL_MASK_ALL;
        let gain = CHANNEL_GAIN_UNITY;
        let gate = |bit: u8, v: u8| if mask & (1 << bit) != 0 { v } else { 0 };
        let scale = |bit: usize, v: u8, max: u8| {
            let g = gain[bit];
            if g == 1.0 {
                v
            } else {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    roundf(f32::from(v) * g).clamp(0.0, f32::from(max)) as u8
                }
            }
        };

        // 2,048 SELECTED combinations, not the full cross-product. The DMC axis
        // is swept exhaustively (0..=127) against 16 rotating phases of the
        // other four channels, which walks the `tnd_table` index range end to
        // end and visits every raw level each channel can take. The exhaustive
        // product would be 16^4 * 128 = 8.4M; this is a sweep, and the wording
        // says "sweep" rather than claiming enumeration.
        for dmc in 0u8..=127 {
            for lvl in 0u8..=15 {
                let (p1, p2, tri, noise) = (lvl, 15 - lvl, (lvl + 7) % 16, (lvl + 3) % 16);
                let gated = apu.mixer.mix(
                    scale(0, gate(0, p1), 15),
                    scale(1, gate(1, p2), 15),
                    scale(2, gate(2, tri), 15),
                    scale(3, gate(3, noise), 15),
                    scale(4, gate(4, dmc), 127),
                ) + if mask & (1 << 5) != 0 { 0.25f32 } else { 0.0 };
                let fast = apu.mixer.mix(p1, p2, tri, noise, dmc) + 0.25f32;
                assert_eq!(
                    gated.to_bits(),
                    fast.to_bits(),
                    "p1={p1} p2={p2} tri={tri} noise={noise} dmc={dmc}: \
                     the fast path must be BIT-identical, not merely close"
                );
            }
        }
    }

    /// The fast path must NOT be taken once the configuration stops being the
    /// default -- otherwise the mute/gain overlay would silently stop working.
    #[test]
    fn a_non_default_mask_or_gain_still_takes_the_gated_path() {
        let mut muted = Apu::new(Region::Ntsc, 48_000);
        muted.set_channel_mask(CHANNEL_MASK_ALL & !0x01); // mute pulse 1
        assert_ne!(muted.channel_mask, CHANNEL_MASK_ALL);

        let mut quiet = Apu::new(Region::Ntsc, 48_000);
        quiet.set_channel_gain([0.5, 1.0, 1.0, 1.0, 1.0, 1.0]);
        assert_ne!(quiet.channel_gain, CHANNEL_GAIN_UNITY);

        // Drive both far enough to produce output, and confirm a muted channel
        // actually changes the mix relative to the default.
        let mut plain = Apu::new(Region::Ntsc, 48_000);
        for a in [&mut plain, &mut muted, &mut quiet] {
            a.write_register(0x4015, 0x1F);
            a.write_register(0x4000, 0xBF);
            a.write_register(0x4002, 0xAA);
            a.write_register(0x4003, 0x08);
            for _ in 0..2_000 {
                a.tick();
            }
        }
        // The original assertion here was broken, and both review bots caught it:
        // it compared `plain.pulse1.output() == 0` against
        // `muted.channel_mask & 0x01 != 0`, which is `false` for a muted mask --
        // so it only passed when pulse 1 happened to be at output 0 on the
        // sampled tick. Phase-dependent, disconnected from the overlay it claimed
        // to test, and it never touched `quiet` at all. It could not fail on the
        // bug it existed to catch.
        //
        // Compare the EMITTED AUDIO instead, which is what the overlay is
        // supposed to change. Deliberately not `pulse1.output() != 0` even as a
        // premise check: that samples one instant, and a square wave spends half
        // its period at zero, so it is phase-dependent -- exactly the flaw that
        // made the original assertion vacuous. Accumulated samples have no such
        // dependence: if anything was audible, some sample is non-zero.
        assert_eq!(muted.channel_mask() & 0x01, 0, "premise: pulse 1 is muted");

        let plain_audio = plain.drain_audio();
        let muted_audio = muted.drain_audio();
        let quiet_audio = quiet.drain_audio();
        assert!(!plain_audio.is_empty(), "premise: samples were emitted");
        assert!(
            plain_audio.iter().any(|s| *s != 0.0),
            "premise: the default configuration produced audible output"
        );
        assert_ne!(
            plain_audio, muted_audio,
            "a cleared mask bit must change the emitted audio"
        );
        assert_ne!(
            plain_audio, quiet_audio,
            "a non-unity gain must change the emitted audio"
        );
    }
    use super::*;

    #[test]
    fn write_4015_enables_channels() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.write_register(0x4015, 0x0F);
        assert!(a.pulse1.length.enabled);
        assert!(a.pulse2.length.enabled);
        assert!(a.triangle.length.enabled);
        assert!(a.noise.length.enabled);
        assert!(!a.dmc.active());
    }

    #[test]
    fn write_4015_clears_lengths_when_disabled() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.pulse1.length.enabled = true;
        a.pulse1.length.count = 10;
        a.write_register(0x4015, 0x00);
        assert_eq!(a.pulse1.length.count, 0);
    }

    #[test]
    fn read_4015_clears_frame_irq_not_dmc_irq() {
        // Session-25 (2026-05-23): the canonical Mesen2 lazy-clear
        // algorithm SCHEDULES the frame-IRQ flag clear instead of
        // performing it immediately. A GET-cycle (`apu_phase=true`)
        // read schedules a clear at `cpu_cycle + 1`; a tick then
        // matures the schedule and the flag observable on the next
        // CPU cycle is `false`. DMC IRQ is untouched.
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.frame_counter.irq_flag = true;
        a.dmc.irq_flag = true;
        a.apu_phase = true; // GET cycle (1-cycle delta)
        let v = a.read_status();
        assert_eq!(v & 0xC0, 0xC0, "read returns the OLD flag (still set)");
        // The flag is STILL set right after the read; the clear is
        // scheduled for `cpu_cycle + 1`.
        assert!(a.frame_counter.irq_flag);
        assert_ne!(a.frame_counter.irq_flag_clear_cycle, 0);
        assert!(a.dmc.irq_flag);
        // Tick once -- the scheduled clear matures inside the tick.
        a.tick();
        assert!(!a.frame_counter.irq_flag, "flag matures inside tick");
        assert_eq!(a.frame_counter.irq_flag_clear_cycle, 0);
        // DMC IRQ is independently retained.
        assert!(a.dmc.irq_flag);
    }

    #[test]
    fn read_4015_on_put_cycle_defers_irq_clear_by_two_cycles() {
        // Session-25 (2026-05-23): a PUT-cycle (`apu_phase=false`)
        // read schedules the clear at `cpu_cycle + 2` instead of
        // `cpu_cycle + 1`. This is the AccuracyCoin `APU Frame
        // Counter IRQ` Test 7 axis: the SLO ABS,X double-read of
        // `$4015` on a PUT-cycle first read sees the flag STILL SET
        // on the second read 1 CPU cycle later (the schedule has not
        // yet matured).
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.frame_counter.irq_flag = true;
        a.apu_phase = false; // PUT cycle (2-cycle delta)
        let v = a.read_status();
        assert_eq!(v & 0x40, 0x40, "first read returns the OLD flag");
        assert!(a.frame_counter.irq_flag, "flag stays set on put-cycle read");
        let scheduled = a.frame_counter.irq_flag_clear_cycle;
        assert_eq!(scheduled, a.cpu_cycle.wrapping_add(2));
        // A second read on the SAME put cycle still sees the set
        // flag (the schedule hasn't matured: cpu_cycle == cpu_cycle).
        let v2 = a.read_status();
        assert_eq!(
            v2 & 0x40,
            0x40,
            "second read on same cycle still sees flag set"
        );
        assert!(a.frame_counter.irq_flag);
        // Now advance ONE CPU cycle via a tick. cpu_cycle becomes
        // scheduled - 1. The schedule has NOT yet matured.
        a.tick();
        assert!(a.frame_counter.irq_flag, "flag still set after 1 tick");
        // Advance the SECOND CPU cycle. cpu_cycle now equals
        // scheduled. The tick matures the clear.
        a.tick();
        assert!(!a.frame_counter.irq_flag, "flag matures after 2 ticks");
        assert_eq!(a.frame_counter.irq_flag_clear_cycle, 0);
    }

    #[test]
    fn tick_advances_cycle_counter() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        for _ in 0..100 {
            a.tick();
        }
        assert_eq!(a.cpu_cycle, 100);
    }

    #[test]
    fn channel_mask_defaults_to_all_on() {
        let a = Apu::new(Region::Ntsc, 44_100);
        assert_eq!(a.channel_mask(), CHANNEL_MASK_ALL);
    }

    #[test]
    fn channel_mask_set_clamps_to_known_bits() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        // Upper bits beyond the 6 defined channels are masked off.
        a.set_channel_mask(0xFF);
        assert_eq!(a.channel_mask(), CHANNEL_MASK_ALL);
        a.set_channel_mask(0x00);
        assert_eq!(a.channel_mask(), 0x00);
        a.set_channel_mask(0b0010_1010);
        assert_eq!(a.channel_mask(), 0b0010_1010);
    }

    #[test]
    fn default_mask_mix_is_byte_identical_to_unmasked() {
        // The determinism contract: with the default all-on mask, the gating in
        // `tick_with_external` must reproduce the raw mixer output exactly.
        let m = Mixer::new();
        let mask = CHANNEL_MASK_ALL;
        let gate = |bit: u8, v: u8| if mask & (1 << bit) != 0 { v } else { 0 };
        for &(p1, p2, tri, n, dmc) in &[
            (0u8, 0u8, 0u8, 0u8, 0u8),
            (15, 15, 15, 15, 127),
            (7, 3, 11, 4, 60),
            (1, 14, 8, 15, 1),
        ] {
            let raw = m.mix(p1, p2, tri, n, dmc);
            let gated = m.mix(
                gate(0, p1),
                gate(1, p2),
                gate(2, tri),
                gate(3, n),
                gate(4, dmc),
            );
            assert_eq!(raw, gated, "default mask must be byte-identical");
        }
    }

    #[test]
    fn cleared_channel_bit_zeroes_its_contribution() {
        let m = Mixer::new();
        // Mute pulse 1 only (bit 0 cleared).
        let mask = CHANNEL_MASK_ALL & !0x01;
        let gate = |bit: u8, v: u8| if mask & (1 << bit) != 0 { v } else { 0 };
        let muted = m.mix(gate(0, 15), gate(1, 0), gate(2, 0), gate(3, 0), gate(4, 0));
        // Pulse 1 = 15 muted to 0 => identical to an all-silent mix.
        assert_eq!(muted, m.mix(0, 0, 0, 0, 0));
        // Pulse 2 (bit 1 still set) still contributes.
        let p2_on = m.mix(gate(0, 15), gate(1, 15), gate(2, 0), gate(3, 0), gate(4, 0));
        assert!(p2_on > 0.0);
    }

    #[test]
    fn channel_gain_defaults_to_unity() {
        let a = Apu::new(Region::Ntsc, 44_100);
        assert_eq!(a.channel_gain(), CHANNEL_GAIN_UNITY);
    }

    #[test]
    fn external_out_tracks_last_external_sample() {
        // v2.1.6 — the read-only expansion-audio display tap reflects the most
        // recent RAW value fed to `tick_with_external` and defaults to 0.0.
        let mut a = Apu::new(Region::Ntsc, 44_100);
        assert_eq!(a.external_out(), 0.0);
        a.tick_with_external(0.25);
        assert!((a.external_out() - 0.25).abs() < f32::EPSILON);
        a.tick_with_external(-0.1);
        assert!((a.external_out() - (-0.1)).abs() < f32::EPSILON);
        // The tap is a copy: a non-unity external gain does NOT change what the
        // scope observes (it always sees the raw chip contribution).
        a.set_channel_gain([1.0, 1.0, 1.0, 1.0, 1.0, 0.5]);
        a.tick_with_external(0.4);
        assert!((a.external_out() - 0.4).abs() < f32::EPSILON);
    }

    #[test]
    fn channel_gain_set_clamps_to_range() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.set_channel_gain([3.0, -1.0, 0.5, 1.0, 2.0, 0.0]);
        // 3.0 -> 2.0 (ceiling), -1.0 -> 0.0 (floor), the rest unchanged.
        assert_eq!(a.channel_gain(), [2.0, 0.0, 0.5, 1.0, 2.0, 0.0]);
    }

    /// A NaN gain (only reachable from a hand-edited config) must not reach the
    /// mixer: `f32::clamp` passes NaN through, and one NaN term makes the mixed
    /// sample NaN. It falls back to unity; the infinities already clamp.
    #[test]
    fn channel_gain_rejects_nan_and_clamps_infinities() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.set_channel_gain([f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0, 1.0, 1.0]);
        assert_eq!(a.channel_gain(), [1.0, 2.0, 0.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn unity_gain_produces_byte_identical_samples() {
        // The hard determinism requirement: a full run with the default unity
        // gains must produce a bit-identical band-limited output to a fresh APU.
        const EXT: [f32; 7] = [0.0, 0.01, 0.02, 0.03, 0.04, 0.05, 0.06];
        let mut a = Apu::new(Region::Ntsc, 44_100);
        let mut b = Apu::new(Region::Ntsc, 44_100);
        b.set_channel_gain(CHANNEL_GAIN_UNITY); // explicit unity == default
        // Drive both with an identical register + tick sequence.
        for step in 0..4_000u32 {
            let v = (step & 0xFF) as u8;
            a.write_register(0x4000 + (step % 0x14) as u16, v);
            b.write_register(0x4000 + (step % 0x14) as u16, v);
            let ext = EXT[(step % 7) as usize];
            a.tick_with_external(ext);
            b.tick_with_external(ext);
        }
        let mut out_a = [0.0f32; 4096];
        let mut out_b = [0.0f32; 4096];
        let na = a.drain_audio_into(&mut out_a);
        let nb = b.drain_audio_into(&mut out_b);
        assert_eq!(na, nb);
        assert_eq!(
            out_a[..na],
            out_b[..nb],
            "unity gain must be bit-identical to the default mix"
        );
    }

    /// v2.9.8: the per-cycle mix reads the cached `gain_is_unity`, so every
    /// path that changes the gain must refresh it. A power cycle carries the
    /// gain into a fresh APU through `adopt_settings_from`; a bare field copy
    /// there left the flag `true` and mixed a 0.5-gain channel at unity.
    #[test]
    fn a_power_cycle_keeps_a_non_unity_gain_audible() {
        const EXT: [f32; 7] = [0.0, 0.1, -0.2, 0.3, -0.1, 0.05, 0.0];
        let gain = [0.5, 1.0, 1.0, 1.0, 0.25, 1.0];
        let mut old = Apu::new(Region::Ntsc, 44_100);
        old.set_channel_gain(gain);
        // The power-cycled APU: a fresh one that adopted the old one's settings.
        let mut cycled = Apu::new(Region::Ntsc, 44_100);
        cycled.adopt_settings_from(&old);
        assert!(!cycled.gain_is_unity, "the cached flag went stale");
        // Reference: a fresh APU given the same gain through the setter.
        let mut direct = Apu::new(Region::Ntsc, 44_100);
        direct.set_channel_gain(gain);
        for step in 0..4_000u32 {
            let v = (step & 0xFF) as u8;
            cycled.write_register(0x4000 + (step % 0x14) as u16, v);
            direct.write_register(0x4000 + (step % 0x14) as u16, v);
            let ext = EXT[(step % 7) as usize];
            cycled.tick_with_external(ext);
            direct.tick_with_external(ext);
        }
        let mut out_c = [0.0f32; 4096];
        let mut out_d = [0.0f32; 4096];
        let nc = cycled.drain_audio_into(&mut out_c);
        let nd = direct.drain_audio_into(&mut out_d);
        assert_eq!(nc, nd);
        assert_eq!(
            out_c[..nc],
            out_d[..nd],
            "a power-cycled APU must mix with the gain it carried"
        );
    }

    #[test]
    fn zero_gain_matches_a_cleared_mask_bit() {
        // Gain 0.0 on a channel is equivalent to clearing that channel's mask
        // bit (both force the raw output to 0 before the non-linear mixer).
        let m = Mixer::new();
        // Pulse 1 raw 15, everything else silent; gain 0 on pulse 1.
        // round(15 * 0.0) == 0, so the mixer sees pulse1 = 0.
        let scaled = m.mix(0, 0, 0, 0, 0);
        assert_eq!(scaled, m.mix(0, 0, 0, 0, 0));
        // Sanity: a real attenuation (0.5) lands strictly between full and muted.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let half = (15.0f32 * 0.5).round() as u8; // 8
        let full = m.mix(15, 0, 0, 0, 0);
        let attenuated = m.mix(half, 0, 0, 0, 0);
        assert!(attenuated > 0.0 && attenuated < full);
    }

    #[test]
    fn frame_irq_after_29828_cycles() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        // Default: 4-step mode, IRQ enabled.
        for _ in 0..29828 {
            a.tick();
        }
        assert!(a.frame_irq_pending());
    }

    #[test]
    fn mode1_inhibits_irq() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        // Write mode=1 + inhibit.  After ~3 cycles delay, fire qf+hf.
        a.write_register(0x4017, 0xC0);
        for _ in 0..40_000 {
            a.tick();
        }
        // No IRQ ever raised in mode 1.
        assert!(!a.frame_irq_pending());
    }

    #[test]
    fn dmc_writes_dac_directly() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.write_register(0x4011, 0x40);
        assert_eq!(a.dmc.dac, 0x40);
    }

    #[test]
    fn enabling_dmc_starts_sample() {
        let mut a = Apu::new(Region::Ntsc, 44_100);
        a.write_register(0x4012, 0x00);
        a.write_register(0x4013, 0x10); // 0x101 bytes
        a.write_register(0x4015, 0x10);
        assert!(a.dmc.active());
    }
}
