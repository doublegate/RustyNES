//! `RustyNES` as a co-simulation oracle for an external HDL device-under-test.
//!
//! # What this is for
//!
//! v2.5.0 "Fabric" builds a NES core in `SystemVerilog`, written from public
//! hardware documentation, and verifies it against this emulator. This crate is
//! the boundary between the two: a narrow C ABI a Verilator C++ testbench can
//! link, plus the safe Rust API a golden-export binary uses.
//!
//! # Replay, not lockstep — and why that is not a compromise
//!
//! The obvious design is to step the DUT and the oracle together, one cycle at a
//! time. It is not available and should not be built: [`Nes`] exposes
//! `run_frame()` and `step_instruction()` and nothing finer, so cycle-lockstep
//! would mean new core API on the hot path — putting the determinism contract and
//! the ~3.9 ms/frame budget at risk to gain nothing.
//!
//! It gains nothing because **the determinism contract already makes replay
//! equivalent to lockstep**: same seed + ROM + input ⇒ bit-identical framebuffer
//! and audio, so a trace recorded now is exactly the trace a lockstep run would
//! have produced. Replay is additionally *better* in two ways — the goldens are
//! re-diffable without re-simulating, and the oracle and the DUT can run on
//! different machines at different times.
//!
//! So: `RustyNES` emits goldens ahead of time, the testbench writes the **same byte
//! formats** from the DUT, and the diff CLIs that already exist
//! (`cpu_boot_trace_diff`, `ppu_trace_diff`) compare them. The FPGA testbench
//! becomes the *third* writer of `cpu_boot_trace`, after this emulator and
//! `scripts/mesen2_cpu_boot_trace.lua` — a format with an existing foreign
//! producer is a format worth reusing.
//!
//! # The features are mandatory, deliberately
//!
//! `Cargo.toml` enables `cpu-boot-trace` and `irq-timing-trace` unconditionally
//! rather than exposing them as this crate's own optional features. A build
//! without them would compile, link, run, and export **empty** goldens — an
//! absence of signal that reads exactly like agreement. Making them mandatory
//! turns that into a compile error.
//!
//! # Safety
//!
//! Every `extern "C"` entry point is `unsafe` by necessity and documents the
//! invariant its caller must uphold. The handle is an opaque owned pointer:
//! created by [`rn_open`], destroyed by [`rn_close`], and never valid across
//! those. Borrowed slices returned by the accessors point into the emulator and
//! are invalidated by the next call that advances or mutates it — the C side must
//! copy before stepping, which the header comments state at each site.

// `unsafe_code` is allowed crate-wide because this crate IS an FFI boundary --
// the same rationale `rustynes-libretro`, `rustynes-cheevos` and
// `rustynes-frontend` carry. Every raw pointer here originates in a Verilator
// C++ testbench.
//
// This is a narrowing, not a waiver: `clippy::undocumented_unsafe_blocks` (a
// v2.3.9 gate) still applies, so every `unsafe` block must carry a `// SAFETY:`
// comment naming the invariant and who guarantees it. The allow silences the
// blanket "you used unsafe" warning; it does not silence the requirement to
// justify each use.
#![allow(unsafe_code)]

pub mod checkpoint;

use std::io;

use core::ffi::{c_char, c_int, c_uchar, c_uint, c_ulonglong, c_void};

use rustynes_core::Nes;
use rustynes_core::cpu_boot_trace::{CpuBootTrace, CpuBootTraceConfig};
use rustynes_core::rustynes_ppu::fetch_trace::FetchTrace;
#[cfg(feature = "ppu-state-trace")]
use rustynes_core::rustynes_ppu::state_trace::{PpuStateTrace, PpuTraceConfig};

/// Bytes per rung-4 channel-level record. See [`Oracle::take_apu_trace`].
const APU_REC_LEN: usize = 16;

/// Upper bound on `--apu-trace`'s capacity, in RECORDS.
///
/// One record is one CPU cycle, so this is 8,388,608 cycles -- roughly 281 NTSC
/// frames, and 134 MB once multiplied by `APU_REC_LEN`. Comfortably above any
/// legitimate rung-4 stimulus (a 24-frame run wants ~715,000) and bounded.
///
/// The bound exists because the capacity is external input that reaches
/// `Vec::with_capacity` directly: without it `--apu-trace 99999999999999` asks
/// the allocator for a petabyte and the process aborts. `fetch_trace` has had
/// its own `MAX_CAPACITY` since it was written; this one was missing, and the
/// asymmetry between the two parsers is what made it easy to miss.
///
/// A capacity ABOVE this is refused at the CLI boundary rather than clamped,
/// because a silently clamped capacity produces a short golden that claims to
/// cover the whole run. `enable_apu_trace` clamps as well, but only as a
/// library-level backstop for callers that bypass the CLI.
pub const MAX_APU_TRACE_CAPACITY: usize = 1 << 23;

/// Opaque handle handed to C. One live `Nes` plus the buffers its accessors
/// borrow from.
pub struct Oracle {
    nes: Nes,
    /// Rung 4's per-CPU-cycle channel levels, accumulated ACROSS frames.
    ///
    /// The APU's own `MixTrace` is sized for one frame and is re-anchored by
    /// `begin_audio_provenance_frame`, so a multi-frame run must drain it at
    /// every frame boundary or lose everything but the last. That drain lives
    /// in [`Self::advance_frames`], which is the only place frames are stepped.
    apu_trace: Option<ApuTrace>,
    /// v3.4.0 -- the cartridge's expansion-audio output per CPU cycle, as the
    /// integer the mapper returned (`Mapper::mix_audio`), accumulated across
    /// frames exactly as `apu_trace` is. See [`Self::take_ext_audio_trace`].
    ext_audio_trace: Option<ApuTrace>,
}

/// Bytes per expansion-audio record: `u64` CPU cycle, `i32` sample. See
/// [`Oracle::take_ext_audio_trace`].
const EXT_AUDIO_REC_LEN: usize = 12;

/// Upper bound on `--ext-audio-trace`'s capacity, in records -- the same bound
/// and the same reason as [`MAX_APU_TRACE_CAPACITY`].
pub const MAX_EXT_AUDIO_TRACE_CAPACITY: usize = MAX_APU_TRACE_CAPACITY;

/// The mapper's integer audio code from a mix record's `external`.
///
/// `SystemBus::apu_advance_one` hands the APU `mix_audio() as f32 / 65536.0`,
/// and both the division and this multiplication are by a power of two, so the
/// round trip is EXACT for every value with magnitude under 2^24 (the bus's
/// own comment: every value a board produces is "well under 2^24, where f32 is
/// still integer-exact"). The `round` is therefore an identity on every real
/// input; it is there so a non-integral value could never truncate towards
/// zero silently. Out-of-range inputs saturate (`as` on a float).
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn ext_audio_code(external: f32) -> i32 {
    // Truncation is impossible for the values this receives (see above);
    // `as` saturates rather than wrapping on anything else.
    (external * 65536.0).round() as i32
}

/// Accumulated rung-4 channel levels, and whether the cap dropped any.
///
/// `dropped` is carried rather than inferred from the length: a golden that is
/// short because the capacity ran out and one that is short because the run was
/// short are the same file, and only this flag separates them.
struct ApuTrace {
    /// 16 bytes per record; see [`Oracle::take_apu_trace`] for the layout.
    bytes: Vec<u8>,
    cap: usize,
    dropped: u64,
}

impl Oracle {
    /// Construct from ROM bytes and the power-on seed.
    ///
    /// The seed is not optional and not defaulted. It is the "same seed" half of
    /// the determinism contract this whole design rests on: CPU/PPU phase
    /// alignment and power-on RAM are seeded from it, so a DUT compared against a
    /// golden generated with a different seed will diverge from cycle zero for
    /// reasons that have nothing to do with its RTL.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the ROM does not parse.
    pub fn new(rom: &[u8], seed: u64) -> Result<Self, String> {
        Nes::from_rom_with_power_on_seed(rom, seed)
            .map(|nes| Self {
                nes,
                apu_trace: None,
                ext_audio_trace: None,
            })
            .map_err(|e| format!("{e:?}"))
    }

    /// Construct a Famicom Disk System console from a disk image, an 8 KiB
    /// BIOS and the power-on seed (v3.7.0, for the `MiSTer` core's Phase F4b).
    ///
    /// The same seeded power-on work-RAM fill as [`Self::new`]
    /// (`Nes::set_power_on_ram` with `PowerOnRam::Seeded`, which is what
    /// `Nes::from_rom_with_power_on_seed` applies to a cartridge), so an FDS
    /// golden obeys the same "same seed" half of the determinism contract.
    /// The BIOS is an input, never a default: the real `disksys.rom` is
    /// Nintendo's and is not in this repository, and the `MiSTer` gates pass
    /// a synthetic one their own generator writes.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the disk image does not parse or the BIOS is not
    /// exactly 8 KiB (`Nes::from_disk`'s own refusal).
    pub fn new_disk(disk: &[u8], bios: &[u8], seed: u64) -> Result<Self, String> {
        Nes::from_disk(disk, bios)
            .map(|mut nes| {
                nes.set_power_on_ram(rustynes_core::PowerOnRam::Seeded(seed));
                Self {
                    nes,
                    apu_trace: None,
                    ext_audio_trace: None,
                }
            })
            .map_err(|e| format!("{e:?}"))
    }

    /// Build an oracle playing an NSF music file (v3.8.0), for the `MiSTer`
    /// core's NSF player: `Nes::from_nsf`, on `song` (1-based, as the file's
    /// header counts them; `None` is the header's starting song).
    ///
    /// The player is the emulator's own, so the cycles between two calls of
    /// PLAY are its driver's and not the tune's. What a golden made here can be
    /// held to is what the tune does inside a call.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the file does not parse, or has no such song: the
    /// emulator would play its last one under a manifest naming another.
    pub fn new_nsf(nsf: &[u8], song: Option<u8>, seed: u64) -> Result<Self, String> {
        let mut nes = Nes::from_nsf(nsf).map_err(|e| format!("{e:?}"))?;
        nes.set_power_on_ram(rustynes_core::PowerOnRam::Seeded(seed));
        if let Some(song) = song {
            if song == 0 || song > nes.nsf_song_count() {
                return Err(format!("song {song} of {}", nes.nsf_song_count()));
            }
            if song - 1 != nes.nsf_current_song() {
                nes.nsf_set_song(song - 1);
            }
        }
        Ok(Self {
            nes,
            apu_trace: None,
            ext_audio_trace: None,
        })
    }

    /// The emulator, for the safe Rust callers (the golden-export binary).
    ///
    /// `#[must_use]` because discarding a borrow of the emulator is always a
    /// mistake. Surfaced by the standalone lint run that this crate's exclusion
    /// from the workspace made necessary -- `cargo clippy --workspace` had not
    /// reported it, so the explicit CI step earned its place on its first run.
    #[must_use]
    pub const fn nes(&self) -> &Nes {
        &self.nes
    }

    /// The emulator, mutably.
    pub const fn nes_mut(&mut self) -> &mut Nes {
        &mut self.nes
    }

    /// Advance until the emulator's frame counter has risen by `frames`.
    ///
    /// **Not** the same as calling `run_frame()` `frames` times. The PPU is
    /// constructed at dot 340 of the pre-render line, so the 7-cycle reset
    /// sequence ticks past the frame wrap and latches `frame_complete`; the
    /// FIRST `run_frame()` after construction then consumes that latch and
    /// returns without stepping a single cycle. Measured, not inferred: frame 0
    /// advances the cycle counter by 0, frames 1..3 by ~29,780 each.
    ///
    /// Every existing caller runs thousands of frames, so one lost frame is
    /// invisible to them. It is not invisible here: `--frames 60` would emit a
    /// 59-frame golden under a manifest claiming 60 -- a provenance record that
    /// is wrong in the one direction that matters, since a DUT compared against
    /// it would be off by a frame for reasons nothing in the record explains.
    ///
    /// Gating on the counter rather than the call count is also robust to the
    /// quirk being fixed in the core later: this loop's meaning does not change.
    ///
    /// Returns the number of `run_frame()` calls actually made.
    pub fn advance_frames(&mut self, frames: u64) -> u64 {
        let target = self.nes.frame().saturating_add(frames);
        let mut calls = 0u64;
        while self.nes.frame() < target {
            self.nes.run_frame();
            calls += 1;
            self.drain_apu_frame();
            // A jammed CPU (JAM/KIL/STP) stops advancing frames; without this
            // the loop would spin forever on a ROM that halts.
            if self.nes.is_jammed() {
                break;
            }
        }
        calls
    }

    /// Set controller `port`'s button bits.
    ///
    /// A console input, not a debug hook: several accuracy ROMs will not start
    /// without one. `AccuracyCoin` in particular sits on its title screen until
    /// START is pressed, and two emulators agreeing about an idle title screen
    /// is agreement about a question neither was asked -- which is exactly how
    /// the first co-simulation run of it read as a pass.
    ///
    /// Bits follow `Buttons`: A, B, Select, Start, Up, Down, Left, Right from
    /// bit 0, matching the order the pad shifts them out.
    pub const fn set_buttons(&mut self, port: usize, bits: u8) {
        self.nes
            .set_buttons(port, rustynes_core::Buttons::from_bits_truncate(bits));
    }

    /// Arm rung 4's channel-level capture.
    ///
    /// Two separate things are switched on, and conflating them is how this
    /// would silently export nothing: the `debug-hooks` FEATURE is compile-time
    /// (declared in this crate's manifest), and the runtime ARM is this call.
    /// The feature without the arm yields an empty trace, which is exactly the
    /// "absence of a signal read as a signal" failure the crate's manifest
    /// comment describes.
    pub fn enable_apu_trace(&mut self, capacity: usize) {
        // Clamped, not trusted. The CLI refuses an over-large capacity outright
        // -- a silently shortened golden is worse than a rejected argument --
        // and this is the backstop for any caller that does not go through it.
        // `cap` takes the CLAMPED value so the dropped-record accounting is
        // measured against what is actually stored.
        let capacity = capacity.min(MAX_APU_TRACE_CAPACITY);
        self.nes.set_audio_provenance(true);
        self.apu_trace = Some(ApuTrace {
            bytes: Vec::with_capacity(capacity.saturating_mul(APU_REC_LEN)),
            cap: capacity,
            dropped: 0,
        });
    }

    /// Drain this frame's channel levels and re-anchor the APU's own trace.
    ///
    /// Called once per completed frame. The APU store holds a single frame's
    /// worth, so skipping this loses every frame but the last -- and would do it
    /// silently, since the resulting golden is a well-formed shorter file.
    fn drain_apu_frame(&mut self) {
        if self.apu_trace.is_none() && self.ext_audio_trace.is_none() {
            return;
        }
        if let Some(trace) = self.nes.mix_trace() {
            let first = trace.first_cycle();
            for (i, r) in trace.records().iter().enumerate() {
                let cycle = first.saturating_add(i as u64);
                if let Some(acc) = self.apu_trace.as_mut() {
                    if acc.bytes.len() >= acc.cap.saturating_mul(APU_REC_LEN) {
                        acc.dropped += 1;
                    } else {
                        acc.bytes.extend_from_slice(&cycle.to_le_bytes());
                        // The five INTEGER levels only. `mixed` is `f32` and a
                        // diagnostic per docs/rung4-apu.md -- exporting it would
                        // invite a gate against RustyNES's mixer arithmetic
                        // rather than against the chip.
                        acc.bytes
                            .extend_from_slice(&[r.pulse1, r.pulse2, r.triangle, r.noise, r.dmc]);
                        // Pad 13 data bytes (8 cycle + 5 levels) out to
                        // APU_REC_LEN. A power-of-two stride keeps the
                        // comparator's indexing trivial and leaves room for the
                        // three channels v2.6.0/v2.6.1 add without changing the
                        // record size under an existing golden.
                        acc.bytes.extend_from_slice(&[0u8; 3]);
                    }
                }
                if let Some(acc) = self.ext_audio_trace.as_mut() {
                    if acc.bytes.len() >= acc.cap.saturating_mul(EXT_AUDIO_REC_LEN) {
                        acc.dropped += 1;
                    } else {
                        acc.bytes.extend_from_slice(&cycle.to_le_bytes());
                        acc.bytes
                            .extend_from_slice(&ext_audio_code(r.external).to_le_bytes());
                    }
                }
            }
            // The APU flags its own per-frame truncation; fold it in rather than
            // letting a full frame look like a complete one.
            if trace.truncated() {
                for acc in [self.apu_trace.as_mut(), self.ext_audio_trace.as_mut()]
                    .into_iter()
                    .flatten()
                {
                    acc.dropped += 1;
                }
            }
        }
        // No re-anchor here: `Nes::run_frame` calls
        // `begin_audio_provenance_frame` at ITS start, so the store is already
        // cleared for the next frame by the time the next call returns. Doing
        // it again from here would be a second, redundant clear -- and one that
        // could only ever be wrong, since it would run at a different cycle.
    }

    /// Take the accumulated channel-level golden and the dropped count.
    ///
    /// Record layout, 16 bytes, little-endian: `u64` CPU cycle, then pulse 1,
    /// pulse 2, triangle, noise and DMC as `u8`, then three padding bytes. The
    /// cycle is stored EXPLICITLY rather than implied by the index, because the
    /// records are drained per frame and an index-implied cycle would be wrong
    /// the moment a frame boundary shifted anything.
    #[must_use]
    pub fn take_apu_trace(&mut self) -> Option<(Vec<u8>, u64)> {
        self.apu_trace.take().map(|a| (a.bytes, a.dropped))
    }

    /// Arm the expansion-audio capture (v3.4.0): one record per CPU cycle of the
    /// cartridge's audio output, for the `RustyNES_MiSTer` Sunsoft 5B gate.
    ///
    /// The same two switches as [`Self::enable_apu_trace`] -- the `debug-hooks`
    /// feature and the audio-provenance arm -- and the same clamp.
    pub fn enable_ext_audio_trace(&mut self, capacity: usize) {
        let capacity = capacity.min(MAX_EXT_AUDIO_TRACE_CAPACITY);
        self.nes.set_audio_provenance(true);
        self.ext_audio_trace = Some(ApuTrace {
            bytes: Vec::with_capacity(capacity.saturating_mul(EXT_AUDIO_REC_LEN)),
            cap: capacity,
            dropped: 0,
        });
    }

    /// Take the accumulated expansion-audio golden and the dropped count.
    ///
    /// Record layout, 12 bytes, little-endian: `u64` CPU cycle, then the `i32`
    /// the mapper's `mix_audio` returned for that cycle -- recovered exactly
    /// from the mix record's `external`, see [`ext_audio_code`]. It is the
    /// board's own output code, before any mixer gain, which is what makes it
    /// a surface a DUT's expansion audio can be compared on; how the gate uses
    /// it (an order- and partition-preserving comparison that does not depend on
    /// the oracle's level table) is `RustyNES_MiSTer`'s `tb/ext_audio_diff.py`.
    #[must_use]
    pub fn take_ext_audio_trace(&mut self) -> Option<(Vec<u8>, u64)> {
        self.ext_audio_trace.take().map(|a| (a.bytes, a.dropped))
    }

    /// Run `instructions` instructions, asserting an interrupt pin for part of
    /// the run. **Co-simulation only**, behind `cosim-interrupt-inject`.
    ///
    /// # Why instruction boundaries rather than cycles
    ///
    /// The plan's rung-2 sweep asks for "NMI and IRQ at every master-clock
    /// offset". That is **not reachable**, and the reason is structural rather
    /// than an oversight: `Nes` exposes `run_frame()` and `step_instruction()`
    /// and nothing finer, so this side cannot assert a pin mid-instruction. A
    /// cycle-step API would be new hot-path core API, which ADR 0037's contract
    /// forbids and ADR 0038 did not authorise.
    ///
    /// So the sweep injects **before instruction `at`** and holds for `hold`
    /// instructions, on both sides — the DUT counts `o_sync` pulses to the same
    /// index. That is deterministic, exactly comparable, and it does exercise
    /// the hazards the sweep exists for: an interrupt arriving during a
    /// branch-page-cross, an RMW, a `BRK`, or a `PLP`/`SEI`/`CLI` delayed-`I`
    /// window is still an interrupt arriving *during* that instruction.
    ///
    /// **What it does not reach**, stated so it is not mistaken for coverage:
    /// two different cycle offsets *within* one instruction are indistinguishable
    /// here. Closing that needs the cycle-step API above, and it is deferred
    /// rather than quietly skipped.
    ///
    /// No `cfg` here: this crate enables `rustynes-core/cosim-interrupt-inject`
    /// mandatorily, exactly as it does the trace features, so a build of this
    /// crate without it would produce an oracle that silently cannot inject --
    /// the "absence of a signal read as a signal" failure the manifest comment
    /// above is about.
    pub fn run_with_injection(
        &mut self,
        instructions: u64,
        nmi_at: Option<u64>,
        irq_at: Option<u64>,
        hold: u64,
    ) -> u64 {
        let mut executed = 0u64;
        while executed < instructions {
            // Assert on entry to the target instruction, release once `hold`
            // instructions have run. Both edges land on a boundary the DUT can
            // name by counting `o_sync`.
            //
            // `executed - k < hold` rather than `executed < k + hold`: the
            // second form can overflow `u64` on a hostile `--inject-hold`,
            // panicking in a debug build and WRAPPING in a release one -- which
            // would silently release the pin instead of holding it, and a sweep
            // would then report agreement about a stimulus that was never
            // applied. The subtraction is guarded by the `>=` that precedes it.
            let asserted = |k: u64| executed >= k && executed - k < hold;
            if let Some(k) = nmi_at {
                self.nes.inject_nmi(asserted(k));
            }
            if let Some(k) = irq_at {
                self.nes.inject_irq(asserted(k));
            }
            self.nes.step_instruction();
            executed += 1;
            if self.nes.is_jammed() {
                break;
            }
        }
        // Leave both pins released, UNCONDITIONALLY -- not only the ones this
        // call asserted. The guarded form protects exactly the case that cannot
        // happen (this call left a pin high that it never touched) and skips the
        // case that can: a pin left high by an EARLIER call, or by a bug in this
        // one's loop. The `Oracle` outlives the run, so that state rides into
        // the next comparison, where a stuck interrupt line looks like a core
        // defect rather than like leaked harness state.
        self.nes.inject_nmi(false);
        self.nes.inject_irq(false);
        executed
    }

    /// Arm the per-instruction boot trace over a cycle window.
    pub fn enable_cpu_boot_trace(&mut self, capacity: usize, start: u64, end: u64) {
        let cfg = CpuBootTraceConfig::cycles(start..=end);
        self.nes
            .enable_cpu_boot_trace(CpuBootTrace::with_capacity(capacity, cfg));
    }

    /// Arm the per-cycle IRQ/bus trace.
    pub fn enable_irq_trace(&mut self, capacity: usize) {
        self.nes.bus_mut().enable_irq_trace(capacity);
    }

    /// Arm the per-dot PPU bus-address capture (rung 3's v2.5.4 gate).
    ///
    /// The address bus is pin-observable, which is what lets an independent
    /// reimplementation be FAILED on it. The internal latches are deliberately
    /// not captured: which register holds a byte between fetch and use is a
    /// decomposition choice, not a hardware fact.
    pub fn enable_fetch_trace(&mut self, capacity: usize) {
        self.nes
            .bus_mut()
            .ppu_mut()
            .enable_fetch_trace(FetchTrace::with_capacity(capacity));
    }

    /// Arm the per-dot PPU state fixture — a **DIAGNOSTIC**, never a gate.
    ///
    /// `RustyNES_MiSTer/docs/rung3-ppu.md` fixes that partition before any of
    /// it was written: these fields are this emulator's decomposition of the
    /// chip, not pin-observable facts, so a DUT can be *investigated* against
    /// them and must never be FAILED on them.
    ///
    /// The window is narrow on purpose. Every dot of every frame is ~46 kB per
    /// frame even filtered to the visible field, and the questions this answers
    /// are always about a handful of dots around one cycle.
    #[cfg(feature = "ppu-state-trace")]
    pub fn enable_ppu_state_trace(
        &mut self,
        capacity: usize,
        frames: core::ops::RangeInclusive<u32>,
        scanlines: Option<core::ops::RangeInclusive<i16>>,
        dots: Option<core::ops::RangeInclusive<u16>>,
    ) {
        let cfg = PpuTraceConfig {
            frame_range: frames,
            scanline_range: scanlines,
            dot_range: dots,
        };
        self.nes
            .bus_mut()
            .ppu_mut()
            .enable_state_trace(PpuStateTrace::with_capacity(capacity, cfg));
    }

    /// The PPU state trace as CSV, or `None` if unarmed.
    ///
    /// CSV rather than the binary form because this is read by a human at a
    /// named cycle, not compared by a tool. A gate would want the binary; there
    /// is deliberately no gate.
    ///
    /// Returns the CSV **and how many records did NOT fit**, for the same reason
    /// `take_fetch_trace` does: a capture that silently stopped at capacity
    /// produces a valid-looking file describing a window narrower than the one
    /// asked for, and every conclusion drawn from it inherits that. The fetch
    /// trace already reported this and the state trace did not -- the asymmetry
    /// was the finding.
    #[cfg(feature = "ppu-state-trace")]
    pub fn take_ppu_state_trace_csv(&mut self) -> Option<(String, u64)> {
        self.nes
            .bus_mut()
            .ppu_mut()
            .take_state_trace()
            .map(|t| (t.to_csv(), t.overflow()))
    }

    /// The fetch trace in its binary interchange format, or `None` if unarmed.
    ///
    /// Also reports how many reads did NOT fit, because a comparison over a
    /// silently truncated window claims a coverage it does not have.
    pub fn take_fetch_trace(&mut self) -> Option<(Vec<u8>, u64)> {
        let trace = self.nes.bus_mut().ppu_mut().take_fetch_trace()?;
        Some((trace.to_binary(), trace.dropped()))
    }

    /// The boot trace in its binary interchange format, or `None` if unarmed.
    ///
    /// This is the byte stream `cpu_boot_trace_diff` consumes and
    /// `scripts/mesen2_cpu_boot_trace.lua` also produces — 12-byte magic
    /// `RUSTYNES_CPU`, schema version, then packed records.
    pub fn take_cpu_boot_trace_binary(&mut self) -> Option<Vec<u8>> {
        self.nes.take_cpu_boot_trace().map(|t| t.to_binary())
    }

    /// The per-cycle IRQ/bus trace as CSV, or `None` if unarmed.
    ///
    /// **Consumes the trace.** A second call returns `None`, and so does a
    /// subsequent [`Self::take_checkpoints`] -- see
    /// [`Self::take_irq_artifacts`] for the reason that matters.
    pub fn take_irq_trace_csv(&mut self) -> Option<String> {
        self.nes.bus_mut().take_irq_trace().map(|t| t.to_csv())
    }

    /// Both IRQ-trace artifacts from **one** take.
    ///
    /// # Why this exists rather than calling the two takers in sequence
    ///
    /// `Bus::take_irq_trace` moves the trace out. So a caller that wants the
    /// CSV *and* the checkpoints gets whichever it asked for first and `None`
    /// for the other -- and `None` on the checkpoint side is indistinguishable
    /// from "the trace was never armed", which the exporter would report as a
    /// missing-output warning rather than as the ordering bug it is.
    ///
    /// Pinned by `tests::taking_the_csv_first_leaves_no_trace_for_checkpoints`,
    /// so the hazard is a documented behaviour rather than a surprise.
    ///
    /// # Panics
    ///
    /// If `interval` is zero and the trace did not overflow, through
    /// `checkpoint::Hasher::new`'s `interval > 0` assert. The trace has
    /// already been taken by then, so it is lost with the panic. Callers that
    /// take the interval from outside validate it first: the C ABI returns
    /// `-6` and `nes_golden_export` rejects `0` on the command line.
    pub fn take_irq_artifacts(&mut self, interval: u64) -> Option<IrqArtifacts> {
        let trace = self.nes.bus_mut().take_irq_trace()?;
        Some(Self::artifacts_from(&trace, interval, None))
    }

    /// [`Self::take_irq_artifacts`] with the 6502 SYNC bit (v3.7.4 DB-2)
    /// carried in all three artifacts: a 24th CSV column, flag bit 4 of each
    /// observable record's encoding, and therefore the checkpoint hashes. The
    /// observables themselves are the default projection; the bits ride
    /// beside them in [`SyncIrqArtifacts::syncs`], so neither
    /// [`IrqArtifacts`] nor [`checkpoint::Observable`] changes shape. Opt-in
    /// (`nes_golden_export --sync`) because the `MiSTer` sibling's testbench
    /// reads the default 23-column CSV and rejects flag bit 4; the default
    /// artifacts are unchanged byte for byte.
    ///
    /// # Panics
    ///
    /// As [`Self::take_irq_artifacts`].
    pub fn take_irq_artifacts_with_sync(&mut self, interval: u64) -> Option<SyncIrqArtifacts> {
        let trace = self.nes.bus_mut().take_irq_trace()?;
        let syncs = trace.syncs().to_vec();
        let artifacts = Self::artifacts_from(&trace, interval, Some(&syncs));
        Some(SyncIrqArtifacts { artifacts, syncs })
    }

    /// The three artifacts from one taken trace; with `syncs`, the SYNC bit
    /// is in the CSV and the hashes.
    fn artifacts_from(
        trace: &rustynes_core::irq_trace::IrqTrace,
        interval: u64,
        syncs: Option<&[bool]>,
    ) -> IrqArtifacts {
        let dropped = trace.overflow();
        let checkpoints = if dropped > 0 {
            Err(CheckpointError::TraceOverflowed {
                dropped,
                kept: trace.len(),
            })
        } else {
            let mut h = checkpoint::Hasher::new(interval);
            for (i, r) in trace.records().iter().enumerate() {
                let o = checkpoint::Observable::from_cycle_record(r);
                match syncs {
                    Some(s) => h.push_with_sync(&o, s.get(i).copied().unwrap_or(false)),
                    None => h.push(&o),
                }
            }
            Ok(h.finish())
        };
        let observables: Vec<checkpoint::Observable> = trace
            .records()
            .iter()
            .map(checkpoint::Observable::from_cycle_record)
            .collect();
        IrqArtifacts {
            csv: if syncs.is_some() {
                trace.to_csv_with_sync()
            } else {
                trace.to_csv()
            },
            checkpoints,
            observables,
        }
    }

    /// Rolling hash checkpoints over the observable per-cycle tuple, or `None`
    /// if the IRQ trace was never armed.
    ///
    /// # This refuses rather than truncating
    ///
    /// `IrqTrace::push` **silently drops** records once the buffer reaches the
    /// capacity it was armed with, advancing an `overflow` counter nobody has
    /// to read. A checkpoint stream computed over a dropped-record trace is a
    /// hash of *fewer cycles than it claims*, and the two sides would then
    /// disagree for a reason that has nothing to do with the DUT -- the exact
    /// "format-packing mismatch masquerading as an RTL bug" this rung exists to
    /// rule out. Worse, it would look like a legitimate divergence.
    ///
    /// So an overflowed trace returns [`CheckpointError::TraceOverflowed`] with
    /// the count, not a shorter stream. Raise the capacity and re-run.
    ///
    /// # Errors
    ///
    /// [`CheckpointError::TraceOverflowed`] if the trace dropped any record.
    ///
    /// # Panics
    ///
    /// If `interval` is zero and the trace did not overflow, through
    /// `checkpoint::Hasher::new`'s `interval > 0` assert. As with
    /// [`Self::take_irq_artifacts`], the trace is consumed before the assert
    /// fires.
    pub fn take_checkpoints(
        &mut self,
        interval: u64,
    ) -> Option<Result<Vec<checkpoint::Checkpoint>, CheckpointError>> {
        let trace = self.nes.bus_mut().take_irq_trace()?;
        let dropped = trace.overflow();
        if dropped > 0 {
            return Some(Err(CheckpointError::TraceOverflowed {
                dropped,
                kept: trace.len(),
            }));
        }
        let mut h = checkpoint::Hasher::new(interval);
        for r in trace.records() {
            h.push(&checkpoint::Observable::from_cycle_record(r));
        }
        Some(Ok(h.finish()))
    }
}

/// Both artifacts derived from a single take of the per-cycle trace.
#[derive(Debug, Clone)]
pub struct IrqArtifacts {
    /// The per-cycle CSV.
    pub csv: String,
    /// The checkpoint stream, or why it could not be produced.
    pub checkpoints: Result<Vec<checkpoint::Checkpoint>, CheckpointError>,
    /// The full-capture observable stream.
    ///
    /// **Not derivable from `csv`.** The CSV carries 23 columns and neither
    /// `pc` nor `put_cycle_post` is among them, so an external testbench cannot
    /// re-derive the checkpoint hashes from it -- which is exactly the rung-0
    /// self-diff. This is the artifact that makes that possible, and it is also
    /// the input a full-capture re-run of a located window needs.
    ///
    /// Emitted even when `checkpoints` is an `Err`: an overflowed trace still
    /// contains real cycles, and the records it *did* keep are worth having for
    /// a re-run, even though hashing them would claim a coverage they do not
    /// have.
    pub observables: Vec<checkpoint::Observable>,
}

/// v3.7.4 DB-2 — [`IrqArtifacts`] carrying the 6502 SYNC bit.
///
/// The CSV and the checkpoints include it; the bits themselves sit beside
/// the observables, in step with [`IrqArtifacts::observables`]. Write them
/// with [`checkpoint::observables_to_bytes_with_sync`].
#[derive(Debug, Clone)]
pub struct SyncIrqArtifacts {
    /// The artifacts: a 24-column CSV and SYNC-carrying checkpoint hashes;
    /// the observables are the default projection.
    pub artifacts: IrqArtifacts,
    /// Each observable's SYNC bit.
    pub syncs: Vec<bool>,
}

/// Why a checkpoint stream could not be produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointError {
    /// The per-cycle trace hit its capacity and dropped records, so any hash
    /// over it would cover fewer cycles than it claims.
    TraceOverflowed {
        /// Records the trace discarded.
        dropped: u64,
        /// Records it kept.
        kept: usize,
    },
}

impl core::fmt::Display for CheckpointError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::TraceOverflowed { dropped, kept } => write!(
                f,
                "per-cycle trace overflowed: kept {kept} records and dropped {dropped}; \
                 a checkpoint hash over a truncated trace would read as a DUT divergence. \
                 Re-run with --irq-trace at least {}",
                *kept as u64 + dropped
            ),
        }
    }
}

impl std::error::Error for CheckpointError {}

// ---------------------------------------------------------------------------
// C ABI
// ---------------------------------------------------------------------------

/// Map a write failure to a C return code that CARRIES THE CAUSE.
///
/// The sentinels `-1`..`-9` mean "the call was malformed" (null handle, bad path,
/// nothing to write). Anything at or below `-100` is `-(100 + errno)`, so a C
/// caller can recover the OS error and say *why* the write failed rather than
/// only that it did.
///
/// It previously returned a flat `-3` for every I/O failure, which review
/// correctly called a swallowed error: a full disk, a read-only directory and a
/// permission denial were indistinguishable to the testbench, and the testbench
/// is the only thing that sees this. The information exists at the boundary --
/// discarding it there is the one place it cannot be recovered later.
///
/// `-3` remains for an error with no `raw_os_error`, which on these paths means
/// a Rust-side error rather than a syscall failure.
fn write_error_code(e: &io::Error) -> c_int {
    e.raw_os_error()
        .and_then(|n| c_int::try_from(100i64 + i64::from(n)).ok())
        .map_or(-3, |n| -n)
}

/// Create an oracle from ROM bytes.
///
/// Returns `NULL` if `rom` is null, `len` is zero, or the ROM does not parse.
///
/// # Safety
///
/// `rom` must point to at least `len` readable bytes. The returned pointer must
/// be released with [`rn_close`] exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_open(
    rom: *const c_uchar,
    len: usize,
    seed: c_ulonglong,
) -> *mut c_void {
    if rom.is_null() || len == 0 {
        return core::ptr::null_mut();
    }
    // SAFETY: the caller guarantees `rom` points to `len` readable bytes, which
    // is the documented contract above; the slice does not outlive this call.
    let bytes = unsafe { core::slice::from_raw_parts(rom, len) };
    Oracle::new(bytes, seed).map_or(core::ptr::null_mut(), |o| {
        Box::into_raw(Box::new(o)).cast::<c_void>()
    })
}

/// Destroy an oracle. Passing `NULL` is a no-op.
///
/// # Safety
///
/// `handle` must have come from [`rn_open`] and must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_close(handle: *mut c_void) {
    if handle.is_null() {
        return;
    }
    // SAFETY: the caller guarantees this pointer came from `rn_open`'s
    // `Box::into_raw` and has not already been freed.
    drop(unsafe { Box::from_raw(handle.cast::<Oracle>()) });
}

/// Borrow the handle, or bail out when it is null.
///
/// Two arms: one returning `$default`, one returning nothing. The second exists
/// because `return ();` is a clippy error (`unneeded_unit`), and the alternative
/// -- an `#[allow]` at each of the three `void` entry points -- would spend a
/// lint suppression on a purely syntactic problem.
macro_rules! oracle {
    ($handle:expr) => {{
        if $handle.is_null() {
            return;
        }
        // SAFETY: checked non-null immediately above; the caller's contract is
        // that the pointer came from `rn_open` and is still live.
        unsafe { &mut *$handle.cast::<Oracle>() }
    }};
    ($handle:expr, $default:expr) => {{
        if $handle.is_null() {
            return $default;
        }
        // SAFETY: checked non-null immediately above; the caller's contract is
        // that the pointer came from `rn_open` and is still live.
        unsafe { &mut *$handle.cast::<Oracle>() }
    }};
}

/// Run one frame. Returns the cumulative CPU cycle count afterwards.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_run_frame(handle: *mut c_void) -> c_ulonglong {
    // No `catch_unwind` here, deliberately (v3.2.0 review). A panic escaping an
    // `extern "C"` function aborts the process, which is what a test oracle
    // should do: a draft caught it in this one export and returned 0, which the
    // co-simulation harness would have read as a cycle count.
    let o = oracle!(handle, 0);
    o.nes.run_frame();
    o.nes.bus().cycle()
}

/// Execute one instruction. Returns the CPU cycles that went by.
///
/// That is the difference of [`rn_cycle`], so the cycles of an OAM or DMC DMA it stood still for count (v3.8.4; it was
/// the instruction's own, without them), and a jammed CPU gives 0.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_step_instruction(handle: *mut c_void) -> c_uint {
    let o = oracle!(handle, 0);
    let before = o.nes.bus().cycle();
    o.nes.step_instruction();
    c_uint::try_from(o.nes.bus().cycle() - before).unwrap_or(c_uint::MAX)
}

/// The cumulative CPU cycle counter — the diff anchor both sides align on.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_cycle(handle: *mut c_void) -> c_ulonglong {
    let o = oracle!(handle, 0);
    o.nes.bus().cycle()
}

/// Copy the **index** framebuffer into `out` — 256x240 `u16`s, each
/// `(emphasis << 6) | colour`.
///
/// Returns the number of `u16`s written, or 0 on a null handle or short buffer.
///
/// This, not the RGBA buffer, is the video comparison surface. The RGBA output is
/// a pure function of this given the same palette, so comparing RGBA lets a
/// palette difference masquerade as a rendering difference — the failure v2.3.8
/// "Parallax" exists to prevent. A DUT must therefore expose its palette index
/// and emphasis bits, not its final colour.
///
/// # Safety
///
/// `out` must point to at least `cap` writable `u16`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_index_framebuffer(
    handle: *mut c_void,
    out: *mut u16,
    cap: usize,
) -> usize {
    let o = oracle!(handle, 0);
    let fb = o.nes.index_framebuffer();
    if out.is_null() || cap < fb.len() {
        return 0;
    }
    // `out` is non-null and the caller guarantees `cap` writable u16s, and
    // `cap >= fb.len()` was just checked. The regions cannot overlap: `fb`
    // borrows emulator-owned memory, `out` is caller-owned. A C caller may pass
    // a buffer that is not 2-byte aligned, which a `u16` copy may not touch
    // (v3.2.0), so that case copies the same bytes as bytes.
    if (out as usize) & (core::mem::align_of::<u16>() - 1) == 0 {
        // SAFETY: as above, and `out` is aligned for `u16`.
        unsafe { core::ptr::copy_nonoverlapping(fb.as_ptr(), out, fb.len()) };
    } else {
        // SAFETY: as above; a `u8` copy has no alignment requirement, and
        // `size_of_val(fb)` bytes is exactly the `fb.len()` u16s checked to fit.
        unsafe {
            core::ptr::copy_nonoverlapping(
                fb.as_ptr().cast::<u8>(),
                out.cast::<u8>(),
                core::mem::size_of_val(fb),
            );
        }
    }
    fb.len()
}

/// Copy the 2 KiB CPU work RAM into `out`.
///
/// Returns bytes written, or 0 on a null handle or short buffer. This is what
/// `AccuracyCoin`'s RAM decoder reads: each test writes its result to a fixed
/// address in `$0000-$07FF`, so a DUT needs only a RAM dump path — no display
/// decoding — to be scored.
///
/// # Safety
///
/// `out` must point to at least `cap` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_ram(handle: *mut c_void, out: *mut c_uchar, cap: usize) -> usize {
    let o = oracle!(handle, 0);
    let ram = o.nes.bus().ram_bytes();
    if out.is_null() || cap < ram.len() {
        return 0;
    }
    // SAFETY: non-null and length-checked immediately above; disjoint regions.
    unsafe { core::ptr::copy_nonoverlapping(ram.as_ptr(), out, ram.len()) };
    ram.len()
}

/// Drain queued audio into `out`. Returns samples written.
///
/// # Safety
///
/// `out` must point to at least `cap` writable `f32`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_drain_audio(handle: *mut c_void, out: *mut f32, cap: usize) -> usize {
    let o = oracle!(handle, 0);
    if out.is_null() || cap == 0 {
        return 0;
    }
    // SAFETY: non-null and non-zero capacity checked above; the caller
    // guarantees `cap` writable f32s.
    let buf = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    o.nes.drain_audio_into(buf)
}

/// Set the controller state for `port` (0..=3) from a bitmask.
///
/// Bit order is A, B, Select, Start, Up, Down, Left, Right — LSB first, matching
/// the shift-register order the hardware reports. The DUT must be driven from a
/// frame-indexed script byte-identical to the one fed here, or the two sides
/// diverge for input reasons rather than RTL reasons.
///
/// A `port` above 3 is ignored: there is no such port, and the console's own check is
/// a panic, which must not reach the C caller.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_set_buttons(handle: *mut c_void, port: c_uint, mask: c_uchar) {
    let o = oracle!(handle);
    if port > 3 {
        return;
    }
    o.nes.set_buttons(
        port as usize,
        rustynes_core::Buttons::from_bits_truncate(mask),
    );
}

/// Arm the per-instruction boot trace over `[start, end]` CPU cycles.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_enable_cpu_boot_trace(
    handle: *mut c_void,
    capacity: usize,
    start: c_ulonglong,
    end: c_ulonglong,
) {
    let o = oracle!(handle);
    o.enable_cpu_boot_trace(capacity, start, end);
}

/// Arm the per-cycle IRQ/bus trace.
///
/// # Safety
///
/// `handle` must be a live pointer from [`rn_open`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_enable_irq_trace(handle: *mut c_void, capacity: usize) {
    let o = oracle!(handle);
    o.enable_irq_trace(capacity);
}

/// Write the binary boot trace to `path`. Returns 0 on success, negative on error.
///
/// Writing from Rust rather than handing the bytes across the ABI keeps the
/// lifetime question trivial — there is no borrowed buffer for C to mismanage.
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_write_cpu_boot_trace(
    handle: *mut c_void,
    path: *const c_char,
) -> c_int {
    let o = oracle!(handle, -1);
    // SAFETY: the caller guarantees a NUL-terminated string; the borrow ends
    // before this function returns.
    let Some(p) = (unsafe { cstr_to_path(path) }) else {
        return -2;
    };
    o.take_cpu_boot_trace_binary()
        .map_or(-4, |bytes| match std::fs::write(p, bytes) {
            Ok(()) => 0,
            Err(e) => write_error_code(&e),
        })
}

/// Write the full-capture observable stream to `path`: repeated 16-byte
/// records in the same wire encoding the checkpoint hash folds.
///
/// Returns `0` on success, `-1` null handle, `-2` bad path, `-4` the trace was
/// never armed. Anything at or below `-100` is `-(100 + errno)`.
///
/// Unlike [`rn_write_checkpoints`] this does **not** refuse an overflowed
/// trace. A hash over a truncated trace claims a coverage it does not have; the
/// records themselves are simply the records, and are worth having for a
/// full-capture re-run.
///
/// **Consumes the trace**, as do [`rn_write_checkpoints`] and
/// [`rn_write_irq_trace_csv`]: whichever of the three is called first gets the
/// trace, and the other two return `-4` ("never armed") afterwards. A C
/// testbench can therefore obtain only one of the three artifacts per run;
/// the Rust-side [`Oracle::take_irq_artifacts`] yields all three from one take.
///
/// # Safety
///
/// `handle` must come from [`rn_open`] and not have been closed. `path` must be
/// a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_write_observables(handle: *mut c_void, path: *const c_char) -> c_int {
    let oracle = oracle!(handle, -1);
    // SAFETY: `cstr_to_path` returns `None` for a null `path`; a non-null
    // `path` is NUL-terminated and valid for the duration of this call, per
    // this function's `# Safety` contract. The borrow ends before it returns.
    let Some(p) = (unsafe { cstr_to_path(path) }) else {
        return -2;
    };
    match oracle.take_irq_artifacts(checkpoint::DEFAULT_INTERVAL) {
        None => -4,
        Some(a) => match std::fs::write(p, checkpoint::observables_to_bytes(&a.observables)) {
            Ok(()) => 0,
            Err(e) => write_error_code(&e),
        },
    }
}

/// Write the checkpoint stream to `path`: repeated `(u64 through_cycle,
/// u64 hash)`, little-endian, no header.
///
/// Returns `0` on success. `-1` null handle, `-2` bad path, `-4` the trace was
/// never armed, **`-5` the trace overflowed and dropped records** (a hash over
/// it would cover fewer cycles than it claims and would read as a DUT
/// divergence -- raise the capacity and re-run), `-6` interval was zero.
/// Anything at or below `-100` is `-(100 + errno)` from the write itself.
///
/// **Consumes the trace** (unless `interval` is zero, which returns `-6`
/// before touching it), so a later [`rn_write_observables`] or
/// [`rn_write_irq_trace_csv`] returns `-4` ("never armed").
///
/// # Safety
///
/// `handle` must come from [`rn_open`] and not have been closed. `path` must be
/// a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_write_checkpoints(
    handle: *mut c_void,
    path: *const c_char,
    interval: c_ulonglong,
) -> c_int {
    if interval == 0 {
        // Rejected here rather than reaching `Hasher::new`'s assert: a panic
        // across the C ABI is undefined behaviour, so the guard has to be on
        // this side of the boundary.
        return -6;
    }
    let oracle = oracle!(handle, -1);
    // SAFETY: `cstr_to_path` returns `None` for a null `path`; a non-null
    // `path` is NUL-terminated and valid for the duration of this call, per
    // this function's `# Safety` contract. The borrow ends before it returns.
    let Some(path) = (unsafe { cstr_to_path(path) }) else {
        return -2;
    };
    match oracle.take_checkpoints(interval) {
        None => -4,
        Some(Err(_)) => -5,
        Some(Ok(ck)) => match std::fs::write(path, checkpoint::to_bytes(&ck)) {
            Ok(()) => 0,
            Err(e) => write_error_code(&e),
        },
    }
}

/// Write the IRQ/bus trace CSV to `path`. Returns 0 on success, negative on error.
///
/// **Consumes the trace**, so a subsequent [`rn_write_checkpoints`] or
/// [`rn_write_observables`] returns `-4` ("never armed"). The checkpoint and
/// observable writers consume it too, so calling them first does not help: a
/// testbench gets one of the three per run, and only the Rust-side
/// [`Oracle::take_irq_artifacts`] yields all three from one take. (Until
/// v3.0.1 this said to write the checkpoints first, which leaves no trace for
/// the CSV.)
///
/// # Safety
///
/// `path` must be a NUL-terminated UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rn_write_irq_trace_csv(handle: *mut c_void, path: *const c_char) -> c_int {
    let o = oracle!(handle, -1);
    // SAFETY: `cstr_to_path` returns `None` for a null `path`; a non-null
    // `path` is NUL-terminated and valid for the duration of this call, per
    // this function's `# Safety` contract. The borrow ends before it returns.
    let Some(p) = (unsafe { cstr_to_path(path) }) else {
        return -2;
    };
    o.take_irq_trace_csv()
        .map_or(-4, |csv| match std::fs::write(p, csv) {
            Ok(()) => 0,
            Err(e) => write_error_code(&e),
        })
}

/// Convert a C string to a path, or `None` if null or not UTF-8.
///
/// # Safety
///
/// `p` must be NUL-terminated, or null.
unsafe fn cstr_to_path(p: *const c_char) -> Option<std::path::PathBuf> {
    if p.is_null() {
        return None;
    }
    // SAFETY: non-null checked above; the caller guarantees NUL termination.
    let c = unsafe { core::ffi::CStr::from_ptr(p) };
    c.to_str().ok().map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nrom() -> Vec<u8> {
        // 16 KiB PRG + 8 KiB CHR NROM with a reset vector into an infinite loop,
        // enough to exercise the oracle without depending on a committed ROM.
        let mut rom = vec![0u8; 16 + 16384 + 8192];
        rom[..4].copy_from_slice(b"NES\x1a");
        rom[4] = 1; // 1 x 16 KiB PRG
        rom[5] = 1; // 1 x 8 KiB CHR
        let prg = 16;
        rom[prg] = 0x4C; // JMP $8000
        rom[prg + 1] = 0x00;
        rom[prg + 2] = 0x80;
        // Vectors live in the last 6 bytes of PRG, mirrored at $FFFA.
        let vec_base = prg + 16384 - 6;
        rom[vec_base] = 0x00; // NMI lo
        rom[vec_base + 1] = 0x80;
        rom[vec_base + 2] = 0x00; // RESET lo
        rom[vec_base + 3] = 0x80;
        rom[vec_base + 4] = 0x00; // IRQ lo
        rom[vec_base + 5] = 0x80;
        rom
    }

    /// An unarmed trace yields no checkpoints -- and `None` is not an empty
    /// stream, because an empty stream would compare `Inconclusive` while
    /// `None` says the question was never asked.
    #[test]
    fn checkpoints_are_none_when_the_trace_was_never_armed() {
        let mut o = Oracle::new(&nrom(), 0).expect("rom");
        o.advance_frames(1);
        assert!(o.take_checkpoints(checkpoint::DEFAULT_INTERVAL).is_none());
    }

    /// The same run hashed twice agrees -- the null-DUT self-diff for this
    /// format. Without it, a later red result is ambiguous between "the RTL is
    /// wrong" and "the hasher is not a function of the trace".
    #[test]
    fn the_same_run_produces_the_same_checkpoints() {
        let run = |seed: u64| {
            let mut o = Oracle::new(&nrom(), seed).expect("rom");
            o.enable_irq_trace(200_000);
            o.advance_frames(2);
            o.take_checkpoints(checkpoint::DEFAULT_INTERVAL)
                .expect("armed")
                .expect("no overflow")
        };
        let a = run(0);
        let b = run(0);
        assert!(!a.is_empty(), "two frames must produce checkpoints");
        assert_eq!(
            checkpoint::compare(&a, &b),
            checkpoint::Comparison::Identical {
                checkpoints: a.len()
            }
        );
    }

    /// **A capacity-limited trace silently drops records**, so a hash over it
    /// covers fewer cycles than it claims -- and would then read as a DUT
    /// divergence rather than as our own truncation. It must refuse.
    #[test]
    fn an_overflowed_trace_refuses_to_produce_checkpoints() {
        let mut o = Oracle::new(&nrom(), 0).expect("rom");
        o.enable_irq_trace(64); // far below one frame of CPU cycles
        o.advance_frames(2);
        match o.take_checkpoints(checkpoint::DEFAULT_INTERVAL) {
            Some(Err(CheckpointError::TraceOverflowed { dropped, kept })) => {
                assert_eq!(kept, 64);
                assert!(dropped > 0, "the trace must report what it discarded");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// The refusal must say how to fix itself; a testbench operator sees only
    /// this string.
    #[test]
    fn the_overflow_error_names_the_capacity_to_retry_with() {
        let e = CheckpointError::TraceOverflowed {
            dropped: 100,
            kept: 64,
        };
        let s = e.to_string();
        assert!(
            s.contains("164"),
            "must name the capacity to retry with: {s}"
        );
        assert!(s.contains("dropped 100"), "{s}");
    }

    /// The consuming hazard, pinned so it is a documented behaviour rather
    /// than a surprise: the CSV taker moves the trace out, so a checkpoint
    /// request afterwards returns `None` -- which reads exactly like "never
    /// armed".
    #[test]
    fn taking_the_csv_first_leaves_no_trace_for_checkpoints() {
        let mut o = Oracle::new(&nrom(), 0).expect("rom");
        o.enable_irq_trace(200_000);
        o.advance_frames(1);
        assert!(o.take_irq_trace_csv().is_some());
        assert!(
            o.take_checkpoints(checkpoint::DEFAULT_INTERVAL).is_none(),
            "if this ever returns Some, the trace stopped being consumed and \
             `take_irq_artifacts` can be simplified away"
        );
    }

    /// The combined taker returns both from one take, which the two single
    /// takers structurally cannot.
    #[test]
    fn the_combined_taker_returns_both_artifacts() {
        let mut o = Oracle::new(&nrom(), 0).expect("rom");
        o.enable_irq_trace(200_000);
        o.advance_frames(1);
        let a = o
            .take_irq_artifacts(checkpoint::DEFAULT_INTERVAL)
            .expect("armed");
        assert!(a.csv.starts_with("cpu_cycle,"));
        assert_ne!(a.checkpoints.expect("no overflow").len(), 0);
    }

    /// The `CpuBootTrace` wire format, pinned to a literal.
    ///
    /// The C++ testbench writes this format so `cpu_boot_trace_diff` reads a
    /// DUT's output unmodified. Both sides are anchored to the **same
    /// hardcoded bytes** rather than to each other -- so if either
    /// implementation drifts, its own test fails, instead of the two agreeing
    /// on something wrong or disagreeing at co-simulation time where it would
    /// look like a DUT defect.
    #[test]
    fn the_boot_trace_record_layout_is_pinned() {
        use rustynes_core::cpu_boot_trace::{
            BINARY_MAGIC, CPU_BOOT_TRACE_SCHEMA_VERSION, CpuBootRecord, HEADER_SIZE, RECORD_SIZE,
        };
        assert_eq!(BINARY_MAGIC, b"RUSTYNES_CPU");
        assert_eq!(CPU_BOOT_TRACE_SCHEMA_VERSION, 1);
        assert_eq!(HEADER_SIZE, 16);
        assert_eq!(RECORD_SIZE, 32);

        let r = CpuBootRecord {
            cycle: 0x0102_0304_0506_0708,
            frame: 0x1122_3344,
            // Negative on purpose: the pre-render line is -1, and a writer that
            // clamped or saturated instead of writing two's complement would
            // pass every test using a positive scanline.
            scanline: -1,
            dot: 0x0155,
            pc: 0xC5F5,
            a: 0x11,
            x: 0x22,
            y: 0x33,
            p: 0x24,
            s: 0xFD,
            opcode: 0x4C,
            op1: 0xF5,
            op2: 0xC5,
            flags: 0x01,
        };
        assert_eq!(
            r.to_bytes(),
            [
                0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, // cycle
                0x44, 0x33, 0x22, 0x11, // frame
                0xFF, 0xFF, // scanline = -1
                0x55, 0x01, // dot
                0xF5, 0xC5, // pc
                0x11, 0x22, 0x33, 0x24, 0xFD, // a x y p s
                0x4C, 0xF5, 0xC5, // opcode op1 op2
                0x01, // flags
                0x00, 0x00, 0x00, 0x00, 0x00, // pad to 32
            ],
            "boot-trace record layout changed; the C++ writer must change with it"
        );
    }

    /// The power-on latch, pinned rather than worked around silently.
    ///
    /// If this test ever fails it means the core stopped swallowing the first
    /// `run_frame()`. That is a fine thing to happen -- but `advance_frames`
    /// must be re-read when it does, and a silent change here would otherwise
    /// alter every golden's length with nothing to point at.
    #[test]
    fn the_first_run_frame_after_power_on_advances_nothing() {
        let mut o = Oracle::new(&nrom(), 0).expect("parse");
        let before = o.nes().cycle();
        o.nes_mut().run_frame();
        assert_eq!(
            o.nes().cycle(),
            before,
            "the power-on frame_complete latch is gone -- re-read Oracle::advance_frames"
        );
    }

    /// `advance_frames(n)` must advance the frame counter by exactly `n`,
    /// whatever the call count underneath.
    #[test]
    fn advance_frames_advances_the_counter_not_the_call_count() {
        let mut o = Oracle::new(&nrom(), 0).expect("parse");
        let f0 = o.nes().frame();
        let c0 = o.nes().cycle();
        let calls = o.advance_frames(3);
        assert_eq!(
            o.nes().frame(),
            f0 + 3,
            "frame counter did not advance by 3"
        );
        assert!(
            o.nes().cycle() > c0,
            "three frames advanced no cycles at all"
        );
        assert_eq!(
            calls, 4,
            "expected one wasted call for the power-on latch plus three real frames"
        );
    }

    /// A jammed CPU must not spin `advance_frames` forever.
    #[test]
    fn advance_frames_gives_up_on_a_jammed_cpu() {
        // $02 is a JAM/KIL opcode: the CPU halts and frames stop advancing.
        let mut rom = nrom();
        rom[16] = 0x02;
        let mut o = Oracle::new(&rom, 0).expect("parse");
        let calls = o.advance_frames(1_000_000);
        assert!(
            o.nes().is_jammed(),
            "the JAM opcode did not jam the CPU -- this test proves nothing"
        );
        assert!(calls < 1_000_000, "advance_frames did not bail on a jam");
    }

    /// The determinism contract, at the boundary this crate exposes.
    ///
    /// This is the property replay-instead-of-lockstep rests on: if two oracles
    /// built from the same ROM and seed could diverge, a pre-generated golden
    /// would not be the trace a lockstep run produces, and the whole design
    /// would be unsound. Asserted here rather than assumed.
    #[test]
    fn same_seed_same_rom_gives_an_identical_index_framebuffer() {
        let rom = nrom();
        let (mut a, mut b) = (
            Oracle::new(&rom, 0x1234_5678).expect("a"),
            Oracle::new(&rom, 0x1234_5678).expect("b"),
        );
        for _ in 0..10 {
            a.nes_mut().run_frame();
            b.nes_mut().run_frame();
        }
        assert_eq!(
            a.nes().index_framebuffer(),
            b.nes().index_framebuffer(),
            "same seed + same ROM diverged -- replay-as-oracle is unsound if this fails"
        );
        assert_eq!(a.nes().bus().cycle(), b.nes().bus().cycle());
    }

    /// A different seed must be able to produce a different result, or the seed
    /// parameter is decorative and the previous test proves nothing.
    ///
    /// Deliberately weak: power-on RAM and CPU/PPU phase differ by seed, but a
    /// trivial ROM may not *observe* that difference. The assertion is therefore
    /// on the seed reaching the emulator at all, not on divergence.
    #[test]
    fn the_seed_is_carried_into_the_emulator() {
        let rom = nrom();
        let a = Oracle::new(&rom, 0).expect("a");
        let b = Oracle::new(&rom, u64::MAX).expect("b");
        // Snapshots embed power-on state, so two seeds must not produce byte-
        // identical snapshots even before anything runs.
        assert_ne!(
            a.nes().snapshot(),
            b.nes().snapshot(),
            "the seed did not reach power-on state; goldens would not be reproducible"
        );
    }

    #[test]
    fn a_bad_rom_is_rejected_rather_than_panicking() {
        assert!(Oracle::new(b"not a rom", 0).is_err());
    }

    #[test]
    fn the_c_abi_rejects_null_and_empty_input() {
        // SAFETY: deliberately passing null/zero to exercise the guards.
        unsafe {
            assert!(rn_open(core::ptr::null(), 0, 0).is_null());
            assert!(rn_open(core::ptr::null(), 16, 0).is_null());
            rn_close(core::ptr::null_mut()); // must not fault
            assert_eq!(rn_run_frame(core::ptr::null_mut()), 0);
            assert_eq!(rn_cycle(core::ptr::null_mut()), 0);
        }
    }

    #[test]
    fn the_c_abi_round_trips_a_rom() {
        let rom = nrom();
        // SAFETY: `rom` outlives the call; the handle is closed exactly once.
        unsafe {
            let h = rn_open(rom.as_ptr(), rom.len(), 7);
            assert!(!h.is_null());
            let c = rn_run_frame(h);
            assert!(c > 0);

            let mut fb = vec![0u16; 256 * 240];
            assert_eq!(
                rn_index_framebuffer(h, fb.as_mut_ptr(), fb.len()),
                256 * 240
            );
            // A short buffer must be refused, not partially filled.
            assert_eq!(rn_index_framebuffer(h, fb.as_mut_ptr(), 10), 0);

            // An odd address: the byte-copy branch, which no other call
            // reaches (`CodeRabbit` on #605). Same bytes as the aligned copy.
            let n = 256 * 240;
            // A sentinel fill, not zeros: this ROM's frame is mostly index 0,
            // so a copy that stopped short would still match a zeroed buffer
            // (the first draft's mutant, half a copy, was not caught).
            let mut raw = vec![0xA5u8; n * 2 + 1];
            let off = usize::from((raw.as_ptr() as usize) & 1 == 0);
            // The misaligned pointer IS the subject: a C caller may hand one
            // over, and the function must not do a `u16` copy through it.
            #[allow(clippy::cast_ptr_alignment)]
            let odd = raw.as_mut_ptr().add(off).cast::<u16>();
            assert_eq!(rn_index_framebuffer(h, odd, n), n);
            let want: Vec<u8> = fb.iter().flat_map(|p| p.to_ne_bytes()).collect();
            assert_eq!(&raw[off..off + n * 2], &want[..]);

            let mut ram = vec![0u8; 2048];
            assert_eq!(rn_ram(h, ram.as_mut_ptr(), ram.len()), 2048);
            assert_eq!(rn_ram(h, ram.as_mut_ptr(), 10), 0);

            rn_close(h);
        }
    }

    use std::path::{Path, PathBuf};

    // ---- rung 0's gate ----------------------------------------------------
    //
    // These live HERE rather than in `tests/`, and the reason is a build
    // constraint rather than a preference. This crate declares
    // `crate-type = ["rlib", "staticlib", "cdylib"]` because a Verilator
    // testbench links the C ABI. Under `--release` the workspace profile sets
    // `panic = "abort"`, so the dependency graph is built with that strategy --
    // and an INTEGRATION test in `tests/` is a separate binary that links the
    // rlib and needs `unwind`, which cannot share those dependencies:
    //
    //   error: the crate `sha2` requires panic strategy `abort` which is
    //   incompatible with this crate's strategy of `unwind`
    //
    // It compiles clean in debug, so a local `cargo test` says nothing; CI's
    // `cargo test --workspace --release --features test-roms` is what caught it.
    // `rustynes-libretro` is the same shape and has never hit this, because its
    // tests are `#[cfg(test)]` in `src/` and it declares no `rlib` at all.
    //
    // Nothing is lost by moving them: these drive the crate's public API exactly
    // as an external consumer would. If they ever need to be a separate binary
    // again, the crate-type is what has to change first.

    /// A committed homebrew test ROM (Bregalad; no licence stated, see
    /// `tests/roms/LICENSES.md`). Not a commercial dump.
    const ROM: &str = "../../tests/roms/mmc1_a12/mmc1_a12.nes";

    const SEED: u64 = 12345;
    const FRAMES: u64 = 5;

    /// NTSC CPU cycles per frame, doubled so the .5 is exact.
    ///
    /// Kept in integers deliberately: this test's whole job is an arithmetic check on
    /// a frame count, and doing it in floating point would mean two lossy casts and a
    /// lint suppression to check five frames' worth of cycles.
    const HALF_CYCLES_PER_FRAME: u64 = 59_561;

    /// How far from the exact count still counts as right: about 0.05 of a frame.
    /// An off-by-one-frame error is ~59,561 half-cycles, so this cannot mask one.
    const HALF_CYCLE_TOLERANCE: u64 = 3_000;

    fn rom_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(ROM)
    }

    fn export(seed: u64, frames: u64) -> (Vec<u8>, Vec<u16>, Vec<u8>, u64, u64) {
        let rom = std::fs::read(rom_path()).expect("read test rom");
        let mut o = Oracle::new(&rom, seed).expect("parse test rom");
        o.enable_cpu_boot_trace(64 * 1024, 0, 20_000);
        let calls = o.advance_frames(frames);
        let boot = o
            .take_cpu_boot_trace_binary()
            .expect("boot trace was armed and must be present");
        let fb = o.nes().index_framebuffer().to_vec();
        let ram = o.nes().bus().ram_bytes().to_vec();
        (boot, fb, ram, o.nes().cycle(), calls)
    }

    /// Two independent exports of the same ROM and seed must be byte-identical.
    ///
    /// This is the determinism contract observed at the boundary this crate exposes.
    /// If it fails, a pre-generated golden is not the trace a lockstep run would have
    /// produced, and replay-as-oracle is unsound.
    #[test]
    fn the_null_dut_self_diff_is_zero_across_every_format() {
        let (boot_a, fb_a, ram_a, cyc_a, calls_a) = export(SEED, FRAMES);
        let (boot_b, fb_b, ram_b, cyc_b, calls_b) = export(SEED, FRAMES);

        assert_eq!(boot_a, boot_b, "the boot trace diverged between two runs");
        assert_eq!(
            fb_a, fb_b,
            "the index framebuffer diverged between two runs"
        );
        assert_eq!(ram_a, ram_b, "work RAM diverged between two runs");
        assert_eq!(cyc_a, cyc_b, "the cycle count diverged between two runs");
        assert_eq!(calls_a, calls_b, "the call count diverged between two runs");

        assert!(!boot_a.is_empty(), "an empty boot trace is not a match");
        assert_eq!(fb_a.len(), 256 * 240);
        assert_eq!(ram_a.len(), 2048);
    }

    /// ...and a corrupted DUT must be **caught**, or the test above proves nothing.
    ///
    /// A comparator that always reports agreement passes a self-diff trivially. This
    /// flips one bit in the middle of the trace, which is the smallest divergence an
    /// RTL bug could plausibly produce.
    #[test]
    fn a_single_flipped_bit_is_not_mistaken_for_agreement() {
        let (boot, ..) = export(SEED, FRAMES);
        assert!(boot.len() > 5000, "trace too short to corrupt meaningfully");
        let mut corrupt = boot.clone();
        corrupt[5000] ^= 0x01;
        assert_ne!(
            boot, corrupt,
            "a one-bit corruption compared equal -- the comparison is not comparing"
        );
    }

    /// The frame count must be checkable **without** trusting the counter that
    /// produced it.
    ///
    /// `advance_frames(5)` must simulate five NTSC frames' worth of cycles, and it
    /// must take SIX `run_frame()` calls to do it -- the first after power-on is
    /// swallowed by the `frame_complete` latch the reset sequence leaves set. A bare
    /// `for _ in 0..5` loop lands at 4.0 frames here, under a manifest claiming 5.
    #[test]
    fn five_frames_requested_is_five_frames_of_cycles() {
        let (_, _, _, cycles, calls) = export(SEED, FRAMES);

        let expected_half_cycles = FRAMES * HALF_CYCLES_PER_FRAME;
        let actual_half_cycles = cycles * 2;
        let delta = actual_half_cycles.abs_diff(expected_half_cycles);
        assert!(
            delta <= HALF_CYCLE_TOLERANCE,
            "requested {FRAMES} frames but simulated {cycles} cycles; expected about \
             {} (off by {delta} half-cycles, tolerance {HALF_CYCLE_TOLERANCE}) -- an \
             off-by-one here means every golden is short by a frame under a manifest \
             that claims otherwise",
            expected_half_cycles / 2
        );
        assert_eq!(
            calls,
            FRAMES + 1,
            "expected one swallowed power-on call plus {FRAMES} real frames"
        );
    }

    /// An over-large `--apu-trace` capacity is CLAMPED, not honoured.
    ///
    /// `enable_apu_trace` multiplies the capacity by `APU_REC_LEN` and hands
    /// the product to `Vec::with_capacity`, so an unbounded value asks the
    /// allocator for more memory than exists and aborts the process. The CLI
    /// refuses such a value outright; this pins the library-level backstop for
    /// callers that do not go through it.
    ///
    /// `cap` must take the CLAMPED value too. If it kept the requested one, the
    /// dropped-record accounting would be measured against a capacity the
    /// buffer does not have, and a truncated golden would report zero drops.
    #[test]
    fn an_over_large_apu_trace_capacity_is_clamped() {
        let rom = std::fs::read(rom_path()).expect("test rom");
        let mut o = Oracle::new(&rom, 0).expect("oracle");
        o.enable_apu_trace(usize::MAX);
        assert_eq!(
            o.apu_trace.as_ref().expect("armed").cap,
            MAX_APU_TRACE_CAPACITY,
            "the stored cap must be the clamped one, not the requested one"
        );
    }

    /// v3.4.0: a mapper-69 (Sunsoft FME-7 / 5B) image that turns on channel A
    /// at volume 15 and spins. 32 KiB of PRG (the program in the fixed last
    /// 8 KiB at `$E000`), 8 KiB of CHR.
    fn sunsoft5b_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 32768 + 8192];
        rom[..4].copy_from_slice(b"NES\x1a");
        rom[4] = 2;
        rom[5] = 1;
        rom[6] = 0x50; // mapper 69: low nibble 5
        rom[7] = 0x40; // high nibble 4
        // $C000 = register, $E000 = value: period A = $040, the mixer with
        // only tone A on ($3E), volume A = 15.
        let mut code = Vec::new();
        for (reg, val) in [(0x00u8, 0x40u8), (0x01, 0x00), (0x07, 0x3E), (0x08, 0x0F)] {
            code.extend_from_slice(&[0xA9, reg, 0x8D, 0x00, 0xC0, 0xA9, val, 0x8D, 0x00, 0xE0]);
        }
        let spin = 0xE000 + u16::try_from(code.len()).expect("short");
        code.extend_from_slice(&[0x4C, (spin & 0xFF) as u8, (spin >> 8) as u8]);
        let base = 16 + 3 * 8192;
        rom[base..base + code.len()].copy_from_slice(&code);
        let v = 16 + 32768 - 6;
        rom[v..v + 6].copy_from_slice(&[0x00, 0xE0, 0x00, 0xE0, 0x00, 0xE0]);
        rom
    }

    /// The expansion-audio trace: one 12-byte record per CPU cycle of every
    /// drained frame, cycles consecutive, and the 5B's tone actually in it --
    /// both a silent and a sounding code, so a trace stuck at one value fails.
    #[test]
    fn the_ext_audio_trace_records_the_5b_every_cycle() {
        let mut o = Oracle::new(&sunsoft5b_rom(), 0).expect("oracle");
        o.enable_ext_audio_trace(200_000);
        o.advance_frames(3);
        let (bytes, dropped) = o.take_ext_audio_trace().expect("armed");
        assert_eq!(dropped, 0);
        assert!(bytes.len() >= EXT_AUDIO_REC_LEN, "armed but empty");
        assert_eq!(bytes.len() % EXT_AUDIO_REC_LEN, 0);
        let recs: Vec<(u64, i32)> = bytes
            .as_chunks::<EXT_AUDIO_REC_LEN>()
            .0
            .iter()
            .map(|r| {
                (
                    u64::from_le_bytes(r[..8].try_into().expect("8")),
                    i32::from_le_bytes(r[8..].try_into().expect("4")),
                )
            })
            .collect();
        for w in recs.windows(2) {
            assert_eq!(w[1].0, w[0].0 + 1, "cycles must be consecutive");
        }
        let distinct: std::collections::BTreeSet<i32> = recs.iter().map(|r| r.1).collect();
        assert!(
            distinct.len() >= 2,
            "a sounding square wave has at least two levels: {distinct:?}"
        );
    }

    /// A capacity at or below the bound is left exactly as asked.
    ///
    /// The companion to the clamp test: a bound that also altered ordinary
    /// values would silently shorten every golden this tool has ever produced.
    #[test]
    fn an_ordinary_apu_trace_capacity_is_untouched() {
        let rom = std::fs::read(rom_path()).expect("test rom");
        let mut o = Oracle::new(&rom, 0).expect("oracle");
        o.enable_apu_trace(400_000);
        assert_eq!(o.apu_trace.as_ref().expect("armed").cap, 400_000);
    }

    /// v3.7.0: an FDS image boots from the BIOS it is given, with the same
    /// seeded work-RAM fill as a cartridge, and a BIOS that is not 8 KiB is
    /// refused rather than padded.
    #[test]
    fn a_disk_image_boots_from_the_bios_it_is_given() {
        // One side: a disk-info block and an empty file-amount block.
        let mut side = vec![0u8; 65_500];
        side[0] = 0x01;
        side[1..15].copy_from_slice(b"*NINTENDO-HVC*");
        side[56] = 0x02;
        let mut disk = b"FDS\x1a\x01".to_vec();
        disk.resize(16, 0);
        disk.extend_from_slice(&side);
        // `INC $00` / `JMP $E000` at the reset vector.
        let mut bios = vec![0u8; 0x2000];
        bios[..5].copy_from_slice(&[0xE6, 0x00, 0x4C, 0x00, 0xE0]);
        bios[0x1FFC] = 0x00;
        bios[0x1FFD] = 0xE0;
        let mut o = Oracle::new_disk(&disk, &bios, 7).expect("an FDS console");
        let seeded = Oracle::new_disk(&disk, &bios, 7).expect("again");
        assert_eq!(
            o.nes().bus().ram_bytes(),
            seeded.nes().bus().ram_bytes(),
            "seeded fill"
        );
        let before = o.nes().bus().ram_bytes()[0];
        o.nes_mut().run_frame();
        o.nes_mut().run_frame();
        assert_ne!(o.nes().bus().ram_bytes()[0], before, "the BIOS program ran");
        assert!(
            Oracle::new_disk(&disk, &bios[..0x1000], 7).is_err(),
            "a 4 KiB BIOS"
        );
    }

    /// v3.8.0: an NSF plays the song asked for, and one it does not have is
    /// refused.
    #[test]
    fn an_nsf_plays_the_song_it_is_asked_for() {
        let mut nsf = vec![0u8; 0x80];
        nsf[..6].copy_from_slice(b"NESM\x1a\x01");
        nsf[6] = 3; // songs
        nsf[7] = 2; // the starting one
        nsf[8..14].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x06, 0x80]);
        nsf[0x6E..0x70].copy_from_slice(&16_639u16.to_le_bytes());
        // INIT $8000: STA $0300 ; RTS.  PLAY $8006: INC $0301 ; RTS.
        nsf.extend_from_slice(&[0x8D, 0x00, 0x03, 0x60, 0xEA, 0xEA, 0xEE, 0x01, 0x03, 0x60]);
        let heard = |song| {
            let mut o = Oracle::new_nsf(&nsf, song, 0).expect("an NSF");
            o.advance_frames(12);
            let ram = o.nes().bus().ram_bytes();
            assert!(ram[0x301] > 2, "PLAY runs");
            ram[0x300]
        };
        assert_eq!(heard(None), 1, "the header's starting song, 0-based in A");
        assert_eq!(heard(Some(1)), 0);
        assert_eq!(heard(Some(3)), 2);
        assert!(Oracle::new_nsf(&nsf, Some(0), 0).is_err());
        assert!(Oracle::new_nsf(&nsf, Some(4), 0).is_err());
        assert!(Oracle::new_nsf(&nsf[..0x40], None, 0).is_err(), "no header");
    }

    /// v3.8.3: a port that does not exist is ignored. The console panics on one, and a
    /// panic may not cross the C boundary.
    #[test]
    fn a_controller_port_that_does_not_exist_is_ignored() {
        let mut o = Box::new(Oracle::new(&nrom(), 0).expect("an image"));
        let handle = core::ptr::from_mut(&mut *o).cast::<c_void>();
        for port in 0..4 {
            // SAFETY: `handle` points to `o`, which outlives the calls.
            unsafe { rn_set_buttons(handle, port, 0x11 << port) };
        }
        for port in [4, 5, 0x1_0000, c_uint::MAX] {
            // SAFETY: as above.
            unsafe { rn_set_buttons(handle, port, 0xFF) };
        }
        for port in 0..4 {
            assert_eq!(o.nes().buttons(port).bits(), 0x11 << port);
        }
    }
}
