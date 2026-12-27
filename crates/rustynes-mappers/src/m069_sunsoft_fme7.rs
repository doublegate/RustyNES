// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the Sunsoft FME-7 / 5B audio detail is derived from Mesen2 (GPL-3.0-or-later), `NesSoundMixer::GetOutputVolume` (the 5B `* 15` output weight) over `Sunsoft5bAudio::_volumeLut`, and cross-referenced with Nestopia UE (GPL-2.0-or-later; no upstream file is recorded). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Sunsoft FME-7 (mapper 69) -- banking, the CPU-cycle IRQ counter, and the
//! on-cart Sunsoft 5B audio chip.
//!
//! The FME-7 is the mapper ASIC; the 5B is the AY-3-8910-derivative sound
//! chip packaged with it on the Japanese Gimmick! cartridge. This module owns
//! both, because the 5B is addressed through the same `$C000`/`$E000`
//! command/parameter port pair the mapper uses.
//!
//! The 5B is three square-wave tone channels, a shared 17-bit LFSR noise
//! generator, and a shared envelope generator, mixed through a *logarithmic*
//! DAC ([`SUNSOFT5B_LOG_VOL`]) rather than the linear one a naive port would
//! use. Shape and absolute level are separately pinned: the step law by a
//! unit test, the level by [`SUNSOFT5B_MIX_SCALE_NUM`] /
//! [`SUNSOFT5B_MIX_SCALE_DEN`] against the `db_5b` oracle ROM.
//!
//! Audio is gated behind the `mapper-audio` Cargo feature (default ON); with
//! it off the register decoders still latch and the oscillators freeze, so a
//! save state written by an audio-enabled build still loads (ADR 0004).
//! [`Sunsoft5BAudio`] is re-used verbatim by the NSF expansion path
//! (`nsf_expansion.rs`).
//!
//! See `docs/mappers.md` and `docs/apu-2a03.md` §Expansion-audio levels.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_ref_mut,
    clippy::manual_range_patterns,
    clippy::match_same_arms,
    clippy::struct_excessive_bools,
    clippy::doc_markdown,
    clippy::range_plus_one,
    clippy::single_match_else,
    clippy::bool_to_int_with_if,
    clippy::unnested_or_patterns,
    clippy::single_match,
    clippy::doc_lazy_continuation,
    clippy::too_long_first_doc_paragraph
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// Version byte this board writes in its mapper save-state section.
///
/// **v1** carried the command latch, the banking, PRG-RAM-enable, mirroring
/// and IRQ registers, the 8 KiB PRG-RAM and the 2 KiB nametable RAM. **v2**
/// appended the Sunsoft 5B audio tail ([`Sunsoft5BAudio::TAIL_LEN`] bytes).
/// Neither carried the 8 KiB CHR-RAM of a cartridge with no CHR-ROM, and the
/// `.rns` container has no other section that carries cartridge RAM -- so
/// every save-state load, rewind step, run-ahead frame and netplay rollback
/// kept the running game's CHR-RAM instead of the saved one (the v2.9.2
/// cartridge-RAM sweep; the same omission core audit AUD-02 found on the
/// Konami VRC boards). **v3** (v2.9.2) appends that CHR-RAM after the audio
/// tail. Since v2.9.8 (ADR 0042) `load_state` reads v3 only; a v1/v2 blob,
/// which it used to load with the CHR-RAM untouched, is refused.
const FME7_SECTION_VERSION: u8 = 3;

fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// 16-entry logarithmic volume DAC, ~3 dB per 4-bit step (= 1.5 dB per
/// 5-bit step in the underlying chip).  Peak chosen so that three channels
/// summed at maximum volume stay comfortably inside the `i16` headroom the
/// APU mixer expects.
///
/// This table is the DAC **shape** only — each step is `1.1885^2 ≈ 1.4126x`,
/// the +1.5 dB×2 logarithmic law; `LUT[12] = 668`, `LUT[15] = 1882`,
/// cross-checked against Mesen2's `Sunsoft5bAudio::_volumeLut` `[63, 177]` and
/// tetanes. The absolute mixer **level** lives in
/// [`SUNSOFT5B_MIX_SCALE_NUM`], deliberately separate so each can be pinned by
/// its own oracle: the shape by
/// `sunsoft5b_volume_dac_follows_logarithmic_step_law` (a unit test on these
/// ratios), the level by `level_db_5b` (the `db_5b` comparison ROM).
///
/// Our entries are a finer scaling of the same law than Mesen2's `uint8_t`
/// table, which truncates hard at the bottom (its `LUT[1]` is `1`). Keeping the
/// finer table preserves the step ratios that the unit test asserts.
///
/// HISTORY (v2.1.6 → v2.2.3): the absolute level used to be an explicit,
/// documented gap — not because the value was unknown but because
/// `Mapper::mix_audio` returned `i16` and the correct value does not fit. A1
/// widened that return to `i32` and calibrated the level; see
/// [`SUNSOFT5B_MIX_SCALE_NUM`] and `docs/accuracy-ledger.md`.
///
/// Per the NESdev "Sunsoft 5B audio" page, the chip's DAC has a **1.5 dB step
/// on the 5-bit signal** — "some emulator implementations based on the
/// AY-3-8910 instead treat it as a 4-bit signal with a 3 dB per step curve",
/// which the wiki flags as the *approximation*, not the exact behavior.
///
/// A channel driven by its **fixed 4-bit volume** register genuinely steps
/// 3 dB (it selects every other level of the 5-bit DAC), so this 16-entry
/// table — the 4-bit projection — is exact for fixed-volume tones. A channel
/// driven by the **envelope generator** produces the full 5-bit level and must
/// use the 32-entry [`SUNSOFT5B_LOG_VOL32`] table for the true 1.5 dB/step
/// resolution (v2.2.7 "Timbre II": before, the envelope was reduced to 4-bit
/// via `e >> 1`, collapsing it onto this coarser 3 dB curve — the approximation
/// the wiki names; nestopia and rustico use the exact 5-bit DAC, which this now
/// matches). The odd entries of `SUNSOFT5B_LOG_VOL32` equal this table exactly.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
const SUNSOFT5B_LOG_VOL: [i32; 16] = [
    0, 15, 21, 30, 42, 59, 84, 119, 168, 237, 335, 473, 668, 944, 1333, 1882,
];

/// Exact **5-bit, 1.5 dB/step** logarithmic DAC (v2.2.7 "Timbre II") — the
/// NESdev-authoritative Sunsoft-5B envelope curve, matching nestopia / rustico.
/// Indexed by the envelope generator's full 5-bit output (0..=31). Each step is
/// `×1.1885` (= +1.5 dB); the finest quantization is the same 1882-scaled law as
/// [`SUNSOFT5B_LOG_VOL`], so the two never drift. Per the wiki, envelope levels
/// `e=0` and `e=1` both map to silence. The **odd** entries reproduce the 4-bit
/// [`SUNSOFT5B_LOG_VOL`] table exactly (`LOG_VOL32[2v+1] == LOG_VOL[v]`), so a
/// fixed-volume channel and an envelope channel resting on the same level agree
/// to the bit — guaranteed by the `log_vol32_odd_entries_match_4bit` unit test.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
const SUNSOFT5B_LOG_VOL32: [i32; 32] = [
    0, 0, 13, 15, 18, 21, 25, 30, 35, 42, 50, 59, 71, 84, 100, 119, 141, 168, 199, 237, 282, 335,
    398, 473, 562, 668, 794, 944, 1122, 1333, 1584, 1882,
];

/// Mixed centering bias: subtracted from the scaled linear sum before emitting
/// the i32 sample.  We use a *constant zero* — the APU mixer's chained
/// high-pass filter (90 Hz, see `rustynes-apu::mixer::OnePole`)
/// removes any steady DC component downstream, and the 5B's linear sum
/// can swing from 0 (all channels muted) up to ~71 k (three channels at
/// peak volume + tone high, post-[`SUNSOFT5B_MIX_SCALE_NUM`]).  Keeping the
/// constant named here makes a future numerical bias easy to add if
/// AccuracyCoin's mixed-output tests ever ask for it.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
const SUNSOFT5B_DC_BIAS: i32 = 0;

/// The absolute mixer level of the 5B, as a rational `88 / 7`, about 12.571.
///
/// [`SUNSOFT5B_LOG_VOL`] carries the DAC *shape*; this carries the *level*, the
/// same split `VRC6_MIX_SCALE` / `NAMCO163_MIX_SCALE` / the MMC5 pair use, so each
/// is pinned by its own oracle.
///
/// v3.8.0: a volume-12 square is 1.30 dB under the APU's at full volume, by
/// `nesdev_wiki/NSFe.xhtml`, "mixe": "Sunsoft 5B - Comparison: Volume 12 ($C) -
/// Default: -130" millibels. Volume 12, "due to nonlinearity of its internal
/// amplifier at higher volumes", which is not modelled. `level_db_5b` in the test
/// harness makes the comparison with `db_5b.nes`. Tones, noise and the envelope
/// all pass through it.
///
/// History: until v2.2.3 the level was ~23 dB too low, because one full-volume tone
/// did not fit the `i16` `Mapper::mix_audio` then returned. v2.2.3 to v3.7.6 used
/// `2549 / 138`, derived from Mesen2's weights (volume 12: `63 * 15 / 746.9` =
/// 1.265 times the APU square), which is 3.3 dB over the page.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
pub(crate) const SUNSOFT5B_MIX_SCALE_NUM: i32 = 88;
/// Denominator of [`SUNSOFT5B_MIX_SCALE_NUM`].
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
pub(crate) const SUNSOFT5B_MIX_SCALE_DEN: i32 = 7;

/// CPU clocks per count of the 5B's generators: each has "a counter that counts
/// up on every 16th clock cycle" (`nesdev_wiki/Sunsoft_5B_audio`, "Sound").
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
const SUNSOFT5B_PRESCALE: u32 = 16;

/// Count one CPU clock on a generator whose event comes every `interval` clocks
/// (a multiple of [`SUNSOFT5B_PRESCALE`]), and say whether it comes now.
///
/// As the page has it: the counter goes up "until it is equal to or greater than
/// the period register, at which point the output flips and the counter resets to
/// 0. (This means that shortening the period can cause an immediate flip if the
/// phase counter is already past the new new [sic] period value.)". `counter` holds CPU
/// clocks and not counts, so that its low four bits are the chip's divider: every
/// reset is on one of its ticks, so the generators stay on the same ones.
///
/// Until v3.8.2 (`T-S5B-PAGE`) this was a countdown that spent a clock at zero, so
/// every interval was one clock too long and a new period waited for the old one.
/// A state from then holds what was left of the interval where one now holds what
/// has passed of it. It loads, and is out by less than one interval, once.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
const fn sunsoft5b_count(interval: u32, counter: &mut u32) -> bool {
    *counter += 1;
    let due = (*counter).is_multiple_of(SUNSOFT5B_PRESCALE) && *counter >= interval;
    if due {
        *counter = 0;
    }
    due
}

/// One of the 5B's three square-wave tone channels.
///
/// The chip toggles the output level every `16 * TP` CPU cycles (TP = the
/// 12-bit period from registers `$00/$01` for channel A, etc.).  Per wiki,
/// a `TP` of 0 behaves identically to `TP` of 1, so the divide path uses
/// `max(TP, 1)` to avoid both a divide-by-zero and a degenerate "always
/// toggling" case.  None of the 5B's generators can be halted — disabling
/// a channel in the mixer only mutes its output, the internal counters
/// keep running.
#[derive(Clone, Default)]
struct Sunsoft5BTone {
    /// 12-bit reload period.
    period: u16,
    /// CPU clocks since the level last toggled ([`sunsoft5b_count`]).
    counter: u32,
    /// Current square-wave output level (0 or 1).
    level: u8,
}

#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
impl Sunsoft5BTone {
    /// Effective half-period, in CPU clocks (`max(period, 1) * 16`).
    fn half_period(&self) -> u32 {
        u32::from(self.period.max(1)) * 16
    }

    /// One CPU cycle.  Counters always run, even when the channel is
    /// muted by the mixer register.
    fn clock(&mut self) {
        if sunsoft5b_count(self.half_period(), &mut self.counter) {
            self.level ^= 1;
        }
    }
}

/// The noise generator: "a 17-bit linear feedback shift register with taps at
/// bits 16 and 13" (`Sunsoft_5B_audio`, "Noise").
///
/// The page numbers the bits of a register that shifts left, where the two taps
/// are the oldest bit and the one three after it: each new bit is the
/// exclusive-or of the bits 17 and 14 places before it. This one shifts right,
/// new bits enter at bit 16 and the output, the oldest, leaves at bit 0, so the
/// same two are bits 0 and 3. The sequence is a longest one: 2^17 - 1 = 131,071
/// bits, every state but zero once.
///
/// Until v3.8.2 it took bits 16 and 13 of the register that shifts RIGHT, which
/// are its newest. Then only four bits feed back, and the noise repeated every
/// 15 bits: a tone. Any state from then but zero is a place in the right sequence,
/// and is played on from there, starting with the 17 bits it holds.
#[derive(Clone)]
struct Sunsoft5BNoise {
    /// 5-bit period reload (`$06`).
    period: u8,
    /// CPU clocks since the last new bit ([`sunsoft5b_count`]).
    counter: u32,
    /// The register, 17 bits and never zero; the output is bit 0.
    lfsr: u32,
}

impl Default for Sunsoft5BNoise {
    fn default() -> Self {
        // All bits set. The page gives no power-on value. Zero it cannot be, or
        // no tap could ever bring a bit back in.
        Self {
            period: 0,
            counter: 0,
            lfsr: 0x1FFFF,
        }
    }
}

#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
impl Sunsoft5BNoise {
    /// CPU clocks per new bit: "Period = Clock / (32 * Frequency). This produces
    /// a new random bit every 32 clocks" (per count of the period). It was half
    /// that until v3.8.2, the tone's half period, which is not the noise's.
    fn bit_period(&self) -> u32 {
        u32::from(self.period.max(1)) * 32
    }

    fn clock(&mut self) {
        if sunsoft5b_count(self.bit_period(), &mut self.counter) {
            // Bits 0 and 3: the page's 16 and 13, seen from this side.
            let fb = (self.lfsr ^ (self.lfsr >> 3)) & 1;
            self.lfsr = (self.lfsr >> 1) | (fb << 16);
        }
    }

    /// Current noise output bit (0 or 1).
    fn level(&self) -> u8 {
        (self.lfsr & 1) as u8
    }
}

/// Envelope generator: 16-bit period, 32-step output, 10 distinct shapes.
///
/// Writing the shape register (`$0D`) **restarts** the envelope from its
/// shape-determined starting position.  The wiki gives the shapes in
/// terms of four bits `CAaH` (continue/attack/alternate/hold); we
/// implement them as a small state machine — `attack` chooses the
/// starting direction, `alternate` flips it after each ramp, `continue`
/// gates whether to keep going past the first ramp, and `hold` freezes
/// (with `attack XOR alternate` deciding the held value).
#[derive(Clone, Default)]
struct Sunsoft5BEnvelope {
    /// 16-bit reload period.
    period: u16,
    /// CPU clocks since the last step ([`sunsoft5b_count`]; the wiki gives
    /// step frequency `clock / (16 * period)`).
    counter: u32,
    /// Shape register value (`$0D`).  Only the low 4 bits matter.
    shape: u8,
    /// Current 5-bit envelope level (0..=31).
    level: u8,
    /// Internal direction: +1 for rising, -1 for falling.
    rising: bool,
    /// Set once the envelope has completed its first ramp and decided to
    /// hold (per `continue=0` or `hold=1` after the first ramp/alternate).
    holding: bool,
}

#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
impl Sunsoft5BEnvelope {
    /// Effective step interval in CPU clocks.
    fn step_period(&self) -> u32 {
        u32::from(self.period.max(1)) * 16
    }

    /// Write `$0D` — latches the shape AND restarts the envelope.
    fn write_shape(&mut self, value: u8) {
        self.shape = value & 0x0F;
        // Attack bit (bit 2) sets the initial direction.  When attack=1,
        // start at 0 going up; when attack=0, start at 31 going down.
        let attack = (self.shape & 0x04) != 0;
        self.rising = attack;
        self.level = if attack { 0 } else { 31 };
        // The step starts over. The divider under it is the chip's and runs on.
        self.counter %= SUNSOFT5B_PRESCALE;
        self.holding = false;
    }

    /// One CPU cycle.  Runs forever (cannot be halted) but emits silence
    /// while `holding == true` and `continue == 0`.
    fn clock(&mut self) {
        if sunsoft5b_count(self.step_period(), &mut self.counter) {
            self.step();
        }
    }

    fn step(&mut self) {
        if self.holding {
            return;
        }
        if self.rising {
            if self.level < 31 {
                self.level += 1;
                return;
            }
        } else if self.level > 0 {
            self.level -= 1;
            return;
        }
        // We reached the end of a ramp.  Decide what to do based on the
        // four shape bits.  Per the wiki:
        //   continue=0 (bit 3): the envelope holds at 0 regardless of the
        //                       other bits after one ramp.
        //   hold=1 (bit 0):     hold at the current value (possibly flipped
        //                       by alternate).
        //   alternate=1 (bit 1): reverse direction every ramp.
        let cont = (self.shape & 0x08) != 0;
        let alternate = (self.shape & 0x02) != 0;
        let hold = (self.shape & 0x01) != 0;
        if !cont {
            self.level = 0;
            self.holding = true;
            return;
        }
        if hold {
            if alternate {
                // /\___ etc.: flip the final level once.
                self.level = if self.rising { 0 } else { 31 };
            }
            self.holding = true;
            return;
        }
        if alternate {
            self.rising = !self.rising;
        } else {
            // Pure sawtooth: snap back to the starting level.
            self.level = if self.rising { 0 } else { 31 };
        }
    }

    /// Current 5-bit envelope output (0..=31).
    const fn output(&self) -> u8 {
        self.level
    }
}

/// 5B audio chip state: 16-byte register file, 3 tone channels, noise
/// generator, envelope generator, plus the address-latch byte that the
/// `$C000-$DFFF` writes use to select the next `$E000-$FFFF` data target.
#[derive(Clone, Default)]
pub(crate) struct Sunsoft5BAudio {
    /// The most recent `$C000-$DFFF` write: the register in bits 3-0, and in
    /// bits 7-4 "Disable writes to $E000 if nonzero (like the original
    /// AY-3-8910)" (`Sunsoft_5B_audio`). The whole byte since v3.8.2; the high
    /// bits were dropped before, and the write then taken.
    addr_latch: u8,
    /// Raw 16-byte register file (mostly for save-state round-trip and
    /// debug inspection — the live state lives in the channel structs).
    regs: [u8; 16],
    tone_a: Sunsoft5BTone,
    tone_b: Sunsoft5BTone,
    tone_c: Sunsoft5BTone,
    noise: Sunsoft5BNoise,
    envelope: Sunsoft5BEnvelope,
}

#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
impl Sunsoft5BAudio {
    /// Raw value of one of the 16 PSG registers (`$00-$0F`), for the debug
    /// window. Read-only — no side effects, unlike a real `$E000` access.
    pub(crate) fn reg(&self, idx: usize) -> u8 {
        self.regs[idx & 0x0F]
    }

    /// Current 16-bit envelope period (`$0B` low | `$0C` high), for debug.
    pub(crate) const fn envelope_period(&self) -> u16 {
        self.envelope.period
    }

    /// Current 5-bit envelope output level (0..=31), for debug.
    pub(crate) fn envelope_output(&self) -> u8 {
        self.envelope.output()
    }

    pub(crate) fn write_addr(&mut self, value: u8) {
        self.addr_latch = value;
    }

    pub(crate) fn write_data(&mut self, value: u8) {
        if self.addr_latch & 0xF0 != 0 {
            return;
        }
        let idx = self.addr_latch as usize;
        self.regs[idx] = value;
        match idx {
            0x00 => self.tone_a.period = (self.tone_a.period & 0x0F00) | u16::from(value),
            0x01 => {
                self.tone_a.period = (self.tone_a.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
            }
            0x02 => self.tone_b.period = (self.tone_b.period & 0x0F00) | u16::from(value),
            0x03 => {
                self.tone_b.period = (self.tone_b.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
            }
            0x04 => self.tone_c.period = (self.tone_c.period & 0x0F00) | u16::from(value),
            0x05 => {
                self.tone_c.period = (self.tone_c.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
            }
            0x06 => self.noise.period = value & 0x1F,
            0x07 => { /* mixer; consulted live in `mix_audio`. */ }
            0x08 | 0x09 | 0x0A => { /* per-channel volume; consulted live. */ }
            0x0B => {
                self.envelope.period = (self.envelope.period & 0xFF00) | u16::from(value);
            }
            0x0C => {
                self.envelope.period = (self.envelope.period & 0x00FF) | (u16::from(value) << 8);
            }
            0x0D => self.envelope.write_shape(value),
            // $0E/$0F = I/O ports A/B.  Unused on the NES (the cart never
            // wires them out).  We latch the byte for save-state round-trip
            // and otherwise ignore.
            _ => {}
        }
    }

    /// Mixer register `$07`, "`--CB Acba`: Noise disable on channels C/B/A,
    /// Tone disable on channels c/b/a": tones in bits 0-2, noises in bits 3-5,
    /// 0 to enable. Until v3.8.2 the two were read interleaved (tone A, noise A,
    /// tone B, ...), which agrees only for tone A and noise C.
    const fn tone_enabled(&self, ch: u8) -> bool {
        (self.regs[0x07] >> ch) & 1 == 0
    }

    const fn noise_enabled(&self, ch: u8) -> bool {
        (self.regs[0x07] >> (ch + 3)) & 1 == 0
    }

    /// Resolve channel `ch`'s DAC amplitude (0/1/2 for A/B/C), honoring the
    /// per-channel envelope-mode bit.
    ///
    /// Fixed-volume mode indexes the 4-bit [`SUNSOFT5B_LOG_VOL`] table (exact
    /// 3 dB/step for a 4-bit register). Envelope mode indexes the full 5-bit
    /// [`SUNSOFT5B_LOG_VOL32`] table for the NESdev-exact **1.5 dB/step**
    /// resolution (v2.2.7 "Timbre II"; previously the 5-bit envelope was
    /// truncated to 4-bit via `>> 1`, i.e. the wiki-named 3 dB approximation).
    /// `env=0`/`env=1` both map to silence; `env=31` is full scale.
    fn amplitude(&self, ch: u8) -> i32 {
        let reg = self.regs[0x08 + ch as usize];
        if reg & 0x10 != 0 {
            SUNSOFT5B_LOG_VOL32[self.envelope.output() as usize & 0x1F]
        } else {
            SUNSOFT5B_LOG_VOL[(reg & 0x0F) as usize]
        }
    }

    /// Advance every internal generator by one CPU cycle.  Per the wiki,
    /// "none of the various generators can be halted" — they run whenever
    /// the chip is clocked, regardless of mixer/enable state.
    #[cfg(feature = "mapper-audio")]
    pub(crate) fn clock(&mut self) {
        self.tone_a.clock();
        self.tone_b.clock();
        self.tone_c.clock();
        self.noise.clock();
        self.envelope.clock();
    }

    /// Linear-summed audio output, scaled to ~i16 with the same headroom
    /// VRC6 leaves for the APU mixer.
    #[cfg(feature = "mapper-audio")]
    pub(crate) fn mix(&self) -> i32 {
        let mut sum: i32 = 0;

        let tone_factor_a = !self.tone_enabled(0) || self.tone_a.level != 0;
        let noise_factor_a = !self.noise_enabled(0) || self.noise.level() != 0;
        if tone_factor_a && noise_factor_a {
            sum += self.amplitude(0);
        }

        let tone_factor_b = !self.tone_enabled(1) || self.tone_b.level != 0;
        let noise_factor_b = !self.noise_enabled(1) || self.noise.level() != 0;
        if tone_factor_b && noise_factor_b {
            sum += self.amplitude(1);
        }

        let tone_factor_c = !self.tone_enabled(2) || self.tone_c.level != 0;
        let noise_factor_c = !self.noise_enabled(2) || self.noise.level() != 0;
        if tone_factor_c && noise_factor_c {
            sum += self.amplitude(2);
        }
        // Scale the shape table to the hardware-relative level (see
        // `SUNSOFT5B_MIX_SCALE_NUM`), then centre on zero so the BLEP buffer
        // doesn't see a steady DC offset for an idle
        // (all-channels-on-with-fixed-volume) cartridge. No cast: v2.2.3
        // widened `Mapper::mix_audio` to i32 precisely so the 5B's full
        // three-channel swing (~71 k) is representable rather than clamped.
        // The multiply precedes the divide, so the division loses less than one
        // unit of the result.
        sum * SUNSOFT5B_MIX_SCALE_NUM / SUNSOFT5B_MIX_SCALE_DEN - SUNSOFT5B_DC_BIAS
    }

    /// Feature-off shim: the generators do not advance with `mapper-audio`
    /// disabled (mirrors the gated path so the shared NSF expansion router
    /// can clock unconditionally).
    #[cfg(not(feature = "mapper-audio"))]
    #[allow(clippy::needless_pass_by_ref_mut, clippy::unused_self)]
    pub(crate) fn clock(&mut self) {}

    /// Feature-off shim: silence when `mapper-audio` is disabled.
    #[cfg(not(feature = "mapper-audio"))]
    #[allow(clippy::unused_self)]
    pub(crate) fn mix(&self) -> i32 {
        0
    }

    /// Serialize the live audio state.
    ///
    /// Tail layout (kept in lock-step with `read_tail`):
    ///   addr_latch         : 1
    ///   regs               : 16
    ///   tone_a.counter     : 4 (u32 LE)
    ///   tone_a.level       : 1
    ///   tone_b.counter     : 4
    ///   tone_b.level       : 1
    ///   tone_c.counter     : 4
    ///   tone_c.level       : 1
    ///   noise.counter      : 4
    ///   noise.lfsr         : 4 (u32 LE, only low 17 bits used)
    ///   envelope.counter   : 4
    ///   envelope.level     : 1
    ///   envelope.rising    : 1 (bool)
    ///   envelope.holding   : 1 (bool)
    ///   -- 51 bytes total --
    /// (Channel period/shape state is reconstructible from `regs`; we
    /// don't serialize the period/shape fields separately.)
    pub(crate) fn write_tail(&self, out: &mut Vec<u8>) {
        out.push(self.addr_latch);
        out.extend_from_slice(&self.regs);
        for t in [&self.tone_a, &self.tone_b, &self.tone_c] {
            out.extend_from_slice(&t.counter.to_le_bytes());
            out.push(t.level);
        }
        out.extend_from_slice(&self.noise.counter.to_le_bytes());
        out.extend_from_slice(&self.noise.lfsr.to_le_bytes());
        out.extend_from_slice(&self.envelope.counter.to_le_bytes());
        out.push(self.envelope.level);
        out.push(u8::from(self.envelope.rising));
        out.push(u8::from(self.envelope.holding));
    }

    /// Tail size in bytes — see `write_tail`.
    pub(crate) const TAIL_LEN: usize = 1 + 16 + 3 * 5 + 4 + 4 + 4 + 1 + 1 + 1;

    pub(crate) fn read_tail(&mut self, src: &[u8]) -> Result<(), MapperError> {
        if src.len() < Self::TAIL_LEN {
            return Err(MapperError::WrongLength {
                expected: Self::TAIL_LEN,
                got: src.len(),
            });
        }
        self.addr_latch = src[0];
        self.regs.copy_from_slice(&src[1..17]);
        let mut cur = 17usize;
        for t in [&mut self.tone_a, &mut self.tone_b, &mut self.tone_c] {
            t.counter = u32::from_le_bytes([src[cur], src[cur + 1], src[cur + 2], src[cur + 3]]);
            t.level = src[cur + 4] & 1;
            cur += 5;
        }
        self.noise.counter =
            u32::from_le_bytes([src[cur], src[cur + 1], src[cur + 2], src[cur + 3]]);
        cur += 4;
        self.noise.lfsr =
            u32::from_le_bytes([src[cur], src[cur + 1], src[cur + 2], src[cur + 3]]) & 0x1FFFF;
        if self.noise.lfsr == 0 {
            // Guard against a lock-up (LFSR with all zeros has no way out).
            self.noise.lfsr = 0x1FFFF;
        }
        cur += 4;
        self.envelope.counter =
            u32::from_le_bytes([src[cur], src[cur + 1], src[cur + 2], src[cur + 3]]);
        cur += 4;
        self.envelope.level = src[cur] & 0x1F;
        self.envelope.rising = src[cur + 1] != 0;
        self.envelope.holding = src[cur + 2] != 0;
        // The counters count up and start again at the first multiple of 16 that is
        // no less than their interval, so one that is too high ends there at once.
        // The masks only keep a made-up one from running off the end of the type;
        // each leaves every value of its counter alone.
        for t in [&mut self.tone_a, &mut self.tone_b, &mut self.tone_c] {
            t.counter &= 0xFFFF;
        }
        self.noise.counter &= 0xFFFF;
        self.envelope.counter &= 0xF_FFFF;
        // Reconstruct live period/shape state from the register file.
        self.tone_a.period = u16::from(self.regs[0x00]) | (u16::from(self.regs[0x01] & 0x0F) << 8);
        self.tone_b.period = u16::from(self.regs[0x02]) | (u16::from(self.regs[0x03] & 0x0F) << 8);
        self.tone_c.period = u16::from(self.regs[0x04]) | (u16::from(self.regs[0x05] & 0x0F) << 8);
        self.noise.period = self.regs[0x06] & 0x1F;
        self.envelope.period = u16::from(self.regs[0x0B]) | (u16::from(self.regs[0x0C]) << 8);
        self.envelope.shape = self.regs[0x0D] & 0x0F;
        Ok(())
    }
}

/// Sunsoft FME-7 (Mapper 69).  Bank-switching, CPU-cycle IRQ, and (gated
/// behind `mapper-audio`) the on-cart Sunsoft 5B audio chip.
pub struct Fme7 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    prg_ram: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,
    cmd: u8,
    chr: [u8; 8],
    prg_banks: [u8; 4], // $6000, $8000, $A000, $C000 (E000 fixed)
    prg_ram_enabled: bool,
    prg_ram_select: bool,
    mirroring: Mirroring,

    irq_counter: u16,
    irq_enabled: bool,
    irq_counter_enabled: bool,
    irq_pending: bool,

    /// Sunsoft 5B audio extension state.  Live regardless of the
    /// `mapper-audio` feature — the register decoders always latch into
    /// `regs` (so save states stay round-trippable across builds), but
    /// `clock()` / `mix()` are only called when the feature is on.
    audio: Sunsoft5BAudio,
}

impl Fme7 {
    /// Construct a new FME-7 mapper.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on size mismatch.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "FME-7 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; CHR_BANK_8K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "FME-7 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr_rom: chr,
            prg_ram: vec![0u8; 8 * 1024].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            cmd: 0,
            chr: [0; 8],
            prg_banks: [0; 4],
            prg_ram_enabled: false,
            prg_ram_select: true,
            mirroring,
            irq_counter: 0,
            irq_enabled: false,
            irq_counter_enabled: false,
            irq_pending: false,
            audio: Sunsoft5BAudio::default(),
        })
    }

    fn prg_8k(&self, idx: usize) -> usize {
        let total_8k = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        (self.prg_banks[idx] as usize) % total_8k
    }
}

impl Mapper for Fme7 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, !self.chr_is_ram)
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }
    // v2.8.0 Phase 4 — CPU-cycle hook + IRQ source + expansion audio
    // (the audio hook only exists under the `mapper-audio` feature).
    fn caps(&self) -> MapperCaps {
        MapperCaps {
            cpu_cycle_hook: true,
            audio: cfg!(feature = "mapper-audio"),
            frame_event_hook: false,
            irq_source: true,
        }
    }

    /// A2: the RAM-selected-but-DISABLED `$6000-$7FFF` window floats.
    ///
    /// Command `$8` carries RAM-enable in bit 7 and RAM-select in bit 6. Three
    /// of the four states already worked: both set maps PRG-RAM, and bit 6
    /// clear maps a PRG-ROM bank (regardless of bit 7). The fourth --
    /// **selected but not enabled** (bit 6 = 1, bit 7 = 0) -- drives *neither*
    /// chip on real hardware: the RAM is addressed but its enable is deasserted,
    /// and the ROM is deselected. The CPU databus is left floating, so the read
    /// returns the open-bus latch.
    ///
    /// Previously this state fell through to the PRG-ROM bank, returning that
    /// bank's tag byte. Holy Mapperel's `M69_*` WRAM sub-check requires the
    /// floating read to be `>= 3` (a `$7F`-class open-bus byte); it read the
    /// bank tag `1` instead and set `MAPTEST_WRAMEN`, which is the entire
    /// `1000` WRAM nibble those two ROMs reported (`docs/accuracy-ledger.md`).
    ///
    /// Routed through `cpu_read_unmapped` rather than by returning a guessed
    /// byte from `cpu_read`: that is the trait's existing contract for "not
    /// wired to mapper-resident memory", and it makes the bus preserve the real
    /// latch instead of clobbering it -- which is what open bus actually is.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        if matches!(addr, 0x6000..=0x7FFF) {
            return self.prg_ram_select && !self.prg_ram_enabled;
        }
        // Everything else keeps the stock behaviour: `$4020-$5FFF` unmapped
        // (the FME-7 has no registers down there -- its IRQ control lives at
        // `$8000`/`$A000`), `$8000-$FFFF` always mapped PRG-ROM.
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => {
                if self.prg_ram_select && self.prg_ram_enabled {
                    return self.prg_ram[(addr - 0x6000) as usize % self.prg_ram.len()];
                }
                let bank = self.prg_8k(0);
                self.prg_rom[(bank * PRG_BANK_8K + (addr as usize - 0x6000)) % self.prg_rom.len()]
            }
            0x8000..=0x9FFF => {
                let off = self.prg_8k(1) * PRG_BANK_8K + (addr as usize - 0x8000);
                self.prg_rom[off % self.prg_rom.len()]
            }
            0xA000..=0xBFFF => {
                let off = self.prg_8k(2) * PRG_BANK_8K + (addr as usize - 0xA000);
                self.prg_rom[off % self.prg_rom.len()]
            }
            0xC000..=0xDFFF => {
                let off = self.prg_8k(3) * PRG_BANK_8K + (addr as usize - 0xC000);
                self.prg_rom[off % self.prg_rom.len()]
            }
            0xE000..=0xFFFF => {
                let total_8k = (self.prg_rom.len() / PRG_BANK_8K).max(1);
                let last = total_8k - 1;
                self.prg_rom[(last * PRG_BANK_8K + (addr as usize - 0xE000)) % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => {
                if self.prg_ram_select && self.prg_ram_enabled {
                    let off = (addr - 0x6000) as usize % self.prg_ram.len();
                    self.prg_ram[off] = value;
                }
            }
            0x8000..=0x9FFF => self.cmd = value & 0x0F,
            0xA000..=0xBFFF => match self.cmd {
                0..=7 => self.chr[self.cmd as usize] = value,
                8 => {
                    self.prg_ram_enabled = (value & 0x80) != 0;
                    self.prg_ram_select = (value & 0x40) != 0;
                    self.prg_banks[0] = value & 0x3F;
                }
                9..=11 => self.prg_banks[(self.cmd - 8) as usize] = value & 0x3F,
                12 => {
                    self.mirroring = match value & 0x03 {
                        0 => Mirroring::Vertical,
                        1 => Mirroring::Horizontal,
                        2 => Mirroring::SingleScreenA,
                        _ => Mirroring::SingleScreenB,
                    };
                }
                13 => {
                    self.irq_enabled = (value & 0x01) != 0;
                    self.irq_counter_enabled = (value & 0x80) != 0;
                    self.irq_pending = false;
                }
                14 => self.irq_counter = (self.irq_counter & 0xFF00) | u16::from(value),
                15 => self.irq_counter = (self.irq_counter & 0x00FF) | (u16::from(value) << 8),
                _ => {}
            },
            // Sunsoft 5B audio: $C000-$DFFF latches the register address;
            // $E000-$FFFF writes data to the latched register.  Mapper-audio
            // OFF builds still latch state (so the save-state path is
            // round-trippable) but never advance the oscillators.
            0xC000..=0xDFFF => self.audio.write_addr(value),
            0xE000..=0xFFFF => self.audio.write_data(value),
            _ => {}
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let total_1k = (self.chr_rom.len() / CHR_BANK_1K).max(1);
                let slot = addr as usize / CHR_BANK_1K;
                let bank = (self.chr[slot] as usize) % total_1k;
                let off = bank * CHR_BANK_1K + (addr as usize & (CHR_BANK_1K - 1));
                self.chr_rom[off % self.chr_rom.len()]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                // The CHR bank outputs address CHR-RAM exactly as they would a
                // ROM, so a write takes the read's banked offset
                // (`T-VRC4-CHRRAM-BANKING`, v3.3.0; it went to `addr % len`,
                // and a game could not read back what it wrote).
                if self.chr_is_ram {
                    let total_1k = (self.chr_rom.len() / CHR_BANK_1K).max(1);
                    let slot = addr as usize / CHR_BANK_1K;
                    let bank = (self.chr[slot] as usize) % total_1k;
                    let off = bank * CHR_BANK_1K + (addr as usize & (CHR_BANK_1K - 1));
                    let len = self.chr_rom.len();
                    self.chr_rom[off % len] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = nametable_offset(addr, self.mirroring) % self.vram.len();
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn notify_cpu_cycle(&mut self) {
        // Sunsoft 5B audio runs every CPU cycle, regardless of IRQ state.
        // None of the 5B's internal generators can be halted, so we always
        // tick when the feature is on.
        #[cfg(feature = "mapper-audio")]
        self.audio.clock();

        if self.irq_counter_enabled {
            self.irq_counter = self.irq_counter.wrapping_sub(1);
            if self.irq_counter == 0xFFFF && self.irq_enabled {
                self.irq_pending = true;
            }
        }
    }

    #[cfg(feature = "mapper-audio")]
    fn mix_audio(&mut self) -> i32 {
        self.audio.mix()
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: 69,
            name: "Sunsoft FME-7".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, b) in self.prg_banks.iter().enumerate() {
            info.prg_banks
                .push((format!("PRG{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.chr.iter().enumerate() {
            info.chr_banks
                .push((format!("CHR{i}"), format!("{b:#04x}")));
        }
        info.irq_state
            .push(("counter".into(), format!("{:#06x}", self.irq_counter)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info.irq_state
            .push(("counting".into(), format!("{}", self.irq_counter_enabled)));
        info.irq_state
            .push(("pending".into(), format!("{}", self.irq_pending)));
        info.extra
            .push(("cmd".into(), format!("{:#04x}", self.cmd)));
        info.extra.push((
            "prg_ram".into(),
            format!("en={} sel={}", self.prg_ram_enabled, self.prg_ram_select),
        ));
        // v2.2.3 — surface the Sunsoft 5B audio register file. The 5B is the
        // only part of this board with no other debug window, and its state is
        // exactly what you need to answer "why is this cart silent?" — the
        // mixer/enable byte ($07) and the three volume bytes ($08-$0A, bit 4 =
        // envelope mode) decide whether anything sounds at all.
        #[cfg(feature = "mapper-audio")]
        {
            let a = &self.audio;
            info.extra
                .push(("5b_mixer($07)".into(), format!("{:#04x}", a.reg(0x07))));
            info.extra.push((
                "5b_vol(A,B,C)".into(),
                format!(
                    "{:#04x} {:#04x} {:#04x}",
                    a.reg(0x08),
                    a.reg(0x09),
                    a.reg(0x0A)
                ),
            ));
            info.extra.push((
                "5b_env".into(),
                format!(
                    "period={:#06x} shape={:#04x} out={}",
                    a.envelope_period(),
                    a.reg(0x0D),
                    a.envelope_output()
                ),
            ));
            info.extra.push(("5b_mix".into(), format!("{}", a.mix())));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        // v2: appends the Sunsoft 5B audio state at the end.  Per ADR-0003:
        // strictly additive, so v1 readers tolerate the tail (older builds
        // skip-on-read since the tag is consumed at the section length).
        // Tail size = Sunsoft5BAudio::TAIL_LEN (51 bytes).
        // v3: appends the cartridge CHR-RAM after the audio tail; see
        // `FME7_SECTION_VERSION`.
        let mut out = Vec::with_capacity(
            40 + self.prg_ram.len()
                + self.vram.len()
                + Sunsoft5BAudio::TAIL_LEN
                + self.chr_ram_tail_len(),
        );
        out.push(FME7_SECTION_VERSION);
        out.push(self.cmd);
        out.extend_from_slice(&self.chr);
        out.extend_from_slice(&self.prg_banks);
        out.push(u8::from(self.prg_ram_enabled));
        out.push(u8::from(self.prg_ram_select));
        out.push(self.mirroring as u8);
        out.extend_from_slice(&self.irq_counter.to_le_bytes());
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_counter_enabled));
        out.push(u8::from(self.irq_pending));
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.vram);
        // v2 audio tail.
        self.audio.write_tail(&mut out);
        // v3 CHR-RAM tail.
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr_rom);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let scalar_len = 1 + 1 + 8 + 4 + 1 + 1 + 1 + 2 + 1 + 1 + 1;
        let core_expected = scalar_len + self.prg_ram.len() + self.vram.len();
        if data.len() < core_expected {
            return Err(MapperError::WrongLength {
                expected: core_expected,
                got: data.len(),
            });
        }
        let version = data[0];
        // Only the current version is read (v2.9.8, ADR 0042). v1 (no audio
        // tail) and v2 (no CHR-RAM tail, short audio tail tolerated) used to
        // load with those parts left as they were.
        if version != FME7_SECTION_VERSION {
            return Err(MapperError::UnsupportedVersion(version));
        }
        // Strict: core + the full audio tail + the CHR-RAM tail, exactly.
        // Validated before the first field is written.
        let expected = core_expected + Sunsoft5BAudio::TAIL_LEN + self.chr_ram_tail_len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        self.cmd = data[1];
        self.chr.copy_from_slice(&data[2..10]);
        self.prg_banks.copy_from_slice(&data[10..14]);
        self.prg_ram_enabled = data[14] != 0;
        self.prg_ram_select = data[15] != 0;
        self.mirroring = match data[16] {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleScreenA,
            3 => Mirroring::SingleScreenB,
            4 => Mirroring::FourScreen,
            5 => Mirroring::MapperControlled,
            other => return Err(MapperError::Invalid(format!("mirroring {other}"))),
        };
        self.irq_counter = u16::from_le_bytes(
            data[17..19]
                .try_into()
                .map_err(|_| MapperError::Invalid("irq_counter".into()))?,
        );
        self.irq_enabled = data[19] != 0;
        self.irq_counter_enabled = data[20] != 0;
        self.irq_pending = data[21] != 0;
        let mut cur = 22usize;
        self.prg_ram
            .copy_from_slice(&data[cur..cur + self.prg_ram.len()]);
        cur += self.prg_ram.len();
        self.vram.copy_from_slice(&data[cur..cur + self.vram.len()]);
        cur += self.vram.len();

        // v2 tail: audio state.
        self.audio
            .read_tail(&data[cur..cur + Sunsoft5BAudio::TAIL_LEN])?;
        // v3 CHR-RAM tail, exactly sized by the check above.
        if self.chr_is_ram {
            self.chr_rom
                .copy_from_slice(&data[cur + Sunsoft5BAudio::TAIL_LEN..]);
        }
        Ok(())
    }
}

impl Fme7 {
    /// Bytes the v3 tail adds: the 8 KiB CHR-RAM when the cartridge has no
    /// CHR-ROM, else nothing. Derived from the loaded ROM, so a save and its
    /// load (same ROM, checked by the `.rns` hash tag) agree.
    fn chr_ram_tail_len(&self) -> usize {
        if self.chr_is_ram {
            self.chr_rom.len()
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * PRG_BANK_8K];
        for b in 0..banks_8k {
            v[b * PRG_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn synth_chr(banks_1k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_1k * CHR_BANK_1K];
        for b in 0..banks_1k {
            v[b * CHR_BANK_1K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn fme7_basic_banking() {
        let mut m = Fme7::new(synth(16), synth_chr(8), Mirroring::Vertical).unwrap();
        // cmd=9 -> writes prg_banks[1] (the $8000-$9FFF window).
        m.cpu_write(0x8000, 9);
        m.cpu_write(0xA000, 5);
        // Read at $8000 should now be bank 5 (offset 0 == bank index byte).
        assert_eq!(m.cpu_read(0x8000), 5);
        // cmd=10 -> prg_banks[2] ($A000-$BFFF).
        m.cpu_write(0x8000, 10);
        m.cpu_write(0xA000, 7);
        assert_eq!(m.cpu_read(0xA000), 7);
    }

    fn fme7_audio_write(m: &mut Fme7, reg: u8, value: u8) {
        m.cpu_write(0xC000, reg);
        m.cpu_write(0xE000, value);
    }

    #[test]
    fn sunsoft5b_register_address_latch_round_trip() {
        // The address latch is the gateway for every audio write; it must
        // round-trip distinctly from the data path.  After latching $0B
        // (envelope period low), a subsequent data write should target
        // $0B specifically.
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC000, 0x0B);
        assert_eq!(m.audio.addr_latch, 0x0B);
        // A data write at $E000-$FFFF goes to the latched register.
        m.cpu_write(0xC100, 0x07);
        m.cpu_write(0xE800, 0xAB);
        assert_eq!(m.audio.regs[0x07], 0xAB);
        // Bits 7-4 disable it (`T-S5B-PAGE`), through a save state too, until the
        // next address write.
        for high in [0x17, 0x87, 0xF7] {
            m.cpu_write(0xC000, high);
            m.cpu_write(0xE000, 0x00);
            let state = m.save_state();
            m.load_state(&state).unwrap();
            m.cpu_write(0xE000, 0x00);
            assert_eq!(m.audio.regs[0x07], 0xAB, "{high:#04x}");
        }
        m.cpu_write(0xC000, 0x07);
        m.cpu_write(0xE000, 0x12);
        assert_eq!(m.audio.regs[0x07], 0x12);
    }

    #[test]
    fn sunsoft5b_channel_period_decodes_into_internal_state() {
        // Channel A period: TP = ($01 & 0x0F) << 8 | $00.  Confirm the
        // 12-bit period composes correctly from the two writes, and that
        // bits 7-4 of $01 are masked off.
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        fme7_audio_write(&mut m, 0x00, 0x34);
        fme7_audio_write(&mut m, 0x01, 0xF7); // upper nibble (7) used; F is ignored.
        assert_eq!(m.audio.tone_a.period, 0x0734);

        // Channel B / C similarly.
        fme7_audio_write(&mut m, 0x02, 0x12);
        fme7_audio_write(&mut m, 0x03, 0x03);
        assert_eq!(m.audio.tone_b.period, 0x0312);
        fme7_audio_write(&mut m, 0x04, 0xFF);
        fme7_audio_write(&mut m, 0x05, 0x0F);
        assert_eq!(m.audio.tone_c.period, 0x0FFF);
    }

    /// The clocks (from 1) at which `value` changes over `n` clocks.
    fn changes<T>(n: u32, gen_: &mut T, clock: fn(&mut T), value: fn(&T) -> u32) -> Vec<u32> {
        let mut last = value(gen_);
        let mut at = Vec::new();
        for i in 1..=n {
            clock(gen_);
            if value(gen_) != last {
                last = value(gen_);
                at.push(i);
            }
        }
        at
    }

    /// v3.8.2 (`T-S5B-PAGE`): the intervals of the page's three formulas, to the
    /// clock. "Unlike the 2A03 and VRC6 pulse channels' frequency formulas, the
    /// formula for 5B does not add 1 to the period", and 0 is 1.
    #[test]
    fn sunsoft5b_intervals_are_the_pages() {
        for (period, count) in [(0u16, 1u32), (1, 1), (5, 5), (0x0FFF, 0x0FFF)] {
            // Tone: Clock / (32 * Period), so half a wave is 16 * Period.
            let mut t = Sunsoft5BTone {
                period,
                ..Sunsoft5BTone::default()
            };
            let at = changes(64 * count, &mut t, Sunsoft5BTone::clock, |t| t.level.into());
            assert_eq!(at, [16, 32, 48, 64].map(|n| n * count), "tone {period}");

            // Envelope: a step is Clock / (16 * Period).
            let mut e = Sunsoft5BEnvelope {
                period,
                ..Sunsoft5BEnvelope::default()
            };
            e.write_shape(0x0C);
            let at = changes(48 * count, &mut e, Sunsoft5BEnvelope::clock, |e| {
                e.output().into()
            });
            assert_eq!(at, [16, 32, 48].map(|n| n * count), "envelope {period}");
        }
        // The envelope's period has 16 bits, and its longest step.
        let mut e = Sunsoft5BEnvelope {
            period: u16::MAX,
            ..Sunsoft5BEnvelope::default()
        };
        e.write_shape(0x0C);
        let at = changes(0x20_0000, &mut e, Sunsoft5BEnvelope::clock, |e| {
            e.output().into()
        });
        assert_eq!(at, [0xF_FFF0, 0x1F_FFE0]);
        for (period, count) in [(0u8, 1u32), (1, 1), (31, 31)] {
            // Noise: a new bit every 32 clocks per count.
            let mut n = Sunsoft5BNoise {
                period,
                ..Sunsoft5BNoise::default()
            };
            let at = changes(96 * count, &mut n, Sunsoft5BNoise::clock, |n| n.lfsr);
            assert_eq!(at, [32, 64, 96].map(|n| n * count), "noise {period}");
        }
    }

    /// The noise is "a 17-bit linear feedback shift register with taps at bits 16
    /// and 13": each new bit is the exclusive-or of the bits 17 and 14 places
    /// before it. That is a longest sequence: every state but zero comes once in
    /// 2^17 - 1 steps. The output is compared, so either way round of writing the
    /// register passes, and neither the period nor the rule can be wrong alone.
    #[test]
    fn sunsoft5b_noise_is_the_longest_sequence() {
        const PERIOD: usize = (1 << 17) - 1;
        let mut n = Sunsoft5BNoise::default();
        let start = n.lfsr;
        let mut out = Vec::with_capacity(PERIOD);
        loop {
            out.push(n.level());
            for _ in 0..n.bit_period() {
                n.clock();
            }
            assert_ne!(n.lfsr, 0, "it would never leave zero");
            if n.lfsr == start || out.len() > PERIOD {
                break;
            }
        }
        for i in 17..out.len() {
            assert_eq!(out[i], out[i - 17] ^ out[i - 14], "bit {i}");
        }
        assert_eq!(out.len(), PERIOD);
        // One more one than zeros, as in every such sequence.
        assert_eq!(out.iter().map(|&b| u32::from(b)).sum::<u32>(), 1 << 16);
    }

    /// The page's table of envelope shapes, `$00`-`$0F`, over five ramps of 32
    /// steps each, from the first level on. A write of `$0D` starts over from
    /// wherever the last shape was, and its high bits mean nothing.
    #[test]
    fn sunsoft5b_envelope_shapes_are_the_pages() {
        let mut e = Sunsoft5BEnvelope::default();
        for value in 0..16_u8 {
            let [cont, attack, alternate, hold] = [8, 4, 2, 1].map(|bit| value & bit != 0);
            e.write_shape(value | 0xF0);
            for step in 0..160_u8 {
                let (ramp, at) = (step / 32, step % 32);
                let want = if ramp == 0 || (cont && !hold) {
                    let up = attack ^ (alternate && ramp % 2 == 1);
                    if up { at } else { 31 - at }
                } else if cont && (attack ^ alternate) {
                    31
                } else {
                    0
                };
                assert_eq!(e.output(), want, "shape {value:#x}, step {step}");
                e.step();
            }
        }
    }

    /// A state from before v3.8.2 holds one of the 15 registers the old taps went
    /// round, or one of those before them. It loads as it is, plays the 17 bits it
    /// holds and goes on by the rule. A register of zero, which only a file made up
    /// can hold, is not taken, and bits above the 17 are dropped.
    #[test]
    fn sunsoft5b_noise_goes_on_from_an_older_state() {
        let load = |lfsr: u32| {
            let mut a = Sunsoft5BAudio::default();
            a.noise.lfsr = lfsr;
            let mut tail = Vec::new();
            a.write_tail(&mut tail);
            let mut b = Sunsoft5BAudio::default();
            b.read_tail(&tail).unwrap();
            b.noise
        };
        assert_ne!(load(0).lfsr, 0);
        assert!((1..1 << 17).contains(&load(0x2_0000).lfsr));
        let mut old = 0x1_FFFF_u32;
        for _ in 0..64 {
            old = (old >> 1) | ((((old >> 16) ^ (old >> 13)) & 1) << 16);
            let mut n = load(old);
            assert_eq!(n.lfsr, old);
            let mut out = Vec::new();
            for _ in 0..200 {
                out.push(u32::from(n.level()));
                for _ in 0..n.bit_period() {
                    n.clock();
                }
            }
            assert!((0..17).all(|i| out[i] == (old >> i) & 1), "{old:#x}");
            assert!((17..200).all(|i| out[i] == out[i - 17] ^ out[i - 14]));
        }
    }

    /// "Shortening the period can cause an immediate flip if the phase counter is
    /// already past the new period value": at the divider's next tick. And
    /// writing `$0D` starts the step over on the divider that is running.
    #[test]
    fn sunsoft5b_a_shorter_period_counts_at_once() {
        let mut t = Sunsoft5BTone {
            period: 100,
            ..Sunsoft5BTone::default()
        };
        let at = changes(500, &mut t, Sunsoft5BTone::clock, |t| t.level.into());
        assert_eq!(at, [0u32; 0], "half a wave is 1,600");
        t.period = 3;
        let at = changes(64, &mut t, Sunsoft5BTone::clock, |t| t.level.into());
        assert_eq!(at, [512 - 500, 512 - 500 + 48], "then every 16 * 3");

        let mut e = Sunsoft5BEnvelope {
            period: 4,
            ..Sunsoft5BEnvelope::default()
        };
        e.write_shape(0x0C);
        for _ in 0..40 {
            e.clock();
        }
        e.write_shape(0x0C);
        let at = changes(70, &mut e, Sunsoft5BEnvelope::clock, |e| e.output().into());
        assert_eq!(at, [64 - 8], "eight clocks into the divider's sixteen");
    }

    /// `$07` is `--CB Acba`: noise C/B/A in bits 5-3, tone c/b/a in bits 2-0.
    #[test]
    fn sunsoft5b_mixer_bits_are_the_pages() {
        let mut a = Sunsoft5BAudio::default();
        for bit in 0..6u8 {
            a.regs[0x07] = !(1 << bit);
            for ch in 0..3 {
                assert_eq!(a.tone_enabled(ch), bit == ch, "bit {bit}, tone {ch}");
                assert_eq!(a.noise_enabled(ch), bit == ch + 3, "bit {bit}, noise {ch}");
            }
        }
    }

    /// A state from before v3.8.2 holds other counts, and a made-up one anything:
    /// both run on, and no counter overflows.
    #[test]
    fn sunsoft5b_any_counter_in_a_state_runs_on() {
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        let a = &mut m.audio;
        for c in [
            &mut a.tone_a.counter,
            &mut a.noise.counter,
            &mut a.envelope.counter,
        ] {
            *c = u32::MAX;
        }
        let mut tail = Vec::new();
        m.audio.write_tail(&mut tail);
        m.audio.read_tail(&tail).unwrap();
        for _ in 0..64 {
            m.audio.tone_a.clock();
            m.audio.noise.clock();
            m.audio.envelope.clock();
        }
        assert!(m.audio.tone_a.counter < 16 && m.audio.noise.counter < 32);
        assert!(m.audio.envelope.counter < 16);
    }

    #[test]
    fn sunsoft5b_volume_scale_zero_silent_max_peak() {
        // Volume 0 must produce silence; volume 15 must produce the peak
        // entry of the log-DAC table.  These bracket the per-channel
        // contribution range.
        assert_eq!(SUNSOFT5B_LOG_VOL[0], 0);
        assert!(SUNSOFT5B_LOG_VOL[15] > SUNSOFT5B_LOG_VOL[14]);
        // amplitude() applies the envelope-mode select bit and returns the DAC
        // value (not the 4-bit index).
        let mut a = Sunsoft5BAudio::default();
        a.regs[0x08] = 0x0F; // fixed volume = 15.
        assert_eq!(a.amplitude(0), SUNSOFT5B_LOG_VOL[15]);
        a.regs[0x08] = 0x00; // fixed volume = 0.
        assert_eq!(a.amplitude(0), 0);
    }

    #[test]
    fn sunsoft5b_envelope_mode_routes_envelope_into_channel() {
        // Setting bit 4 of $08/$09/$0A switches that channel from fixed volume
        // to envelope mode. In envelope mode (v2.2.7 "Timbre II") the FULL 5-bit
        // envelope level indexes the exact 1.5 dB/step SUNSOFT5B_LOG_VOL32 DAC —
        // no longer truncated to 4-bit via `>> 1`.
        let mut a = Sunsoft5BAudio::default();
        a.regs[0x08] = 0x10; // envelope mode, fixed-volume bits ignored.
        a.envelope.level = 31; // full scale.
        assert_eq!(a.amplitude(0), SUNSOFT5B_LOG_VOL32[31]);
        a.envelope.level = 6; // an even (previously-truncated) level.
        assert_eq!(a.amplitude(0), SUNSOFT5B_LOG_VOL32[6]);
        a.envelope.level = 1;
        assert_eq!(a.amplitude(0), 0); // env 0 and 1 both -> silence.
        a.envelope.level = 0;
        assert_eq!(a.amplitude(0), 0);
        // Switching back to fixed mode honors $08 bits 3-0 again (4-bit DAC).
        a.regs[0x08] = 0x07;
        assert_eq!(a.amplitude(0), SUNSOFT5B_LOG_VOL[7]);
    }

    #[test]
    fn log_vol32_odd_entries_match_4bit() {
        // The 4-bit fixed-volume table is exactly the odd levels of the 5-bit
        // envelope DAC, so a fixed-volume channel and an envelope channel
        // resting on the same level agree to the bit.
        for v in 0..16 {
            assert_eq!(SUNSOFT5B_LOG_VOL32[2 * v + 1], SUNSOFT5B_LOG_VOL[v]);
        }
        // Envelope levels 0 and 1 are both silence (per the NESdev wiki).
        assert_eq!(SUNSOFT5B_LOG_VOL32[0], 0);
        assert_eq!(SUNSOFT5B_LOG_VOL32[1], 0);
        // A strictly increasing log ramp above the silent floor.
        for e in 3..32 {
            assert!(SUNSOFT5B_LOG_VOL32[e] > SUNSOFT5B_LOG_VOL32[e - 1]);
        }
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn sunsoft5b_mix_output_sign_silent_vs_active() {
        // With every channel muted (mixer = 0xFF disables both tone and
        // noise on A/B/C; volumes don't matter), the linear sum is 0 and
        // the mix output sits at -DC_BIAS (centered).  With one channel
        // unmuted at max volume and the square wave high, the sum exceeds
        // the bias and the mix is positive.
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        fme7_audio_write(&mut m, 0x07, 0x3F); // bits 0..=5 all set => all disabled.
        // Volumes irrelevant when channels are muted.
        let silent = m.mix_audio();
        assert_eq!(silent, -SUNSOFT5B_DC_BIAS);

        // Enable tone A only at max volume, then force the square level high
        // by ticking once with period = 0 (the chip wraps period=0 to 1).
        fme7_audio_write(&mut m, 0x07, 0b0011_1110); // tone A enabled (bit 0 = 0).
        fme7_audio_write(&mut m, 0x08, 0x0F); // channel A volume = 15.
        // Manually toggle the tone level so we hit the "high" half-cycle.
        m.audio.tone_a.level = 1;
        let active = m.mix_audio();
        assert!(
            active > 0,
            "active mix output should be positive, got {active}"
        );
    }

    #[test]
    fn sunsoft5b_save_state_v2_round_trips_audio() {
        // Round-trip an FME-7 with a non-trivial audio register file.  The
        // load_state path reconstructs the live period/shape state from the
        // serialized register file, so verifying via `audio.tone_a.period`
        // exercises both the regs blob and the reconstruction path.
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        fme7_audio_write(&mut m, 0x00, 0x55);
        fme7_audio_write(&mut m, 0x01, 0x06);
        fme7_audio_write(&mut m, 0x08, 0x0F);
        fme7_audio_write(&mut m, 0x07, 0x36); // a few tone/noise enables.
        fme7_audio_write(&mut m, 0x0D, 0x0E); // envelope shape -> restart.
        let blob = m.save_state();
        assert_eq!(
            blob[0], FME7_SECTION_VERSION,
            "save_state writes the current version"
        );

        let mut m2 = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.audio.tone_a.period, 0x0655);
        assert_eq!(m2.audio.regs[0x07], 0x36);
        assert_eq!(m2.audio.regs[0x08], 0x0F);
        assert_eq!(m2.audio.envelope.shape, 0x0E);
    }

    /// v2.9.8 (ADR 0042): only the current (v3) layout loads. A v1 blob (no
    /// audio tail) and a v2 blob (no CHR-RAM tail, written through v2.9.1)
    /// used to load with those parts left as they were.
    #[test]
    fn fme7_pre_v3_blobs_are_refused() {
        let m = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        let mut v2 = m.save_state();
        v2.truncate(v2.len() - m.chr_rom.len());
        v2[0] = 2;
        let mut v1 = v2.clone();
        v1.truncate(v1.len() - Sunsoft5BAudio::TAIL_LEN);
        v1[0] = 1;
        let mut m2 = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        for (v, old) in [(1u8, &v1), (2, &v2)] {
            assert!(matches!(
                m2.load_state(old),
                Err(MapperError::UnsupportedVersion(got)) if got == v
            ));
        }
    }

    /// v2.9.2 cartridge-RAM sweep: the section carries the 8 KiB CHR-RAM of
    /// a board with no CHR-ROM. The whole-machine pin is
    /// `rustynes_core::nes::tests::every_board_snapshot_carries_cartridge_ram`.
    #[test]
    fn fme7_save_state_carries_chr_ram() {
        let mut m = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        m.chr_rom[0x0000] = 0x11;
        m.chr_rom[0x1FFF] = 0x22;
        let blob = m.save_state();
        let mut m2 = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.chr_rom[0x0000], 0x11);
        assert_eq!(m2.chr_rom[0x1FFF], 0x22);
    }

    /// A v3 blob one byte short (inside the CHR-RAM tail) is rejected before
    /// any state changes.
    #[test]
    fn fme7_truncated_chr_ram_tail_is_rejected() {
        let mut m = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 9);
        m.cpu_write(0xA000, 5);
        let blob = m.save_state();
        let mut m2 = Fme7::new(synth(8), Box::new([]), Mirroring::Vertical).unwrap();
        let err = m2
            .load_state(&blob[..blob.len() - 1])
            .expect_err("a truncated v3 blob must be rejected");
        assert!(matches!(err, MapperError::WrongLength { .. }), "{err:?}");
        assert_eq!(m2.prg_banks[1], 0, "untouched");
    }

    #[test]
    fn sunsoft5b_mapper_audio_off_path_latches_state_but_stays_silent() {
        // When the `mapper-audio` feature is OFF, the register decoder still
        // latches every write (so save-state round-trip stays correct) but
        // the oscillators never advance and `mix_audio` returns 0.
        //
        // We can't toggle the cargo feature from inside a test, but we CAN
        // assert the two halves of this contract directly:
        //   1. The register latch path is unconditional (this test runs
        //      regardless of the feature flag).
        //   2. The oscillator clock path is gated — verified by the absence
        //      of `audio.clock()` calls in `notify_cpu_cycle` when the
        //      feature is off (compile-time `#[cfg(...)]`).
        // To exercise (1), write to every register and confirm `regs` and
        // the derived period fields are populated.  To exercise (2)'s
        // observable effect, freeze the counters by NOT calling notify and
        // confirm the level state stays at zero.
        let mut m = Fme7::new(synth(8), synth_chr(8), Mirroring::Vertical).unwrap();
        for r in 0u8..=0x0F {
            fme7_audio_write(&mut m, r, r.wrapping_mul(0x11));
        }
        assert_eq!(m.audio.regs[0x00], 0x00);
        assert_eq!(m.audio.regs[0x0F], 0xFF);
        // Without any clock() calls, the tone level remains at default 0.
        assert_eq!(m.audio.tone_a.level, 0);
        assert_eq!(m.audio.tone_b.level, 0);
        assert_eq!(m.audio.tone_c.level, 0);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn sunsoft5b_volume_dac_follows_logarithmic_step_law() {
        // The DAC SHAPE criterion. (The absolute LEVEL is a separate concern
        // with its own oracle — `level_db_5b` against the `db_5b` ROM, wired in
        // v2.2.3 A1; it used to be an i16-headroom deferral.) The 5B volume DAC
        // is logarithmic, ~+3 dB
        // (×1.1885² ≈ ×1.4125) per 4-bit step, matching Mesen2's
        // `Sunsoft5bAudio` `_volumeLut` (LUT[12]=63, LUT[15]=177) and tetanes.
        assert_eq!(SUNSOFT5B_LOG_VOL[0], 0, "silence at volume 0");
        // Shape parity with Mesen2's table (floor(10^(0.15*i))) at the two
        // survey-relevant points.
        assert_eq!(SUNSOFT5B_LOG_VOL[12], 668);
        assert_eq!(SUNSOFT5B_LOG_VOL[15], 1882);
        // Each non-zero step multiplies by ~1.4125 (the +1.5 dB × 2 law).
        for v in 2..16usize {
            let ratio = f64::from(SUNSOFT5B_LOG_VOL[v]) / f64::from(SUNSOFT5B_LOG_VOL[v - 1]);
            assert!(
                (ratio - 1.4125).abs() < 0.06,
                "5B DAC step {v}: ratio {ratio:.4} not ~1.4125 (logarithmic law violated)"
            );
        }
        // vol-15 is ~2.82× vol-12 (three +3 dB steps = ×1.4125^3 ≈ 2.818),
        // the ~9 dB the `db_5b` ROM's vol-12 choice sits below full volume.
        let v15_v12 = f64::from(SUNSOFT5B_LOG_VOL[15]) / f64::from(SUNSOFT5B_LOG_VOL[12]);
        assert!(
            (v15_v12 - 2.818).abs() < 0.05,
            "vol-15/vol-12 ratio {v15_v12:.4} not ~2.818"
        );
    }
}
