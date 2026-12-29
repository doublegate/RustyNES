// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the band-limited (BLEP) synthesis is derived from blip_buf by Shay Green (Blargg), LGPL-2.1-or-later (GPLv3-compatible). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Band-limited synthesis for the APU's audio output.
//!
//! # What this is
//!
//! A streaming **BLEP (Band-Limited Step) decimator** that takes the
//! per-CPU-cycle mixer output and produces band-limited samples at the
//! host audio rate (default 44.1 kHz).
//!
//! The technique is band-limited step (BLEP) synthesis — the same general
//! approach popularized by Shay Green's `blip_buf` and used by many emulators.
//! Provenance: the band-limited-step technique is **derived from Shay Green's
//! `blip_buf`** (LGPL-2.1-or-later, which is GPLv3-compatible); our polyphase
//! kernel in [`crate::blip_kernel`] uses a finer 32-phase resolution than
//! `blip_buf`. See NOTICE and docs/originality-and-provenance.md (Section 1):
//!
//! - Pre-compute a polyphase windowed-sinc kernel ([`crate::blip_kernel`])
//!   keyed by `PHASES = 32` sub-output-sample fractional offsets, with
//!   `TAPS = 32` coefficients per row giving the FIR a ±16-output-sample
//!   reach.
//! - For each CPU-rate input, compute the amplitude **delta** from the
//!   previous value.
//! - Position the delta at its fractional output-sample location and add
//!   `delta * kernel[phase][m]` to `TAPS` positions of a **host-rate
//!   delta buffer**.
//! - Integrate the delta buffer (running cumulative sum) to recover the
//!   reconstructed signal, then push through the existing analog
//!   [`crate::mixer::FilterChain`] (90 Hz HPF + 14 kHz LPF).
//!
//! This is the textbook BLEP structure: each abrupt step in the input is
//! replaced by the band-limited equivalent (`sinc * window`-shaped step
//! response), eliminating the alias products that a naive sample-and-
//! hold decimator leaves above Nyquist.
//!
//! # Why this replaces the previous ratio-counter decimator
//!
//! The pre-v0.9.x decimator was a ratio-counter with sample-and-hold
//! reconstruction — functionally a rectangular-window decimator that
//! left aliased energy above Nyquist (~22.05 kHz at 44.1 kHz host rate).
//! The existing 14 kHz LPF in the [`crate::mixer::FilterChain`] suppressed
//! the audible portion, but the band beyond 14 kHz contained alias-
//! pumping products that the analog filter could not fully kill. With
//! the v0.9.x mapper-audio extensions (VRC6 / Sunsoft 5B / Namco 163 /
//! MMC5) adding wavetable + envelope-modulated FM-like complexity, the
//! alias floor started clearing the LPF's stopband attenuation in spots.
//!
//! The polyphase BLEP decimator pushes the alias rejection well below
//! -60 dB across the audible band even for input frequencies above the
//! host Nyquist (verified by the spectral FFT regression test in
//! `tests/spectral.rs`).
//!
//! # API contract
//!
//! Unchanged from the previous decimator:
//!
//! - [`BlipBuf::new(sample_rate, cpu_rate)`] — same signature.
//! - [`BlipBuf::add_sample(value)`] — called once per CPU cycle.
//! - [`BlipBuf::drain`], [`BlipBuf::drain_all`], [`BlipBuf::len`],
//!   [`BlipBuf::is_empty`], [`BlipBuf::reset`] — same semantics.
//!
//! Save-state compat: the snapshot module reads/writes `sample_rate`,
//! `cpu_rate`, `phase`, `filter`, and `held_value`. All five are
//! preserved on this rewrite. The internal delta ring is NOT serialized
//! — same intentional behavior as before (the ring's contents are sub-
//! audio-sample-window detail; a fresh restored state begins emitting
//! samples as soon as `tick()` runs forward).
//!
//! # Determinism
//!
//! All math is `f32` with a fixed operation order. The kernel is pre-
//! computed bit-identically across builds (see
//! [`crate::blip_kernel::Kernel`]). No allocations on the hot path.

#[cfg(test)]
use crate::blip_kernel::PHASES;
use crate::blip_kernel::{Kernel, TAPS};
use crate::mixer::{FilterChain, OnePole};
use alloc::vec::Vec;

/// The most capacity [`BlipBuf::drain_all`] keeps for the next frame, in
/// samples (v2.7.5). A frame is about 800 samples at 48 kHz, so four frames'
/// worth keeps the per-frame benefit at any common output rate while a caller
/// that once let audio pile up (the probe engine's undrained trials, ~24,000
/// samples) does not leave a buffer that size resident for good.
const DRAIN_ALL_KEEP_CAPACITY: usize = 4096;

/// CPU cycles per second, NTSC.
pub const CPU_HZ_NTSC: f64 = 1_789_773.0;
/// CPU cycles per second, PAL (slightly slower).
pub const CPU_HZ_PAL: f64 = 1_662_607.0;
/// Dendy CPU rate in Hz: PAL's crystal, 26.6017125 MHz, divided by 15 (v3.8.3; its audio
/// was made at the NTSC rate until then, 0.9 % too few samples a second).
pub const CPU_HZ_DENDY: f64 = 1_773_447.5;

/// Size of the host-rate delta ring buffer. Must be a power of two for
/// the modulo via bitmask. Held large enough to comfortably absorb a
/// burst of pending output samples plus the kernel's TAPS-sample reach.
/// 4096 samples ≈ 93 ms of audio at 44.1 kHz — far more than any single
/// frame's worth of output (~735 samples).
const RING_SIZE: usize = 4096;
const RING_MASK: usize = RING_SIZE - 1;

/// A second input to [`BlipBuf`] that skips the console's output filters
/// (v3.7.5, D6): the EPSM has its own output stage, so its sound joins after the
/// NES's high-pass and low-pass filters.
///
/// It uses the main input's kernel, phase and ring position, so the two cannot
/// drift apart, and it costs nothing while absent but one check per host sample.
#[derive(Clone, Debug)]
struct BoardInput {
    held_value: f32,
    integrator: f32,
    delta_ring: alloc::boxed::Box<[f32; RING_SIZE]>,
    /// Takes out the steady part of the sound, as a coupling capacitor does.
    dc_blocker: OnePole,
}

/// Cutoff of [`BoardInput::dc_blocker`]. The board's own value is not
/// documented; this is below hearing.
const BOARD_DC_CUTOFF_HZ: f32 = 10.0;

/// The saved state of the board's input: level, integrator, the filter's two
/// values, and the deltas still in flight. The position is the main input's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardAudioState {
    held_value: f32,
    integrator: f32,
    filter_in: f32,
    filter_out: f32,
    window: [f32; TAPS],
}

impl BoardAudioState {
    /// Whether a running input can be in this state, for a DC blocker with
    /// coefficient `coeff`. The rules are the main input's; the note on them in
    /// the `snapshot` module derives each.
    fn is_possible(&self, coeff: f32) -> bool {
        use crate::snapshot::{
            FILTER_SLACK, RESAMPLER_DRIFT_MAX, RESAMPLER_HELD_MAX, RESAMPLER_INTEGRATOR_MAX,
        };
        // False for NaN, and for infinity.
        let within = |v: f32, limit: f32| v.abs() <= limit;
        // Every level the integrator will pass through on its way.
        let mut level = self.integrator;
        let mut bounded = within(level, RESAMPLER_INTEGRATOR_MAX);
        for delta in self.window {
            level += delta;
            bounded &= within(level, RESAMPLER_INTEGRATOR_MAX);
        }
        bounded
            && within(self.held_value, RESAMPLER_HELD_MAX)
            && within(level - self.held_value, RESAMPLER_DRIFT_MAX)
            && within(self.filter_in, RESAMPLER_INTEGRATOR_MAX)
            && within(
                self.filter_out - coeff * self.filter_in,
                coeff * RESAMPLER_INTEGRATOR_MAX + FILTER_SLACK,
            )
    }

    /// Bytes in a saved state.
    pub const LEN: usize = 4 * (4 + TAPS);

    /// The state as bytes.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; Self::LEN] {
        let mut out = [0; Self::LEN];
        let values = [
            self.held_value,
            self.integrator,
            self.filter_in,
            self.filter_out,
        ]
        .into_iter()
        .chain(self.window);
        for (bytes, value) in out.as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *bytes = value.to_le_bytes();
        }
        out
    }
}

/// Streaming BLEP decimator + filter chain that feeds host-rate samples
/// to the frontend's audio thread.
#[derive(Debug, Clone)]
pub struct BlipBuf {
    /// Host sample rate (Hz).
    pub(crate) sample_rate: u32,
    /// CPU rate (Hz, fractional).
    pub(crate) cpu_rate: f64,
    /// Fractional output-sample position. Advances by `step = sample_rate
    /// / cpu_rate` per input sample. Whenever the integer part advances,
    /// one host-rate output sample is "ready" (its delta contributions
    /// have been written for at least `TAPS/2` future samples ahead, so
    /// it's safe to read out).
    pub(crate) phase: f64,
    /// Step per input sample (`sample_rate / cpu_rate`).
    step: f64,
    /// Output filter chain (90 Hz HPF + 14 kHz LPF).
    pub(crate) filter: FilterChain,
    /// Output ring of finalized post-filter samples awaiting drain.
    pub(crate) samples: Vec<f32>,
    /// Most recent input value handed to [`Self::add_sample`]. The next
    /// call's delta is `value - held_value`.
    pub(crate) held_value: f32,
    /// Pre-computed polyphase windowed-sinc kernel.
    kernel: Kernel,
    /// Host-rate delta ring buffer. Each input delta scatters its
    /// `kernel * delta` contributions across `TAPS` positions of this
    /// buffer; the buffer is then integrated (cumulative sum) to
    /// recover the actual sample stream.
    delta_ring: [f32; RING_SIZE],
    /// The expansion board's input, if one is attached.
    board: Option<BoardInput>,
    /// Integer output-sample index of the **current** input's scatter
    /// center. Each scatter writes to ring positions
    /// `[head - TAPS/2, head + TAPS/2)`. The next emit reads at
    /// `head - TAPS/2 - 1` (one past the leftmost scatter slot).
    /// Wraps within `RING_SIZE` via `& RING_MASK`.
    head: usize,
    /// True once `head` has advanced far enough that the leftmost
    /// scatter slot `head - TAPS/2` has settled (no future input can
    /// write to it). Output emission gated on this flag — for the very
    /// first `TAPS/2 + 1` inputs, the integrator is just warming up
    /// and no samples are emitted yet. This costs one frame of startup
    /// latency (~16 samples = 0.36 ms @ 44.1 kHz, well below human-
    /// perceptible).
    primed: bool,
    /// Running integrator state (cumulative sum of consumed delta-ring
    /// entries since reset). Converts the scattered delta stream back
    /// into an absolute-amplitude sample stream.
    integrator: f32,
}

impl BlipBuf {
    /// Create a new band-limited buffer.
    ///
    /// `sample_rate` is the host audio rate in Hz (typically 44 100).
    /// `cpu_rate` is the NES CPU rate in Hz ([`CPU_HZ_NTSC`] or
    /// [`CPU_HZ_PAL`]).
    #[must_use]
    pub fn new(sample_rate: u32, cpu_rate: f64) -> Self {
        Self::with_kernel(sample_rate, cpu_rate, Kernel::new())
    }

    /// [`Self::new`] with a kernel already built (v3.4.0).
    ///
    /// The kernel is a constant table (`Kernel::new` takes no arguments), so
    /// a buffer rebuilt from a snapshot can take a copy of the live buffer's
    /// instead of recomputing it. Recomputing is 8,192 `sin` / `cos`
    /// evaluations, and a snapshot restore did it every time: with
    /// run-ahead 1 that is every frame, and rewind and netplay rollback
    /// restore too. Measured at 1.8% of the emulation thread
    /// (`Kernel::new` plus its `sinf` / `cosf`). The copy is identical to a
    /// fresh build, so nothing the buffer produces changes.
    #[must_use]
    pub(crate) fn with_kernel(sample_rate: u32, cpu_rate: f64, kernel: Kernel) -> Self {
        let step = f64::from(sample_rate) / cpu_rate;
        let mut b = Self {
            sample_rate,
            cpu_rate,
            phase: 0.0,
            step,
            filter: FilterChain::new(sample_rate),
            samples: Vec::with_capacity(8192),
            held_value: 0.0,
            kernel,
            delta_ring: [0.0; RING_SIZE],
            board: None,
            // Start `head` at TAPS so the initial scatter (writing to
            // `head - TAPS/2 .. head + TAPS/2`) lands at indices
            // `[TAPS/2, 3*TAPS/2)` and never goes negative.
            head: TAPS,
            primed: false,
            integrator: 0.0,
        };
        b.reset();
        b
    }

    /// The polyphase kernel, for [`Self::with_kernel`] (v3.4.0).
    pub(crate) const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// v2.1.3 — swap the analog output-filter model (see
    /// [`crate::mixer::FilterModel`]), rebuilding the filter chain at the
    /// current sample rate. This resets the filter's IIR state, so switching
    /// while audio is playing (the Settings selector applies it live) produces a
    /// brief transient — as with any live filter swap. The frontend also applies
    /// it at ROM load / power-cycle, where there is no audible discontinuity.
    pub fn set_filter_model(&mut self, model: crate::mixer::FilterModel) {
        self.filter = crate::mixer::FilterChain::for_model(self.sample_rate, model);
    }

    /// Reset to silence. Empties the input ring, the pending output
    /// queue, and the filter chain state.
    pub fn reset(&mut self) {
        if self.has_board() {
            self.attach_board();
        }
        self.phase = 0.0;
        self.filter.reset();
        self.samples.clear();
        self.held_value = 0.0;
        self.delta_ring = [0.0; RING_SIZE];
        self.head = TAPS;
        self.primed = false;
        self.integrator = 0.0;
    }

    /// The resampler state a save state must carry for a restore to resume
    /// the exact sample stream (v2.9.9, NL-12): the head's ring position,
    /// whether warm-up is over, the integrator, and the `TAPS` delta-ring
    /// slots a scatter can still reach. Every other slot is zero: an emitted
    /// slot is zeroed as it is consumed, and no scatter writes outside
    /// `[head - TAPS/2, head + TAPS/2)`.
    pub(crate) fn live_state(&self) -> (u16, bool, f32, [f32; TAPS]) {
        let mut window = [0.0; TAPS];
        let start = self.head.wrapping_sub(TAPS / 2);
        for (i, v) in window.iter_mut().enumerate() {
            *v = self.delta_ring[start.wrapping_add(i) & RING_MASK];
        }
        // RING_SIZE is 4096, so the masked head fits a u16.
        #[allow(clippy::cast_possible_truncation)]
        let head = (self.head & RING_MASK) as u16;
        (head, self.primed, self.integrator, window)
    }

    /// Install a state [`Self::live_state`] produced. The caller validates
    /// the values; `head` is masked into the ring here.
    pub(crate) fn set_live_state(
        &mut self,
        head: u16,
        primed: bool,
        integrator: f32,
        window: &[f32; TAPS],
    ) {
        self.delta_ring = [0.0; RING_SIZE];
        self.head = usize::from(head) & RING_MASK;
        self.primed = primed;
        self.integrator = integrator;
        let start = self.head.wrapping_sub(TAPS / 2);
        for (i, &v) in window.iter().enumerate() {
            self.delta_ring[start.wrapping_add(i) & RING_MASK] = v;
        }
    }

    /// Add one mixed sample at CPU resolution. The buffer accumulates
    /// host-rate samples internally; drain via [`Self::drain`] or
    /// [`Self::drain_all`].
    ///
    /// The mixer's output is approximately in `[-0.5, 0.5]` for the 2A03
    /// alone, with on-cart audio expansions pushing the absolute range
    /// up somewhat. We clamp `value` defensively so a stray NaN/Inf or
    /// runaway mapper can't propagate non-finite values into the FIR
    /// state. The clamp range is far outside any sane mixer output, so
    /// the gate is purely a saturation backstop, not a normal-operation
    /// limiter.
    #[inline]
    pub fn add_sample(&mut self, value: f32) {
        self.add_sample_bounded(Self::sanitize(value));
    }

    /// The saturation [`Self::add_sample`] applies: a finite value clamped to
    /// `[-4, 4]`, and 0 for NaN / infinity. Real mixer output never exceeds
    /// ~1.5; the clamp catches NaN / Inf from a runaway mapper-audio path so
    /// the FIR cannot propagate non-finite values through the ring.
    ///
    /// Separate from the scatter so a caller choosing between a trusted and an
    /// untrusted input can pick the VALUE and make one call to
    /// [`Self::add_sample_bounded`] (v3.2.0).
    #[inline]
    #[must_use]
    pub fn sanitize(value: f32) -> f32 {
        if value.is_finite() {
            value.clamp(-4.0, 4.0)
        } else {
            0.0
        }
    }

    /// [`Self::add_sample`] for an input the caller knows is finite and within
    /// `[-4, 4]` (the 2A03 DAC tables alone): skips the `is_finite` / `clamp`
    /// of [`Self::sanitize`], whose result it would leave unchanged, so the
    /// output is byte-identical.
    #[inline]
    pub fn add_sample_bounded(&mut self, value: f32) {
        let delta = value - self.held_value;
        self.held_value = value;

        // Scatter the delta into the host-rate ring via the kernel row
        // matching the input's fractional output-sample position.
        //
        // `self.phase` ∈ [0, 1) is the fractional output-sample position
        // of THIS input within the current output-grid interval. The
        // kernel row matching this fractional offset spreads the delta
        // across `TAPS` output samples centered at `head`. The center
        // sits at `head + TAPS/2 - 1` (the right-half tap that's closest
        // to the input's position); we walk the kernel from `head` for
        // `TAPS` slots.
        if delta != 0.0 {
            #[allow(clippy::cast_possible_truncation)]
            let row = self.kernel.row(self.phase as f32);
            // Center the scatter at `head` (the current integer output
            // index). Tap 0 lands at `head - TAPS/2`; tap TAPS-1 lands
            // at `head + TAPS/2 - 1`. The kernel itself encodes the
            // sub-sample fractional shift via the row index.
            //
            // v2.8.0 Phase 4b — the 32-tap window wraps the ring at most
            // once, so split it into (at most) two CONTIGUOUS runs instead
            // of masking every index: each run is a plain SAXPY LLVM
            // auto-vectorizes (SSE2/NEON/wasm-simd), which the per-tap
            // `& RING_MASK` form structurally prevented. Per-slot math is
            // unchanged (`slot += delta * coeff`, one touch per slot, mul
            // then add — no FMA contraction), so output is bit-identical
            // to the scalar form.
            //
            // Measured, keep this shape (v3.2.0): a variant that took ONE
            // full-length slice when the window does not wrap and the two
            // runs only when it does made `apu_tick_active_frame_with_external`
            // 46-48% SLOWER in two A/B runs. That workload scatters on almost
            // every cycle (its expansion sample changes each cycle), so the
            // scatter's codegen dominates it. Reverting to this form recovered
            // it (docs/performance.md, "v3.2.0 APU").
            let start = self.head.wrapping_sub(TAPS / 2) & RING_MASK;
            let first = (RING_SIZE - start).min(TAPS);
            for (slot, &coeff) in self.delta_ring[start..start + first]
                .iter_mut()
                .zip(&row[..first])
            {
                *slot += delta * coeff;
            }
            for (slot, &coeff) in self.delta_ring[..TAPS - first]
                .iter_mut()
                .zip(&row[first..])
            {
                *slot += delta * coeff;
            }
        }

        // Advance phase. When it crosses 1.0, advance `head` and
        // emit the output sample that just fell out of the scatter
        // window (one slot to the left of `head - TAPS/2`).
        self.phase += self.step;
        while self.phase >= 1.0 {
            self.phase -= 1.0;
            self.head = self.head.wrapping_add(1);

            // The slot at `head - TAPS/2 - 1` is now permanently
            // finalized: any future scatter writes to `[new_head -
            // TAPS/2, new_head + TAPS/2)`, which doesn't reach back
            // this far. Emit it.
            //
            // During warm-up (the first TAPS/2 + 1 head advances), the
            // initial slots haven't been written by any scatter yet
            // (they're still zero from construction); we burn through
            // them silently to flush the startup phase, then start
            // emitting once `primed` is set.
            let emit_idx = self.head.wrapping_sub(TAPS / 2 + 1) & RING_MASK;
            self.integrator += self.delta_ring[emit_idx];
            self.delta_ring[emit_idx] = 0.0;
            if let Some(board) = &mut self.board {
                board.integrator += board.delta_ring[emit_idx];
                board.delta_ring[emit_idx] = 0.0;
            }

            if !self.primed {
                // Have we advanced past the initial dead zone? The
                // first scatter wrote at `head_initial = TAPS` (i.e.,
                // covering `[TAPS/2, 3*TAPS/2)`). We start emitting
                // once `head >= TAPS + TAPS/2 + 1`, i.e., the emit
                // slot has caught up with the first scatter's right
                // edge.
                if self.head > TAPS + TAPS / 2 {
                    self.primed = true;
                }
                continue;
            }

            let mut sample = self.filter.process(self.integrator);
            if let Some(board) = &mut self.board {
                sample += board.dc_blocker.process_hpf(board.integrator);
            }
            self.samples.push(sample);
        }
    }

    /// Attach the expansion board's input, silent, or silence the one attached.
    pub fn attach_board(&mut self) {
        #[allow(clippy::cast_precision_loss)] // host rates are far below 2^24
        let fs = self.sample_rate as f32;
        // Keep the ring's allocation.
        let delta_ring = self.board.take().map_or_else(
            || alloc::boxed::Box::new([0.0; RING_SIZE]),
            |mut board| {
                board.delta_ring.fill(0.0);
                board.delta_ring
            },
        );
        self.board = Some(BoardInput {
            held_value: 0.0,
            integrator: 0.0,
            delta_ring,
            dc_blocker: OnePole::high_pass(BOARD_DC_CUTOFF_HZ, fs),
        });
    }

    /// Whether [`Self::attach_board`] was called.
    const fn has_board(&self) -> bool {
        self.board.is_some()
    }

    /// Take over the board input of the buffer this one replaces, silent. Moves
    /// its ring: run-ahead replaces the buffer every frame.
    pub(crate) fn take_board_from(&mut self, replaced: &mut Self) {
        self.board = replaced.board.take();
        if self.has_board() {
            self.attach_board();
        }
    }

    /// The board's level for the coming input sample. Call it before
    /// [`Self::add_sample`] of the same cycle. Does nothing without a board.
    pub fn set_board_level(&mut self, value: f32) {
        let Some(board) = &mut self.board else {
            return;
        };
        let value = Self::sanitize(value);
        let delta = value - board.held_value;
        if delta == 0.0 {
            return;
        }
        board.held_value = value;
        #[allow(clippy::cast_possible_truncation)]
        let row = self.kernel.row(self.phase as f32);
        let start = self.head.wrapping_sub(TAPS / 2);
        for (tap, &coeff) in row.iter().enumerate() {
            board.delta_ring[start.wrapping_add(tap) & RING_MASK] += delta * coeff;
        }
    }

    /// The board input's state, if one is attached. Always one that
    /// [`Self::board_state_from_bytes`] accepts.
    #[must_use]
    pub fn board_state(&self) -> Option<BoardAudioState> {
        let board = self.board.as_ref()?;
        let start = self.head.wrapping_sub(TAPS / 2);
        let state = BoardAudioState {
            held_value: board.held_value,
            integrator: board.integrator,
            filter_in: board.dc_blocker.prev_in,
            filter_out: board.dc_blocker.prev_out,
            window: core::array::from_fn(|tap| {
                board.delta_ring[start.wrapping_add(tap) & RING_MASK]
            }),
        };
        if state.is_possible(board.dc_blocker.coeff) {
            return Some(state);
        }
        // Only a damaged state loaded at its very limits gets here, for the
        // fraction of a millisecond in which new sound adds to it. The machine's
        // own snapshot must always load, so save the level it is settling to.
        Some(BoardAudioState {
            held_value: board.held_value,
            integrator: board.held_value,
            filter_in: board.held_value,
            filter_out: 0.0,
            window: [0.0; TAPS],
        })
    }

    /// Read [`BoardAudioState::to_bytes`] back for this buffer. `None` for a wrong
    /// length, or for a state no running input can be in.
    #[must_use]
    pub fn board_state_from_bytes(&self, bytes: &[u8]) -> Option<BoardAudioState> {
        let coeff = self.board.as_ref()?.dc_blocker.coeff;
        if bytes.len() != BoardAudioState::LEN {
            return None;
        }
        let mut values = [0.0_f32; 4 + TAPS];
        for (value, b) in values.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *value = f32::from_le_bytes(*b);
        }
        let [held_value, integrator, filter_in, filter_out, window @ ..] = values;
        let state = BoardAudioState {
            held_value,
            integrator,
            filter_in,
            filter_out,
            window,
        };
        state.is_possible(coeff).then_some(state)
    }

    /// Install a state at this buffer's current position. Attaches the board's
    /// input if there is none.
    pub fn set_board_state(&mut self, state: &BoardAudioState) {
        self.attach_board();
        let start = self.head.wrapping_sub(TAPS / 2);
        if let Some(board) = &mut self.board {
            board.held_value = state.held_value;
            board.integrator = state.integrator;
            board.dc_blocker.prev_in = state.filter_in;
            board.dc_blocker.prev_out = state.filter_out;
            for (tap, &v) in state.window.iter().enumerate() {
                board.delta_ring[start.wrapping_add(tap) & RING_MASK] = v;
            }
        }
    }

    /// Drain finalized samples into `out`. Returns the number written.
    /// Excess pending samples are kept; if `out.len() < self.samples.len()`
    /// the remainder waits for the next drain.
    pub fn drain(&mut self, out: &mut [f32]) -> usize {
        let n = self.samples.len().min(out.len());
        out[..n].copy_from_slice(&self.samples[..n]);
        self.samples.drain(..n);
        n
    }

    /// Move the finalized, undrained samples out, leaving the queue empty
    /// (v3.7.4). For the APU's transactional-restore plumbing
    /// (`Apu::take_pending_audio`); the queue is host output and in no
    /// snapshot. A move, so it allocates nothing.
    #[must_use]
    pub(crate) fn take_samples(&mut self) -> Vec<f32> {
        core::mem::take(&mut self.samples)
    }

    /// Install a queue lifted by [`Self::take_samples`], replacing the one
    /// held now (after a rollback, the rebuilt resampler's empty queue).
    pub(crate) fn put_samples(&mut self, samples: Vec<f32>) {
        self.samples = samples;
    }

    /// Drain all finalized samples into a new `Vec`.
    ///
    /// The filled buffer goes to the caller, and a fresh one with the same
    /// capacity takes its place (v2.7.5, core audit IMP-07). A buffer returned
    /// by value must be replaced every call whatever happens; the choice is
    /// only whether its replacement starts empty. With `mem::take` it started
    /// at capacity zero and regrew by doubling through the next frame's pushes
    /// (about nine reallocations for a frame's ~800 samples); now it is one
    /// allocation of the size the last frame needed, up to
    /// `DRAIN_ALL_KEEP_CAPACITY` samples. Measured -0.89% frame
    /// time on a steady-state frame-then-drain workload, reproduced on two
    /// runs (`docs/performance.md` §v2.7.5). Callers that drain into their own
    /// buffer with [`Self::drain`] allocate nothing and are unaffected. The
    /// samples themselves are untouched, so the output is byte-identical.
    #[must_use]
    pub fn drain_all(&mut self) -> Vec<f32> {
        // The `core` path keeps this module portable to `#![no_std]` builds.
        // See `docs/architecture.md` §no_std boundary.
        // Nothing queued: hand back an unallocated `Vec` and keep the buffer,
        // rather than allocate a replacement for an empty one.
        if self.samples.is_empty() {
            return Vec::new();
        }
        // Clamped so a one-off backlog is not kept as a high-water mark
        // (see `DRAIN_ALL_KEEP_CAPACITY`); a per-frame drain is far below it.
        let capacity = self.samples.capacity().min(DRAIN_ALL_KEEP_CAPACITY);
        core::mem::replace(&mut self.samples, Vec::with_capacity(capacity))
    }

    /// Number of samples currently buffered, awaiting drain.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Whether the pending-output queue is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_buffer() -> BlipBuf {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        b.attach_board();
        b
    }

    fn state_bytes(head: [f32; 4], window: &[f32]) -> Vec<u8> {
        let mut values = [0.0_f32; 4 + TAPS];
        values[..4].copy_from_slice(&head);
        values[4..4 + window.len()].copy_from_slice(window);
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// v3.7.5 — what a damaged state may not contain.
    #[test]
    fn impossible_board_states_are_refused() {
        let b = board_buffer();
        let good = state_bytes([0.0; 4], &[]);
        assert!(b.board_state_from_bytes(&good).is_some());
        assert!(b.board_state_from_bytes(&good[1..]).is_none());
        assert!(b.board_state_from_bytes(&[]).is_none());
        for (name, head, window) in [
            ("not a number", [f32::NAN, 0.0, 0.0, 0.0], &[][..]),
            ("infinite", [0.0, 0.0, f32::INFINITY, 0.0], &[]),
            ("held too high", [5.0, 5.0, 0.0, 0.0], &[]),
            ("integrator too high", [0.0, 17.0, 0.0, 0.0], &[-17.0]),
            (
                "goes too high on the way",
                [0.0; 4],
                &[16.0, 16.0, -16.0, -16.0],
            ),
            ("leads elsewhere", [1.0, -1.0, 0.0, 0.0], &[]),
            ("filter runs away", [0.0, 0.0, -16.0, 16.0], &[]),
        ] {
            let bytes = state_bytes(head, window);
            assert!(b.board_state_from_bytes(&bytes).is_none(), "{name}");
        }
        // A buffer without a board has nowhere to put one.
        let none = BlipBuf::new(44_100, CPU_HZ_NTSC);
        assert!(none.board_state_from_bytes(&good).is_none());
    }

    /// v3.7.5 — every state that is accepted leads only to states that are
    /// accepted, at its limits too.
    #[test]
    fn an_accepted_board_state_can_always_be_saved_again() {
        for (head, window) in [
            ([4.0, 4.0, 16.0, 0.0], &[][..]),
            ([-4.0, 4.0, 4.0, 15.0], &[-4.0, -4.0]),
            ([0.0; 4], &[16.0, -32.0, 16.0]),
            ([4.0, -11.0, -16.0, -31.0], &[15.0]),
        ] {
            let mut b = board_buffer();
            let state = b
                .board_state_from_bytes(&state_bytes(head, window))
                .unwrap();
            b.set_board_state(&state);
            for n in 0..200_000 {
                b.set_board_level(if n / 900 % 2 == 0 { 4.0 } else { -4.0 });
                b.add_sample(0.0);
                if n < 4000 || n % 500 == 0 {
                    let bytes = b.board_state().unwrap().to_bytes();
                    assert!(b.board_state_from_bytes(&bytes).is_some(), "step {n}");
                }
            }
        }
    }

    /// Total CPU cycles in 1 second of NTSC playback. Used as a "long-
    /// run" fixture for the determinism / DC tests.
    const ONE_SECOND_NTSC: usize = 1_789_773;

    /// 10 frames at 60 Hz (used by spectral tests + decay tests).
    const TEN_FRAMES_NTSC: usize = ONE_SECOND_NTSC / 6;

    /// v2.7.5 (core audit IMP-07): `drain_all` hands the filled buffer to the
    /// caller and keeps a same-capacity one for the next frame. With
    /// `mem::take` the buffer restarted at capacity zero and regrew by doubling
    /// through every frame's pushes (about nine reallocations for a frame's
    /// ~800 samples). Measured on a steady-state frame-then-drain workload:
    /// -0.89% frame time on two runs (docs/performance.md §v2.7.5).
    #[test]
    fn drain_all_keeps_room_for_the_next_frame() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..TEN_FRAMES_NTSC / 10 {
            b.add_sample(0.25);
        }
        let first = b.drain_all();
        assert!(!first.is_empty(), "a frame produces samples");
        assert!(
            b.samples.capacity() >= first.len(),
            "the next frame must not start from capacity zero: {} < {}",
            b.samples.capacity(),
            first.len()
        );
        assert!(b.is_empty(), "the drained samples are gone");
    }

    /// An empty drain hands back an empty, unallocated `Vec` and keeps the
    /// buffer as it is (agy on #553): polling with nothing queued used to
    /// allocate a replacement and return the old, empty buffer to be freed.
    #[test]
    fn an_empty_drain_all_allocates_nothing() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..TEN_FRAMES_NTSC / 10 {
            b.add_sample(0.25);
        }
        let _ = b.drain_all();
        let kept = b.samples.capacity();
        let empty = b.drain_all();
        assert_eq!(empty, [] as [f32; 0]);
        assert_eq!(empty.capacity(), 0, "no buffer handed out for nothing");
        assert_eq!(b.samples.capacity(), kept, "the kept buffer stays");
    }

    /// The kept capacity is clamped (agy on #553): a caller that lets audio
    /// pile up once -- the probe engine's undrained trials, ~24,000 samples --
    /// must not leave a buffer that size resident for good. The per-frame case
    /// (~800 samples) is far below the clamp, so it keeps its full benefit.
    #[test]
    fn drain_all_does_not_keep_a_high_water_mark() {
        let mut b = BlipBuf::new(48_000, CPU_HZ_NTSC);
        for _ in 0..ONE_SECOND_NTSC {
            b.add_sample(0.25);
        }
        let backlog = b.drain_all();
        assert!(
            backlog.len() > DRAIN_ALL_KEEP_CAPACITY,
            "a long undrained run"
        );
        assert!(
            b.samples.capacity() <= DRAIN_ALL_KEEP_CAPACITY,
            "kept {} after a {}-sample backlog",
            b.samples.capacity(),
            backlog.len()
        );
    }

    #[test]
    fn empty_buffer_reads_zero_samples() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        let mut out = [0.0_f32; 16];
        assert_eq!(b.drain(&mut out), 0);
        assert!(b.is_empty());
        assert_eq!(b.len(), 0);
    }

    #[test]
    fn emits_expected_sample_count() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..ONE_SECOND_NTSC {
            b.add_sample(0.0);
        }
        let drained = b.drain_all();
        let n = drained.len();
        // Expected: 44_100 samples ± a small warm-up loss. The BLEP
        // structure delays output by `TAPS/2 + 1` host samples after
        // construction so each emitted sample has received its full
        // kernel scatter — that's ~17 samples of startup delay at our
        // TAPS=32 configuration. After 1 s, output count is
        // `44_100 - 17 ± rounding`.
        let max_loss = TAPS / 2 + 4;
        assert!(
            n <= 44_100 && n + max_loss >= 44_100,
            "expected 44100 - {max_loss}..=44100 samples in 1 s, got {n}"
        );
    }

    #[test]
    fn dc_passes_through_with_settled_gain() {
        // A constant 0.5 input. The FIR scatters NO delta (the input
        // never changes after the first sample), so the integrator
        // converges to 0.5. The HPFs then attenuate the DC; after
        // ~200 000 samples the output is near zero.
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..200_000 {
            b.add_sample(0.5);
        }
        let drained = b.drain_all();
        let last = *drained.last().unwrap();
        assert!(last.abs() < 0.05, "DC not removed; last sample = {last}");
    }

    #[test]
    fn drain_empties_buffer() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..1000 {
            b.add_sample(0.0);
        }
        let _ = b.drain_all();
        assert!(b.is_empty());
    }

    #[test]
    fn single_delta_produces_band_limited_step() {
        // Feed silence, then a unit step. The output should be a
        // band-limited ramp (sinc-ringing) reaching the new amplitude
        // over ~TAPS host-rate samples.
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..10_000 {
            b.add_sample(0.0);
        }
        for _ in 0..10_000 {
            b.add_sample(1.0);
        }
        // Push enough samples to fully settle the FIR + HPF response.
        for _ in 0..50_000 {
            b.add_sample(1.0);
        }
        let drained = b.drain_all();
        // After 50_000+ samples of constant 1.0, the HPFs drive output
        // back to ~0 (DC blocked).
        let last = *drained.last().unwrap();
        assert!(
            last.abs() < 0.05,
            "constant input not DC-blocked: last = {last}"
        );
        // And the step transient produced finite peak < the saturation
        // clip (1.5 is our cap before clamp).
        let max_abs = drained.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            max_abs > 0.0 && max_abs < 1.5,
            "step transient max = {max_abs}, expected (0, 1.5)"
        );
    }

    #[test]
    fn opposing_deltas_cancel_to_dc() {
        // Equal amounts of +1 and -1 in long runs, end with HPF-blocked
        // output. The integrator must NOT drift.
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..100_000 {
            b.add_sample(1.0);
        }
        for _ in 0..100_000 {
            b.add_sample(-1.0);
        }
        let drained = b.drain_all();
        let last = *drained.last().unwrap();
        assert!(last.abs() < 0.05, "didn't cancel; last = {last}");
    }

    #[test]
    fn deterministic_across_runs() {
        // Same input sequence produces bit-identical output.
        let drive = |b: &mut BlipBuf| {
            for i in 0..TEN_FRAMES_NTSC {
                #[allow(clippy::cast_precision_loss)]
                let v = ((i as f32) * 0.0001).sin() * 0.5;
                b.add_sample(v);
            }
        };
        let mut a = BlipBuf::new(44_100, CPU_HZ_NTSC);
        drive(&mut a);
        let av = a.drain_all();
        let mut c = BlipBuf::new(44_100, CPU_HZ_NTSC);
        drive(&mut c);
        let cv = c.drain_all();
        assert_eq!(av.len(), cv.len(), "same input, different output length");
        for (i, (x, y)) in av.iter().zip(cv.iter()).enumerate() {
            assert_eq!(
                x.to_bits(),
                y.to_bits(),
                "non-determinism at index {i}: {x} vs {y}"
            );
        }
    }

    #[test]
    fn saturation_clips_extreme_values() {
        // A pathological NaN / Inf input must not poison the output ring.
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        b.add_sample(f32::NAN);
        b.add_sample(f32::INFINITY);
        b.add_sample(f32::NEG_INFINITY);
        for _ in 0..200 {
            b.add_sample(1.0e20);
        }
        // No panics, drained samples are all finite.
        let drained = b.drain_all();
        for v in &drained {
            assert!(v.is_finite(), "output poisoned by extreme input: {v}");
        }
        assert!(b.held_value.is_finite());
    }

    #[test]
    fn reset_clears_all_state() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..1000 {
            b.add_sample(0.5);
        }
        b.reset();
        assert_eq!(b.phase, 0.0);
        assert_eq!(b.held_value, 0.0);
        assert!(b.is_empty());
        for v in &b.delta_ring {
            assert_eq!(*v, 0.0);
        }
        assert_eq!(b.integrator, 0.0);
    }

    #[test]
    fn drain_slice_handles_partial_read() {
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for _ in 0..10_000 {
            b.add_sample(0.0);
        }
        let queued = b.len();
        assert!(queued > 0);
        let mut out = [0.0_f32; 16];
        let n = b.drain(&mut out);
        assert_eq!(n, 16);
        assert_eq!(b.len(), queued - 16);
    }

    #[test]
    fn long_run_produces_finite_output() {
        // Sweep amplitudes so the FIR convolution + integrator path is
        // exercised. All drained samples must be finite (no NaN/Inf
        // leakage from the kernel-row lookup or integrator drift).
        let mut b = BlipBuf::new(44_100, CPU_HZ_NTSC);
        for i in 0..(ONE_SECOND_NTSC / 100) {
            #[allow(clippy::cast_precision_loss)]
            let v = ((i % 100) as f32) / 100.0 - 0.5;
            b.add_sample(v);
        }
        let drained = b.drain_all();
        for (i, v) in drained.iter().enumerate() {
            assert!(v.is_finite(), "non-finite at index {i}: {v}");
        }
    }

    #[test]
    fn kernel_phases_accessible() {
        // Sanity: PHASES + TAPS are the kernel's dimensional parameters.
        // Powers of two keep the delta_ring's RING_MASK modulo working
        // and allow the kernel-row lookup to stay branch-free under
        // the hood. PHASES ≥ 32 ensures sub-sample-phase quantization
        // noise stays below the spectral acceptance gate (verified by
        // `tests/spectral.rs`).
        assert!(PHASES.is_power_of_two() && PHASES >= 32);
        assert!(TAPS.is_power_of_two() && TAPS >= 16);
    }
}
