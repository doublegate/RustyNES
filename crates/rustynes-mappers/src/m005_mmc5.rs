//! MMC5 (iNES mapper 5) — v0 implementation.
//!
//! See `docs/mappers.md` §MMC5 and the nesdev wiki page
//! <https://www.nesdev.org/wiki/MMC5>.
//!
//! # Scope (v0 + v1)
//!
//! Implemented:
//! - Register layout `$5000-$5FFF` (banking, mirroring, ExRAM, IRQ).
//! - 4 PRG banking modes (`$5100`): 32K / 16K+16K / 16K+8K+8K / 4x8K.
//! - 4 CHR banking modes (`$5101`): 8K / 4K+4K / 4x2K / 8x1K.
//! - Per-1KiB nametable mirroring control via `$5105` (NT_A / NT_B / ExRAM /
//!   fill).
//! - 8 KiB PRG-RAM (single bank) at `$6000-$7FFF` with the PRG-RAM protect
//!   pair `$5102` / `$5103` (two-write unlock).
//! - ExRAM 1 KiB at `$5C00-$5FFF` with mode select via `$5104`:
//!   - Mode 00: extra nametable. ExRAM serves the byte directly via
//!     `Mapper::nametable_fetch`; the PPU bypasses CIRAM for those tables.
//!   - Mode 01 (ExGrafix): per-tile attribute + per-tile CHR bank via
//!     `Mapper::peek_ex_attribute`; the PPU overrides the AT-derived
//!     palette and the BG pattern fetch routes through the latched 4 KiB
//!     bank.
//!   - Mode 10: general-purpose ExRAM. CPU read/write to `$5C00-$5FFF`.
//!   - Mode 11: read-only ExRAM (CPU writes ignored).
//! - 4-byte fill mode (`$5105` per-NT selector 0b11). Nametable byte reads
//!   in those tables return `$5106` (fill tile); attribute byte reads
//!   return `$5107` low 2 bits replicated 4 ways.
//! - Two CHR bank sets, A (`$5120-$5127`) and B (`$5128-$512B`). Sprite
//!   fetches (`Mapper::ppu_read_sprite`) always use A. In 8x8 mode the B set
//!   is ignored and A serves background fetches and `$2007` too; in 8x16
//!   mode background fetches use B while rendering and `$2007` uses the set
//!   written last. The chip learns the sprite size and render enables by
//!   decoding the PPU's `$2000` / `$2001` itself
//!   (`Mapper::notify_ppu_register_write`). `$5101` selects which registers
//!   drive which window, and a value indexes banks of the selected size.
//! - Scanline IRQ at PPU cycle 4 of visible line N for `$5203` = N, from
//!   the page's read-watching detector (v3.5.0): the chip watches the PPU's
//!   reads (`Mapper::notify_ppu_read`), detects a scanline at the read after
//!   three consecutive reads of one nametable address, and clears its
//!   in-frame flag when three CPU cycles pass with no PPU read, on a `$2001`
//!   write that disables rendering, and on a `$FFFA` / `$FFFB` read. Before
//!   v3.5.0 the counter ticked at dot 0 of the pre-render line and of every
//!   visible line, rendering or not, which put it one line ahead of the chip
//!   (see "Scanline detection" on [`Mmc5`]).
//! - 8x8 multiply unit at `$5205` / `$5206`.
//!
//! Implemented (continued):
//! - Vertical split-screen mode (`$5200`-`$5202`). The PPU queries
//!   [`Mapper::bg_split_state`] at each BG fetch-group boundary; when the
//!   current tile column falls inside the alt region (determined by `$5200`
//!   bit 6 + bits 4-0), the mapper supplies a synthesized NT/AT address
//!   anchored at ExRAM (rather than the loopy-v derivation) plus the
//!   `$5202` 4 KiB CHR bank and an alt fine-Y from `$5201` + the current
//!   scanline. Castlevania III (J) uses this for its independently-scrolled
//!   status bar.
//!
//! Implemented (continued, audio):
//! - MMC5 audio extension at `$5000-$5015` (Track C2). Two pulse-wave
//!   channels (`$5000-$5007`) modelled on the 2A03 pulse but with no
//!   sweep unit; one raw 8-bit PCM channel via `$5010` (mode, IRQ) +
//!   `$5011` (sample), with the `$00` IRQ and read mode (v3.7.4). Used by Castlevania III: Dracula's Curse
//!   (Japan / PAL) and Just Breed. The envelope and length counter run
//!   on the chip's own audio frame clock, M2 divided by 7424 (about
//!   241 Hz), which clocks both on every tick and never sees `$4017`
//!   (v3.7.4, AO-1; before v3.7.4 they followed the 2A03 quarter and half
//!   frame events). Behind the `mapper-audio` Cargo feature (default ON); when off,
//!   register decoders still latch state (save-state round-trip
//!   preserved) but oscillators do not advance and `mix_audio`
//!   returns silence.
//!
//! # Register layout (v0 cheat sheet)
//!
//! | Range            | Purpose                                                |
//! |------------------|--------------------------------------------------------|
//! | `$5000-$5015`    | Audio: 2 pulse + raw PCM (Track C2)                    |
//! | `$5100`          | PRG mode (low 2 bits)                                  |
//! | `$5101`          | CHR mode (low 2 bits)                                  |
//! | `$5102`          | PRG-RAM protect 1: must equal `0b01`                   |
//! | `$5103`          | PRG-RAM protect 2: must equal `0b10`                   |
//! | `$5104`          | ExRAM mode (low 2 bits)                                |
//! | `$5105`          | Nametable mapping (4 x 2 bits)                         |
//! | `$5106`          | Fill-mode tile (active)                                |
//! | `$5107`          | Fill-mode attribute (active)                           |
//! | `$5113`          | PRG-RAM bank select @ `$6000-$7FFF`                    |
//! | `$5114-$5117`    | PRG bank select 0..3 @ `$8000-$FFFF`                   |
//! | `$5120-$5127`    | Sprite CHR banks (active — used for 8x16 sprite fetch)  |
//! | `$5128-$512B`    | BG CHR banks (active)                                  |
//! | `$5130`          | CHR-bank upper bits (active)                            |
//! | `$5200-$5202`    | Vertical split-screen mode / scroll / CHR bank         |
//! | `$5203`          | Scanline IRQ compare value                             |
//! | `$5204`          | Scanline IRQ status (read) / enable (write bit 7)      |
//! | `$5205-$5206`    | 8x8 multiplier (factor1 / factor2)                     |
//! | `$5C00-$5FFF`    | ExRAM (1 KiB)                                          |
//! | `$6000-$7FFF`    | PRG-RAM (banked via `$5113`)                           |
//! | `$8000-$FFFF`    | PRG-ROM (banked per `$5100` mode)                      |

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::struct_excessive_bools,
    clippy::match_same_arms,
    clippy::manual_range_patterns,
    clippy::too_many_arguments,
    clippy::useless_let_if_seq,
    clippy::doc_markdown,
    clippy::if_not_else,
    clippy::nonminimal_bool,
    clippy::cognitive_complexity
)]

use crate::cartridge::Mirroring;
use crate::mapper::{BgSplitState, ExAttribute, Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const PRG_BANK_16K: usize = 0x4000;
const PRG_BANK_32K: usize = 0x8000;
const CHR_BANK_1K: usize = 0x0400;
const PRG_RAM_BANK: usize = 0x2000;
const EXRAM_SIZE: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;

/// v6 (v2.9.9): the `$2000` / `$2001` snoop (`ppu_sprites_8x16`,
/// `ppu_rendering`) follows `last_chr_write_was_sprite`.
///
/// v7 (v3.5.0): the read-watching scanline detector (`render_window`,
/// `det_last_addr`, `det_match_count`, `det_armed`, `det_idle_cycles`,
/// `det_read_this_cycle`) as a tail after the superset pages. A v6 state is
/// refused: its `in_frame` / `scanline_counter` were the old line counter's,
/// a line ahead of the detector's, and it carries no detector state.
///
/// v8 (v3.7.4): the audio tail grows by [`V8_TAIL_LEN`] bytes after the
/// detector tail: the 240 Hz audio frame divider (AO-1) and the PCM IRQ trip
/// (AO-2). A v7 state still loads, with the divider at 0 (its power-on phase)
/// and the trip clear. `pcm_sample` keeps its byte; a v7 one is at most
/// `$7F`, which v8 reads as the same level.
///
/// v9 (v3.7.4, wave 5 AO-12): [`V9_TAIL_LEN`] bytes after the v8 tail, the
/// MMC5A hardware timer (`$5209` / `$520A`): the 16-bit count, the running
/// flag and the IRQ flag. On the letterless MMC5 (the default revision) they
/// never leave zero. A v7 or v8 state loads with the timer stopped and clear.
///
/// v10 (v3.8.3): the CHR bank registers hold what the chip's ten bits do, put together at
/// the write ([`Mmc5::chr_register`]). Same length; a state of before is put together as
/// if its banks had been written in the CHR mode it was in, which gives the banks it had.
const SAVE_STATE_VERSION: u8 = 10;

/// The oldest layout [`Mmc5::load_state`] still reads.
const OLDEST_LOADABLE_VERSION: u8 = 7;

/// Bytes in the v9 tail: the MMC5A timer count (`u16`, little-endian), the
/// running flag and the timer IRQ flag (0 or 1 each).
const V9_TAIL_LEN: usize = 4;

/// Bytes in the v8 tail: the audio frame divider (`u16`, little-endian) and
/// the PCM IRQ trip (0 or 1).
const V8_TAIL_LEN: usize = 3;

/// The detector's "no previous read" address (`lastAddress := undefined` in
/// the page's pseudocode). PPU addresses are 14 bits, so no read matches it.
const DET_NO_ADDR: u16 = 0xFFFF;

/// Bytes in the v7 detector tail of a save-state.
const DETECTOR_TAIL_LEN: usize = 7;

/// The MMC5's two CHR bank-register sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChrSet {
    /// `$5120-$5127`: sprites always; everything in 8x8 mode.
    A,
    /// `$5128-$512B`: background tiles in 8x16 mode.
    B,
}
/// The PRG-RAM address space the MMC5 always presents: 64 KiB, the wiki's
/// "compatible superset for all games" (see [`Mmc5::prg_ram_offset`]).
const PRG_RAM_SUPERSET: usize = 0x1_0000;

// ---------------------------------------------------------------------------
// MMC5 audio mixer level (v2.1.6 "Expansion Audio")
//
// The single source of truth for the MMC5 expansion-audio DAC scale. Both the
// cartridge path ([`Mmc5::mix_audio`]) and the NSF-playback path
// (`crate::nsf_expansion::Mmc5Exp::mix`) reference these so the two can never
// drift apart — an NSF MMC5 tune is guaranteed level-matched to an MMC5
// cartridge. Per the nesdev wiki §"MMC5 audio" and Mesen2, the MMC5 pulses use
// the SAME DAC/gain as the 2A03 pulses, so a full-volume MMC5 square is
// ~equal in loudness to a full-volume 2A03 square (`db_mmc5` ≈ 1.0×; the
// per-pulse scale ≈ `pulse_table[15] * 65536 / 15 ≈ 650`). The 7-bit raw PCM
// keeps its documented ~half-gain relative to the pulses (`40 ≈ 650 / 16`).
// See `docs/apu-2a03.md` §Expansion-audio levels.
// ---------------------------------------------------------------------------

/// Per-pulse linear scale for the two MMC5 square channels (0..=15 each).
pub(crate) const MMC5_PULSE_SCALE: i16 = 650;
/// Linear scale per step of the raw PCM DAC. The DAC is 8 bits wide (0..=255,
/// v3.7.4); a step is the same size it was when the channel was modelled as
/// 7 bits, so a value below `$80` is exactly as loud as before and the top
/// bit doubles the range (the wiki: "using the extra high bit of input it can
/// become twice as loud").
pub(crate) const MMC5_PCM_SCALE: i16 = 40;
/// DC bias subtracted to centre the AC signal near zero. It is the v2.1.6
/// figure, half of `(15+15) * PULSE + 127 * PCM`, kept when the DAC widened to
/// 8 bits in v3.7.4 so that the DC level of every MMC5 title that never sets
/// `$5011` bit 7 is unchanged (`midpoint(30*650, 127*40) = 12290`). The APU
/// mixer's downstream high-pass filters remove any residual DC regardless, and
/// the 8-bit peak still fits: `19500 + 255*40 - 12290 = 17410`.
pub(crate) const MMC5_MIX_BIAS: i16 = i16::midpoint(30 * MMC5_PULSE_SCALE, 127 * MMC5_PCM_SCALE);

/// M2 cycles per tick of the MMC5's own audio frame clock (v3.7.4, AO-1).
///
/// nesdev_wiki/MMC5_audio.xhtml: "MMC5 does not have an equivalent frame
/// sequencer (APU $4017); envelope and length counter are fixed to a 240Hz
/// update rate. Based on die images, the exact rate appears to be the M2
/// frequency divided by the simplified integer 7424, which gives 241.079Hz.
/// However, a bench test has not been performed to confirm this 0.45%
/// difference." The figure is from die images, not a bench measurement.
pub(crate) const MMC5_AUDIO_FRAME_DIVIDER: u16 = 7424;

/// 32-entry length-counter lookup table (same as the 2A03 APU).
/// Indexed by the top 5 bits of `$5003` / `$5007` writes.
const LENGTH_TABLE: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];

/// 4-duty x 8-step duty waveform table, identical to the 2A03 pulse channel.
const DUTY_TABLE: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0], // 12.5%
    [0, 1, 1, 0, 0, 0, 0, 0], // 25.0%
    [0, 1, 1, 1, 1, 0, 0, 0], // 50.0%
    [1, 0, 0, 1, 1, 1, 1, 1], // 25.0% negated
];

/// MMC5 audio extension state. See top-level module docs §"Implemented
/// (continued, audio)" for protocol details.
///
/// Layout & semantics follow nesdev wiki "MMC5 audio":
/// - `$5000-$5003`: Pulse 1 (control, unused, timer-lo, length+timer-hi).
///   Identical to APU `$4000-$4003` but with NO sweep unit at `$5001`.
/// - `$5004-$5007`: Pulse 2 (same shape).
/// - `$5010`: PCM mode / IRQ (write: bit 0 = read mode, bit 7 = IRQ enable;
///   read: bit 7 = IRQ trip AND enable, which the read acknowledges; bit 0 =
///   revision, 0 for the letterless MMC5 modelled here). v3.7.4 (AO-2).
/// - `$5011`: the 8-bit PCM DAC (all 8 bits, v3.7.4). Written directly in
///   write mode; in read mode the DAC instead takes every CPU read of
///   `$8000-$BFFF`. Either way a `$00` leaves the DAC where it was and trips
///   the PCM IRQ, and any other value clears the trip.
/// - `$5015`: Status. Bit 0 = pulse-1 length > 0; bit 1 = pulse-2 length > 0.
///   On write, bits 0/1 enable/disable each pulse length counter (same
///   contract as `$4015` for the 2A03 pulses; no DMC bit since there's no
///   DMC).
#[derive(Debug, Clone, Default)]
pub(crate) struct Mmc5Audio {
    pub(crate) pulse1: Mmc5Pulse,
    pub(crate) pulse2: Mmc5Pulse,
    /// `$5010` raw byte. Bit 0 = read mode (the DAC takes `$8000-$BFFF`
    /// reads instead of `$5011` writes); bit 7 = PCM IRQ enable.
    pub(crate) pcm_ctrl: u8,
    /// The 8-bit PCM DAC level (0..=255). 0 at power-on; a DAC input never
    /// sets it to `$00`, because a `$00` input trips the IRQ instead of
    /// reaching the DAC.
    pub(crate) pcm_sample: u8,
    /// M2 cycles since the last tick of the 240 Hz audio frame clock.
    pub(crate) frame_divider: u16,
    /// The PCM IRQ's `irqTrip` latch (the wiki's pseudocode name): set by a
    /// `$00` DAC input, cleared by any other DAC input and by a `$5010` read.
    pub(crate) pcm_irq_trip: bool,
}

/// MMC5 audio pulse channel. Same architecture as the 2A03 pulse (duty
/// sequencer + 11-bit timer + envelope + length counter), but with NO
/// sweep unit. Length and envelope tick together on the MMC5's own M2/7424
/// frame clock ([`Mmc5Audio::clock_frame_divider`], v3.7.4), so the length
/// runs twice as fast as the 2A03's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Mmc5Pulse {
    /// Duty selection (bits 6-7 of `$5000` / `$5004`).
    duty: u8,
    /// Length-halt + envelope-loop bit (bit 5 of `$5000` / `$5004`).
    halt: bool,
    /// Envelope constant-volume flag (bit 4 of `$5000` / `$5004`).
    envelope_constant: bool,
    /// Envelope volume (constant) or decay period (decay rate) — bits 0-3
    /// of `$5000` / `$5004`.
    envelope_volume_or_period: u8,
    /// 11-bit timer reload period (from `$5002`/`$5003` low+high writes).
    timer_period: u16,
    /// Internal countdown timer.
    timer: u16,
    /// 3-bit step into `DUTY_TABLE`.
    step: u8,
    /// Length counter (5-bit lookup -> 0..=254). 0 mutes the channel.
    pub(crate) length: u8,
    /// Length-counter channel-enable from `$5015` writes.
    length_enabled: bool,
    /// Envelope start flag (set on `$5003`/`$5007` write).
    envelope_start: bool,
    /// Envelope divider countdown.
    envelope_divider: u8,
    /// Envelope decay level (0..=15).
    envelope_decay: u8,
}

impl Mmc5Pulse {
    /// `$5000` / `$5004` write: duty + length-halt + envelope.
    pub(crate) fn write_ctrl(&mut self, value: u8) {
        self.duty = (value >> 6) & 0x03;
        self.halt = (value & 0x20) != 0;
        self.envelope_constant = (value & 0x10) != 0;
        self.envelope_volume_or_period = value & 0x0F;
    }

    /// `$5002` / `$5006` write: timer-period low byte.
    pub(crate) fn write_timer_lo(&mut self, value: u8) {
        self.timer_period = (self.timer_period & 0xFF00) | u16::from(value);
    }

    /// `$5003` / `$5007` write: length-load + timer-period high 3 bits.
    /// Also resets the duty step and primes the envelope.
    pub(crate) fn write_timer_hi(&mut self, value: u8) {
        self.timer_period = (self.timer_period & 0x00FF) | (u16::from(value & 0x07) << 8);
        if self.length_enabled {
            self.length = LENGTH_TABLE[(value >> 3) as usize];
        }
        self.step = 0;
        self.envelope_start = true;
    }

    /// `$5015` write: per-channel length-enable. Clearing the bit forces
    /// the length count to 0 (same contract as `$4015` for the 2A03).
    pub(crate) fn set_length_enabled(&mut self, enabled: bool) {
        self.length_enabled = enabled;
        if !enabled {
            self.length = 0;
        }
    }

    /// One APU clock (every other CPU cycle) — advance the timer / duty
    /// sequencer. Caller is responsible for the every-other-cycle gating.
    pub(crate) fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.timer_period;
            self.step = (self.step + 1) & 0x07;
        } else {
            self.timer -= 1;
        }
    }

    /// One tick of the 240 Hz frame clock: clock the envelope.
    pub(crate) fn clock_envelope(&mut self) {
        if self.envelope_start {
            self.envelope_start = false;
            self.envelope_decay = 15;
            self.envelope_divider = self.envelope_volume_or_period;
        } else if self.envelope_divider == 0 {
            self.envelope_divider = self.envelope_volume_or_period;
            if self.envelope_decay > 0 {
                self.envelope_decay -= 1;
            } else if self.halt {
                self.envelope_decay = 15;
            }
        } else {
            self.envelope_divider -= 1;
        }
    }

    /// One tick of the 240 Hz frame clock: clock the length counter (no
    /// sweep — MMC5 pulses have no sweep unit).
    pub(crate) fn clock_length(&mut self) {
        if !self.halt && self.length > 0 {
            self.length -= 1;
        }
    }

    /// Effective envelope output volume (0..=15) — constant or decay.
    fn envelope_output(&self) -> u8 {
        if self.envelope_constant {
            self.envelope_volume_or_period
        } else {
            self.envelope_decay
        }
    }

    /// True iff the channel is currently muted: length 0, timer period < 8,
    /// or duty waveform low. Matches the 2A03 pulse gating except for the
    /// absent sweep mute.
    fn muted(&self) -> bool {
        self.length == 0 || self.timer_period < 8
    }

    /// Per-cycle 4-bit output (0..=15). 0 when muted.
    pub(crate) fn output(&self) -> u8 {
        if DUTY_TABLE[self.duty as usize][self.step as usize] == 0 || self.muted() {
            0
        } else {
            self.envelope_output()
        }
    }
}

impl Mmc5Audio {
    /// One M2 (CPU) cycle of the MMC5's own audio frame clock (v3.7.4, AO-1).
    ///
    /// The chip has no frame sequencer of its own and does not see `$4017`:
    /// a free-running M2/[`MMC5_AUDIO_FRAME_DIVIDER`] divider (about
    /// 241.08 Hz on NTSC) clocks BOTH the envelope and the length counter of
    /// each pulse on every tick. The wiki: "envelope and length counter are
    /// fixed to a 240Hz update rate", and the "Length counter operates twice
    /// as fast as the APU length counter (might be clocked at the envelope
    /// rate)". Shared by the cartridge ([`Mmc5`]) and the NSF player
    /// (`crate::nsf_expansion`), so the two cannot disagree.
    ///
    /// Phase: the divider is 0 at power-on (MD-9: a decision, the die images
    /// do not show it), so the first tick lands on the 7424th M2 cycle after
    /// power-on. A console RESET leaves it running (see [`Mmc5`]'s
    /// `reset`-free contract); a power cycle rebuilds the mapper, phase 0.
    pub(crate) fn clock_frame_divider(&mut self) {
        self.frame_divider += 1;
        if self.frame_divider >= MMC5_AUDIO_FRAME_DIVIDER {
            self.frame_divider = 0;
            self.pulse1.clock_envelope();
            self.pulse2.clock_envelope();
            self.pulse1.clock_length();
            self.pulse2.clock_length();
        }
    }

    /// True in PCM read mode (`$5010` bit 0).
    fn pcm_read_mode(&self) -> bool {
        self.pcm_ctrl & 0x01 != 0
    }

    /// A value presented to the PCM DAC (a `$5011` write in write mode, a
    /// `$8000-$BFFF` read in read mode). The wiki's pseudocode: "if(value=0)
    /// irqTrip=1 else irqTrip=0", and "If you try to assign a value of $00,
    /// the DAC is not changed".
    fn pcm_dac_input(&mut self, value: u8) {
        if value == 0 {
            self.pcm_irq_trip = true;
        } else {
            self.pcm_irq_trip = false;
            self.pcm_sample = value;
        }
    }

    /// `$5011` write: reaches the DAC in write mode only ("Ignores direct
    /// writes in PCM read-mode").
    pub(crate) fn write_pcm_data(&mut self, value: u8) {
        if !self.pcm_read_mode() {
            self.pcm_dac_input(value);
        }
    }

    /// A CPU read the cartridge answered at `addr` with `value`: in read mode
    /// a read of `$8000-$BFFF` is also a DAC input ("Write-by-read writes to
    /// this register in PCM read-mode").
    pub(crate) fn observe_cpu_read(&mut self, addr: u16, value: u8) {
        if self.pcm_read_mode() && (0x8000..=0xBFFF).contains(&addr) {
            self.pcm_dac_input(value);
        }
    }

    /// Whether the PCM IRQ holds the cartridge's /IRQ line low: "Cart /IRQ
    /// line= NOT(irqTrip AND irqEnable)".
    pub(crate) fn pcm_irq(&self) -> bool {
        self.pcm_irq_trip && self.pcm_ctrl & 0x80 != 0
    }

    /// `$5010` as a read would return it, without the acknowledge: bit 7 =
    /// trip AND enable, bit 0 = revision (0, the letterless MMC5; the
    /// MMC5A's `$01` is synthesis row AO-12, not modelled). The other bits are
    /// returned as 0, the approximation the rest of `$5000-$5FFF` uses.
    pub(crate) fn peek_pcm_status(&self) -> u8 {
        if self.pcm_irq() { 0x80 } else { 0x00 }
    }

    /// `$5010` read: [`Self::peek_pcm_status`], then "Reading $5010
    /// acknowledges the IRQ and clears this flag" (irqTrip = 0, whether or
    /// not the enable let bit 7 read 1).
    pub(crate) fn read_pcm_status(&mut self) -> u8 {
        let v = self.peek_pcm_status();
        self.pcm_irq_trip = false;
        v
    }

    /// The MMC5 audio mix: two pulses (0..=15 each) plus the 8-bit PCM DAC,
    /// biased towards zero. Shared by the cartridge (`Mmc5::mix_audio`) and
    /// the NSF player (`crate::nsf_expansion`), so they cannot drift apart.
    /// Read mode does not silence the DAC (v3.7.4): it only changes where the
    /// DAC's input comes from, and the DAC holds its level in between.
    pub(crate) fn mix(&self) -> i16 {
        let p1 = i16::from(self.pulse1.output());
        let p2 = i16::from(self.pulse2.output());
        let pcm = i16::from(self.pcm_sample);
        let pulse_mix = (p1 + p2) * MMC5_PULSE_SCALE; // 0..=19500
        let pcm_mix = pcm * MMC5_PCM_SCALE; // 0..=10200
        (pulse_mix + pcm_mix) - MMC5_MIX_BIAS
    }

    /// Encode the audio state to a save-state tail. `frame_divider` and
    /// `pcm_irq_trip` are not in this tail: `Mmc5::save_state` writes them in
    /// its own v8 tail, after the detector bytes, so the v7 layout of this
    /// tail is unchanged. Versioned by the
    /// surrounding MMC5 save-state (see `SAVE_STATE_VERSION`). Layout per
    /// pulse: ctrl-byte(1) + halt(1) + envelope-constant(1) +
    /// envelope-volume(1) + timer_period(2) + timer(2) + step(1) +
    /// length(1) + length_enabled(1) + envelope_start(1) +
    /// envelope_divider(1) + envelope_decay(1) = 14 bytes.
    /// Plus pcm_ctrl(1) + pcm_sample(1) = 2 bytes.
    /// Total audio tail = 2 * 14 + 2 = 30 bytes.
    pub(crate) const TAIL_LEN: usize = 30;

    pub(crate) fn write_tail(&self, out: &mut Vec<u8>) {
        Self::write_pulse(out, &self.pulse1);
        Self::write_pulse(out, &self.pulse2);
        out.push(self.pcm_ctrl);
        out.push(self.pcm_sample);
    }

    fn write_pulse(out: &mut Vec<u8>, p: &Mmc5Pulse) {
        // Re-emit the source register bytes for ctrl so a round-trip stays
        // self-describing. We don't store the literal $5000 byte; instead
        // we serialize the decoded fields directly (same shape as VRC6).
        let ctrl = (p.duty << 6)
            | (u8::from(p.halt) << 5)
            | (u8::from(p.envelope_constant) << 4)
            | (p.envelope_volume_or_period & 0x0F);
        out.push(ctrl);
        out.push(u8::from(p.halt));
        out.push(u8::from(p.envelope_constant));
        out.push(p.envelope_volume_or_period);
        out.extend_from_slice(&p.timer_period.to_le_bytes());
        out.extend_from_slice(&p.timer.to_le_bytes());
        out.push(p.step);
        out.push(p.length);
        out.push(u8::from(p.length_enabled));
        out.push(u8::from(p.envelope_start));
        out.push(p.envelope_divider);
        out.push(p.envelope_decay);
    }

    /// Decode the tail [`Self::write_tail`] wrote. Like it, this covers only
    /// the v7 fields: `frame_divider` and `pcm_irq_trip` are left as they
    /// are, and `Mmc5::load_state` restores them from its own v8 tail (or
    /// resets them for a v7 state). A future caller of this pair, an NSF
    /// save state for instance, must carry those two fields itself, or they
    /// silently survive from before the load (v3.7.4 audit of #712's final
    /// Antigravity round).
    pub(crate) fn read_tail(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if data.len() != Self::TAIL_LEN {
            return Err(MapperError::Invalid(format!(
                "MMC5 audio tail expected {} bytes, got {}",
                Self::TAIL_LEN,
                data.len()
            )));
        }
        Self::read_pulse(&data[0..14], &mut self.pulse1);
        Self::read_pulse(&data[14..28], &mut self.pulse2);
        self.pcm_ctrl = data[28];
        self.pcm_sample = data[29];
        Ok(())
    }

    fn read_pulse(data: &[u8], p: &mut Mmc5Pulse) {
        // We re-derive the decoded fields from the ctrl byte to match the
        // write side; the ctrl byte itself is informational. The next
        // bytes carry the authoritative state.
        let ctrl = data[0];
        p.duty = (ctrl >> 6) & 0x03;
        p.halt = data[1] != 0;
        p.envelope_constant = data[2] != 0;
        p.envelope_volume_or_period = data[3] & 0x0F;
        p.timer_period = u16::from_le_bytes([data[4], data[5]]);
        p.timer = u16::from_le_bytes([data[6], data[7]]);
        p.step = data[8] & 0x07;
        p.length = data[9];
        p.length_enabled = data[10] != 0;
        p.envelope_start = data[11] != 0;
        p.envelope_divider = data[12];
        p.envelope_decay = data[13] & 0x0F;
    }
}

/// Per-1 KiB nametable source as decoded from `$5105`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NtSource {
    /// CIRAM bank 0 (logical NT_A).
    CiramA,
    /// CIRAM bank 1 (logical NT_B).
    CiramB,
    /// On-cart ExRAM (only meaningful when `$5104` is mode 0 or 1).
    ExRam,
    /// Fill-mode: returns the `$5106` fill tile with the `$5107` attribute.
    Fill,
}

impl NtSource {
    const fn from_bits(b: u8) -> Self {
        match b & 0x03 {
            0 => Self::CiramA,
            1 => Self::CiramB,
            2 => Self::ExRam,
            _ => Self::Fill,
        }
    }
}

/// `$5114-$5117` PRG bank slot. Bit 7 selects ROM (1) vs. RAM (0); the low
/// 7 bits index 8 KiB pages within the selected medium.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PrgSlot {
    /// Raw register value (we keep this for save-state symmetry).
    raw: u8,
}

impl PrgSlot {
    const fn is_rom(self) -> bool {
        // For `$5117` (the fixed-last slot) MMC5 forces ROM regardless of
        // bit 7; the caller handles that. For the other slots the bit
        // selects ROM (1) vs PRG-RAM (0).
        (self.raw & 0x80) != 0
    }
    const fn page(self) -> usize {
        (self.raw & 0x7F) as usize
    }
}

/// Which MMC5 die the board carries (v3.7.4, wave 5 AO-12).
///
/// `nesdev_wiki/MMC5.xhtml`: "A later MMC5A revision was introduced with a
/// few extra features, but all released games do not rely on these features
/// and are compatible with the original MMC5." The default is the letterless
/// [`Self::Mmc5`], the model every release before v3.7.4 ran, so a default
/// build is byte-identical. [`Self::Mmc5A`] is opt-in configuration, set
/// through `Nes::set_mmc5_revision`, kept by the bus across a power cycle
/// (which rebuilds the board) and by the mapper across a restore (the save
/// state does not carry it). Selecting the letterless chip, or restoring
/// onto it, drops any MMC5A timer state, which that chip does not have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Mmc5Revision {
    /// The letterless MMC5 (default).
    #[default]
    Mmc5,
    /// The MMC5A: `$5010` bit 0 reads 1 ("Revision (0 = Letterless MMC5. 1 =
    /// MMC5A.)", `MMC5_audio`) and the 16-bit hardware timer at `$5209` /
    /// `$520A` with its own IRQ. `$5207` / `$5208` (the CL3 / SL3 pin
    /// controls) and the `$5800-$5BFF` peripheral strobes drive pins no
    /// emulated board connects, so they have no visible effect here; the
    /// letterless chip's `$2005` 3-bit CHR A0-A2 counter, which the MMC5A
    /// lacks, is not modelled on either revision ("It is not known how or
    /// when the counter does that").
    Mmc5A,
}

/// MMC5 mapper (iNES mapper 5).
///
/// # Scanline detection (v3.5.0)
///
/// The chip has no view of the PPU's timing. It watches the PPU's reads
/// (`nesdev_wiki/MMC5.xhtml`, "Scanline Detection and Scanline IRQ"):
///
/// > The MMC5 detects scanlines by first looking for three consecutive PPU
/// > reads from the same nametable address in the range $2xxx. Once this
/// > has been seen, the next PPU read, regardless of address, is the point
/// > at which the scanline is detected. This works because the PPU does two
/// > matching dummy nametable byte reads at the end of each scanline,
/// > followed by a third matching nametable byte read at the beginning of
/// > the next scanline, followed by an attribute table byte read. So, the
/// > scanline gets detected when the PPU does the attribute table byte
/// > read, which is at PPU cycle 4.
///
/// At a detection, if "in frame" was clear it is set and the counter reset
/// to 0; otherwise the counter is incremented and compared with `$5203`
/// (`$00` never matches). The pre-render line's own reads follow the whole
/// vertical blank, in which "3 CPU cycles pass without a PPU read" reset
/// the matcher, and its first three nametable reads are not one address,
/// so it is not detected: the first detection of a frame is visible line 0
/// (its third matching read is line 0's first nametable fetch, after the
/// pre-render line's two dummy reads), and visible line N reads N. With
/// rendering off the PPU reads nothing, so nothing counts. blargg's 2005
/// hardware measurement agrees at line resolution: in frame set at visible
/// line 0, `$5203` = 1 at line 1, `$5203` = 239 at line 239.
///
/// Before v3.5.0 the counter ticked from `notify_scanline_start` at dot 0 of
/// the pre-render line and of every visible line, rendering or not, so line
/// N read N + 1, a `$5203` = N IRQ rose at dot 0 of line N - 1, and the
/// counter ran with rendering off. Pinned by
/// `crates/rustynes-test-harness/tests/mmc5_scanline_irq.rs`.
///
/// Where the page's own descriptions disagree, the model follows its prose:
///
/// - **The detection read.** The prose (twice: "at PPU cycle 4") and the
///   state diagram detect at the read AFTER the third match; the pseudocode
///   detects at the third match itself, two dots earlier. The model takes
///   the prose.
/// - **A `$FFFA` / `$FFFB` read** clears in frame, acknowledges the IRQ and
///   resets the counter (the prose's list). The pseudocode also forgets the
///   last address there; the diagram says the address matcher "is
///   unaffected by reading V-blank interrupt vector". The model leaves the
///   matcher alone, as the diagram says; the two differ only for a vector
///   read inside the few dots between a line's dummy reads and its first
///   fetch.
///
/// Not modelled: the `$2002`-read and `$4014`-write counter resets the
/// register summary lists (the prose marks the `$4014` one "believed but
/// not tested"; both normally fall in vertical blank, where nothing is in
/// frame anyway), pin 92, and the MMC5A's `$5207`-`$520A`.
pub struct Mmc5 {
    // === ROM / RAM storage ===
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// The 64 KiB superset (v2.7.2), or what the header declares if that is more. In one piece
    /// since v3.8.4, as a save of all of it is.
    prg_ram: Box<[u8]>,
    /// How much of it, from the start, the header declares. That is where the battery save
    /// lives and where older save states put it; the pages behind, which a header
    /// under-declared, are their v5 tail.
    stated_ram: usize,
    /// The header does not say how much of the RAM there is ([`Self::with_unstated_ram`]).
    ram_unstated: bool,
    /// The save that was loaded has all of the RAM, so what is saved has too. Not in a save
    /// state: it is about the file, which a state neither shortens nor lengthens.
    saves_all: bool,
    /// 2 KiB on-cart CIRAM (indexed via `nametable_address`).
    /// Sized to the maximum the bus exposes (2 KiB) — extra nametables go
    /// through ExRAM, not VRAM.
    vram: Box<[u8]>,
    /// 1 KiB ExRAM. Always allocated; access pattern depends on `$5104`.
    exram: [u8; EXRAM_SIZE],

    // === CPU bus state ===
    /// `$5100` low 2 bits.
    prg_mode: u8,
    /// `$5101` low 2 bits.
    chr_mode: u8,
    /// `$5102` last write (low 2 bits), and `$5103` last write — both must
    /// match the magic pair to unlock PRG-RAM writes.
    prg_ram_protect_1: u8,
    prg_ram_protect_2: u8,
    /// `$5104` low 2 bits.
    exram_mode: u8,
    /// `$5105` raw byte (4 fields of 2 bits, low->high = NT0..NT3).
    nametable_map: u8,
    /// `$5106` fill-mode tile.
    fill_tile: u8,
    /// `$5107` fill-mode attribute (bottom 2 bits replicated).
    fill_attr: u8,
    /// `$5113` PRG-RAM bank (low 7 bits used; only one 8 KiB PRG-RAM bank
    /// supported in v0 — high bits ignored).
    prg_ram_bank: u8,
    /// `$5114-$5117` PRG bank registers.
    prg_banks: [PrgSlot; 4],
    /// `$5128-$512B`, the "B" CHR bank set, each ten bits, CHR A19-A10
    /// ([`Mmc5::chr_register`]). Used only while 8x16 sprites
    /// are selected: for background fetches while rendering, and for `$2007`
    /// when this set was written last. In 8x8 mode the MMC5 ignores it.
    bg_chr_banks: [u16; 4],
    /// `$5120-$5127`, the "A" CHR bank set, the same. Sprite fetches always use it; in
    /// 8x8 mode background fetches and `$2007` use it too. Which registers
    /// drive which window depends on `$5101` (see [`Mmc5::chr_set_offset`]).
    sprite_chr_banks: [u16; 8],
    /// `$5130`: the upper 2 bits that go into a CHR bank register at its write.
    chr_upper: u8,
    /// Whether the A set (`$5120-$5127`) was written after the B set. In 8x16
    /// mode `$2007` uses the set written last; selecting 8x8 sprites resets
    /// it to the A set (loopy's hardware tests on the NESdev thread the MMC5
    /// page cites: "Switching back to 8x16, it still uses $5120-27 (until
    /// 5128-2B is written again)").
    last_chr_write_was_sprite: bool,
    /// `$2000` bit 5 as the MMC5 last saw it written. The chip decodes the
    /// PPU's `$2000` itself (exactly `$2000`, not a mirror), which is how it
    /// knows 8x16 sprites are selected (MMC5 page, "8x16 mode enable").
    ppu_sprites_8x16: bool,
    /// `$2001` bits 3-4 (show background / show sprites) as the MMC5 last saw
    /// them written, at exactly `$2001`. "Only when Z is set and at least one
    /// E bit is set does the MMC5 draw 8x16 sprites from eight independent
    /// banks."
    ppu_rendering: bool,
    /// MMC5 ExGrafix per-tile CHR bank latch. Set by `peek_ex_attribute`
    /// at NT-fetch time, consumed by the next BG `ppu_read` call(s).
    /// 4 KiB bank index (combined with the in-tile 12-bit offset).
    /// `None` outside ExGrafix mode 01 or before the first tile latch.
    ex_chr_bank_latch: Option<u16>,

    // === Vertical split-screen ($5200-$5202) ===
    /// `$5200` bit 7 — split enable.
    split_enable: bool,
    /// `$5200` bit 6 — split side: `false` = alt region occupies tile
    /// columns `< split_tile` (left); `true` = alt region occupies tile
    /// columns `>= split_tile` (right).
    split_side_right: bool,
    /// `$5200` bits 4-0 — split tile column (0..=31).
    split_tile: u8,
    /// `$5201` — vertical scroll within the alt region (0..=239 useful).
    split_v_scroll: u8,
    /// `$5202` — 4 KiB CHR bank for the alt region's BG pattern fetches.
    split_chr_bank: u8,
    /// 4 KiB CHR bank latch for the current BG fetch group when split is
    /// active. Set by `bg_split_state` at the NT-byte boundary; cleared on
    /// any subsequent non-split fetch. Distinct from `ex_chr_bank_latch`
    /// (split takes precedence when both would apply).
    split_chr_bank_latch: Option<u8>,

    // === Scanline IRQ state ===
    /// `$5203` compare value.
    irq_compare: u8,
    /// True when `$5204` bit 7 is set.
    irq_enabled: bool,
    /// True when the IRQ "pending" latch is set (read at `$5204` bit 7,
    /// cleared by reading `$5204`).
    irq_pending: bool,
    /// "In-frame" flag, `$5204` bit 6 (v3.5.0: the page's flag). Set by
    /// the first scanline detection of a frame (visible line 0, near PPU
    /// cycle 4); cleared when three CPU cycles pass with no PPU read (early
    /// on line 240, or soon after rendering stops), on a `$2001` write with
    /// bits 3-4 clear, on a `$FFFA` / `$FFFB` read, on the off-to-on `$2001`
    /// transition, and on a 241st detection.
    in_frame: bool,
    /// Internal 8-bit scanline counter: 0 at the first detection of a frame,
    /// incremented at each later detection, so visible line N reads N.
    scanline_counter: u8,

    // === Scanline detector (v3.5.0; `nesdev_wiki/MMC5.xhtml`, "Scanline
    // Detection and Scanline IRQ") ===
    /// The previous PPU read's address, or [`DET_NO_ADDR`] after the
    /// detector is reset ("lastAddress := undefined").
    det_last_addr: u16,
    /// Consecutive repeats of one `$2000-$2FFF` address: 0 after a
    /// non-matching read, 1 after the second identical read, 2 after the
    /// third. Saturates at 2.
    det_match_count: u8,
    /// Three identical nametable reads have been seen, so the NEXT read,
    /// whatever its address, is the detection point ("the next PPU read,
    /// regardless of address, is the point at which the scanline is
    /// detected" -- the attribute read at PPU cycle 4).
    det_armed: bool,
    /// CPU cycles in a row with no PPU read; at 3 "in frame" clears.
    /// Saturates at 3.
    det_idle_cycles: u8,
    /// A PPU read happened since the last CPU cycle boundary (the page's
    /// `ppuIsReading`).
    det_read_this_cycle: bool,
    /// The window in which a pattern fetch counts as a BACKGROUND fetch for
    /// the 8x16 CHR-set choice ([`Mmc5::non_sprite_set`]): opened at dot 0 of
    /// the pre-render and every visible line (`notify_scanline_start`),
    /// closed when three idle M2 cycles pass with rendering enabled (a few
    /// dots into line 240; v3.6.1) and at vertical blank (`notify_vblank`,
    /// which the PPU sends on every frame since v3.6.1, including one whose
    /// VBL flag a `$2002` read suppressed). This is exactly what
    /// `in_frame` meant before v3.5.0; it was split off so the scanline-IRQ
    /// fix moves no CHR-set choice. Whether the chip's own set choice follows
    /// its detector instead (Fiskbit's hardware note that the first fetches
    /// of a frame read the wrong extended-attribute data suggests it does)
    /// is a separate, unmade change.
    render_window: bool,

    // === Multiplier ===
    /// `$5205` factor 1.
    mul_a: u8,
    /// `$5206` factor 2.
    mul_b: u8,

    // === Mirroring (last-resort fallback for headers / save state) ===
    /// MMC5 has fully runtime-controlled mirroring; this field is a derived
    /// summary for `current_mirroring` (callers like the save-state loader
    /// or debuggers).
    current_mirroring_summary: Mirroring,

    // === Audio extension ($5000-$5015) ===
    /// 2 pulse channels + raw PCM. See [`Mmc5Audio`] docs.
    audio: Mmc5Audio,
    /// APU-phase toggle. MMC5 pulses (like the 2A03 pulses) clock their
    /// timer / duty sequencer every other CPU cycle. We toggle this on
    /// each `notify_cpu_cycle`.
    audio_apu_phase: bool,

    // === MMC5A (v3.7.4, wave 5 AO-12) ===
    /// The die revision; configuration, not state.
    revision: Mmc5Revision,
    /// MMC5A `$5209` (low) / `$520A` (high): "an internal 16-bit counter
    /// that decrements each CPU cycle, specifically on the rising edge of
    /// M2".
    timer: u16,
    /// The timer is counting: started by a `$5209` write with a non-zero
    /// count, stopped by the `$0001` -> `$0000` transition or a reset.
    timer_running: bool,
    /// The hardware timer IRQ flag (`$5209` read bit 7), independent of
    /// `$5204`.
    timer_irq: bool,
}

/// Where a CPU access lands in PRG-RAM terms (v2.7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RamTarget {
    /// The address is not a PRG-RAM access in the current mapping.
    NotRam,
    /// A PRG-RAM access landing at this offset of the 64 KiB space.
    At(usize),
}

impl Mmc5 {
    /// Construct a new MMC5 mapper.
    ///
    /// `prg_rom` must be a non-zero multiple of 8 KiB. CHR-RAM is selected
    /// when `chr_rom` is empty; otherwise CHR-ROM length must be a multiple
    /// of 1 KiB. `prg_ram_bytes == 0` selects the default 8 KiB.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on size mismatch.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        initial_mirroring: Mirroring,
        prg_ram_bytes: usize,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "MMC5 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            // Some carts use 8 KiB CHR-RAM with MMC5; allocate a default.
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "MMC5 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        };
        let prg_ram_size = if prg_ram_bytes == 0 {
            PRG_RAM_BANK
        } else {
            prg_ram_bytes
        };
        let total_prg_pages = prg_rom.len() / PRG_BANK_8K;
        let last_page = (total_prg_pages.saturating_sub(1)) as u8;

        // Power-on defaults: PRG mode 3 (4x8K), `$5117` -> last bank ROM,
        // other slots zero. CHR mode 0 (single 8K bank).
        let mut prg_banks = [PrgSlot::default(); 4];
        prg_banks[3] = PrgSlot {
            raw: 0x80 | (last_page & 0x7F),
        };

        Ok(Self {
            prg_rom,
            chr,
            chr_is_ram,
            prg_ram: vec![0u8; prg_ram_size.max(PRG_RAM_SUPERSET)].into_boxed_slice(),
            stated_ram: prg_ram_size,
            ram_unstated: false,
            saves_all: false,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            exram: [0u8; EXRAM_SIZE],
            prg_mode: 3,
            chr_mode: 0,
            prg_ram_protect_1: 0,
            prg_ram_protect_2: 0,
            exram_mode: 0,
            // Default mirroring (vertical) is `0b01_00_01_00` = NT_B, NT_A,
            // NT_B, NT_A — but real MMC5 power-on is undefined. Use a
            // mirroring of "all NT_A" which is the most defensive default.
            nametable_map: 0,
            fill_tile: 0,
            fill_attr: 0,
            prg_ram_bank: 0,
            prg_banks,
            bg_chr_banks: [0; 4],
            sprite_chr_banks: [0; 8],
            chr_upper: 0,
            // The PPU powers on with 8x8 sprites, which selects the A set.
            last_chr_write_was_sprite: true,
            ppu_sprites_8x16: false,
            ppu_rendering: false,
            ex_chr_bank_latch: None,
            split_enable: false,
            split_side_right: false,
            split_tile: 0,
            split_v_scroll: 0,
            split_chr_bank: 0,
            split_chr_bank_latch: None,
            irq_compare: 0,
            irq_enabled: false,
            irq_pending: false,
            in_frame: false,
            scanline_counter: 0,
            det_last_addr: DET_NO_ADDR,
            det_match_count: 0,
            det_armed: false,
            det_idle_cycles: 0,
            det_read_this_cycle: false,
            render_window: false,
            mul_a: 0,
            mul_b: 0,
            current_mirroring_summary: initial_mirroring,
            audio: Mmc5Audio::default(),
            audio_apu_phase: false,
            revision: Mmc5Revision::Mmc5,
            timer: 0,
            timer_running: false,
            timer_irq: false,
        })
    }

    /// The die revision this board models (v3.7.4, wave 5 AO-12).
    #[must_use]
    pub const fn revision(&self) -> Mmc5Revision {
        self.revision
    }

    /// Select the die revision. Configuration, not state: a save state does
    /// not carry it. Selecting the letterless MMC5 clears the MMC5A timer,
    /// its running flag and its IRQ, so a timer started under the MMC5A
    /// cannot keep `/IRQ` asserted on a chip with no `$5209` to acknowledge
    /// it (Antigravity on #729).
    pub const fn set_revision(&mut self, revision: Mmc5Revision) {
        self.revision = revision;
        if matches!(revision, Mmc5Revision::Mmc5) {
            self.clear_timer();
        }
    }

    /// Stop the MMC5A timer and drop its IRQ: a RESET ("it clears the timer
    /// if active, and it clears the IRQ and IRQ flag if set"), and any state
    /// the letterless chip cannot hold.
    const fn clear_timer(&mut self) {
        self.timer = 0;
        self.timer_running = false;
        self.timer_irq = false;
    }

    /// `$5010` bit 0: "Revision (0 = Letterless MMC5. 1 = MMC5A.)".
    const fn revision_bit(&self) -> u8 {
        match self.revision {
            Mmc5Revision::Mmc5 => 0,
            Mmc5Revision::Mmc5A => 1,
        }
    }

    /// MMC5A `$5209` read: "Reading this register reports the IRQ flag, then
    /// automatically clears the IRQ and IRQ flag"; "Reading register $5209
    /// while the timer is running reports $00". The flag is set only as the
    /// timer stops, so those agree unless a program restarts the timer
    /// without first acknowledging it, a case the page does not cover; the
    /// read then reports the flag it acknowledges, so `$5209` and `/IRQ`
    /// never disagree (Antigravity on #729).
    const fn timer_status(&self) -> u8 {
        if self.timer_irq { 0x80 } else { 0 }
    }

    /// One M2 rise of the MMC5A timer: "The transition from counter value
    /// $0001 to $0000 generates an IRQ and sets the hardware timer IRQ flag.
    /// The timer stops at this point."
    const fn clock_timer(&mut self) {
        // The letterless MMC5 has no timer; `set_revision` and `load_state`
        // keep its fields at zero, and this gate keeps it so regardless.
        if self.timer_running && matches!(self.revision, Mmc5Revision::Mmc5A) {
            self.timer = self.timer.wrapping_sub(1);
            if self.timer == 0 {
                self.timer_running = false;
                self.timer_irq = true;
            }
        }
    }

    /// True iff the PRG-RAM protect "magic pair" is currently unlocked.
    /// Hardware: `$5102` low 2 bits == 0b10 AND `$5103` low 2 bits == 0b01.
    /// Any other value locks the RAM; the typical unlock sequence is two
    /// adjacent writes of the right values.
    fn prg_ram_writable(&self) -> bool {
        (self.prg_ram_protect_1 & 0x03) == 0b10 && (self.prg_ram_protect_2 & 0x03) == 0b01
    }

    /// Offset into the PRG-RAM space for an 8 KiB bank value: bank x 8 KiB,
    /// over a 64 KiB space.
    ///
    /// The wiki (`nesdev_wiki/MMC5.xhtml` §"PRG-RAM configurations") gives
    /// four commercial layouts -- 8 KiB (EKROM), 2 x 8 KiB (ETROM), 32 KiB
    /// (EWROM), 2 x 32 KiB -- with bit 2 as a chip select and open bus where
    /// no chip answers. It also says iNES headers are unreliable here and that
    /// "no ExROM game is known to write PRG-RAM with one bank value and then
    /// attempt to read back the same data with a different bank value, [so]
    /// emulating the PRG-RAM as 64K at all times can be used as a compatible
    /// superset for all games". v2.7.2 first implemented the exact table and
    /// the commercial oracle caught the cost: *L'Empereur* is ETROM (the wiki's
    /// board table) but its NES 2.0 dump declares only the 8 KiB battery chip,
    /// so its work-RAM chip floated and the game stopped at its logo. The
    /// superset gives every game the RAM it expects whatever its header says.
    /// The battery save is still the header's declared part (see `sram`).
    fn prg_ram_offset(&self, bank: u8, off_8k: usize) -> usize {
        let total = self.prg_ram.len();
        (usize::from(bank & 0x07) * PRG_RAM_BANK + (off_8k & (PRG_RAM_BANK - 1))) % total.max(1)
    }

    /// Of an iNES 1.0 header, whose 8 KiB are only nominal (v3.8.4), corrected or not. A save of that length is
    /// loaded and written as ever. One of all 64 KiB, bank 0 first, loads too, and then all of
    /// it is saved: this project's `MiSTer` core writes one where the header cannot say, and a
    /// shorter one in its place would lose seven banks.
    #[must_use]
    pub(crate) const fn with_unstated_ram(mut self, unstated: bool) -> Self {
        self.ram_unstated = unstated;
        self
    }

    /// Read a byte of the 64 KiB PRG-RAM space.
    fn ram_get(&self, idx: usize) -> u8 {
        self.prg_ram[idx]
    }

    /// Write a byte of the 64 KiB PRG-RAM space.
    fn ram_set(&mut self, idx: usize, value: u8) {
        self.prg_ram[idx] = value;
    }

    /// The byte a PRG-RAM access reads (0 for a non-RAM target, which the
    /// caller never reaches for RAM).
    fn ram_read(&self, t: RamTarget) -> u8 {
        match t {
            RamTarget::At(idx) => self.ram_get(idx),
            RamTarget::NotRam => 0,
        }
    }

    /// What a CPU access at `addr` reaches in PRG-RAM terms.
    fn prg_ram_target(&self, addr: u16) -> RamTarget {
        match addr {
            // `$5113` always maps RAM, 8 KiB, at `$6000-$7FFF`.
            0x6000..=0x7FFF => {
                RamTarget::At(self.prg_ram_offset(self.prg_ram_bank, usize::from(addr - 0x6000)))
            }
            0x8000..=0xFFFF => {
                let (slot, slot_size, region_off) = self.prg_window_lookup(addr);
                let raw = self.prg_banks[slot];
                if slot == 3 || raw.is_rom() {
                    return RamTarget::NotRam;
                }
                // In a 16 KiB window the register's bit 0 is ignored and CPU
                // A13 drives PRG A13 (wiki §"PRG Bankswitching").
                #[allow(clippy::cast_possible_truncation)] // page is 7 bits
                let page = raw.page() as u8;
                let bank = if slot_size == PRG_BANK_16K {
                    (page & !1) | u8::from(region_off >= PRG_BANK_8K)
                } else {
                    page
                };
                RamTarget::At(self.prg_ram_offset(bank, region_off))
            }
            _ => RamTarget::NotRam,
        }
    }

    /// Resolve a CPU PRG address (`$8000-$FFFF`) to either a ROM byte offset
    /// or, for PRG-RAM mapped into the window (PRG modes that allow it),
    /// a `(slot, offset)` indication. Returns `Some(byte)` if PRG-RAM was
    /// hit; `None` if the caller should fall through to ROM.
    fn read_prg_window(&self, addr: u16) -> u8 {
        let (slot, slot_size, region_off) = self.prg_window_lookup(addr);
        let raw = self.prg_banks[slot];
        // `$5117` is forced ROM regardless of bit 7.
        let force_rom = slot == 3;
        if force_rom || raw.is_rom() {
            // ROM path. The slot indexes 8 KiB pages, but in larger windows
            // (16 K / 32 K) the low bits of `page` are masked to align.
            let page = raw.page();
            let (page, mask) = match slot_size {
                PRG_BANK_8K => (page, !0usize),
                PRG_BANK_16K => (page & !1, !0usize),
                PRG_BANK_32K => (page & !3, !0usize),
                _ => (page, !0usize),
            };
            let base = (page * PRG_BANK_8K) & mask;
            let off = (base + region_off) % self.prg_rom.len();
            self.prg_rom[off]
        } else {
            // PRG-RAM at this slot, paged over the 64 KiB superset, where
            // every page answers. (The exact per-board table, whose chip-less
            // cells were open bus, was replaced during v2.7.2.)
            self.ram_read(self.prg_ram_target(addr))
        }
    }

    /// Decode a CPU PRG address into `(slot_index, slot_size, offset_within_region)`
    /// where `slot_index` is the index into `self.prg_banks` and
    /// `slot_size` is the size of the *physical* bank window (8/16/32 K).
    fn prg_window_lookup(&self, addr: u16) -> (usize, usize, usize) {
        let off16 = (addr - 0x8000) as usize; // 0..0x8000
        match self.prg_mode & 0x03 {
            0 => {
                // 32 K window driven by `$5117` (slot 3, but page bits & ~3).
                (3, PRG_BANK_32K, off16)
            }
            1 => {
                // 16 K + 16 K. `$5115` (slot 1) -> $8000-$BFFF (page & ~1);
                // `$5117` (slot 3) -> $C000-$FFFF (page & ~1).
                if off16 < PRG_BANK_16K {
                    (1, PRG_BANK_16K, off16)
                } else {
                    (3, PRG_BANK_16K, off16 - PRG_BANK_16K)
                }
            }
            2 => {
                // 16 K + 8 K + 8 K. `$5115` (slot 1) -> $8000-$BFFF (page & ~1);
                // `$5116` (slot 2) -> $C000-$DFFF; `$5117` (slot 3) -> $E000-$FFFF.
                if off16 < PRG_BANK_16K {
                    (1, PRG_BANK_16K, off16)
                } else if off16 < PRG_BANK_16K + PRG_BANK_8K {
                    (2, PRG_BANK_8K, off16 - PRG_BANK_16K)
                } else {
                    (3, PRG_BANK_8K, off16 - PRG_BANK_16K - PRG_BANK_8K)
                }
            }
            _ => {
                // Mode 3: 8 K x 4. `$5114` -> $8000; `$5115` -> $A000;
                // `$5116` -> $C000; `$5117` -> $E000.
                let slot = off16 / PRG_BANK_8K; // 0..=3
                (slot, PRG_BANK_8K, off16 % PRG_BANK_8K)
            }
        }
    }

    /// Write into the PRG window. PRG-RAM writes honor the protect pair;
    /// ROM writes are silently dropped.
    fn write_prg_window(&mut self, addr: u16, value: u8) {
        let (slot, _slot_size, _region_off) = self.prg_window_lookup(addr);
        // `$5117` is always ROM; never writable.
        if slot == 3 {
            return;
        }
        let raw = self.prg_banks[slot];
        if raw.is_rom() {
            return;
        }
        if !self.prg_ram_writable() {
            return;
        }
        if let RamTarget::At(off) = self.prg_ram_target(addr) {
            self.ram_set(off, value);
        }
    }

    /// A scanline detection: the read after three consecutive reads of one
    /// nametable address. "If the in-frame flag was clear, it becomes set,
    /// and the internal 8-bit scanline counter is reset to zero; but if it
    /// was already set, the scanline counter is incremented, then compared
    /// against the value written to $5203."
    fn scanline_detected(&mut self) {
        if !self.in_frame {
            self.in_frame = true;
            self.scanline_counter = 0;
            // "The scanline IRQ is acknowledged, but the 'in frame' flag is
            // not cleared and the scanline counter is not reset [when]
            // scanline 0 is detected."
            self.irq_pending = false;
            return;
        }
        self.scanline_counter = self.scanline_counter.wrapping_add(1);
        if self.scanline_counter == 240 {
            // "the 241st scanline is detected": in frame cleared, the IRQ
            // acknowledged, the counter reset. Rendering never produces it
            // (line 240 makes no reads); a game that keeps the PPU reading
            // past line 239 could.
            self.leave_frame_and_acknowledge();
            return;
        }
        // "A $5203 value of $00 is a special case where the comparison is
        // never true."
        if self.scanline_counter == self.irq_compare && self.irq_compare != 0 {
            self.irq_pending = true;
        }
    }

    /// The page's second list: "The 'in frame' flag is cleared, scanline IRQ
    /// is automatically acknowledged, and the internal scanline counter is
    /// reset".
    fn leave_frame_and_acknowledge(&mut self) {
        self.in_frame = false;
        self.irq_pending = false;
        self.scanline_counter = 0;
    }

    /// Forget the address history ("lastAddress := undefined"), so the
    /// next three matching nametable reads start a fresh run.
    fn reset_matcher(&mut self) {
        self.det_last_addr = DET_NO_ADDR;
        self.det_match_count = 0;
        self.det_armed = false;
    }

    /// Resolve a sprite pattern fetch. Sprites always use the A set
    /// (`$5120-$5127`), in 8x8 and 8x16 mode alike, laid out by `$5101`
    /// exactly as the MMC5 page's "CHR select $5120-$512B" table gives it.
    ///
    /// Until v2.9.9 this read the A registers as eight 1 KiB banks whatever
    /// `$5101` said; a game in 4 KiB or 8 KiB mode drew its sprites from the
    /// wrong place (T-MMC5-8X8-SET).
    fn chr_offset_sprite(&self, addr: u16) -> usize {
        self.chr_set_offset(addr, ChrSet::A)
    }

    /// The bank set a non-sprite CHR access uses: a background fetch while
    /// rendering, or a `$2007` access.
    ///
    /// The MMC5 page and the hardware tests it cites (loopy, on the NESdev
    /// thread its footnotes link) give:
    ///
    /// - **8x8 sprites:** "only registers $5120-$5127 are used. Registers
    ///   $5128-$512B are completely ignored", for background tiles and
    ///   `$2007` as well as sprites.
    /// - **8x16 sprites, rendering:** background tiles use the B set
    ///   (`$5128-$512B`).
    /// - **8x16 sprites, `$2007`:** "the last set of registers written to";
    ///   but with extended attributes on, `$2007` READS always use the A set
    ///   (Sour's result on the same thread). `read` selects that case.
    ///
    /// The MMC5 tells a rendering fetch from a `$2007` access by counting
    /// PPU reads since its last scanline detection. The model's equivalent is
    /// its background-fetch window (`render_window`, the pre-v3.5.0 meaning
    /// of `in_frame`) together with the snooped `$2001` render enables: a
    /// fetch made while both say "rendering" is a background fetch.
    fn non_sprite_set(&self, read: bool) -> ChrSet {
        if !self.ppu_sprites_8x16 {
            ChrSet::A
        } else if self.render_window && self.ppu_rendering {
            ChrSet::B
        } else if self.last_chr_write_was_sprite || (read && self.exram_mode & 0x03 == 1) {
            ChrSet::A
        } else {
            ChrSet::B
        }
    }

    /// What a write of `value` puts into a CHR bank register in the CHR mode now active.
    ///
    /// "Technically, $5120-512B are 10-bit registers inside the MMC5. When writing to these
    /// registers, all 10 bits are written. The source [...] of the bits depends on the
    /// active CHR mode" (the MMC5 page, "CHR select $5120-$512B"): with larger banks the
    /// value goes in further up, under `$5130`'s bits, and bit 0 is D0 in every mode. "When
    /// changing CHR modes, the contents of the 10-bit CHR bank registers ($512x) are
    /// unaffected." Until v3.8.3 the written value was kept and read by the mode of the
    /// fetch, so `$5101` alone moved every bank.
    ///
    /// **`BestEffort`**: bits 1 and 2, where the page's table has "?", are 0. They show only
    /// after a change to a mode of smaller banks.
    const fn chr_register(mode: u8, upper: u8, value: u8) -> u16 {
        let shift = 3 - (mode & 0x03);
        let banks = (upper as u16) << 8 | value as u16;
        (banks << shift | value as u16 & 1) & 0x03FF
    }

    /// Resolve `addr` (`$0000-$1FFF`) through one CHR bank set, per the
    /// MMC5 page's table:
    ///
    /// | `$5101` | size  | A set (`$5120-$5127`)        | B set (`$5128-$512B`)                 |
    /// |---------|-------|------------------------------|---------------------------------------|
    /// | 0       | 8 KiB | `$5127`                      | `$512B`                               |
    /// | 1       | 4 KiB | `$5123`, `$5127`             | `$512B` for both halves               |
    /// | 2       | 2 KiB | `$5121`, `$5123`, `$5125`, `$5127` | `$5129`, `$512B`, repeated per 4 KiB |
    /// | 3       | 1 KiB | `$5120`-`$5127`              | `$5128`-`$512B`, repeated per 4 KiB   |
    ///
    /// "The banks are always indexed by the currently selected size": a
    /// value N written in 4 KiB mode selects the N-th 4 KiB bank, and its
    /// low bits are not ignored ([`Self::chr_register`]). The registers' own bits
    /// below the bank size are: the PPU's lines take their place. Before v2.9.9 the 8 KiB, 4 KiB and 2 KiB
    /// modes masked the value and indexed 1 KiB banks, and modes 1 and 2
    /// read B registers the table does not use.
    fn chr_set_offset(&self, addr: u16, set: ChrSet) -> usize {
        let a = (addr & 0x1FFF) as usize;
        let (size, bank) = match (self.chr_mode & 0x03, set) {
            (0, ChrSet::A) => (0x2000, self.sprite_chr_banks[7]),
            (1, ChrSet::A) => (0x1000, self.sprite_chr_banks[(a >> 12) * 4 + 3]),
            (2, ChrSet::A) => (0x0800, self.sprite_chr_banks[(a >> 11) * 2 + 1]),
            (_, ChrSet::A) => (0x0400, self.sprite_chr_banks[a >> 10]),
            (0, ChrSet::B) => (0x2000, self.bg_chr_banks[3]),
            (1, ChrSet::B) => (0x1000, self.bg_chr_banks[3]),
            (2, ChrSet::B) => (0x0800, self.bg_chr_banks[((a >> 11) & 1) * 2 + 1]),
            (_, ChrSet::B) => (0x0400, self.bg_chr_banks[(a >> 10) & 0x03]),
        };
        // A register value wraps modulo the image's bank count. `Mmc5::new`
        // accepts any multiple of 1 KiB, so that count need not be a power
        // of two (24 KiB is three 8 KiB banks), and a mask would leave banks
        // unreachable (#583 review). It counts a PARTIAL final bank too
        // (`div_ceil`: 10 KiB in 8 KiB mode is two banks), whose missing
        // tail the caller's `% len` wraps; floor division left that bank's
        // bytes unreachable (#583 review, round 4). Every image that is a
        // multiple of the bank size maps as before.
        let banks = self.chr.len().div_ceil(size).max(1);
        let bank = usize::from(bank) / (size / CHR_BANK_1K);
        (bank % banks) * size + (a & (size - 1))
    }

    /// The byte offset of `addr` within 4 KiB CHR bank `bank4k`, for the
    /// split-screen and ExGrafix overrides, which both select 4 KiB banks.
    /// The bank wraps modulo the image's 4 KiB bank count, a partial final
    /// bank included, as [`Mmc5::chr_set_offset`] does for the register
    /// sets; the two used to mask by the 1 KiB bank count, which reaches
    /// every bank only when that count is a power of two. Offsets past the
    /// image's end are wrapped `% len` by the caller.
    fn chr_4k_offset(&self, bank4k: usize, addr: u16) -> usize {
        let banks = self.chr.len().div_ceil(0x1000).max(1);
        (bank4k % banks) * 0x1000 + (addr & 0x0FFF) as usize
    }

    /// Resolve a non-sprite PPU CHR address (`$0000-$1FFF`) to a byte offset
    /// in `chr`: a background fetch or a `$2007` access, `read` telling a
    /// `$2007` read from a write. The bank set is [`Mmc5::non_sprite_set`]'s.
    ///
    /// In MMC5 ExGrafix mode (`$5104` mode 01) the per-tile CHR bank
    /// latched at the most recent NT-byte fetch overrides the standard
    /// BG bank decoding; we apply that override here.
    ///
    /// Both overrides are substitutions to background fetches made while the
    /// PPU renders, so they apply only inside the model's rendering-fetch
    /// predicate (the background-fetch window with `$2001` rendering on,
    /// the same one [`Mmc5::non_sprite_set`] uses). Outside it a `$2007`
    /// access reaches the bank set the page gives `$2007`, "the last set of
    /// registers written to", whatever tile was latched last. The latches are
    /// left set, as the next frame's fetches overwrite them before use.
    /// Before v3.5.1 a latch applied whenever it was set
    /// (`T-MMC5-LATCH-VBLANK`).
    fn chr_offset(&self, addr: u16, read: bool) -> usize {
        if self.render_window && self.ppu_rendering {
            // Vertical split-screen override: takes precedence over both
            // ExGrafix and standard BG bank decoding. 4 KiB bank from $5202
            // (latched at NT-fetch time by `bg_split_state`).
            if let Some(bank4k) = self.split_chr_bank_latch {
                return self.chr_4k_offset(bank4k as usize, addr);
            }
            // ExGrafix override: per-tile 4 KiB bank from the latch.
            if let Some(bank4k) = self.ex_chr_bank_latch {
                return self.chr_4k_offset(bank4k as usize, addr);
            }
        }

        self.chr_set_offset(addr, self.non_sprite_set(read))
    }

    /// The nametable byte `$5105` maps at `addr`; `None` for CIRAM, which the
    /// PPU holds. No per-tile substitution.
    fn mapped_nametable_byte(&self, addr: u16) -> Option<u8> {
        let (src, local) = self.nt_resolve(addr);
        match src {
            NtSource::CiramA | NtSource::CiramB => None,
            NtSource::ExRam => {
                // ExRAM-as-nametable: synthesize the byte directly from
                // ExRAM. In ExGrafix mode (mode 01) the byte is also used
                // as a per-tile attribute by `peek_ex_attribute`; here we
                // just return the raw byte for any nametable / AT read.
                if self.exram_is_nametable() {
                    Some(self.exram[local])
                } else {
                    // ExRAM not configured as nametable (modes 10/11) but
                    // `$5105` points there — return open-bus 0.
                    Some(0)
                }
            }
            NtSource::Fill => {
                // Fill mode: the 32x30 nametable region returns the fill
                // tile (`$5106`); the 64-byte attribute region returns the
                // 2-bit fill attribute (`$5107`) replicated 4 ways.
                if local < 0x03C0 {
                    Some(self.fill_tile)
                } else {
                    let a = self.fill_attr & 0x03;
                    Some((a << 6) | (a << 4) | (a << 2) | a)
                }
            }
        }
    }

    /// Decode the per-1KiB nametable source for logical table 0..=3.
    fn nt_source(&self, table: u8) -> NtSource {
        let bits = (self.nametable_map >> ((table & 0x03) * 2)) & 0x03;
        NtSource::from_bits(bits)
    }

    /// Resolve a PPU nametable address `$2000-$3EFF` to either
    /// (a) a CIRAM offset 0..0x800, or (b) an ExRAM offset, or (c) fill mode.
    fn nt_resolve(&self, addr: u16) -> (NtSource, usize) {
        let table = (((addr - 0x2000) / NAMETABLE_SIZE as u16) & 0x03) as u8;
        let local = (addr as usize) & (NAMETABLE_SIZE - 1);
        let src = self.nt_source(table);
        (src, local)
    }

    /// True iff ExRAM is currently configured for use as a nametable
    /// (mode 0 or 1 — extended attributes is also a "nametable-mapped"
    /// mode for routing purposes; the per-tile-attribute interpretation
    /// is what's deferred).
    /// How much of the header's declared RAM is battery-backed:
    /// all of it, except the 16 KiB two-chip ETROM layout, where "games with
    /// 16K PRG-RAM only battery-save the first 8K". The superset's extra pages
    /// are part of the save only if the one that was loaded had them
    /// (`save_data`), so save files keep the size they had.
    const fn battery_len(&self) -> usize {
        if self.stated_ram == 0x4000 {
            PRG_RAM_BANK
        } else {
            self.stated_ram
        }
    }

    fn exram_is_nametable(&self) -> bool {
        matches!(self.exram_mode & 0x03, 0 | 1)
    }
}

impl Mapper for Mmc5 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    // The battery save. "Games with 16K PRG-RAM only battery-save the first
    // 8K" (nesdev MMC5): ETROM's second chip is volatile work RAM, so it is
    // not part of the save.
    fn sram(&self) -> &[u8] {
        let n = self.battery_len();
        &self.prg_ram[..n]
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        let n = self.battery_len();
        &mut self.prg_ram[..n]
    }

    /// [`Mapper::sram`], or all of the RAM if the save that was loaded had it. `sram` itself
    /// stays what it is, for the memory maps and searches that go by it.
    fn save_data(&self) -> &[u8] {
        if self.saves_all {
            &self.prg_ram
        } else {
            self.sram()
        }
    }
    fn save_data_mut(&mut self) -> &mut [u8] {
        if self.saves_all {
            &mut self.prg_ram
        } else {
            self.sram_mut()
        }
    }

    fn accepts_save_len(&self, len: usize) -> bool {
        len == self.battery_len() || (self.ram_unstated && len == self.prg_ram.len())
    }

    /// The length of the file decides how long the save is from then on.
    fn load_save_data(&mut self, bytes: &[u8]) -> bool {
        if !self.accepts_save_len(bytes.len()) {
            return false;
        }
        self.prg_ram[..bytes.len()].copy_from_slice(bytes);
        self.saves_all = bytes.len() != self.battery_len();
        true
    }

    /// The pages behind the saved ones too, and the length is the usual one again: a movie
    /// starts from a console without a save, whatever the player's is.
    fn clear_save_data(&mut self) {
        self.prg_ram.fill(0);
        self.saves_all = false;
    }
    // v2.8.0 Phase 4 — MMC5: CPU-cycle hook + IRQ (+ expansion audio under
    // `mapper-audio`). v3.7.4 (AO-1): no frame-event hook any more; the audio
    // frame clock is the chip's own M2 divider, run from `notify_cpu_cycle`.
    fn caps(&self) -> MapperCaps {
        MapperCaps {
            cpu_cycle_hook: true,
            audio: cfg!(feature = "mapper-audio"),
            frame_event_hook: false,
            irq_source: true,
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // v2.7.2's "no save RAM -> `$6000-$7FFF` floats" default does not apply:
        // the header RAM is at least 8 KiB (`prg_ram_size`), so `sram()` is never
        // empty. Nor does any PRG-RAM access float: over the 64 KiB superset
        // every page answers (`prg_ram_target` returns `At` for all of them).
        {
            // MMC5 maps almost the entire `$5000-$5FFF` window: audio at
            // `$5000-$5015`, ExGfx config at `$5100-$5107`, PRG bank regs
            // at `$5113-$5117`, CHR bank regs at `$5120-$512B`, upper-CHR
            // bits at `$5130`, multiplier at `$5205-$5206`, scanline IRQ
            // at `$5203-$5204`, split-screen at `$5200-$5207`, and ExRAM
            // at `$5C00-$5FFF`. The `$4020-$4FFF` range is not mapped
            // (per the default impl convention).
            (0x4020..=0x4FFF).contains(&addr)
        }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        // v1.4.0 Workstream F (F2): PRG-ROM/RAM fetches at `$8000-$FFFF`
        // dominate `cpu_read` (every opcode + operand fetch on an MMC5 cart),
        // while the register/ExRAM arms only fire on explicit `$5xxx` accesses.
        // Short-circuit the hot case before the register-range match so the
        // common path is one compare, not a walk of the `$5xxx` decision tree.
        // Byte-identical to the `0x8000..=0xFFFF` match arm below.
        if addr >= 0x8000 {
            // v3.5.0 — a `$FFFA` / `$FFFB` read (the NMI vector fetch, or a
            // program reading it): "The 'in frame' flag is cleared, scanline
            // IRQ is automatically acknowledged, and the internal scanline
            // counter is reset". One masked compare on the hot path.
            if addr & 0xFFFE == 0xFFFA {
                self.leave_frame_and_acknowledge();
            }
            let value = self.read_prg_window(addr);
            // v3.7.4 (AO-2): in PCM read mode a `$8000-$BFFF` read also
            // feeds the DAC. One compare on the hot path while read mode is
            // off (`addr < 0xC000` is checked only when it is on).
            if self.audio.pcm_ctrl & 0x01 != 0 {
                self.audio.observe_cpu_read(addr, value);
            }
            return value;
        }
        match addr {
            // Audio status (`$5015`): bit 0 = pulse-1 length > 0, bit 1 =
            // pulse-2 length > 0. No DMC bit (MMC5 has no DMC).
            0x5015 => {
                let mut v = 0u8;
                if self.audio.pulse1.length > 0 {
                    v |= 0x01;
                }
                if self.audio.pulse2.length > 0 {
                    v |= 0x02;
                }
                v
            }

            // PCM status (`$5010`, v3.7.4): bit 7 = IRQ trip AND enable; the
            // read acknowledges (clears the trip).
            0x5010 => self.audio.read_pcm_status() | self.revision_bit(),

            // MMC5A hardware timer status (v3.7.4, wave 5 AO-12); the read
            // acknowledges. The letterless MMC5 has no register here.
            0x5209 if self.revision == Mmc5Revision::Mmc5A => {
                let v = self.timer_status();
                self.timer_irq = false;
                v
            }

            // The other audio registers are write-only on real hardware and
            // fall through to the catch-all $5000-$5FFF "open bus = 0".

            // Multiplier readback — most-significant byte and
            // least-significant byte of the 16-bit product.
            0x5205 => {
                let prod = u16::from(self.mul_a) * u16::from(self.mul_b);
                (prod & 0xFF) as u8
            }
            0x5206 => {
                let prod = u16::from(self.mul_a) * u16::from(self.mul_b);
                ((prod >> 8) & 0xFF) as u8
            }

            // IRQ status (and ack on read).
            0x5204 => {
                let mut v = 0u8;
                if self.irq_pending {
                    v |= 0x80;
                }
                if self.in_frame {
                    v |= 0x40;
                }
                self.irq_pending = false;
                v
            }

            // ExRAM CPU read window. Modes 10/11 are CPU-readable; modes
            // 00/01 are *also* CPU-readable per nesdev (writes are restricted
            // depending on rendering state, but reads always succeed).
            0x5C00..=0x5FFF => {
                let off = (addr - 0x5C00) as usize;
                self.exram[off]
            }

            // Other registers in `$5000-$5FFF` are write-only on real
            // hardware — return 0 (open bus is approximated as zero;
            // the lockstep bus latches its own open-bus value).
            0x5000..=0x5FFF => 0,

            // PRG-RAM at `$6000-$7FFF`: always 8 KiB, bank from `$5113`.
            0x6000..=0x7FFF => self.ram_read(self.prg_ram_target(addr)),

            // PRG-ROM / PRG-RAM windowed by `$5114-$5117`.
            0x8000..=0xFFFF => self.read_prg_window(addr),

            _ => 0,
        }
    }

    /// The byte [`Self::cpu_read`] would return, without its side effects:
    /// a debugger peek must neither acknowledge the scanline IRQ (`$5204`)
    /// nor reset the scanline state (`$FFFA` / `$FFFB`, v3.5.0).
    fn cpu_peek(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xFFFF => self.read_prg_window(addr),
            0x5204 => {
                (if self.irq_pending { 0x80 } else { 0 }) | (if self.in_frame { 0x40 } else { 0 })
            }
            // No PCM acknowledge from a peek.
            0x5010 => self.audio.peek_pcm_status() | self.revision_bit(),
            // No timer acknowledge from a peek either.
            0x5209 if self.revision == Mmc5Revision::Mmc5A => self.timer_status(),
            _ => self.cpu_read(addr),
        }
    }

    #[allow(clippy::too_many_lines)]
    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            // === Audio extension ($5000-$5015) ===
            // Pulse 1 (`$5000-$5003`). $5001 (sweep slot) is unused — MMC5
            // pulses have no sweep unit; write is silently absorbed so
            // round-tripping a memcpy of `$5000-$5003` stays no-op.
            0x5000 => self.audio.pulse1.write_ctrl(value),
            0x5001 => {} // no sweep unit on MMC5 pulse channels.
            0x5002 => self.audio.pulse1.write_timer_lo(value),
            0x5003 => self.audio.pulse1.write_timer_hi(value),
            // Pulse 2 (`$5004-$5007`).
            0x5004 => self.audio.pulse2.write_ctrl(value),
            0x5005 => {} // no sweep unit.
            0x5006 => self.audio.pulse2.write_timer_lo(value),
            0x5007 => self.audio.pulse2.write_timer_hi(value),
            // $5008-$500F: unused on real hardware (open bus). Absorb writes.
            0x5008..=0x500F => {}
            // $5010: PCM mode / IRQ. Bit 0 = mode (0 = write mode: `$5011`
            // feeds the DAC; 1 = read mode: `$8000-$BFFF` reads feed it).
            // Bit 7 = PCM IRQ enable. The trip is left alone (v3.7.4).
            0x5010 => {
                self.audio.pcm_ctrl = value;
            }
            // $5011: the 8-bit PCM DAC, write mode only; `$00` trips the IRQ
            // and leaves the DAC (v3.7.4, AO-2; was `value & 0x7F`, stored).
            0x5011 => self.audio.write_pcm_data(value),
            // $5012-$5014: unused.
            0x5012..=0x5014 => {}
            // $5015: per-channel length-enable. Bit 0 -> pulse 1, bit 1 ->
            // pulse 2. Other bits ignored (no DMC).
            0x5015 => {
                self.audio.pulse1.set_length_enabled((value & 0x01) != 0);
                self.audio.pulse2.set_length_enabled((value & 0x02) != 0);
            }

            // PRG mode.
            0x5100 => {
                self.prg_mode = value & 0x03;
            }
            // CHR mode.
            0x5101 => {
                self.chr_mode = value & 0x03;
            }
            // PRG-RAM protect (two-write magic pair).
            0x5102 => {
                self.prg_ram_protect_1 = value;
            }
            0x5103 => {
                self.prg_ram_protect_2 = value;
            }
            // ExRAM mode.
            0x5104 => {
                self.exram_mode = value & 0x03;
                // Switching modes invalidates any cached ExGrafix CHR
                // bank latch.
                self.ex_chr_bank_latch = None;
            }
            // Nametable mapping.
            0x5105 => {
                self.nametable_map = value;
                // Update mirroring summary for `current_mirroring`.
                self.current_mirroring_summary = nt_summary(value);
            }
            // Fill-mode tile.
            0x5106 => {
                self.fill_tile = value;
            }
            0x5107 => {
                self.fill_attr = value & 0x03;
            }
            // PRG-RAM bank select (v0: only the default single bank).
            0x5113 => {
                self.prg_ram_bank = value & 0x7F;
            }
            // PRG bank select 0..3 -> $5114..$5117.
            0x5114..=0x5117 => {
                let idx = (addr - 0x5114) as usize;
                self.prg_banks[idx] = PrgSlot { raw: value };
            }
            // Sprite CHR banks. Used for sprite tile fetches when 8x16
            // sprites are enabled.
            0x5120..=0x5127 => {
                let idx = (addr - 0x5120) as usize;
                self.sprite_chr_banks[idx] =
                    Self::chr_register(self.chr_mode, self.chr_upper, value);
                self.last_chr_write_was_sprite = true;
            }
            // BG CHR banks. Always used for BG tile fetches.
            0x5128..=0x512B => {
                let idx = (addr - 0x5128) as usize;
                self.bg_chr_banks[idx] = Self::chr_register(self.chr_mode, self.chr_upper, value);
                self.last_chr_write_was_sprite = false;
            }
            // Upper CHR bank bits, for the next writes to $5120-$512B.
            0x5130 => {
                self.chr_upper = value & 0x03;
            }
            // Vertical split-screen mode / scroll / CHR bank.
            // $5200 (mode): bit 7 = enable, bit 6 = side (0 = left, 1 = right),
            //               bits 4-0 = split tile column (0..=31).
            0x5200 => {
                self.split_enable = (value & 0x80) != 0;
                self.split_side_right = (value & 0x40) != 0;
                self.split_tile = value & 0x1F;
            }
            // $5201: vertical scroll within the alt region.
            0x5201 => {
                self.split_v_scroll = value;
            }
            // $5202: 4 KiB CHR bank for the alt region's BG pattern fetches.
            0x5202 => {
                self.split_chr_bank = value;
            }
            // Scanline IRQ compare value.
            0x5203 => {
                self.irq_compare = value;
            }
            // Scanline IRQ enable.
            0x5204 => {
                self.irq_enabled = (value & 0x80) != 0;
            }
            // Multiplier inputs.
            0x5205 => {
                self.mul_a = value;
            }
            0x5206 => {
                self.mul_b = value;
            }
            // MMC5A hardware timer (v3.7.4, wave 5 AO-12): "Each 8-bit value
            // is written directly to an internal 16-bit counter ...
            // Additional writes while the timer is running will directly
            // overwrite that portion of the counter." A `$5209` write starts
            // it "if the 16-bit timer value does not equal $0000"; a `$520A`
            // write does not. A count overwritten to `$0000` while running
            // stops without an IRQ (no `$0001` -> `$0000` transition), a case
            // the page does not cover.
            0x5209 if self.revision == Mmc5Revision::Mmc5A => {
                self.timer = (self.timer & 0xFF00) | u16::from(value);
                self.timer_running = self.timer != 0;
            }
            0x520A if self.revision == Mmc5Revision::Mmc5A => {
                self.timer = (self.timer & 0x00FF) | (u16::from(value) << 8);
                if self.timer == 0 {
                    self.timer_running = false;
                }
            }
            // ExRAM CPU writes. Behavior depends on mode and rendering
            // state; v0 simplifies:
            //   Mode 00/01: writable always (nametable mode — real hardware
            //               only allows during rendering, but games tend
            //               to update during VBL too; we accept writes).
            //   Mode 10:    writable always (general RAM).
            //   Mode 11:    read-only (writes ignored).
            0x5C00..=0x5FFF => {
                let off = (addr - 0x5C00) as usize;
                if (self.exram_mode & 0x03) != 0b11 {
                    self.exram[off] = value;
                }
            }
            // PRG-RAM at `$6000-$7FFF`.
            0x6000..=0x7FFF => {
                if self.prg_ram_writable()
                    && let RamTarget::At(off) = self.prg_ram_target(addr)
                {
                    self.ram_set(off, value);
                }
            }
            // PRG window writes (PRG-RAM banks may be mapped here).
            0x8000..=0xFFFF => self.write_prg_window(addr, value),

            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        // MMC5 CHR / nametable reads have no side effect here. Since v3.5.0
        // its scanline detection watches every PPU read through
        // `notify_ppu_read` (the bus reports them because `snoops_ppu_reads`
        // is true), not this method; `notify_scanline_start` /
        // `notify_vblank` only bound the render window. A v3.2.0 import
        // moved a nametable-snoop detector into this method, but the
        // lockstep bus never routes nametable fetches through `ppu_read`
        // (they go via `peek_nametable`), so the IRQ stopped firing in real
        // play; reverted (`external_mmc5_*` caught it).
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr, true);
                let len = self.chr.len();
                self.chr[off % len]
            }
            0x2000..=0x3EFF => {
                // Fill / ExRAM / CIRAM is decided by `$5105`. The lockstep
                // bus's PPU calls `peek_nametable` first; this `ppu_read`
                // path is only used by the test bus and direct mapper
                // probes, so we still service the same logic here.
                let (src, local) = self.nt_resolve(addr);
                match src {
                    NtSource::CiramA => self.vram[local],
                    NtSource::CiramB => self.vram[NAMETABLE_SIZE + local],
                    NtSource::ExRam => {
                        if self.exram_is_nametable() {
                            self.exram[local]
                        } else {
                            0
                        }
                    }
                    NtSource::Fill => {
                        if local < 0x03C0 {
                            self.fill_tile
                        } else {
                            let a = self.fill_attr & 0x03;
                            (a << 6) | (a << 4) | (a << 2) | a
                        }
                    }
                }
            }
            _ => 0,
        }
    }

    fn ppu_read_sprite(&mut self, addr: u16) -> u8 {
        self.ppu_peek_sprite(addr)
    }

    fn ppu_peek_sprite(&self, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let off = self.chr_offset_sprite(addr);
        let len = self.chr.len();
        self.chr[off % len]
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    let off = self.chr_offset(addr, false);
                    let len = self.chr.len();
                    self.chr[off % len] = value;
                }
            }
            0x2000..=0x3EFF => {
                let (src, local) = self.nt_resolve(addr);
                match src {
                    NtSource::CiramA => self.vram[local] = value,
                    NtSource::CiramB => self.vram[NAMETABLE_SIZE + local] = value,
                    NtSource::ExRam => {
                        if self.exram_is_nametable() {
                            self.exram[local] = value;
                        }
                    }
                    NtSource::Fill => {
                        // Fill mode is a read-only synthetic surface; ignore.
                    }
                }
            }
            _ => {}
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        // CIRAM-bound mapping. For ExRAM and fill mode, the PPU consults
        // `nametable_fetch` first (returning a synthesized byte and
        // bypassing the CIRAM read entirely); this path is only used as a
        // fallback / for callers that have not adopted that hook.
        let (src, local) = self.nt_resolve(addr);
        let bank = match src {
            NtSource::CiramA | NtSource::ExRam | NtSource::Fill => 0,
            NtSource::CiramB => 1,
        };
        (bank * NAMETABLE_SIZE + local) as u16
    }

    fn serves_nametables(&self) -> bool {
        true
    }

    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        // Vertical split-screen: when the current BG fetch group has been
        // marked as inside the alt region (split CHR bank latched), the
        // NT and AT bytes come from ExRAM regardless of the $5105 mapping
        // for the synthesized $2000-$23FF address the PPU passes in.
        // Like the CHR half in `chr_offset`, this is a substitution to
        // fetches made while the PPU renders: outside that predicate a
        // `$2007` nametable read follows `$5105`, whatever the last tile
        // latched (`T-MMC5-LATCH-VBLANK`; before v3.5.1 the latch applied
        // whenever it was set).
        if self.render_window && self.ppu_rendering && self.split_chr_bank_latch.is_some() {
            let local = (addr as usize) & (NAMETABLE_SIZE - 1);
            return Some(self.exram[local & (EXRAM_SIZE - 1)]);
        }
        self.mapped_nametable_byte(addr)
    }

    /// The `$5105` mapping alone. The split's substitution belongs to the tile
    /// being fetched, so a view that followed it showed `ExRAM` across all four
    /// tables whenever the emulation stopped inside the split, and the real
    /// tables otherwise (`T-DEBUGGER-MMC5-SPLIT-PEEK`).
    fn nametable_peek(&mut self, addr: u16) -> Option<u8> {
        self.mapped_nametable_byte(addr)
    }

    /// The bank set background fetches use (`Mmc5::non_sprite_set`'s rules
    /// for a rendering fetch), without the split's or `ExGrafix`'s bank latched
    /// for the tile in progress. With `ExGrafix` on each tile has a bank of its
    /// own, which one answer per address cannot give: a view of it shows the
    /// right tile numbers drawn from the ordinary banks.
    fn bg_pattern_peek(&self, addr: u16) -> u8 {
        let set = if self.ppu_sprites_8x16 {
            ChrSet::B
        } else {
            ChrSet::A
        };
        self.chr[self.chr_set_offset(addr & 0x1FFF, set) % self.chr.len()]
    }

    /// The split region's nametable is `ExRAM` and its patterns come from the
    /// 4 KiB bank in `$5202`, exactly as `bg_split_state`, `nametable_fetch` and
    /// `chr_offset` serve them during the fetches.
    fn split_region_peek(&self, addr: u16) -> Option<u8> {
        if !self.split_enable {
            return None;
        }
        Some(if addr < 0x2000 {
            let off = self.chr_4k_offset(usize::from(self.split_chr_bank), addr);
            self.chr[off % self.chr.len()]
        } else {
            self.exram[usize::from(addr) & (EXRAM_SIZE - 1)]
        })
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        let (src, local) = self.nt_resolve(addr);
        match src {
            NtSource::CiramA | NtSource::CiramB => {
                // Defer to the PPU's CIRAM write.
                false
            }
            NtSource::ExRam => {
                if self.exram_is_nametable() {
                    self.exram[local] = value;
                }
                // Even when ExRAM-as-NT is not active for the current
                // mode, `$5105` pointing at ExRAM masks the CIRAM write —
                // real hardware drops it on the floor. We absorb it.
                true
            }
            NtSource::Fill => {
                // Fill mode: writes are dropped (read-only synthetic).
                true
            }
        }
    }

    fn peek_ex_attribute(&mut self, v: u16) -> Option<ExAttribute> {
        // ExGrafix is `$5104` mode 01.
        if (self.exram_mode & 0x03) != 0b01 {
            // Clear the chr-bank latch so subsequent BG fetches use the
            // standard BG bank registers.
            self.ex_chr_bank_latch = None;
            return None;
        }
        // The current tile within the active nametable is encoded in the
        // low 12 bits of v: low 5 = coarse-X, next 5 = coarse-Y, next 2 =
        // nametable select. ExRAM is 1 KiB and indexed by the same 10-bit
        // tile coordinate (32 cols * 30 rows = 960; ExRAM is 1024 — we
        // mod by 1024 to avoid OOB on the unused 64 entries).
        let coarse_x = (v & 0x001F) as usize;
        let coarse_y = ((v >> 5) & 0x001F) as usize;
        let tile_idx = (coarse_y * 32 + coarse_x) & (EXRAM_SIZE - 1);
        let byte = self.exram[tile_idx];
        // Bits 7-6 = palette (2 bits).
        let palette = (byte >> 6) & 0x03;
        // Bits 5-0 = upper 6 bits of the CHR bank for this tile.
        // Combined with `$5130` upper 2 bits (low 2 bits of `chr_upper`)
        // shifted left by 6 to form an 8-bit raw bank — but per nesdev
        // the ExGrafix CHR bank is 4 KiB units, with `$5130` bits 1-0
        // as the topmost 2 of an 8-bit bank index.
        let bank_low6 = u16::from(byte & 0x3F);
        let bank_high2 = u16::from(self.chr_upper & 0x03) << 6;
        let bank4k = bank_low6 | bank_high2;
        // Latch internally so the BG pattern fetches in this tile use it.
        self.ex_chr_bank_latch = Some(bank4k);
        Some(ExAttribute {
            palette,
            chr_bank: bank4k,
        })
    }

    fn bg_split_state(&mut self, scanline_y: u16, coarse_x: u16) -> Option<BgSplitState> {
        // `nesdev_wiki/MMC5.xhtml`, "Vertical Split Mode ($5200)": "Extended RAM
        // mode ($5104) should be set to %00 or %01. RAM modes %10 or %11
        // disable split mode." (v3.8.0, T-MMC5-SPLIT.)
        if !self.split_enable || !self.exram_is_nametable() {
            // Drop any stale CHR latch from the previous tile group.
            self.split_chr_bank_latch = None;
            return None;
        }
        // Decide whether this tile column is in the alt region.
        // `split_side_right == false` (bit 6 = 0): alt region = columns < split_tile.
        // `split_side_right == true`              : alt region = columns >= split_tile.
        let cx = (coarse_x & 0x1F) as u8;
        let split_tile = self.split_tile & 0x1F;
        let in_alt = if self.split_side_right {
            cx >= split_tile
        } else {
            cx < split_tile
        };
        if !in_alt {
            self.split_chr_bank_latch = None;
            return None;
        }

        // Compute the alt region's logical row from the current scanline +
        // $5201 vertical scroll. The alt region is a flat 32x30 nametable
        // backed by ExRAM (`$5C00-$5FBF` for NT bytes, `$5FC0-$5FFF` for
        // attributes). Scrolling wraps at 240.
        let y_in_region = (u16::from(self.split_v_scroll) + scanline_y) % 240;
        let coarse_y = (y_in_region / 8) & 0x1F;
        let fine_y = (y_in_region % 8) as u8;

        // Synthesize an NT byte address inside the $2000-$23FF window — the
        // PPU's `peek_nametable` (calling `nametable_fetch`) will route this
        // to ExRAM (the alt region is *always* sourced from ExRAM, regardless
        // of $5105 — see nesdev MMC5 §"Vertical split mode").
        //
        // We anchor the address inside NT0 so the PPU's loopy-style decoding
        // (`coarse_y * 32 + coarse_x`) lands at the correct ExRAM index.
        // Our `nametable_fetch` below treats split-active addresses inside
        // NT0 specially.
        let nt_addr = 0x2000 | (coarse_y << 5) | u16::from(cx);
        let at_addr = 0x23C0 | ((coarse_y >> 2) << 3) | u16::from(cx >> 2);

        // Latch the $5202 4 KiB CHR bank for the pattern fetches in this
        // 8-dot group.
        self.split_chr_bank_latch = Some(self.split_chr_bank);

        Some(BgSplitState {
            nt_addr,
            at_addr,
            fine_y,
            chr_bank: self.split_chr_bank,
        })
    }

    fn current_mirroring(&self) -> Mirroring {
        self.current_mirroring_summary
    }

    fn set_mmc5_revision(&mut self, revision: Mmc5Revision) -> bool {
        self.set_revision(revision);
        true
    }

    /// The console's RESET. The MMC5A timer: "If the MMC5 detects a reset,
    /// it clears the timer if active, and it clears the IRQ and IRQ flag if
    /// set" (v3.7.4, wave 5 AO-12). The letterless MMC5's timer fields never
    /// leave zero, so this changes nothing there. The other "reset detection
    /// is used" registers are not modelled (unchanged).
    fn reset(&mut self) {
        self.clear_timer();
    }

    fn notify_a12(&mut self, _level: bool) {
        // MMC5 does NOT use A12 for IRQ — it has its own scanline detector.
        // Intentionally empty.
    }

    fn notify_cpu_cycle(&mut self) {
        // v3.5.0 — the in-frame flag's idle rule, once per CPU cycle (M2):
        // "This is detected when 3 CPU cycles pass without a PPU read having
        // occurred (PPU /RD has not been low during the last 3 M2 rises)."
        // While rendering, the PPU reads every second dot and a CPU cycle
        // spans three (3.2 on PAL), so every cycle sees a read and the count
        // stays 0; it reaches 3 a few dots into line 240, or three cycles
        // after rendering stops. The pseudocode also forgets the last
        // address ("lastAddress := undefined"), which is what keeps the
        // pre-render line from being detected.
        if self.det_read_this_cycle {
            self.det_idle_cycles = 0;
        } else if self.det_idle_cycles < 3 {
            self.det_idle_cycles += 1;
            if self.det_idle_cycles == 3 {
                self.in_frame = false;
                self.reset_matcher();
                // v3.6.1 (`T-MMC5-WINDOW-END`): with rendering enabled, an
                // idle M2 run happens only once the PPU stops fetching, a
                // few dots into post-render line 240 (or at vertical blank),
                // so the background-fetch window closes here too, as the
                // in-frame flag does. Before v3.6.1 it closed only at
                // `notify_vblank`, so a `$2007` access on line 240 could still
                // take the split or extended-attribute substitution. An idle
                // run caused by a `$2001` disable (rendering off) leaves the
                // window as it was, so a mid-frame re-enable fetches with the
                // same CHR set choice as before.
                if self.ppu_rendering {
                    self.render_window = false;
                }
            }
        }
        self.det_read_this_cycle = false;
        // MMC5A timer (v3.7.4, wave 5 AO-12); never running on the letterless
        // MMC5, so one predictable branch there.
        self.clock_timer();
        // The audio extension's two pulse channels tick their 11-bit timer /
        // duty sequencer every *other* CPU cycle, as the 2A03 pulses do. Their
        // envelope and length counter run on the MMC5's own M2/7424 frame
        // clock (v3.7.4, AO-1), advanced here once per M2 cycle; before
        // v3.7.4 they followed the 2A03's quarter and half frame events, and
        // so the `$4017` mode, which the chip never sees.
        #[cfg(feature = "mapper-audio")]
        {
            self.audio_apu_phase = !self.audio_apu_phase;
            if self.audio_apu_phase {
                self.audio.pulse1.clock_timer();
                self.audio.pulse2.clock_timer();
            }
            self.audio.clock_frame_divider();
        }
    }

    #[cfg(feature = "mapper-audio")]
    fn mix_audio(&mut self) -> i32 {
        // v2.1.6 — hardware-accurate levels. The nesdev wiki §"MMC5 audio" and
        // Mesen2 both note the MMC5 pulses use the SAME DAC/gain as the 2A03
        // pulses, so a full-volume MMC5 square must be ~equal in loudness to a full-volume
        // 2A03 square. A single pulse toggling 0↔15 must therefore swing the
        // mixer by ~`0.1488 * 65536 ≈ 9755` raw units (the 2A03
        // `pulse_table[15]` amplitude after the bus's `/65536` normalization)
        // — i.e. a per-pulse scale of `9755/15 ≈ 650`. The raw PCM keeps its
        // documented ~half-gain per step (`40 ≈ 650/16`); v3.7.4 widened the
        // DAC to 8 bits and stopped read mode from silencing it. Peak stays
        // in range: `(15+15)*650 + 255*40 - 12290 = 17410 < i16::MAX`. See
        // `docs/mappers.md` §MMC5 audio. The math lives in
        // [`Mmc5Audio::mix`], shared with the NSF path so it cannot drift.
        i32::from(self.audio.mix())
    }

    fn snoops_ppu_reads(&self) -> bool {
        true
    }

    fn notify_ppu_read(&mut self, addr: u16) {
        // v3.5.0 — the page's detector, one PPU read at a time ("On every PPU
        // read -- PPU /RD falling edge").
        self.det_read_this_cycle = true;
        if self.det_armed {
            // The read after the third match is the detection point, whatever
            // its address: the attribute fetch at PPU cycle 4.
            self.det_armed = false;
            self.scanline_detected();
        }
        if (0x2000..=0x2FFF).contains(&addr) && addr == self.det_last_addr {
            if self.det_match_count < 2 {
                self.det_match_count += 1;
                if self.det_match_count == 2 {
                    self.det_armed = true;
                }
            }
        } else {
            self.det_match_count = 0;
        }
        self.det_last_addr = addr;
    }

    fn notify_scanline_start(&mut self) {
        // Since v3.5.0 this no longer counts scanlines (the detector in
        // `notify_ppu_read` does); it only opens the background-fetch window
        // the 8x16 CHR-set choice uses, exactly where `in_frame` used to be
        // set, so no CHR fetch moves.
        self.render_window = true;
    }

    fn notify_ppu_register_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x2000 => {
                self.ppu_sprites_8x16 = value & 0x20 != 0;
                // "being in 8x8 resets what set of registers was written
                // last" (loopy's hardware result): 8x16 then uses the A set
                // for `$2007` until the B set is written again.
                if !self.ppu_sprites_8x16 {
                    self.last_chr_write_was_sprite = true;
                }
            }
            0x2001 => {
                let enabled = value & 0x18 != 0;
                if !enabled {
                    // "(On every CPU write) if address == $2001 and
                    // (value & $18) == 0: inFrame := false, lastAddress :=
                    // undefined."
                    self.in_frame = false;
                    self.reset_matcher();
                } else if !self.ppu_rendering {
                    // "when the MMC5 believes that $2001 bits 3 and 4 are
                    // both clear and then either one of them gets set": in
                    // frame cleared, IRQ acknowledged, counter reset. ("The
                    // transition from disabled to enabled resets the scanline
                    // counter.")
                    self.leave_frame_and_acknowledge();
                    // v3.6.1 (CodeRabbit on #639): restart the idle count, so
                    // the fetch window's idle close (`notify_cpu_cycle`) can
                    // fire for THIS rendering-on stretch. Rendering switched
                    // off long enough saturates the count at 3 with the window
                    // deliberately kept open; re-enabled on post-render line
                    // 240, with no fetch to clear the count, it would never
                    // reach 3 again and the window would stay open until
                    // vertical blank. Nothing else the count drives can
                    // change: in-frame is already clear and the matcher was
                    // reset by the disable.
                    self.det_idle_cycles = 0;
                }
                self.ppu_rendering = enabled;
            }
            _ => {}
        }
    }

    fn notify_vblank(&mut self) {
        // Vertical blank closes the background-fetch window (the 8x16
        // CHR-set choice). The `$5204` in-frame flag no longer follows this
        // since v3.5.0: it clears on the idle rule, early on line 240.
        self.render_window = false;
    }

    fn irq_pending(&self) -> bool {
        // Two sources drive the one cartridge /IRQ line: the scanline IRQ
        // and, since v3.7.4 (AO-2), the PCM IRQ (trip AND enable).
        // Since v3.7.4 (wave 5 AO-12), also the MMC5A timer IRQ: "This
        // register's IRQ operation is completely independent from register
        // $5204."
        (self.irq_pending && self.irq_enabled)
            || self.audio.pcm_irq()
            || (self.timer_irq && matches!(self.revision, Mmc5Revision::Mmc5A))
    }

    fn irq_acknowledge(&mut self) {
        // MMC5 acks via reading $5204 (scanline) or $5010 (PCM); we don't
        // ack here.
    }

    fn debug_pcm_dac(&self) -> Option<(u8, bool)> {
        // v3.7.4: the DAC level and the trip, read without the `$5010`
        // acknowledge (see the trait method).
        Some((self.audio.pcm_sample, self.audio.pcm_irq_trip))
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: 5,
            name: "MMC5".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("mode".into(), format!("{}", self.prg_mode)));
        for (i, slot) in self.prg_banks.iter().enumerate() {
            info.prg_banks
                .push((format!("$5114+{i}"), format!("{:#04x}", slot.raw)));
        }
        info.chr_banks
            .push(("mode".into(), format!("{}", self.chr_mode)));
        for (i, b) in self.bg_chr_banks.iter().enumerate() {
            info.chr_banks.push((format!("BG{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.sprite_chr_banks.iter().enumerate() {
            info.chr_banks.push((format!("SP{i}"), format!("{b:#04x}")));
        }
        info.irq_state
            .push(("compare".into(), format!("{:#04x}", self.irq_compare)));
        info.irq_state
            .push(("scanline".into(), format!("{:#04x}", self.scanline_counter)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info.irq_state
            .push(("pending".into(), format!("{}", self.irq_pending)));
        info.irq_state
            .push(("in_frame".into(), format!("{}", self.in_frame)));
        // v3.7.4 (AO-2): the PCM IRQ, the cartridge line's second source.
        info.irq_state
            .push(("pcm_trip".into(), format!("{}", self.audio.pcm_irq_trip)));
        info.irq_state.push((
            "pcm_enabled".into(),
            format!("{}", self.audio.pcm_ctrl & 0x80 != 0),
        ));
        info.irq_state.push((
            "detector".into(),
            format!(
                "match={} armed={} idle={}",
                self.det_match_count, self.det_armed, self.det_idle_cycles
            ),
        ));
        info.extra
            .push(("nt_map".into(), format!("{:#04x}", self.nametable_map)));
        info.extra
            .push(("exram_mode".into(), format!("{}", self.exram_mode)));
        info.extra.push((
            "split".into(),
            format!(
                "en={} tile={} v={} chr={}",
                self.split_enable, self.split_tile, self.split_v_scroll, self.split_chr_bank
            ),
        ));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            128 + self.prg_ram.len() + self.vram.len() + self.exram.len() + self.chr.len(),
        );
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_mode);
        out.push(self.chr_mode);
        out.push(self.prg_ram_protect_1);
        out.push(self.prg_ram_protect_2);
        out.push(self.exram_mode);
        out.push(self.nametable_map);
        out.push(self.fill_tile);
        out.push(self.fill_attr);
        out.push(self.prg_ram_bank);
        for slot in &self.prg_banks {
            out.push(slot.raw);
        }
        for &b in &self.bg_chr_banks {
            out.extend_from_slice(&b.to_le_bytes());
        }
        for &b in &self.sprite_chr_banks {
            out.extend_from_slice(&b.to_le_bytes());
        }
        out.push(self.chr_upper);
        out.push(u8::from(self.last_chr_write_was_sprite));
        out.push(u8::from(self.ppu_sprites_8x16));
        out.push(u8::from(self.ppu_rendering));
        // ExGrafix CHR bank latch: 1 byte tag (0/1 = absent/present)
        // followed by 2 bytes of bank value.
        if let Some(b) = self.ex_chr_bank_latch {
            out.push(1);
            out.extend_from_slice(&b.to_le_bytes());
        } else {
            out.push(0);
            out.extend_from_slice(&[0u8, 0u8]);
        }
        // Vertical split-screen state ($5200-$5202) — added in v3.
        // 6 bytes total: split_enable | split_side_right | split_tile |
        //                split_v_scroll | split_chr_bank | latch_tag(+1 byte value).
        out.push(u8::from(self.split_enable));
        out.push(u8::from(self.split_side_right));
        out.push(self.split_tile);
        out.push(self.split_v_scroll);
        out.push(self.split_chr_bank);
        if let Some(b) = self.split_chr_bank_latch {
            out.push(1);
            out.push(b);
        } else {
            out.push(0);
            out.push(0);
        }
        out.push(self.irq_compare);
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_pending));
        out.push(u8::from(self.in_frame));
        out.push(self.scanline_counter);
        out.push(self.mul_a);
        out.push(self.mul_b);
        out.push(self.current_mirroring_summary as u8);
        out.extend_from_slice(&self.prg_ram[..self.stated_ram]);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.exram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        // v4 tail: audio extension state (30 bytes).
        out.push(u8::from(self.audio_apu_phase));
        self.audio.write_tail(&mut out);
        // v5 tail (v2.7.2): the superset's extra PRG-RAM pages.
        out.extend_from_slice(&self.prg_ram[self.stated_ram..]);
        // v7 tail (v3.5.0): the scanline detector, DETECTOR_TAIL_LEN bytes.
        out.extend_from_slice(&self.det_last_addr.to_le_bytes());
        out.push(self.det_match_count);
        out.push(u8::from(self.det_armed));
        out.push(self.det_idle_cycles);
        out.push(u8::from(self.det_read_this_cycle));
        out.push(u8::from(self.render_window));
        // v8 tail (v3.7.4): the MMC5 audio frame divider and the PCM IRQ
        // trip, V8_TAIL_LEN bytes.
        out.extend_from_slice(&self.audio.frame_divider.to_le_bytes());
        out.push(u8::from(self.audio.pcm_irq_trip));
        // v9 tail (v3.7.4, wave 5 AO-12): the MMC5A timer, V9_TAIL_LEN bytes.
        out.extend_from_slice(&self.timer.to_le_bytes());
        out.push(u8::from(self.timer_running));
        out.push(u8::from(self.timer_irq));
        out
    }

    #[allow(clippy::too_many_lines)]
    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_part = if self.chr_is_ram { self.chr.len() } else { 0 };
        // Scalar layout:
        //   1 (version) + 9 (prg_mode..prg_ram_bank) + 4 (prg_banks)
        //   + 8 (4 * 2 bytes BG) + 16 (8 * 2 bytes sprite)
        //   + 1 (chr_upper) + 1 (last_chr_write_was_sprite)
        //   + 2 (ppu_sprites_8x16, ppu_rendering; v6)
        //   + 1 (ex_chr_bank_latch tag) + 2 (ex_chr_bank_latch value)
        //   + 1 (irq_compare) + 1 (irq_enabled) + 1 (irq_pending)
        //   + 1 (in_frame) + 1 (scanline_counter) + 1 (mul_a) + 1 (mul_b)
        //   + 1 (mirroring_summary)
        // v3 adds 7 bytes for vertical split state:
        //   split_enable + split_side_right + split_tile + split_v_scroll
        //   + split_chr_bank + split_chr_bank_latch (tag + value)
        let scalar_len: usize =
            1 + 9 + 4 + 8 + 16 + 1 + 1 + 2 + 1 + 2 + 7 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1;
        let core_expected =
            scalar_len + self.stated_ram + self.vram.len() + self.exram.len() + chr_part;
        // Only the current version is read (v2.9.8, ADR 0042): v3 (no audio
        // tail) and v4 (no superset pages) used to load with those parts at
        // their defaults. v5 (v2.9.8, no `$2000` / `$2001` snoop) is refused
        // too: a v5 state restored with 8x8 assumed would draw an 8x16 game
        // from the wrong bank set until its next `$2000` write. v6 (v3.4.x
        // and earlier) is refused as well: its `in_frame` and
        // `scanline_counter` are the old line counter's, a line ahead of the
        // v3.5.0 detector's, and it carries no detector state.
        // v8 (v3.7.4) loads v7 too: v8 only appends the audio frame divider
        // and the PCM IRQ trip, which a v7 state restores at power-on values
        // (phase 0, trip clear).
        let version = if data.is_empty() { 0 } else { data[0] };
        if !(OLDEST_LOADABLE_VERSION..=SAVE_STATE_VERSION).contains(&version) {
            return Err(MapperError::UnsupportedVersion(version));
        }
        let v8_tail = if version >= 8 { V8_TAIL_LEN } else { 0 };
        let v9_tail = if version >= 9 { V9_TAIL_LEN } else { 0 };
        let expected = core_expected
            + 1
            + Mmc5Audio::TAIL_LEN
            + (self.prg_ram.len() - self.stated_ram)
            + DETECTOR_TAIL_LEN
            + v8_tail
            + v9_tail;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // Validate EVERY refusable field before assigning any (docs/mappers.md
        // rule 12): an error returned halfway through used to leave the banks,
        // PRG-RAM, nametables, ExRAM and audio of the refused state in place
        // under the old detector (Antigravity on #654). The scalar block ends
        // `.. in_frame, scanline_counter, mul_a, mul_b, mirroring`, so the
        // counter sits four bytes before its end and the mirroring tag on its
        // last byte; the detector tail is the last `DETECTOR_TAIL_LEN` bytes.
        // `load_state_refuses_detector_values_the_board_cannot_produce` finds
        // each offset by diffing two saves, so a layout change that moves one
        // fails that test rather than these indices going quietly stale.
        let scanline = data[scalar_len - 4];
        // The counter resets on reaching 240 (`scanline_detected`), so 239 is
        // the largest value it can hold; a larger one would count past the
        // 240 reset and never leave the frame.
        if scanline > 239 {
            return Err(MapperError::Invalid(format!(
                "MMC5 scanline counter {scanline} is past 239"
            )));
        }
        let mirroring = match data[scalar_len - 1] {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleScreenA,
            3 => Mirroring::SingleScreenB,
            4 => Mirroring::FourScreen,
            5 => Mirroring::MapperControlled,
            other => {
                return Err(MapperError::Invalid(format!(
                    "unknown mirroring tag {other}"
                )));
            }
        };
        // The detector's two counters saturate at 2 (matching reads) and 3
        // (idle cycles), so a larger value is one it cannot produce and is
        // refused rather than clamped (the closed-PR review sweep of #624).
        let det_at = expected - v9_tail - v8_tail - DETECTOR_TAIL_LEN;
        let det = &data[det_at..det_at + DETECTOR_TAIL_LEN];
        if det[2] > 2 || det[4] > 3 {
            return Err(MapperError::Invalid(format!(
                "MMC5 detector counts out of range (match {}, idle {})",
                det[2], det[4]
            )));
        }
        // The audio frame divider wraps to 0 on reaching 7424, so it never
        // holds more than 7423 (v8).
        let (frame_divider, pcm_irq_trip) = if version >= 8 {
            let v8 = &data[expected - v9_tail - V8_TAIL_LEN..expected - v9_tail];
            let d = u16::from_le_bytes([v8[0], v8[1]]);
            if d >= MMC5_AUDIO_FRAME_DIVIDER {
                return Err(MapperError::Invalid(format!(
                    "MMC5 audio frame divider {d} is past {}",
                    MMC5_AUDIO_FRAME_DIVIDER - 1
                )));
            }
            // The trip is one latch bit.
            if v8[2] > 1 {
                return Err(MapperError::Invalid(format!(
                    "MMC5 PCM IRQ trip byte {} is not 0 or 1",
                    v8[2]
                )));
            }
            (d, v8[2] != 0)
        } else {
            (0, false)
        };
        // The MMC5A timer (v9): two flags, and a running timer always holds a
        // non-zero count (it stops on reaching `$0000`).
        let (timer, timer_running, timer_irq) = if version >= 9 {
            let v9 = &data[expected - V9_TAIL_LEN..];
            let t = u16::from_le_bytes([v9[0], v9[1]]);
            if v9[2] > 1 || v9[3] > 1 || (v9[2] == 1 && t == 0) {
                return Err(MapperError::Invalid(format!(
                    "MMC5A timer state {v9:02X?} is not one the chip can hold"
                )));
            }
            (t, v9[2] != 0, v9[3] != 0)
        } else {
            (0, false, false)
        };
        let mut cur = 1usize;
        self.prg_mode = data[cur];
        cur += 1;
        self.chr_mode = data[cur];
        cur += 1;
        self.prg_ram_protect_1 = data[cur];
        cur += 1;
        self.prg_ram_protect_2 = data[cur];
        cur += 1;
        self.exram_mode = data[cur];
        cur += 1;
        self.nametable_map = data[cur];
        cur += 1;
        self.fill_tile = data[cur];
        cur += 1;
        self.fill_attr = data[cur];
        cur += 1;
        self.prg_ram_bank = data[cur];
        cur += 1;
        for slot in &mut self.prg_banks {
            slot.raw = data[cur];
            cur += 1;
        }
        for b in &mut self.bg_chr_banks {
            *b = u16::from_le_bytes([data[cur], data[cur + 1]]);
            cur += 2;
        }
        for b in &mut self.sprite_chr_banks {
            *b = u16::from_le_bytes([data[cur], data[cur + 1]]);
            cur += 2;
        }
        for b in self
            .bg_chr_banks
            .iter_mut()
            .chain(&mut self.sprite_chr_banks)
        {
            if version < 10 {
                let [value, upper] = b.to_le_bytes();
                *b = Self::chr_register(self.chr_mode, upper, value);
            }
            *b &= 0x03FF;
        }
        self.chr_upper = data[cur];
        cur += 1;
        self.last_chr_write_was_sprite = data[cur] != 0;
        cur += 1;
        self.ppu_sprites_8x16 = data[cur] != 0;
        cur += 1;
        self.ppu_rendering = data[cur] != 0;
        cur += 1;
        // ExGrafix CHR bank latch: tag + 2-byte value.
        let tag = data[cur];
        cur += 1;
        let bank_lo = data[cur];
        let bank_hi = data[cur + 1];
        cur += 2;
        self.ex_chr_bank_latch = if tag != 0 {
            Some(u16::from_le_bytes([bank_lo, bank_hi]))
        } else {
            None
        };
        // v3: vertical split state.
        self.split_enable = data[cur] != 0;
        cur += 1;
        self.split_side_right = data[cur] != 0;
        cur += 1;
        self.split_tile = data[cur] & 0x1F;
        cur += 1;
        self.split_v_scroll = data[cur];
        cur += 1;
        self.split_chr_bank = data[cur];
        cur += 1;
        let split_tag = data[cur];
        cur += 1;
        let split_lat = data[cur];
        cur += 1;
        self.split_chr_bank_latch = if split_tag != 0 {
            Some(split_lat)
        } else {
            None
        };
        self.irq_compare = data[cur];
        cur += 1;
        self.irq_enabled = data[cur] != 0;
        cur += 1;
        self.irq_pending = data[cur] != 0;
        cur += 1;
        self.in_frame = data[cur] != 0;
        cur += 1;
        debug_assert_eq!(cur, scalar_len - 4, "scanline counter offset");
        self.scanline_counter = scanline;
        cur += 1;
        self.mul_a = data[cur];
        cur += 1;
        self.mul_b = data[cur];
        cur += 1;
        self.current_mirroring_summary = mirroring;
        cur += 1;
        let stated = self.stated_ram;
        self.prg_ram[..stated].copy_from_slice(&data[cur..cur + stated]);
        cur += stated;
        let vram_len = self.vram.len();
        self.vram.copy_from_slice(&data[cur..cur + vram_len]);
        cur += vram_len;
        let exram_len = self.exram.len();
        self.exram.copy_from_slice(&data[cur..cur + exram_len]);
        cur += exram_len;
        if self.chr_is_ram {
            let chr_len = self.chr.len();
            self.chr.copy_from_slice(&data[cur..cur + chr_len]);
            cur += chr_len;
        }
        // v4 tail: the audio extension.
        self.audio_apu_phase = data[cur] != 0;
        cur += 1;
        self.audio
            .read_tail(&data[cur..cur + Mmc5Audio::TAIL_LEN])?;
        cur += Mmc5Audio::TAIL_LEN;
        // v5 tail: the superset pages.
        let n = self.prg_ram.len() - stated;
        self.prg_ram[stated..].copy_from_slice(&data[cur..cur + n]);
        cur += n;
        // v7 tail: the scanline detector, validated above.
        debug_assert_eq!(cur, det_at, "detector offset");
        self.det_last_addr = u16::from_le_bytes([data[cur], data[cur + 1]]);
        self.det_match_count = data[cur + 2];
        self.det_armed = data[cur + 3] != 0;
        self.det_idle_cycles = data[cur + 4];
        self.det_read_this_cycle = data[cur + 5] != 0;
        self.render_window = data[cur + 6] != 0;
        // v8 tail, validated above (power-on values for a v7 state).
        self.audio.frame_divider = frame_divider;
        self.audio.pcm_irq_trip = pcm_irq_trip;
        self.timer = timer;
        self.timer_running = timer_running;
        self.timer_irq = timer_irq;
        // The revision is configuration and survives the load; a letterless
        // MMC5 drops timer state saved under the MMC5A (Antigravity / Codex
        // on #729).
        if matches!(self.revision, Mmc5Revision::Mmc5) {
            self.clear_timer();
        }
        Ok(())
    }
}

/// Decode `$5105` into a coarse `Mirroring` summary for `current_mirroring`.
/// MMC5 supports per-1KiB nametable mapping that `Mirroring` cannot fully
/// represent; we collapse common cases:
///   `0b01_00_01_00` (NT_A/B/A/B) -> Vertical
///   `0b00_00_01_01` (NT_A/A/B/B) -> Horizontal (well, the inverse of...)
///   `0b00_00_00_00` -> SingleScreenA
///   `0b01_01_01_01` -> SingleScreenB
/// For more exotic mappings we report `MapperControlled`.
fn nt_summary(byte: u8) -> Mirroring {
    match byte {
        0x44 /* 0b01_00_01_00 */ => Mirroring::Vertical,
        0x50 /* 0b01_01_00_00 */ => Mirroring::Horizontal,
        0x00 => Mirroring::SingleScreenA,
        0x55 /* 0b01_01_01_01 */ => Mirroring::SingleScreenB,
        _ => Mirroring::MapperControlled,
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    #[cfg(feature = "mapper-audio")]
    use crate::mapper::MapperFrameEvents;

    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * PRG_BANK_8K];
        for b in 0..banks_8k {
            // Mark the start of each 8 KiB page with its bank index so we
            // can verify banking math.
            v[b * PRG_BANK_8K] = b as u8;
            // Mark the last byte of each page with bank index XOR 0xFF.
            v[(b + 1) * PRG_BANK_8K - 1] = !(b as u8);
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

    fn fresh(prg_banks: usize, chr_banks: usize) -> Mmc5 {
        Mmc5::new(
            synth_prg(prg_banks),
            synth_chr(chr_banks),
            Mirroring::Vertical,
            0,
        )
        .unwrap()
    }

    #[test]
    fn power_on_defaults_to_prg_mode_3_with_last_bank_at_e000() {
        let mut m = fresh(8, 8);
        // Default: PRG mode 3 (4x8K), $5117 -> last bank ROM. $E000 should
        // read bank 7's first byte (= 7).
        assert_eq!(m.cpu_read(0xE000), 7);
        // Last byte of $FFFF window:
        assert_eq!(m.cpu_read(0xFFFF), !7u8);
    }

    #[test]
    fn prg_mode_0_uses_single_32k_bank() {
        let mut m = fresh(8, 8);
        // Mode 0: 32K driven by $5117 (page bits & ~3).
        m.cpu_write(0x5100, 0);
        // Set $5117 to bank 4 (which gets masked to 4 since 4 & ~3 == 4).
        m.cpu_write(0x5117, 0x80 | 4);
        // $8000 -> page 4, $A000 -> page 5, $C000 -> page 6, $E000 -> page 7.
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xA000), 5);
        assert_eq!(m.cpu_read(0xC000), 6);
        assert_eq!(m.cpu_read(0xE000), 7);
    }

    #[test]
    fn prg_mode_1_two_16k_banks() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5100, 1);
        // $5115 -> low 16K (page & ~1), $5117 -> high 16K (page & ~1).
        m.cpu_write(0x5115, 0x80 | 2); // page 2 -> 2 & ~1 = 2
        m.cpu_write(0x5117, 0x80 | 5); // page 5 -> 5 & ~1 = 4
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xA000), 3);
        assert_eq!(m.cpu_read(0xC000), 4);
        assert_eq!(m.cpu_read(0xE000), 5);
    }

    #[test]
    fn prg_mode_2_16k_plus_8k_plus_8k() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5100, 2);
        m.cpu_write(0x5115, 0x80 | 2); // 16K @ $8000
        m.cpu_write(0x5116, 0x80 | 5); // 8K @ $C000
        m.cpu_write(0x5117, 0x80 | 7); // 8K @ $E000
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xA000), 3);
        assert_eq!(m.cpu_read(0xC000), 5);
        assert_eq!(m.cpu_read(0xE000), 7);
    }

    #[test]
    fn prg_mode_3_four_8k_banks() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5100, 3);
        m.cpu_write(0x5114, 0x80 | 1);
        m.cpu_write(0x5115, 0x80 | 3);
        m.cpu_write(0x5116, 0x80 | 5);
        m.cpu_write(0x5117, 0x80 | 7);
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(m.cpu_read(0xA000), 3);
        assert_eq!(m.cpu_read(0xC000), 5);
        assert_eq!(m.cpu_read(0xE000), 7);
    }

    #[test]
    fn slot_5117_is_always_rom() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5100, 3);
        // Try to mark $5117 as RAM by clearing bit 7.
        m.cpu_write(0x5117, 7); // page 7, no bit-7 set ("RAM" bit)
        // Should still read ROM bank 7.
        assert_eq!(m.cpu_read(0xE000), 7);
    }

    /// Put the MMC5 in 8x16 mode while rendering, the only state in which the
    /// B set (`$5128-$512B`) drives background fetches.
    fn rendering_8x16(m: &mut Mmc5) {
        m.notify_ppu_register_write(0x2000, 0x20);
        m.notify_ppu_register_write(0x2001, 0x18);
        m.notify_scanline_start();
    }

    // The CHR tests below are written from the MMC5 page's "CHR select
    // $5120-$512B" table and its rule that "the banks are always indexed by
    // the currently selected size" (`nesdev_wiki/output/MMC5.md`). Before
    // v2.9.9 the model masked the value and indexed 1 KiB banks in the 8, 4
    // and 2 KiB modes, read B registers the table does not use, and used the
    // B set for background tiles in 8x8 mode (T-MMC5-8X8-SET).

    #[test]
    fn chr_mode_0_indexes_8k_banks() {
        // 32 KiB of CHR = four 8 KiB banks; bank N starts at 1 KiB bank 8N.
        let mut m = fresh(8, 32);
        m.cpu_write(0x5101, 0);
        m.cpu_write(0x5127, 1); // A set, 8x8 mode: background too
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x1C00), 15);
        assert_eq!(m.ppu_read_sprite(0x0400), 9);
        rendering_8x16(&mut m);
        m.cpu_write(0x512B, 3);
        assert_eq!(m.ppu_read(0x0000), 24);
        assert_eq!(m.ppu_read_sprite(0x0000), 8);
    }

    #[test]
    fn a_chr_image_that_is_not_a_power_of_two_reaches_every_bank() {
        // `Mmc5::new` accepts any multiple of 1 KiB. 24 KiB is three 8 KiB
        // banks (1 KiB banks 0, 8 and 16); a power-of-two mask (`& 2`) could
        // never select bank 1 and folded bank 3 onto bank 1 (#583 review).
        let mut m = fresh(8, 24);
        m.cpu_write(0x5101, 0);
        for (reg, first_1k) in [(0u8, 0u8), (1, 8), (2, 16), (3, 0)] {
            m.cpu_write(0x5127, reg);
            assert_eq!(m.ppu_read(0x0000), first_1k, "8 KiB bank {reg}");
        }
        // The ExGrafix override indexes 4 KiB banks of the same image: six
        // of them, so 4 KiB bank 2 is 1 KiB bank 8 and bank 6 wraps to 0.
        // A background fetch: the override applies only while rendering.
        m.cpu_write(0x5104, 1);
        rendering(&mut m);
        for (bank4k, first_1k) in [(2u16, 8u8), (5, 20), (6, 0)] {
            m.ex_chr_bank_latch = Some(bank4k);
            assert_eq!(m.ppu_read(0x0000), first_1k, "ExGrafix 4 KiB bank {bank4k}");
        }
    }

    #[test]
    fn a_partial_final_chr_bank_is_selectable() {
        // #583 review round 4 (CodeRabbit): a bank count by floor division
        // leaves a partial final bank unreachable. 10 KiB in 8 KiB mode is
        // one whole bank and 2 KiB of a second; register 1 must reach that
        // second bank's bytes (1 KiB bank 8), not wrap to bank 0. The
        // byte-offset wrap (`% len`) keeps the read in range.
        let mut m = fresh(8, 10);
        m.cpu_write(0x5101, 0);
        m.cpu_write(0x5127, 1);
        assert_eq!(m.ppu_read(0x0000), 8, "8 KiB bank 1 starts at 1 KiB bank 8");
        assert_eq!(m.ppu_read(0x0400), 9);
        // 6 KiB under the 4 KiB ExGrafix override: 4 KiB bank 1 is 1 KiB 4.
        let mut m = fresh(8, 6);
        m.cpu_write(0x5104, 1);
        rendering(&mut m);
        m.ex_chr_bank_latch = Some(1);
        assert_eq!(m.ppu_read(0x0000), 4, "4 KiB bank 1 starts at 1 KiB bank 4");
    }

    #[test]
    fn chr_mode_1_indexes_4k_banks() {
        let mut m = fresh(8, 32);
        m.cpu_write(0x5101, 1);
        m.cpu_write(0x5123, 1); // $0000-$0FFF -> 4 KiB bank 1 (1 KiB 4)
        m.cpu_write(0x5127, 6); // $1000-$1FFF -> 4 KiB bank 6 (1 KiB 24)
        m.cpu_write(0x5121, 7); // not used in 4 KiB mode
        assert_eq!(m.ppu_read(0x0000), 4);
        assert_eq!(m.ppu_read(0x0C00), 7);
        assert_eq!(m.ppu_read(0x1000), 24);
        assert_eq!(m.ppu_read_sprite(0x1400), 25);
        // B set: `$512B` drives both halves; `$5129` is unused.
        rendering_8x16(&mut m);
        m.cpu_write(0x5129, 5);
        m.cpu_write(0x512B, 2);
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x1000), 8);
        assert_eq!(m.ppu_read_sprite(0x0000), 4);
    }

    #[test]
    fn chr_mode_2_indexes_2k_banks() {
        let mut m = fresh(8, 32);
        m.cpu_write(0x5101, 2);
        m.cpu_write(0x5120, 15); // not used in 2 KiB mode
        m.cpu_write(0x5121, 1); // $0000-$07FF -> 1 KiB 2
        m.cpu_write(0x5123, 3); // $0800-$0FFF -> 1 KiB 6
        m.cpu_write(0x5125, 5); // $1000-$17FF -> 1 KiB 10
        m.cpu_write(0x5127, 7); // $1800-$1FFF -> 1 KiB 14
        assert_eq!(m.ppu_read(0x0000), 2);
        assert_eq!(m.ppu_read(0x0400), 3);
        assert_eq!(m.ppu_read(0x0800), 6);
        assert_eq!(m.ppu_read(0x1000), 10);
        assert_eq!(m.ppu_read_sprite(0x1800), 14);
        // B set: `$5129` for $0000-$07FF and $1000-$17FF, `$512B` for the
        // other two; `$5128` / `$512A` are unused.
        rendering_8x16(&mut m);
        m.cpu_write(0x5128, 15);
        m.cpu_write(0x5129, 4);
        m.cpu_write(0x512A, 15);
        m.cpu_write(0x512B, 9);
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x0800), 18);
        assert_eq!(m.ppu_read(0x1000), 8);
        assert_eq!(m.ppu_read(0x1800), 18);
    }

    /// The page's two tables: the value goes into the ten bits at the write, by the mode
    /// then active, and a later mode takes its bits from where they are.
    #[test]
    fn chr_registers_are_put_together_at_the_write() {
        // 1 MiB, each 1 KiB filled with its number in two bytes.
        let chr: Vec<u8> = (0..1024u16)
            .flat_map(|n| n.to_le_bytes().repeat(CHR_BANK_1K / 2))
            .collect();
        let page =
            |m: &mut Mmc5, addr: u16| u16::from_le_bytes([m.ppu_read(addr), m.ppu_read(addr + 1)]);
        let new = || {
            Mmc5::new(
                synth_prg(8),
                chr.clone().into_boxed_slice(),
                Mirroring::Horizontal,
                0,
            )
            .unwrap()
        };
        // Value $25 under $5130 = 2, written in each mode, seen in each mode at $0000 with
        // all of $5120-$5127 the same.
        for (wrote, bits) in [
            (3u8, 0b10_0010_0101u16),
            (2, 0b00_0100_1011),
            (1, 0b00_1001_0101),
            (0, 0b01_0010_1001),
        ] {
            let mut m = new();
            m.cpu_write(0x5101, wrote);
            m.cpu_write(0x5130, 2);
            for reg in 0x5120..=0x5127 {
                m.cpu_write(reg, 0x25);
            }
            for reads in 0..4u8 {
                m.cpu_write(0x5101, reads);
                let below = (1 << (3 - reads)) - 1;
                assert_eq!(page(&mut m, 0x0000), bits & !below, "{wrote} then {reads}");
                assert_eq!(page(&mut m, 0x1C00), bits | below, "{wrote} then {reads}");
            }
            // $5130 alone moves nothing: its bits went in with the value.
            m.cpu_write(0x5130, 0);
            assert_eq!(page(&mut m, 0x0000), bits, "{wrote}");
        }
        // The B set takes them the same way.
        let mut m = new();
        m.cpu_write(0x5101, 1);
        m.cpu_write(0x512B, 0x25);
        assert_eq!(m.bg_chr_banks[3], 0x95);
    }

    /// A state of up to v3.8.2 has the written values; it draws the same banks here.
    #[test]
    fn a_v9_state_keeps_its_chr_banks() {
        for mode in 0..4u8 {
            let build =
                || Mmc5::new(synth_prg(8), synth_chr(256), Mirroring::Horizontal, 0).unwrap();
            let mut m = build();
            m.cpu_write(0x5101, mode);
            m.cpu_write(0x5130, 1);
            for (reg, value) in (0x5120..=0x512Bu16).zip(1u8..) {
                m.cpu_write(reg, value);
            }
            let now = m.save_state();
            assert_eq!(now[0], 10);
            // Version, then two modes, ..., the B set and the A set at 14.
            let mut old = now.clone();
            old[0] = 9;
            for (i, value) in (9u8..=12).chain(1..=8).enumerate() {
                old[14 + 2 * i..16 + 2 * i].copy_from_slice(&[value, 1]);
            }
            let mut again = build();
            again.load_state(&old).expect("a v9 state loads");
            assert_eq!(again.save_state(), now, "mode {mode}");
        }
    }

    #[test]
    fn chr_mode_3_eight_1k_banks() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5101, 3);
        for i in 0..8u8 {
            m.cpu_write(0x5120 + u16::from(i), 7 - i);
        }
        assert_eq!(m.ppu_read(0x0000), 7);
        assert_eq!(m.ppu_read(0x1C00), 0);
        // B set: four registers, the second 4 KiB repeating the first.
        rendering_8x16(&mut m);
        m.cpu_write(0x5128, 1);
        m.cpu_write(0x5129, 3);
        m.cpu_write(0x512A, 5);
        m.cpu_write(0x512B, 7);
        assert_eq!(m.ppu_read(0x0000), 1);
        assert_eq!(m.ppu_read(0x0400), 3);
        assert_eq!(m.ppu_read(0x0800), 5);
        assert_eq!(m.ppu_read(0x0C00), 7);
        assert_eq!(m.ppu_read(0x1000), 1);
        assert_eq!(m.ppu_read(0x1C00), 7);
    }

    #[test]
    fn eight_by_eight_mode_ignores_the_b_set() {
        // "When using 8x8 sprites, only registers $5120-$5127 are used.
        // Registers $5128-$512B are completely ignored." That holds while
        // rendering as well as for `$2007`.
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        for i in 0..8u8 {
            m.cpu_write(0x5120 + u16::from(i), 8 + i);
        }
        for i in 0..4u8 {
            m.cpu_write(0x5128 + u16::from(i), i);
        }
        m.notify_ppu_register_write(0x2000, 0x00);
        m.notify_ppu_register_write(0x2001, 0x18);
        m.notify_scanline_start();
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x1C00), 15);
        assert_eq!(m.ppu_read_sprite(0x1000), 12);
        m.notify_vblank();
        assert_eq!(m.ppu_read(0x0400), 9);
    }

    #[test]
    fn data_port_in_8x16_mode_uses_the_last_written_set() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.notify_ppu_register_write(0x2000, 0x20);
        m.cpu_write(0x5120, 4); // A
        m.cpu_write(0x5128, 2); // B, written last
        assert_eq!(m.ppu_read(0x0000), 2);
        m.cpu_write(0x5120, 5); // A, written last
        assert_eq!(m.ppu_read(0x0000), 5);
        m.cpu_write(0x5128, 3);
        assert_eq!(m.ppu_read(0x0000), 3);
        // Rendering fetches use the B set regardless; `$2007` outside the
        // frame goes back to the set written last.
        m.cpu_write(0x5120, 6);
        rendering_8x16(&mut m);
        assert_eq!(m.ppu_read(0x0000), 3);
        m.notify_vblank();
        assert_eq!(m.ppu_read(0x0000), 6);
    }

    #[test]
    fn forced_blank_mid_frame_returns_the_data_port_to_the_last_written_set() {
        // "The 'In Frame' flag is cleared when the PPU is no longer rendering"
        // (3 CPU cycles without a PPU read). The model has no read counter;
        // the snooped `$2001` enables stand in for it, so a `$2007` access
        // after `$2001 = 0` mid-frame is not taken for a background fetch.
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.cpu_write(0x5128, 2);
        m.cpu_write(0x5120, 4); // A written last
        rendering_8x16(&mut m);
        assert_eq!(m.ppu_read(0x0000), 2);
        m.notify_ppu_register_write(0x2001, 0x00);
        assert_eq!(m.ppu_read(0x0000), 4);
    }

    #[test]
    fn selecting_8x8_resets_the_last_written_set_to_a() {
        // loopy's hardware result: "Switching back to 8x16, it still uses
        // $5120-27 (until 5128-2B is written again)".
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.notify_ppu_register_write(0x2000, 0x20);
        m.cpu_write(0x5120, 4);
        m.cpu_write(0x5128, 2);
        assert_eq!(m.ppu_read(0x0000), 2);
        m.notify_ppu_register_write(0x2000, 0x00);
        m.notify_ppu_register_write(0x2000, 0x20);
        assert_eq!(m.ppu_read(0x0000), 4);
    }

    #[test]
    fn extended_attributes_in_8x16_mode_read_the_a_set() {
        // Sour's result: with 8x16 sprites and extended attributes, "$2007
        // reads always use $5120-5127, no matter which register was last
        // written to".
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.cpu_write(0x5104, 1);
        m.notify_ppu_register_write(0x2000, 0x20);
        m.cpu_write(0x5120, 4);
        m.cpu_write(0x5128, 2);
        assert_eq!(m.ppu_read(0x0000), 4);
    }

    #[test]
    fn only_the_exact_ppu_register_addresses_are_snooped() {
        // The MMC5 decodes `$2000` / `$2001` fully: a mirror write reaches the
        // PPU but not the MMC5 ("A game could write to a mirror of a PPU
        // register to get the MMC5 out of sync").
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.cpu_write(0x5120, 4);
        m.cpu_write(0x5128, 2);
        m.notify_ppu_register_write(0x2008, 0x20);
        m.notify_ppu_register_write(0x2009, 0x18);
        m.notify_scanline_start();
        assert_eq!(m.ppu_read(0x0000), 4);
    }

    #[test]
    fn eight_by_sixteen_sprites_use_the_a_set_and_background_the_b_set() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5101, 3);
        for i in 0..8u8 {
            m.cpu_write(0x5120 + u16::from(i), (i + 2) & 0x07);
        }
        for i in 0..4u8 {
            m.cpu_write(0x5128 + u16::from(i), 0);
        }
        rendering_8x16(&mut m);
        assert_eq!(m.ppu_read(0x0000), 0);
        assert_eq!(m.ppu_read_sprite(0x0000), 2);
        assert_eq!(m.ppu_read_sprite(0x0400), 3);
        assert_eq!(m.ppu_read_sprite(0x1C00), 1);
    }

    #[test]
    fn ppu_snoop_survives_a_save_state_round_trip() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5101, 3);
        m.cpu_write(0x5120, 4);
        m.cpu_write(0x5128, 2);
        m.notify_ppu_register_write(0x2000, 0x20);
        m.notify_ppu_register_write(0x2001, 0x08);
        let state = m.save_state();
        let mut other = fresh(8, 16);
        other.load_state(&state).unwrap();
        assert!(other.ppu_sprites_8x16);
        assert!(other.ppu_rendering);
        assert!(!other.last_chr_write_was_sprite);
        assert_eq!(other.ppu_read(0x0000), 2);
    }

    #[test]
    fn nametable_mapping_routes_per_1kib() {
        let mut m = fresh(8, 8);
        // 0b00_01_10_11 -> NT0=A, NT1=B, NT2=ExRAM, NT3=Fill.
        // Note: low 2 bits = NT0, etc.
        m.cpu_write(0x5105, 0b11_10_01_00);
        assert_eq!(m.nt_source(0), NtSource::CiramA);
        assert_eq!(m.nt_source(1), NtSource::CiramB);
        assert_eq!(m.nt_source(2), NtSource::ExRam);
        assert_eq!(m.nt_source(3), NtSource::Fill);
    }

    #[test]
    fn exram_mode_10_general_ram_readback() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5104, 0b10);
        m.cpu_write(0x5C00, 0xAB);
        m.cpu_write(0x5DEF, 0xCD);
        assert_eq!(m.cpu_read(0x5C00), 0xAB);
        assert_eq!(m.cpu_read(0x5DEF), 0xCD);
    }

    #[test]
    fn exram_mode_11_is_read_only() {
        let mut m = fresh(8, 8);
        // First populate via mode 10.
        m.cpu_write(0x5104, 0b10);
        m.cpu_write(0x5C00, 0x42);
        // Switch to read-only.
        m.cpu_write(0x5104, 0b11);
        m.cpu_write(0x5C00, 0xFF); // ignored
        assert_eq!(m.cpu_read(0x5C00), 0x42);
    }

    #[test]
    fn exram_mode_00_used_as_nametable_via_5105() {
        let mut m = fresh(8, 8);
        // ExRAM mode = 00 (extra nametable).
        m.cpu_write(0x5104, 0b00);
        // Map NT0 to ExRAM.
        m.cpu_write(0x5105, 0b11_10_01_10); // NT0 = ExRAM (10)
        // Write through PPU bus to $2000 (NT0).
        m.ppu_write(0x2000, 0xAA);
        assert_eq!(m.ppu_read(0x2000), 0xAA);
        // ExRAM should reflect this too via CPU read.
        // Need to be in mode 10 to read CPU side cleanly — we left
        // ExRAM mode = 00, but CPU reads from $5C00-$5FFF still work.
        assert_eq!(m.cpu_read(0x5C00), 0xAA);
    }

    #[test]
    fn prg_ram_protect_pair_must_be_unlocked() {
        let mut m = fresh(8, 8);
        // Default lock state -> writes to $6000 are dropped.
        m.cpu_write(0x6000, 0x11);
        assert_eq!(m.cpu_read(0x6000), 0x00);
        // Unlock: $5102 = 0x02, $5103 = 0x01.
        m.cpu_write(0x5102, 0x02);
        m.cpu_write(0x5103, 0x01);
        m.cpu_write(0x6000, 0x22);
        assert_eq!(m.cpu_read(0x6000), 0x22);
        // Re-lock by writing the wrong value to $5102.
        m.cpu_write(0x5102, 0x00);
        m.cpu_write(0x6000, 0x33);
        // Stays at 0x22.
        assert_eq!(m.cpu_read(0x6000), 0x22);
    }

    #[test]
    fn multiplier_returns_8x8_to_16_product() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5205, 0x10);
        m.cpu_write(0x5206, 0x20);
        // 0x10 * 0x20 = 0x200; low byte = 0x00; high byte = 0x02.
        assert_eq!(m.cpu_read(0x5205), 0x00);
        assert_eq!(m.cpu_read(0x5206), 0x02);

        m.cpu_write(0x5205, 0xFF);
        m.cpu_write(0x5206, 0xFF);
        // 0xFE01.
        assert_eq!(m.cpu_read(0x5205), 0x01);
        assert_eq!(m.cpu_read(0x5206), 0xFE);
    }

    // === v3.5.0: the read-watching scanline detector ===

    /// Report PPU reads to the detector with a CPU cycle (M2) after every
    /// second one: the PPU reads every second dot and a CPU cycle spans three,
    /// so while rendering no cycle passes without a read.
    fn ppu_reads(m: &mut Mmc5, addrs: &[u16], phase: &mut u32) {
        for &a in addrs {
            m.notify_ppu_read(a);
            *phase += 1;
            if (*phase).is_multiple_of(2) {
                m.notify_cpu_cycle();
            }
        }
    }

    fn nt(row: u16, col: u16) -> u16 {
        0x2000 | ((row & 0x1F) << 5) | (col & 0x1F)
    }

    fn at(row: u16, col: u16) -> u16 {
        0x23C0 | (((row & 0x1F) >> 2) << 3) | ((col & 0x1F) >> 2)
    }

    /// The reads of one rendered line, in the PPU's order: 32 background
    /// fetch groups (NT, AT, pattern low, pattern high) for tile row `row`,
    /// the sprite window's eight (garbage NT, garbage NT, pattern, pattern),
    /// the next line's first two tiles of `next_row`, and the two dummy
    /// nametable reads, which repeat the NEXT line's first fetch address.
    fn line_reads(row: u16, next_row: u16) -> Vec<u16> {
        let mut v = Vec::with_capacity(170);
        for col in 2..34 {
            v.extend([nt(row, col), at(row, col), 0x0000, 0x0008]);
        }
        for _ in 0..8 {
            v.extend([nt(next_row, 2), nt(next_row, 2), 0x1FF0, 0x1FF8]);
        }
        for col in 0..2 {
            v.extend([nt(next_row, col), at(next_row, col), 0x0000, 0x0008]);
        }
        v.extend([nt(next_row, 2), nt(next_row, 2)]);
        v
    }

    /// Vertical blank: CPU cycles with no PPU read.
    fn vblank_idle(m: &mut Mmc5) {
        for _ in 0..20 {
            m.notify_cpu_cycle();
        }
    }

    /// Vertical blank, then the pre-render line (tile row 29 is whatever `v`
    /// held; its prefetch is visible row 0).
    fn start_frame(m: &mut Mmc5, phase: &mut u32) {
        vblank_idle(m);
        ppu_reads(m, &line_reads(29, 0), phase);
    }

    /// Visible line `line` in full (its prefetch is line + 1's row).
    fn visible_line(m: &mut Mmc5, line: u16, phase: &mut u32) {
        ppu_reads(m, &line_reads(line / 8, (line + 1) / 8), phase);
    }

    /// The pre-render line is never detected: its reads follow the idle
    /// vertical blank, which forgets the last address, and its own first
    /// three nametable reads are not one address.
    #[test]
    fn the_pre_render_line_is_not_detected() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 1);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        assert!(!m.in_frame, "in frame after the pre-render line");
        assert!(!m.irq_pending);
    }

    /// Line 0 is the first detection (in frame, counter 0), at its second
    /// read -- the attribute fetch, PPU cycle 4 -- and not at its first.
    #[test]
    fn line_0_is_detected_at_its_attribute_read() {
        let mut m = fresh(8, 8);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        let line0 = line_reads(0, 0);
        ppu_reads(&mut m, &line0[..1], &mut phase);
        assert!(
            !m.in_frame,
            "detected at the third matching read, not the one after"
        );
        ppu_reads(&mut m, &line0[1..2], &mut phase);
        assert!(m.in_frame, "not detected at line 0's attribute read");
        assert_eq!(m.scanline_counter, 0);
    }

    /// `$5203` = N raises the flag at line N's attribute read, with the
    /// counter at N -- not a line early.
    #[test]
    fn compare_n_flags_on_line_n_with_the_counter_at_n() {
        for n in [1u16, 3, 9, 100, 239] {
            let mut m = fresh(8, 8);
            m.cpu_write(0x5203, n as u8);
            m.cpu_write(0x5204, 0x80);
            let mut phase = 0;
            start_frame(&mut m, &mut phase);
            for line in 0..n {
                visible_line(&mut m, line, &mut phase);
                assert!(!m.irq_pending, "compare {n}: flagged during line {line}");
            }
            assert_eq!(
                m.scanline_counter,
                (n - 1) as u8,
                "compare {n}: counter before line {n}"
            );
            let reads = line_reads(n / 8, (n + 1) / 8);
            ppu_reads(&mut m, &reads[..1], &mut phase);
            assert!(
                !m.irq_pending,
                "compare {n}: flagged at line {n}'s first read"
            );
            ppu_reads(&mut m, &reads[1..2], &mut phase);
            assert!(
                m.irq_pending,
                "compare {n}: not flagged at line {n}'s attribute read"
            );
            assert!(m.irq_pending(), "compare {n}: enabled, so /IRQ");
            assert_eq!(m.scanline_counter, n as u8);
        }
    }

    /// "If the IRQ scanline is set to 0 or 240-255, the IRQ flag never gets
    /// set during the frame" (blargg's hardware result), and the counter of
    /// a full frame ends at 239.
    #[test]
    fn compare_0_and_240_never_flag() {
        for n in [0u8, 240, 255] {
            let mut m = fresh(8, 8);
            m.cpu_write(0x5203, n);
            let mut phase = 0;
            start_frame(&mut m, &mut phase);
            for line in 0..240 {
                visible_line(&mut m, line, &mut phase);
            }
            assert!(!m.irq_pending, "compare {n} flagged");
            assert_eq!(m.scanline_counter, 239);
        }
    }

    /// "3 CPU cycles pass without a PPU read" clears in frame -- the start
    /// of line 240 -- and two do not.
    #[test]
    fn three_idle_cpu_cycles_leave_the_frame() {
        let mut m = fresh(8, 8);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        for line in 0..240 {
            visible_line(&mut m, line, &mut phase);
        }
        assert!(m.in_frame);
        // `line_reads` makes an even number of reads, so the cycle holding
        // line 239's last read has already been clocked.
        m.notify_cpu_cycle();
        m.notify_cpu_cycle();
        assert!(m.in_frame, "cleared after two idle cycles");
        m.notify_cpu_cycle();
        assert!(!m.in_frame, "still in frame after three idle cycles");
        // The next frame starts again at counter 0.
        start_frame(&mut m, &mut phase);
        visible_line(&mut m, 0, &mut phase);
        assert!(m.in_frame);
        assert_eq!(m.scanline_counter, 0);
    }

    /// With rendering off the PPU reads nothing: nothing is detected.
    #[test]
    fn no_reads_no_detection() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 1);
        for _ in 0..100_000 {
            m.notify_cpu_cycle();
            m.notify_scanline_start();
        }
        assert!(!m.in_frame);
        assert!(!m.irq_pending);
    }

    /// A `$2001` write with bits 3-4 clear leaves the frame; the off-to-on
    /// transition acknowledges the IRQ and resets the counter.
    #[test]
    fn ppumask_writes_leave_the_frame() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 2);
        m.notify_ppu_register_write(0x2001, 0x18);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        for line in 0..3 {
            visible_line(&mut m, line, &mut phase);
        }
        assert!(m.irq_pending && m.in_frame);
        assert_eq!(m.scanline_counter, 2);
        // A mirror is not snooped.
        m.notify_ppu_register_write(0x2009, 0x00);
        assert!(m.in_frame);
        m.notify_ppu_register_write(0x2001, 0x00);
        assert!(!m.in_frame, "a $2001 disable did not leave the frame");
        assert!(m.irq_pending, "disabling does not acknowledge");
        m.notify_ppu_register_write(0x2001, 0x08);
        assert!(!m.irq_pending, "the off-to-on transition acknowledges");
        assert_eq!(m.scanline_counter, 0);
    }

    /// A `$FFFA` / `$FFFB` read leaves the frame and acknowledges; a
    /// debugger peek at it, or at `$5204`, changes nothing.
    #[test]
    fn nmi_vector_read_leaves_the_frame_and_a_peek_does_not() {
        for vector in [0xFFFAu16, 0xFFFB] {
            let mut m = fresh(8, 8);
            m.cpu_write(0x5203, 1);
            let mut phase = 0;
            start_frame(&mut m, &mut phase);
            visible_line(&mut m, 0, &mut phase);
            visible_line(&mut m, 1, &mut phase);
            assert!(m.irq_pending && m.in_frame);
            let peeked = m.cpu_peek(vector);
            assert_eq!(m.cpu_peek(0x5204), 0xC0);
            assert!(
                m.irq_pending && m.in_frame,
                "a peek changed the scanline state"
            );
            assert_eq!(m.cpu_read(vector), peeked);
            assert!(!m.in_frame && !m.irq_pending, "{vector:#06X} read");
            assert_eq!(m.scanline_counter, 0);
        }
    }

    /// The 8x16 background-fetch window still opens at
    /// `notify_scanline_start` and closes at `notify_vblank` (what `in_frame`
    /// meant before v3.5.0), independent of the detector.
    #[test]
    fn the_chr_set_window_still_follows_the_ppu_line_hooks() {
        let mut m = fresh(8, 8);
        m.notify_scanline_start();
        assert!(m.render_window && !m.in_frame);
        m.notify_vblank();
        assert!(!m.render_window);
    }

    #[test]
    fn reading_5204_acks_pending_and_returns_status() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 1);
        m.cpu_write(0x5204, 0x80);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        visible_line(&mut m, 0, &mut phase); // counter 0; no match
        let line1 = line_reads(0, 0);
        ppu_reads(&mut m, &line1[..2], &mut phase); // counter 1; match
        assert!(m.irq_pending);
        let v = m.cpu_read(0x5204);
        assert_eq!(v & 0xC0, 0xC0); // pending + in frame
        // Read should clear the pending latch.
        assert!(!m.irq_pending);
        assert!(!m.irq_pending());
    }

    /// The detector's state survives a save-state round trip mid-run: a
    /// state taken between the third matching read and the detection read
    /// must still detect on the next read.
    #[test]
    fn detector_state_survives_a_save_state_round_trip() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 1);
        let mut phase = 0;
        start_frame(&mut m, &mut phase);
        visible_line(&mut m, 0, &mut phase);
        let line1 = line_reads(0, 0);
        ppu_reads(&mut m, &line1[..1], &mut phase);
        assert!(m.det_armed);
        let saved = m.save_state();
        let mut other = fresh(8, 8);
        other.load_state(&saved).expect("v7 loads");
        assert_eq!(other.save_state(), saved);
        other.notify_ppu_read(line1[1]);
        assert!(
            other.irq_pending,
            "the restored detector lost its armed read"
        );
        // A v6 state is refused.
        let mut old = saved;
        old[0] = 6;
        assert!(other.load_state(&old).is_err());
    }

    #[test]
    fn irq_disabled_no_assert_to_cpu() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5203, 1);
        // Don't write $5204 enable bit.
        m.notify_scanline_start();
        m.notify_scanline_start();
        // The internal latch may set, but irq_pending() (CPU-visible) is gated.
        assert!(!m.irq_pending());
    }

    // ------------------------------------------------------------------
    // Feature tests: fill mode, dual CHR for sprites, ExGrafix.
    // ------------------------------------------------------------------

    #[test]
    fn fill_mode_returns_fill_tile_in_nametable_region() {
        let mut m = fresh(8, 8);
        // Set NT0 -> Fill (0b11 in low 2 bits of $5105).
        m.cpu_write(0x5105, 0x03);
        m.cpu_write(0x5106, 0xAB);
        m.cpu_write(0x5107, 0x02);
        // Within the 32x30 NT byte region (offsets 0..0x3C0) -> fill tile.
        assert_eq!(m.nametable_fetch(0x2000), Some(0xAB));
        assert_eq!(m.nametable_fetch(0x2200), Some(0xAB));
        // Within the AT region (offset 0x3C0..0x400) -> 4-way replicated
        // 2-bit fill attr. attr=2 -> 0b10101010 = 0xAA.
        assert_eq!(m.nametable_fetch(0x23C0), Some(0xAA));
        assert_eq!(m.nametable_fetch(0x23FF), Some(0xAA));
    }

    #[test]
    fn fill_mode_writes_are_dropped() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5105, 0x03); // NT0 -> Fill
        m.cpu_write(0x5106, 0x11);
        // Writes via the nametable hook are absorbed and dropped.
        let consumed = m.nametable_write(0x2000, 0xFF);
        assert!(consumed);
        // Read still returns the fill tile.
        assert_eq!(m.nametable_fetch(0x2000), Some(0x11));
    }

    #[test]
    fn fill_mode_only_affects_selected_nametables() {
        let mut m = fresh(8, 8);
        // NT0 = Fill, NT1 = CIRAM_A, NT2 = CIRAM_B, NT3 = Fill.
        m.cpu_write(0x5105, 0b11_01_00_11);
        m.cpu_write(0x5106, 0x55);
        // NT1 and NT2 do not synthesize.
        assert_eq!(m.nametable_fetch(0x2400), None);
        assert_eq!(m.nametable_fetch(0x2800), None);
        // NT0 + NT3 do.
        assert_eq!(m.nametable_fetch(0x2000), Some(0x55));
        assert_eq!(m.nametable_fetch(0x2C00), Some(0x55));
    }

    #[test]
    fn exram_nametable_fetch_returns_exram_byte() {
        let mut m = fresh(8, 8);
        // ExRAM mode 00 + NT0 -> ExRAM.
        m.cpu_write(0x5104, 0b00);
        m.cpu_write(0x5105, 0b11_10_01_10);
        // Stash a value in ExRAM.
        m.exram[0x10] = 0x77;
        assert_eq!(m.nametable_fetch(0x2010), Some(0x77));
    }

    #[test]
    fn exram_nametable_write_routes_into_exram() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5104, 0b00);
        m.cpu_write(0x5105, 0b00_00_00_10); // NT0 = ExRAM
        let consumed = m.nametable_write(0x2042, 0x33);
        assert!(consumed);
        assert_eq!(m.exram[0x42], 0x33);
    }

    #[test]
    fn ciram_nametable_writes_pass_through() {
        let mut m = fresh(8, 8);
        // Default $5105 = 0 -> all NT_A.
        // Writes should NOT be absorbed; the PPU is responsible for CIRAM.
        let consumed = m.nametable_write(0x2000, 0xCC);
        assert!(!consumed);
    }

    #[test]
    fn ex_attribute_returns_none_outside_mode_01() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5104, 0b00); // not ExGrafix
        assert_eq!(m.peek_ex_attribute(0), None);
        m.cpu_write(0x5104, 0b10);
        assert_eq!(m.peek_ex_attribute(0), None);
    }

    #[test]
    fn ex_attribute_decodes_palette_and_chr_bank_in_mode_01() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5104, 0b01); // ExGrafix
        // ExRAM byte for tile (coarse_x=2, coarse_y=3): index 3*32+2 = 98.
        m.exram[98] = 0b11_001010; // palette = 3, bank low = 0x0A
        // v: low 5 = coarse_x = 2; bits 5..9 = coarse_y = 3.
        let v = (3u16 << 5) | 2;
        let ex = m.peek_ex_attribute(v).unwrap();
        assert_eq!(ex.palette, 3);
        assert_eq!(ex.chr_bank, 0x0A);
        // The latch is now stored on the mapper.
        assert_eq!(m.ex_chr_bank_latch, Some(0x0A));
    }

    #[test]
    fn ex_attribute_chr_override_routes_chr_fetch() {
        // CHR with 16 banks of 1K (4 banks of 4K).
        let mut m = fresh(8, 16);
        // Mark each bank's first byte uniquely (already done by synth_chr).
        m.cpu_write(0x5104, 0b01); // ExGrafix
        // Tile at coarse (0, 0): ExRAM[0] -> palette=0, bank low6=2 (4K bank 2).
        m.exram[0] = 0b00_000010;
        let v = 0u16;
        rendering(&mut m);
        let _ = m.peek_ex_attribute(v); // sets ex_chr_bank_latch = Some(2)
        // BG fetch at $0000 -> chr_offset uses 4K bank 2 -> 1K bank 8 -> bank index 8.
        assert_eq!(m.ppu_read(0x0000), 8);
        // BG fetch at $0400 (1K offset 1024 within the 4K bank) -> 1K bank 9.
        assert_eq!(m.ppu_read(0x0400), 9);
    }

    #[test]
    fn ex_attribute_clears_latch_when_leaving_mode() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011;
        let _ = m.peek_ex_attribute(0);
        assert_eq!(m.ex_chr_bank_latch, Some(3));
        // Leave mode -> next peek returns None and clears the latch.
        m.cpu_write(0x5104, 0b00);
        assert_eq!(m.ex_chr_bank_latch, None);
        assert_eq!(m.peek_ex_attribute(0), None);
    }

    #[test]
    fn save_load_round_trip() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5100, 2);
        m.cpu_write(0x5114, 0x80 | 1);
        m.cpu_write(0x5115, 0x80 | 3);
        m.cpu_write(0x5116, 0x80 | 5);
        m.cpu_write(0x5117, 0x80 | 7);
        m.cpu_write(0x5101, 1);
        m.cpu_write(0x5128, 1);
        m.cpu_write(0x5129, 2);
        m.cpu_write(0x512A, 3);
        m.cpu_write(0x512B, 4);
        m.cpu_write(0x5104, 0b10);
        m.cpu_write(0x5C00, 0xDE);
        m.cpu_write(0x5203, 42);
        m.cpu_write(0x5204, 0x80);
        m.cpu_write(0x5205, 0x07);
        m.cpu_write(0x5206, 0x09);

        let blob = m.save_state();
        let mut other = fresh(8, 8);
        other.load_state(&blob).unwrap();

        assert_eq!(other.prg_mode, m.prg_mode);
        assert_eq!(other.chr_mode, m.chr_mode);
        assert_eq!(other.bg_chr_banks, m.bg_chr_banks);
        for i in 0..4 {
            assert_eq!(other.prg_banks[i].raw, m.prg_banks[i].raw);
        }
        assert_eq!(other.exram_mode, m.exram_mode);
        assert_eq!(other.exram[0x000], 0xDE);
        assert_eq!(other.irq_compare, 42);
        assert!(other.irq_enabled);
        assert_eq!(other.mul_a, 0x07);
        assert_eq!(other.mul_b, 0x09);
        // Multiplier readback.
        assert_eq!(other.cpu_read(0x5205), 0x3F);
        assert_eq!(other.cpu_read(0x5206), 0x00);
    }

    // ------------------------------------------------------------------
    // Vertical split-screen ($5200-$5202).
    // ------------------------------------------------------------------

    #[test]
    fn split_registers_default_to_disabled() {
        let mut m = fresh(8, 8);
        assert!(!m.split_enable);
        assert_eq!(m.split_tile, 0);
        assert_eq!(m.split_v_scroll, 0);
        assert_eq!(m.split_chr_bank, 0);
        // bg_split_state returns None when disabled.
        assert_eq!(m.bg_split_state(0, 0), None);
        assert_eq!(m.bg_split_state(100, 15), None);
    }

    #[test]
    fn split_5200_decodes_enable_side_and_tile() {
        let mut m = fresh(8, 8);
        // Enable, left side (bit 6 = 0), split column 10.
        m.cpu_write(0x5200, 0x80 | 0x0A);
        assert!(m.split_enable);
        assert!(!m.split_side_right);
        assert_eq!(m.split_tile, 0x0A);
        // Enable, right side (bit 6 = 1), split column 16.
        m.cpu_write(0x5200, 0x80 | 0x40 | 0x10);
        assert!(m.split_enable);
        assert!(m.split_side_right);
        assert_eq!(m.split_tile, 0x10);
        // Disable (bit 7 = 0).
        m.cpu_write(0x5200, 0x00);
        assert!(!m.split_enable);
    }

    #[test]
    fn split_5201_and_5202_store_raw_values() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5201, 0xC8); // = 200
        m.cpu_write(0x5202, 0x03);
        assert_eq!(m.split_v_scroll, 0xC8);
        assert_eq!(m.split_chr_bank, 0x03);
    }

    #[test]
    fn split_left_side_alt_region_is_columns_below_split_tile() {
        let mut m = fresh(8, 8);
        // Enable + left side + split at tile 10.
        m.cpu_write(0x5200, 0x80 | 0x0A);
        m.cpu_write(0x5201, 0); // no v-scroll
        m.cpu_write(0x5202, 5);
        // Columns 0..=9 are alt; 10..=31 are main.
        assert!(m.bg_split_state(0, 0).is_some());
        assert!(m.bg_split_state(0, 9).is_some());
        assert!(m.bg_split_state(0, 10).is_none());
        assert!(m.bg_split_state(0, 31).is_none());
    }

    /// `MMC5.xhtml`: "RAM modes %10 or %11 disable split mode." The enable bit
    /// is kept, so the split is back when the mode is.
    #[test]
    fn exram_modes_2_and_3_disable_the_split() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80 | 0x0A);
        for (mode, split) in [(0u8, true), (1, true), (2, false), (3, false), (0, true)] {
            m.cpu_write(0x5104, mode);
            assert_eq!(m.bg_split_state(0, 0).is_some(), split, "mode {mode}");
            assert_eq!(m.split_chr_bank_latch.is_some(), split, "mode {mode}");
        }
    }

    #[test]
    fn split_right_side_alt_region_is_columns_at_or_above_split_tile() {
        let mut m = fresh(8, 8);
        // Enable + right side + split at tile 10.
        m.cpu_write(0x5200, 0x80 | 0x40 | 0x0A);
        // Columns 10..=31 are alt; 0..=9 are main.
        assert!(m.bg_split_state(0, 0).is_none());
        assert!(m.bg_split_state(0, 9).is_none());
        assert!(m.bg_split_state(0, 10).is_some());
        assert!(m.bg_split_state(0, 31).is_some());
    }

    #[test]
    fn split_state_supplies_nt_at_addresses_and_fine_y() {
        let mut m = fresh(8, 8);
        // Enable + left side + split at tile 16.
        m.cpu_write(0x5200, 0x80 | 16);
        // V-scroll = 16 -> first alt scanline 0 lands at logical row 16,
        // i.e. coarse_y = 2, fine_y = 0.
        m.cpu_write(0x5201, 16);
        m.cpu_write(0x5202, 7);
        // Coarse-X = 5, scanline = 0.
        let s = m.bg_split_state(0, 5).unwrap();
        assert_eq!(s.chr_bank, 7);
        assert_eq!(s.fine_y, 0);
        // NT addr: NT0 + coarse_y=2, coarse_x=5 -> $2000 | (2 << 5) | 5 = $2045.
        assert_eq!(s.nt_addr, 0x2045);
        // AT addr: $23C0 | ((2 >> 2) << 3) | (5 >> 2) = $23C0 | 0 | 1 = $23C1.
        assert_eq!(s.at_addr, 0x23C1);
    }

    #[test]
    fn split_v_scroll_wraps_at_240() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80); // enable, left, split = 0 (alt covers cols < 0 = none!)
        // Use split tile 31 so cx=0 is in alt.
        m.cpu_write(0x5200, 0x80 | 31);
        m.cpu_write(0x5201, 230);
        m.cpu_write(0x5202, 0);
        // Scanline 20 -> y_in_region = (230 + 20) % 240 = 10 -> coarse_y=1, fine_y=2.
        let s = m.bg_split_state(20, 0).unwrap();
        assert_eq!(s.fine_y, 2);
        // coarse_y = 1 -> NT addr = $2000 | (1 << 5) | 0 = $2020.
        assert_eq!(s.nt_addr, 0x2020);
    }

    #[test]
    fn split_state_latches_chr_bank_for_subsequent_bg_fetch() {
        let mut m = fresh(8, 16);
        // ExGrafix off; split on, left, split=16, bank=2 (4 KiB).
        m.cpu_write(0x5200, 0x80 | 16);
        m.cpu_write(0x5202, 2);
        // Trigger split state at coarse_x=0 (alt region), while rendering.
        rendering(&mut m);
        let _ = m.bg_split_state(0, 0).unwrap();
        assert_eq!(m.split_chr_bank_latch, Some(2));
        // BG fetch at $0000 -> 4 KiB bank 2 -> 1 KiB bank 8 -> first byte = 8.
        assert_eq!(m.ppu_read(0x0000), 8);
        // BG fetch at $0400 -> 1 KiB bank 9.
        assert_eq!(m.ppu_read(0x0400), 9);
    }

    #[test]
    fn split_state_clears_latch_outside_alt_region() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5200, 0x80 | 16); // left, split=16
        m.cpu_write(0x5202, 2);
        let _ = m.bg_split_state(0, 0); // alt
        assert!(m.split_chr_bank_latch.is_some());
        // Now a tile outside the alt region clears the latch.
        let _ = m.bg_split_state(0, 20);
        assert_eq!(m.split_chr_bank_latch, None);
    }

    #[test]
    fn split_disable_drops_latch_and_returns_none() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80 | 16);
        m.cpu_write(0x5202, 1);
        let _ = m.bg_split_state(0, 0);
        assert!(m.split_chr_bank_latch.is_some());
        // Disable.
        m.cpu_write(0x5200, 0x00);
        assert!(!m.split_enable);
        let s = m.bg_split_state(0, 0);
        assert!(s.is_none());
        assert_eq!(m.split_chr_bank_latch, None);
    }

    #[test]
    fn split_nametable_fetch_reads_exram_when_active() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80 | 31); // alt covers cols 0..=30
        m.cpu_write(0x5201, 16); // v-scroll 16 -> first alt scanline at row 16
        m.cpu_write(0x5202, 0);
        rendering(&mut m);
        // Activate split for the tile at cx=5, scanline=0 (alt region).
        // y_in_region = (16 + 0) % 240 = 16; coarse_y = 2; NT addr =
        // $2000 | (2 << 5) | 5 = $2045 -> ExRAM index 0x45.
        let s = m.bg_split_state(0, 5).unwrap();
        assert_eq!(s.nt_addr, 0x2045);
        // Stash a byte at the ExRAM index the synthesized NT addr maps to.
        m.exram[0x45] = 0xC3;
        // The PPU would now call nametable_fetch with $2045; we should get
        // 0xC3 from ExRAM regardless of $5105.
        assert_eq!(m.nametable_fetch(0x2045), Some(0xC3));
    }

    #[test]
    fn split_nametable_fetch_falls_back_to_normal_when_inactive() {
        let mut m = fresh(8, 8);
        // No split activation -> nametable_fetch follows $5105.
        // Default $5105=0 -> all NT_A -> nametable_fetch returns None.
        assert!(m.split_chr_bank_latch.is_none());
        assert_eq!(m.nametable_fetch(0x2000), None);
    }

    #[test]
    fn split_save_load_round_trip_v3() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80 | 0x40 | 0x0C); // enable, right, tile=12
        m.cpu_write(0x5201, 137);
        m.cpu_write(0x5202, 6);
        // Drive a split fetch so the latch is set.
        let _ = m.bg_split_state(0, 20);
        assert!(m.split_chr_bank_latch.is_some());

        let blob = m.save_state();
        // Version byte should be the current SAVE_STATE_VERSION (v4 after
        // the Track C2 MMC5 audio landing; was v3 when this test landed).
        assert_eq!(blob[0], SAVE_STATE_VERSION);
        let mut other = fresh(8, 8);
        other.load_state(&blob).unwrap();
        assert!(other.split_enable);
        assert!(other.split_side_right);
        assert_eq!(other.split_tile, 12);
        assert_eq!(other.split_v_scroll, 137);
        assert_eq!(other.split_chr_bank, 6);
        assert_eq!(other.split_chr_bank_latch, Some(6));
    }

    /// Open the background-fetch window with rendering on, as a frame does.
    fn rendering(m: &mut Mmc5) {
        m.notify_ppu_register_write(0x2001, 0x18);
        m.notify_scanline_start();
    }

    /// The byte a non-substituted CHR read at `addr` returns: the bank set
    /// the page gives `$2007` ("the last set of registers written to").
    fn unsubstituted(m: &Mmc5, addr: u16) -> u8 {
        let off = m.chr_set_offset(addr, m.non_sprite_set(true));
        m.chr[off % m.chr.len()]
    }

    /// `T-MMC5-LATCH-VBLANK` (v3.5.1). The page describes both substitutions
    /// as made to background fetches while the PPU renders ("When the PPU is
    /// rendering in the split region ..."; extended attributes change "CHR
    /// banking ... when fetching background tiles"), and `$2007` reaching
    /// CHR as using "the last set of registers written to". Before v3.5.1 the
    /// last tile's latched 4 KiB bank stayed in force after the frame, so a
    /// `$2007` read in vertical blank read the wrong bank: the Koei games keep
    /// extended attributes on, and the page names Bandit Kings of Ancient
    /// China as reading non-pattern data from CHR through `$2007`.
    #[test]
    fn an_exgrafix_latch_does_not_reach_a_vblank_chr_read() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011; // tile 0: 4 KiB bank 3
        rendering(&mut m);
        let _ = m.peek_ex_attribute(0);
        // During rendering the tile's bank applies: 1 KiB bank 12.
        assert_eq!(m.ppu_read(0x0000), 12);
        m.notify_vblank();
        assert!(m.ex_chr_bank_latch.is_some(), "the latch itself may stay");
        let want = unsubstituted(&m, 0x0000);
        assert_ne!(want, 12, "the fixture must tell the two banks apart");
        assert_eq!(m.ppu_read(0x0000), want);
    }

    /// The split half of `T-MMC5-LATCH-VBLANK`, and the mid-frame case:
    /// with rendering switched off in `$2001` the fetch window is open but
    /// no substitution is made either.
    #[test]
    fn a_split_latch_does_not_reach_a_chr_read_outside_rendering() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5200, 0x80 | 16);
        m.cpu_write(0x5202, 2); // split: 4 KiB bank 2
        rendering(&mut m);
        let _ = m.bg_split_state(0, 0).unwrap();
        assert_eq!(m.ppu_read(0x0000), 8);
        m.notify_ppu_register_write(0x2001, 0x00);
        let want = unsubstituted(&m, 0x0000);
        assert_ne!(want, 8, "the fixture must tell the two banks apart");
        assert_eq!(m.ppu_read(0x0000), want, "rendering off mid-frame");
        rendering(&mut m);
        assert_eq!(m.ppu_read(0x0000), 8, "rendering back on");
        m.notify_vblank();
        assert_eq!(m.ppu_read(0x0000), want, "vertical blank");
    }

    /// `T-MMC5-WINDOW-END` (v3.6.1). The background-fetch window closed only
    /// at `notify_vblank`, so on post-render line 240 (rendering still on,
    /// the PPU fetching nothing) a `$2007` access still took the split and
    /// extended-attribute substitutions the page confines to rendering. The
    /// page's own end-of-frame signal is the in-frame flag's idle rule ("3
    /// CPU cycles pass without a PPU read", a few dots into line 240); the
    /// window now closes there too. No `notify_vblank` is sent in this test,
    /// which is also the frame whose VBL flag a `$2002` read suppressed.
    #[test]
    fn line_240_closes_the_fetch_window_with_rendering_on() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011; // tile 0: 4 KiB bank 3
        rendering(&mut m);
        let _ = m.peek_ex_attribute(0);
        assert_eq!(m.ppu_read(0x0000), 12, "while rendering");
        let want = unsubstituted(&m, 0x0000);
        assert_ne!(want, 12, "the fixture must tell the two banks apart");
        // Two idle cycles are still inside the frame (a fetch can follow).
        m.notify_cpu_cycle();
        m.notify_cpu_cycle();
        assert_eq!(m.ppu_read(0x0000), 12, "two idle cycles: still rendering");
        // (`ppu_read` is the CHR fetch itself; only `notify_ppu_read`, the
        // snoop, counts for the idle rule.) The third idle cycle closes it.
        assert!(m.render_window);
        m.notify_cpu_cycle();
        assert!(!m.render_window, "the third idle cycle closed the window");
        assert_eq!(m.ppu_read(0x0000), want, "line 240, rendering on");

        // The split substitution follows the same window.
        let mut m = fresh(8, 16);
        m.cpu_write(0x5200, 0x80 | 16);
        m.cpu_write(0x5202, 2);
        rendering(&mut m);
        let _ = m.bg_split_state(0, 0).unwrap();
        assert_eq!(m.ppu_read(0x0000), 8, "split while rendering");
        let want = unsubstituted(&m, 0x0000);
        vblank_idle(&mut m);
        assert_eq!(m.ppu_read(0x0000), want, "split on line 240");
    }

    /// The other half of `T-MMC5-WINDOW-END`'s rule: an idle run caused by
    /// switching rendering OFF in `$2001` leaves the fetch window as it was,
    /// so when rendering comes back on before the next line starts the
    /// fetches are classified exactly as before v3.6.1 (no CHR-set choice
    /// moves for a game that blanks part of a frame).
    #[test]
    fn an_idle_run_with_rendering_off_keeps_the_fetch_window() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011;
        rendering(&mut m);
        let _ = m.peek_ex_attribute(0);
        m.notify_ppu_register_write(0x2001, 0x00);
        vblank_idle(&mut m);
        assert!(
            m.render_window,
            "the window survives a rendering-off idle run"
        );
        // Re-enabled with no line start in between: the window is still open.
        m.notify_ppu_register_write(0x2001, 0x18);
        assert_eq!(
            m.ppu_read(0x0000),
            12,
            "substitution resumes with rendering"
        );
    }

    /// v3.6.1 (CodeRabbit on #639) — a rendering-off idle run saturates the
    /// idle count with the window kept open; re-enabled where nothing is
    /// fetched (post-render line 240), three more idle cycles must still close
    /// it, so the count restarts on the off-to-on `$2001` transition.
    #[test]
    fn a_re_enable_without_fetches_still_closes_the_fetch_window() {
        let mut m = fresh(8, 16);
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011;
        rendering(&mut m);
        let _ = m.peek_ex_attribute(0);
        m.notify_ppu_register_write(0x2001, 0x00);
        vblank_idle(&mut m); // the count saturates; the window stays open
        assert!(m.render_window);
        m.notify_ppu_register_write(0x2001, 0x18);
        assert_eq!(m.ppu_read(0x0000), 12, "just re-enabled: still substituted");
        for _ in 0..3 {
            m.notify_cpu_cycle();
        }
        assert!(
            !m.render_window,
            "three idle cycles after the re-enable close it"
        );
        let want = unsubstituted(&m, 0x0000);
        assert_ne!(want, 12);
        assert_eq!(m.ppu_read(0x0000), want);
    }

    /// The nametable half of `T-MMC5-LATCH-VBLANK`, found by the MiSTer
    /// sibling's `mapper5latch490` stimulus: the split region's nametable
    /// and attribute bytes come from ExRAM "when the PPU is rendering in the
    /// split region", so a `$2007` nametable read outside rendering follows
    /// `$5105` like any other. Before this the split latch left by the last
    /// tile of a frame kept substituting ExRAM in vertical blank and with
    /// rendering switched off.
    #[test]
    fn a_split_latch_does_not_reach_a_nametable_read_outside_rendering() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5200, 0x80 | 31);
        m.cpu_write(0x5201, 16);
        m.cpu_write(0x5202, 0);
        m.exram[0x45] = 0xC3;
        rendering(&mut m);
        let _ = m.bg_split_state(0, 5).unwrap();
        assert_eq!(m.nametable_fetch(0x2045), Some(0xC3), "while rendering");
        // Default $5105 = 0 maps every table to CIRAM A: no substitution.
        m.notify_ppu_register_write(0x2001, 0x00);
        assert_eq!(m.nametable_fetch(0x2045), None, "rendering off mid-frame");
        rendering(&mut m);
        assert_eq!(m.nametable_fetch(0x2045), Some(0xC3), "rendering back on");
        m.notify_vblank();
        assert!(
            m.split_chr_bank_latch.is_some(),
            "the latch itself may stay"
        );
        assert_eq!(m.nametable_fetch(0x2045), None, "vertical blank");
    }

    #[test]
    fn split_takes_precedence_over_exgrafix() {
        let mut m = fresh(8, 16);
        // ExGrafix mode + populate ExRAM[0] = bank 3.
        m.cpu_write(0x5104, 0b01);
        m.exram[0] = 0b00_000011;
        // Also enable split, left, tile=16, bank=2.
        m.cpu_write(0x5200, 0x80 | 16);
        m.cpu_write(0x5202, 2);
        // Activate split (cx=0), while rendering.
        rendering(&mut m);
        let _ = m.bg_split_state(0, 0).unwrap();
        // Split CHR latch should win over the (otherwise-applied) ExGrafix latch.
        assert!(m.split_chr_bank_latch.is_some());
        // BG fetch at $0000 -> 4 KiB bank 2 -> 1 KiB bank 8.
        assert_eq!(m.ppu_read(0x0000), 8);
    }

    // -----------------------------------------------------------------
    // MMC5 audio extension (Track C2) — $5000-$5015.
    // -----------------------------------------------------------------

    #[test]
    fn audio_5000_write_decodes_duty_volume_halt() {
        let mut m = fresh(8, 8);
        // 0x9F = 1001_1111 -> duty=2 (bits 6-7), halt=0 (bit 5)... wait,
        // bit 5 is 0 in 0x9F. The task description claims halt=set; that
        // matches 0xBF or 0xB5. We test the canonical decoder: bit 5 set
        // means halt+loop. Use 0xBF: 1011_1111 -> duty=2, halt=1, const=1,
        // vol=15.
        m.cpu_write(0x5000, 0xBF);
        assert_eq!(m.audio.pulse1.duty, 2);
        assert!(m.audio.pulse1.halt);
        assert!(m.audio.pulse1.envelope_constant);
        assert_eq!(m.audio.pulse1.envelope_volume_or_period, 15);
    }

    #[test]
    fn audio_5003_loads_length_counter_via_lookup() {
        let mut m = fresh(8, 8);
        // Enable pulse 1 length counter (per $5015 contract).
        m.cpu_write(0x5015, 0x01);
        // value = (idx << 3) | timer_hi_3bits. idx 4 -> 40.
        m.cpu_write(0x5003, 4 << 3);
        assert_eq!(m.audio.pulse1.length, 40);
        // Disabled channel does NOT load length.
        m.cpu_write(0x5015, 0x00);
        m.cpu_write(0x5003, 5 << 3); // index 5 -> 4
        assert_eq!(m.audio.pulse1.length, 0);
    }

    #[test]
    fn audio_5015_status_reflects_length_and_write_enables() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x03);
        // Load lengths via $5003 / $5007.
        m.cpu_write(0x5003, 4 << 3);
        m.cpu_write(0x5007, 4 << 3);
        // Both pulses now have length > 0.
        let s = m.cpu_read(0x5015);
        assert_eq!(s & 0x03, 0x03);
        // Disable pulse 2 -> length cleared, status drops bit 1.
        m.cpu_write(0x5015, 0x01);
        let s = m.cpu_read(0x5015);
        assert_eq!(s & 0x03, 0x01);
    }

    #[test]
    fn audio_timer_period_assembled_from_5002_5003() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x01);
        m.cpu_write(0x5002, 0xAB);
        // $5003 low 3 bits = timer high, top 5 bits = length idx.
        m.cpu_write(0x5003, (3u8 << 3) | 0x05);
        // 11-bit assembled period = 0x5AB.
        assert_eq!(m.audio.pulse1.timer_period, 0x05AB);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_pulse_muted_when_timer_period_below_8() {
        let mut m = fresh(8, 8);
        // Enable pulse 1, constant volume 15, no halt.
        m.cpu_write(0x5015, 0x01);
        m.cpu_write(0x5000, 0b0001_1111); // duty=0, halt=0, const=1, vol=15
        m.cpu_write(0x5002, 0x07); // period 7 (< 8) -> muted
        m.cpu_write(0x5003, 4 << 3); // length nonzero
        // Advance enough CPU cycles to let the duty sequencer step many
        // times. With period < 8 the muted-rule keeps output at 0.
        for _ in 0..64 {
            m.notify_cpu_cycle();
        }
        // mix_audio biases to -12290 baseline (no audio active). The
        // pulse-1 muted check applies regardless of duty step.
        assert!(m.audio.pulse1.muted());
        // With both pulses muted and pcm=0, the bias is the only term.
        assert_eq!(m.mix_audio(), -12290);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_pulse_timer_advances_step_every_period_plus_one_cycles() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x01);
        // Pulse 1 with period 2 (the smallest non-muted), duty 2 (50%),
        // const vol 15.
        m.cpu_write(0x5000, 0b1001_1111);
        m.cpu_write(0x5002, 0x08); // timer-lo 8 -> period 8 (>= 8 = not muted)
        m.cpu_write(0x5003, 4 << 3);
        // notify_cpu_cycle clocks the timer every OTHER cycle (APU rate).
        // After 18 CPU cycles we expect ~ (18 / 2) / (period+1) = 1 step
        // increment from step 0 -> step 1 (with some integer rounding).
        let start = m.audio.pulse1.step;
        for _ in 0..18 {
            m.notify_cpu_cycle();
        }
        let after = m.audio.pulse1.step;
        // At least one duty step should have advanced.
        assert_ne!(start, after);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_5011_pcm_write_latches_sample_and_mix_reflects_it() {
        let mut m = fresh(8, 8);
        // PCM in write-mode (default, $5010 bit 0 = 0). Sample 64 -> mix
        // contribution 64 * 40 = 2560 above the bias.
        m.cpu_write(0x5010, 0x00);
        m.cpu_write(0x5011, 64);
        assert_eq!(m.audio.pcm_sample, 64);
        // Pulses are silent (no length loaded). Expected mix = pcm_mix - bias.
        let mix = m.mix_audio();
        assert_eq!(mix, 64 * 40 - 12290);
    }

    // ---- v3.7.4 (AO-2, D3): the PCM channel per nesdev_wiki/MMC5_audio ----
    //
    // "$5011 ... 8-bit PCM data ... all 8 bits are used." "The MMC5's DAC is
    // changed either by writing a value to $5011 (in write mode) or reading a
    // value from $8000-BFFF (in read mode). If you try to assign a value of
    // $00, the DAC is not changed; an IRQ is generated instead and must be
    // acknowledged by reading $5010." The IRQ pseudocode: on a DAC write (write
    // mode) or DAC read (read mode), irqTrip = (value == 0); on a $5010 write,
    // irqEnable = bit 7; on a $5010 read, bit 7 = irqTrip AND irqEnable, then
    // irqTrip = 0; "Cart /IRQ line= NOT(irqTrip AND irqEnable)".

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_read_mode_keeps_the_dac_audible() {
        // Read mode changes where the DAC's input comes from, not whether the
        // DAC is heard (before v3.7.4 read mode silenced the channel).
        let mut m = fresh(8, 8);
        m.cpu_write(0x5011, 100);
        let write_mode = m.mix_audio();
        m.cpu_write(0x5010, 0x01);
        assert_eq!(m.mix_audio(), write_mode, "the DAC holds 100 in read mode");
        assert_eq!(write_mode, 100 * 40 - 12290);
        // Direct writes are ignored in read mode.
        m.cpu_write(0x5011, 50);
        assert_eq!(m.audio.pcm_sample, 100);
    }

    #[test]
    fn pcm_5011_takes_all_eight_bits() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5011, 0xC0);
        assert_eq!(m.audio.pcm_sample, 0xC0, "bit 7 is data, not masked off");
        m.cpu_write(0x5011, 0xFF);
        assert_eq!(m.audio.pcm_sample, 0xFF);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn pcm_eight_bit_level_reaches_the_mixer() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5011, 0xC0);
        assert_eq!(m.mix_audio(), 0xC0 * 40 - 12290);
    }

    #[test]
    fn pcm_zero_write_keeps_the_dac_and_trips_the_irq() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5010, 0x80); // write mode, IRQ enabled
        m.cpu_write(0x5011, 0x40);
        assert!(!m.irq_pending());
        m.cpu_write(0x5011, 0x00);
        assert_eq!(
            m.audio.pcm_sample, 0x40,
            "a $00 write does not change the DAC"
        );
        assert!(m.irq_pending(), "it raises the PCM IRQ instead");
        assert_eq!(m.cpu_peek(0x5010), 0x80, "a peek sees the IRQ ...");
        assert!(m.irq_pending(), "... and does not acknowledge it");
        assert_eq!(m.cpu_read(0x5010), 0x80, "$5010 bit 7: trip AND enable");
        assert!(!m.irq_pending(), "reading $5010 acknowledges");
        assert_eq!(m.cpu_read(0x5010), 0x00, "the trip is clear");
    }

    #[test]
    fn debug_pcm_dac_reports_the_level_and_trip_without_acknowledging() {
        // v3.7.4: the observer hook the `mmc5_pcmread` probe polls. It must
        // read the DAC and the trip exactly, and unlike a `$5010` read it
        // must not clear the trip.
        let mut m = fresh(8, 8);
        assert_eq!(m.debug_pcm_dac(), Some((0, false)), "power-on");
        m.cpu_write(0x5010, 0x80);
        m.cpu_write(0x5011, 0x40);
        assert_eq!(m.debug_pcm_dac(), Some((0x40, false)));
        m.cpu_write(0x5011, 0x00);
        assert_eq!(m.debug_pcm_dac(), Some((0x40, true)), "a $00 trips");
        assert_eq!(
            m.debug_pcm_dac(),
            Some((0x40, true)),
            "a second poll still sees the trip: nothing was acknowledged"
        );
        assert!(m.irq_pending(), "and the line is still asserted");
        assert_eq!(m.cpu_read(0x5010), 0x80);
        assert_eq!(
            m.debug_pcm_dac(),
            Some((0x40, false)),
            "a real $5010 read is what acknowledges"
        );
    }

    #[test]
    fn debug_pcm_dac_sees_a_read_mode_trip_with_the_irq_disabled() {
        // The `mmc5_pcmread` ROM's own configuration: `$5010 = $01`, read
        // mode with the IRQ enable clear. A `$00` read trips the latch, the
        // /IRQ line stays high and `$5010` reads bit 7 clear (trip AND
        // enable), but the observer still reports the trip.
        let mut m = fresh(8, 8);
        m.cpu_write(0x5114, 0x81); // ROM bank 1 at $8000-$9FFF (mode 3)
        m.cpu_write(0x5010, 0x01);
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(m.debug_pcm_dac(), Some((1, false)));
        assert_eq!(m.cpu_read(0x8001), 0);
        assert_eq!(m.debug_pcm_dac(), Some((1, true)), "the $00 read trips");
        assert!(!m.irq_pending(), "the disabled IRQ never reaches the line");
        assert_eq!(m.cpu_peek(0x5010), 0x00, "bit 7 is trip AND enable");
        assert_eq!(m.debug_pcm_dac(), Some((1, true)), "the latch is still set");
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(
            m.debug_pcm_dac(),
            Some((1, false)),
            "a non-zero read clears it, even one that does not change the level"
        );
    }

    /// v3.7.4 audit (#712's final Antigravity round): the two read-mode
    /// edges the other PCM tests leave open. A `$00` written to `$5011` in
    /// read mode is ignored like any direct write, so it trips nothing; and a
    /// non-zero `$8000-$BFFF` read clears a trip, as a non-zero write does in
    /// write mode ("if(value=0) irqTrip=1 else irqTrip=0").
    #[test]
    fn pcm_read_mode_ignores_a_zero_write_and_a_nonzero_read_clears_the_trip() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5114, 0x81); // ROM bank 1 at $8000-$9FFF (mode 3)
        m.cpu_write(0x5010, 0x81); // read mode, IRQ enabled
        m.cpu_write(0x5011, 0x00);
        assert!(!m.irq_pending(), "a $00 write in read mode trips nothing");
        assert_eq!(m.cpu_read(0x8001), 0); // a $00 byte trips the IRQ
        assert!(m.irq_pending());
        assert_eq!(m.cpu_read(0x8000), 1);
        assert!(!m.irq_pending(), "a non-zero read clears the trip");
        assert_eq!(m.audio.pcm_sample, 1);
    }

    #[test]
    fn pcm_nonzero_write_clears_the_trip() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5010, 0x80);
        m.cpu_write(0x5011, 0x00);
        assert!(m.irq_pending());
        m.cpu_write(0x5011, 0x22);
        assert!(!m.irq_pending(), "irqTrip = 0 on a non-zero DAC write");
        assert_eq!(m.audio.pcm_sample, 0x22);
    }

    #[test]
    fn pcm_irq_line_is_trip_and_enable() {
        let mut m = fresh(8, 8);
        // Disabled: the trip latches but the line stays high.
        m.cpu_write(0x5011, 0x00);
        assert!(!m.irq_pending());
        // Enabling afterwards asserts the line: /IRQ = NOT(trip AND enable).
        m.cpu_write(0x5010, 0x80);
        assert!(m.irq_pending());
        // Disabling drops it without acknowledging; re-enabling raises it.
        m.cpu_write(0x5010, 0x00);
        assert!(!m.irq_pending());
        assert_eq!(m.cpu_read(0x5010), 0x00, "bit 7 reads trip AND enable");
        // That read cleared the trip even though bit 7 read 0.
        m.cpu_write(0x5010, 0x80);
        assert!(!m.irq_pending());
    }

    #[test]
    fn pcm_irq_and_scanline_irq_share_the_cartridge_line() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5010, 0x80);
        m.cpu_write(0x5011, 0x00);
        // The scanline IRQ, pending and enabled, at the same time.
        m.irq_pending = true;
        m.irq_enabled = true;
        assert!(m.irq_pending());
        // `$5010` acknowledges only the PCM IRQ ...
        assert_eq!(m.cpu_read(0x5010), 0x80);
        assert!(!m.audio.pcm_irq_trip);
        assert!(m.irq_pending(), "the scanline IRQ still holds the line");
        // ... and `$5204` only the scanline IRQ.
        let _ = m.cpu_read(0x5204);
        assert!(!m.irq_pending());
        // In the other order: `$5204` leaves a PCM trip in place.
        m.cpu_write(0x5011, 0x00);
        m.irq_pending = true;
        let _ = m.cpu_read(0x5204);
        assert!(m.irq_pending(), "the PCM IRQ is not acknowledged by $5204");
        let _ = m.cpu_read(0x5010);
        assert!(!m.irq_pending());
    }

    #[test]
    fn pcm_read_mode_latches_8000_to_bfff_reads() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5114, 0x81); // ROM bank 1 at $8000-$9FFF (mode 3)
        m.cpu_write(0x5115, 0x82); // ROM bank 2 at $A000-$BFFF
        m.cpu_write(0x5116, 0x83); // ROM bank 3 at $C000-$DFFF
        m.cpu_write(0x5010, 0x81); // read mode, IRQ enabled
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(m.audio.pcm_sample, 1, "a read of $8000 latches the DAC");
        assert_eq!(m.cpu_read(0xBFFF), !2u8);
        assert_eq!(m.audio.pcm_sample, !2u8, "so does $BFFF");
        assert_eq!(m.cpu_read(0xC000), 3);
        assert_eq!(m.audio.pcm_sample, !2u8, "$C000 is outside the window");
        assert_eq!(m.cpu_peek(0x8000), 1);
        assert_eq!(m.cpu_peek(0x8001), 0);
        assert!(
            !m.irq_pending(),
            "a debugger peek of a $00 byte trips nothing"
        );
        assert_eq!(m.audio.pcm_sample, !2u8, "nor feeds the DAC");
        // A $00 byte read keeps the DAC and trips the IRQ, as a $00 write does.
        assert_eq!(m.cpu_read(0x8001), 0);
        assert_eq!(m.audio.pcm_sample, !2u8);
        assert!(m.irq_pending());
        assert_eq!(m.cpu_read(0x5010), 0x80);
        assert!(!m.irq_pending());
        // In write mode the same reads leave the DAC alone.
        m.cpu_write(0x5010, 0x00);
        let _ = m.cpu_read(0x8000);
        assert_eq!(m.audio.pcm_sample, !2u8);
    }

    #[test]
    fn pcm_trip_survives_a_save_state_and_a_v7_state_has_none() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5011, 0xC0); // an 8-bit level
        m.cpu_write(0x5010, 0x80);
        m.cpu_write(0x5011, 0x00);
        let blob = m.save_state();
        let mut other = fresh(8, 8);
        other.load_state(&blob).unwrap();
        assert!(other.irq_pending(), "the trip is saved");
        assert_eq!(
            other.audio.pcm_sample, 0xC0,
            "bit 7 survives the round trip"
        );
        // A v7 state predates the trip: it loads with the trip clear.
        let mut v7 = blob[..blob.len() - V9_TAIL_LEN - V8_TAIL_LEN].to_vec();
        v7[0] = 7;
        let mut old = fresh(8, 8);
        old.audio.pcm_irq_trip = true; // a stale trip the load must clear
        old.load_state(&v7).unwrap();
        assert!(!old.audio.pcm_irq_trip);
        assert!(!old.irq_pending());
    }

    /// `docs/mappers.md` rule 12: `load_state` refuses a value the board's own
    /// logic cannot produce rather than repairing it. The scanline counter
    /// resets on reaching 240, so it never holds more than 239; the detector's
    /// match count saturates at 2 and its idle count at 3. Before the closed-PR
    /// review sweep (PR #624, CodeRabbit) the two detector bytes were silently
    /// clamped and the counter restored raw. Each offset is found by diffing
    /// two saves that differ in that one field, so the test does not hard-code
    /// the layout.
    #[test]
    fn load_state_refuses_detector_values_the_board_cannot_produce() {
        fn offset_of(set: impl Fn(&mut Mmc5, u8)) -> usize {
            let mut a = fresh(8, 8);
            let mut b = fresh(8, 8);
            set(&mut a, 1);
            set(&mut b, 2);
            let (sa, sb) = (a.save_state(), b.save_state());
            let diffs: Vec<usize> = (0..sa.len()).filter(|&i| sa[i] != sb[i]).collect();
            assert_eq!(diffs.len(), 1, "field must occupy exactly one byte");
            diffs[0]
        }
        let cases: [(usize, u8, u8); 4] = [
            (offset_of(|m, v| m.scanline_counter = v), 239, 240),
            (
                offset_of(|m, v| {
                    m.current_mirroring_summary = if v == 1 {
                        Mirroring::Vertical
                    } else {
                        Mirroring::SingleScreenA
                    };
                }),
                5,
                6,
            ),
            (offset_of(|m, v| m.det_match_count = v), 2, 3),
            (offset_of(|m, v| m.det_idle_cycles = v), 3, 4),
        ];
        // The refused blob carries a DIFFERENT state from the mapper it is
        // loaded into, so a load that writes some fields before refusing shows
        // up as a changed save (Antigravity on #654: the refusal used to come
        // after the banks, RAM and audio had been overwritten).
        let base = {
            let mut src = fresh(8, 8);
            src.cpu_write(0x5100, 0x01);
            src.cpu_write(0x5114, 0x85);
            src.cpu_write(0x5C00, 0x5A);
            src.save_state()
        };
        for (off, max_ok, bad) in cases {
            let mut ok = base.clone();
            ok[off] = max_ok;
            fresh(8, 8)
                .load_state(&ok)
                .unwrap_or_else(|e| panic!("offset {off} = {max_ok} must load: {e:?}"));
            let mut blob = base.clone();
            blob[off] = bad;
            let mut target = fresh(8, 8);
            let before = target.save_state();
            assert_ne!(
                before, base,
                "the refused state must differ from the target's"
            );
            assert!(
                matches!(target.load_state(&blob), Err(MapperError::Invalid(_))),
                "offset {off} = {bad} must be refused with MapperError::Invalid"
            );
            assert_eq!(
                target.save_state(),
                before,
                "offset {off} = {bad}: a refused load must leave the mapper unchanged"
            );
        }
    }

    #[test]
    fn audio_save_load_v3_blob_is_refused() {
        // A v3 blob (pre-audio MMC5 save) used to load with the audio
        // extension silenced. v2.9.8 reads the current layout only (ADR
        // 0042). Build one from a current blob by stripping the v5 superset
        // tail and the v4 audio tail and rewriting the version byte.
        let m = fresh(8, 8);
        let mut blob = m.save_state();
        let tail_len = (m.prg_ram.len() - m.stated_ram) + 1 + Mmc5Audio::TAIL_LEN;
        blob.truncate(blob.len() - tail_len);
        blob[0] = 3;
        let mut other = fresh(8, 8);
        assert!(matches!(
            other.load_state(&blob),
            Err(MapperError::UnsupportedVersion(3))
        ));
    }

    #[test]
    fn audio_save_load_v4_round_trip_preserves_audio_state() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x03);
        m.cpu_write(0x5000, 0xBF); // pulse1 ctrl
        m.cpu_write(0x5002, 0xCD);
        m.cpu_write(0x5003, (5u8 << 3) | 0x07);
        m.cpu_write(0x5004, 0x95);
        m.cpu_write(0x5006, 0x42);
        m.cpu_write(0x5007, (2u8 << 3) | 0x01);
        m.cpu_write(0x5011, 0x42);
        let blob = m.save_state();
        // First byte = current version.
        assert_eq!(blob[0], SAVE_STATE_VERSION);

        let mut other = fresh(8, 8);
        other.load_state(&blob).unwrap();
        assert_eq!(other.audio.pulse1.duty, 2);
        assert_eq!(other.audio.pulse1.timer_period, 0x7CD);
        assert_eq!(other.audio.pulse2.duty, 2);
        assert_eq!(other.audio.pulse2.timer_period, 0x142);
        assert_eq!(other.audio.pcm_sample, 0x42);
    }

    #[test]
    #[cfg(not(feature = "mapper-audio"))]
    fn audio_feature_off_latches_state_but_mixes_silent() {
        // With the feature off, the register decoders still latch state
        // (so save-state round-trip stays compatible across feature-flag
        // builds), but the oscillators do not advance and mix_audio
        // returns 0.
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x03);
        m.cpu_write(0x5000, 0xBF);
        m.cpu_write(0x5011, 0x7F);
        // State latched.
        assert_eq!(m.audio.pulse1.duty, 2);
        assert!(m.audio.pulse1.envelope_constant);
        assert_eq!(m.audio.pcm_sample, 0x7F);
        // mix_audio: the default impl returns 0 under the feature-off
        // build (we do not provide a `mix_audio` override).
        assert_eq!(m.mix_audio(), 0);
        // Timer / step does not advance even under many notify_cpu_cycle calls.
        let s = m.audio.pulse1.step;
        for _ in 0..16 {
            m.notify_cpu_cycle();
        }
        assert_eq!(m.audio.pulse1.step, s);
    }

    // ---- v3.7.4 (AO-1, D2): the MMC5's own 240 Hz audio frame clock ------
    //
    // nesdev_wiki/MMC5_audio.xhtml §"Pulse 1": "MMC5 does not have an
    // equivalent frame sequencer (APU $4017); envelope and length counter are
    // fixed to a 240Hz update rate. Based on die images, the exact rate
    // appears to be the M2 frequency divided by the simplified integer 7424",
    // and the "Length counter operates twice as fast as the APU length
    // counter (might be clocked at the envelope rate)". The divider's phase
    // at power-on is undocumented; MD-9 fixes it at 0, so the first clock
    // lands on the 7424th M2 cycle after power-on.

    /// Prime pulse 1 with a length of 2 (index 3), a decaying envelope and a
    /// running timer, then return the mapper.
    #[cfg(feature = "mapper-audio")]
    fn pulse1_with_length_two() -> Mmc5 {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x03);
        // Pulse 2 gets the same length so the tests also pin that both
        // channels clock on the one tick.
        m.cpu_write(0x5004, 0b0000_1111);
        m.cpu_write(0x5006, 0x10);
        m.cpu_write(0x5007, 3u8 << 3);
        m.cpu_write(0x5000, 0b0000_1111); // duty 0, halt 0, decay, period 15
        m.cpu_write(0x5002, 0x10);
        m.cpu_write(0x5003, 3u8 << 3); // length index 3 -> 2
        assert_eq!(m.audio.pulse1.length, 2);
        m
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_length_expires_on_the_m2_divided_by_7424_clock() {
        let mut m = pulse1_with_length_two();
        for _ in 0..MMC5_AUDIO_FRAME_DIVIDER - 1 {
            m.notify_cpu_cycle();
        }
        assert_eq!(m.audio.pulse1.length, 2, "no clock before M2 cycle 7424");
        assert!(m.audio.pulse1.envelope_start, "the envelope waits too");
        m.notify_cpu_cycle();
        assert_eq!(
            m.audio.pulse1.length, 1,
            "the 7424th M2 cycle clocks the length"
        );
        assert_eq!(m.audio.pulse2.length, 1, "of both pulses");
        assert!(!m.audio.pulse2.envelope_start);
        assert!(
            !m.audio.pulse1.envelope_start,
            "and the envelope, on the same tick"
        );
        assert_eq!(m.audio.pulse1.envelope_decay, 15);
        for _ in 0..MMC5_AUDIO_FRAME_DIVIDER - 1 {
            m.notify_cpu_cycle();
        }
        assert_eq!(m.audio.pulse1.length, 1);
        m.notify_cpu_cycle();
        assert_eq!(
            m.audio.pulse1.length, 0,
            "every 240 Hz tick clocks the length: twice the APU's 120 Hz rate"
        );
        assert_eq!(
            m.cpu_read(0x5015) & 0x03,
            0,
            "$5015 bits 0-1 follow the lengths"
        );
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_envelope_decays_once_per_divider_tick() {
        let mut m = fresh(8, 8);
        m.cpu_write(0x5015, 0x01);
        m.cpu_write(0x5000, 0b0000_0000); // decay, envelope period 0
        m.cpu_write(0x5002, 0x10);
        m.cpu_write(0x5003, 0x08 << 3); // a long length
        let tick = |m: &mut Mmc5| {
            for _ in 0..MMC5_AUDIO_FRAME_DIVIDER {
                m.notify_cpu_cycle();
            }
        };
        tick(&mut m); // start flag -> decay 15
        assert_eq!(m.audio.pulse1.envelope_decay, 15);
        tick(&mut m); // period 0: one step per tick
        assert_eq!(m.audio.pulse1.envelope_decay, 14);
        tick(&mut m);
        assert_eq!(m.audio.pulse1.envelope_decay, 13);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn audio_ignores_the_apu_frame_sequencer() {
        // Whatever `$4017` mode the 2A03 runs, its quarter and half frame
        // events no longer reach the MMC5: the board does not advertise the
        // hook, and the hook (the trait's default) changes nothing.
        let mut m = pulse1_with_length_two();
        assert!(!m.caps().frame_event_hook);
        for _ in 0..8 {
            m.notify_frame_event(MapperFrameEvents {
                quarter: true,
                half: true,
            });
        }
        assert_eq!(m.audio.pulse1.length, 2);
        assert!(m.audio.pulse1.envelope_start);
    }

    #[test]
    fn audio_frame_divider_starts_at_phase_zero_and_survives_a_save_state() {
        // MD-9: phase 0 at power-on.
        let mut m = fresh(8, 8);
        assert_eq!(m.audio.frame_divider, 0);
        for _ in 0..1234 {
            m.notify_cpu_cycle();
        }
        let expect = if cfg!(feature = "mapper-audio") {
            1234
        } else {
            0
        };
        assert_eq!(m.audio.frame_divider, expect);
        let mut other = fresh(8, 8);
        other.load_state(&m.save_state()).unwrap();
        assert_eq!(other.audio.frame_divider, expect);
        // A console RESET is not an MMC5 reset detection here (the board has
        // no `Mapper::reset` override), so the phase runs on.
        m.reset();
        assert_eq!(m.audio.frame_divider, expect);
    }

    #[test]
    fn a_v7_state_loads_with_the_audio_divider_at_phase_zero() {
        // The house pattern: v8 reads the v7 layout it extends. A v7 blob is
        // a v8 blob without the V8_TAIL_LEN tail and with version byte 7
        // (and, since v9, without the V9_TAIL_LEN tail first).
        let mut src = fresh(8, 8);
        src.cpu_write(0x5114, 0x85);
        src.cpu_write(0x5000, 0xBF);
        src.audio.frame_divider = 4321;
        let v9 = src.save_state();
        let mut v7 = v9[..v9.len() - V9_TAIL_LEN - V8_TAIL_LEN].to_vec();
        v7[0] = 7;
        let mut dst = fresh(8, 8);
        dst.audio.frame_divider = 99;
        dst.load_state(&v7).expect("a v7 state still loads");
        assert_eq!(dst.audio.frame_divider, 0, "v7 carries no divider: phase 0");
        assert_eq!(dst.audio.pulse1.duty, 2);
        // Everything else matches the v8 load byte for byte.
        let mut via_v9 = fresh(8, 8);
        via_v9.load_state(&v9).unwrap();
        via_v9.audio.frame_divider = 0;
        assert_eq!(dst.save_state(), via_v9.save_state());
        // v6 stays refused.
        let mut v6 = v7.clone();
        v6[0] = 6;
        assert!(matches!(
            fresh(8, 8).load_state(&v6),
            Err(MapperError::UnsupportedVersion(6))
        ));
    }

    #[test]
    fn load_state_refuses_an_audio_divider_the_chip_cannot_hold() {
        let mut src = fresh(8, 8);
        src.audio.frame_divider = MMC5_AUDIO_FRAME_DIVIDER - 1;
        let ok = src.save_state();
        fresh(8, 8).load_state(&ok).expect("7423 is reachable");
        let mut bad = ok;
        let at = bad.len() - V9_TAIL_LEN - V8_TAIL_LEN;
        bad[at..at + 2].copy_from_slice(&MMC5_AUDIO_FRAME_DIVIDER.to_le_bytes());
        let mut target = fresh(8, 8);
        let before = target.save_state();
        assert!(matches!(
            target.load_state(&bad),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(
            target.save_state(),
            before,
            "a refused load changes nothing"
        );
        // The PCM IRQ trip is one bit: 2 is refused too (v8, AO-2).
        let mut bad_trip = fresh(8, 8).save_state();
        let last = bad_trip.len() - 1;
        bad_trip[last] = 2;
        assert!(matches!(
            fresh(8, 8).load_state(&bad_trip),
            Err(MapperError::Invalid(_))
        ));
    }

    // ---- v2.7.2: PRG-RAM banks (core audit §5.3) ---------------------------
    //
    // nesdev_wiki/MMC5.xhtml §"PRG-RAM configurations": the RAM is paged by
    // the low three bits of the bank value, and "emulating the PRG-RAM as 64K
    // at all times can be used as a compatible superset for all games". The
    // battery save stays the header's declared part.

    fn with_ram(bytes: usize) -> Mmc5 {
        let mut m = Mmc5::new(synth_prg(8), synth_chr(8), Mirroring::Vertical, bytes).unwrap();
        m.cpu_write(0x5102, 0x02); // unlock the protect pair
        m.cpu_write(0x5103, 0x01);
        m
    }

    /// Write a distinct tag through `$6000` with each bank value 0-7, then
    /// report what each bank value reads back.
    fn bank_readback(m: &mut Mmc5) -> [u8; 8] {
        for b in 0..8u8 {
            m.cpu_write(0x5113, b);
            m.cpu_write(0x6000, 0xB0 | b);
        }
        let mut out = [0; 8];
        for b in 0..8u8 {
            m.cpu_write(0x5113, b);
            assert!(!m.cpu_read_unmapped(0x6000), "bank {b}: RAM always answers");
            out[usize::from(b)] = m.cpu_read(0x6000);
        }
        out
    }

    #[test]
    fn every_declared_size_pages_all_eight_bank_values() {
        for bytes in [0x2000, 0x4000, 0x8000, 0x1_0000] {
            let mut m = with_ram(bytes);
            let r = bank_readback(&mut m);
            for b in 0..8u8 {
                assert_eq!(r[usize::from(b)], 0xB0 | b, "{bytes:#x} bytes, bank {b}");
            }
        }
    }

    #[test]
    fn an_under_declared_etrom_keeps_its_work_ram_chip() {
        // L'Empereur is ETROM (2 x 8 KiB; wiki board table), but its NES 2.0
        // dump declares only the 8 KiB battery chip. It keeps work data in
        // bank values 4-7; the exact-table model floated those and the game
        // stopped at its logo.
        let mut m = with_ram(0x2000);
        m.cpu_write(0x5113, 4);
        m.cpu_write(0x6123, 0x42);
        m.cpu_write(0x5113, 0);
        m.cpu_write(0x6123, 0x17);
        m.cpu_write(0x5113, 4);
        assert_eq!(m.cpu_read(0x6123), 0x42, "bank 4 is its own RAM");
        assert_eq!(
            m.sram().len(),
            0x2000,
            "the save is still the declared 8 KiB"
        );
        assert_eq!(m.sram()[0x123], 0x17, "and it is bank 0's page");
    }

    #[test]
    fn the_save_is_the_battery_backed_part_of_the_declared_ram() {
        // "Games with 16K PRG-RAM only battery-save the first 8K."
        assert_eq!(with_ram(0x4000).sram().len(), 0x2000);
        assert_eq!(with_ram(0x8000).sram().len(), 0x8000);
        assert_eq!(with_ram(0x1_0000).sram().len(), 0x1_0000);
    }

    /// An MMC5 of 32 KiB of PRG-ROM with a battery: iNES 1.0, or NES 2.0 with 8 KiB stated.
    fn battery_board(nes2: bool) -> Box<dyn Mapper> {
        let mut v = vec![0u8; 16 + 0x8000 + 0x2000];
        v[..8].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, 1, 0x52, 0]);
        if nes2 {
            (v[7], v[10]) = (0x08, 0x70);
        }
        let mut m = crate::parse(&v).expect("an MMC5").1;
        m.cpu_write(0x5102, 0x02); // unlock the protect pair
        m.cpu_write(0x5103, 0x01);
        m
    }

    /// The first byte of each of the eight banks.
    fn banks(m: &mut dyn Mapper) -> [u8; 8] {
        core::array::from_fn(|bank| {
            m.cpu_write(0x5113, bank as u8);
            m.cpu_read(0x6000)
        })
    }

    /// An iNES 1.0 header does not say how much RAM there is. The save of all of it, bank 0
    /// first, loads then (the `MiSTer` core writes that), and is that long from then on; one of
    /// 8 KiB stays 8 KiB. Where NES 2.0 says 8 KiB there is no other.
    #[test]
    fn a_save_of_all_the_ram_stays_one() {
        let all: Vec<u8> = (0..0x1_0000usize).map(|i| (i >> 13) as u8 | 0xA0).collect();
        let whole = core::array::from_fn(|bank| bank as u8 | 0xA0);
        let mut m = battery_board(false);
        assert_eq!(m.save_data().len(), 0x2000, "without a save");
        assert!(m.accepts_save_len(all.len()) && m.load_save_data(&all));
        assert_eq!(banks(&mut *m), whole);
        assert_eq!(m.save_data(), all);
        assert_eq!(m.longer_save_len(), None, "nothing of it is lost");
        // What the memory maps show is as long as ever.
        assert_eq!(
            (m.sram().len(), m.sram_cpu_window()),
            (0x2000, (0x6000, 0x2000))
        );
        // A write in any bank is in the save.
        m.cpu_write(0x5113, 3);
        m.cpu_write(0x6123, 0x33);
        assert_eq!(m.save_data()[3 * 0x2000 + 0x123], 0x33);

        // 8 KiB, as ever, also behind the other.
        for mut m in [battery_board(false), m] {
            assert!(m.load_save_data(&all[..0x2000]) && !m.load_save_data(&all[..0x4000]));
            assert_eq!(m.save_data(), &all[..0x2000]);
        }
        let mut m = battery_board(true);
        assert!(!m.accepts_save_len(all.len()) && !m.load_save_data(&all));
        assert!(m.load_save_data(&all[..0x2000]) && m.save_data().len() == 0x2000);
    }

    /// A save state holds all of the RAM, and says nothing about the file: that is as long
    /// after a load as it was before.
    #[test]
    fn a_state_does_not_change_how_long_the_save_is() {
        let all = vec![0x64u8; 0x1_0000];
        let (mut long, mut short) = (battery_board(false), battery_board(false));
        assert!(long.load_save_data(&all) && short.load_save_data(&[0x08; 0x2000]));
        let (of_long, of_short) = (long.save_state(), short.save_state());
        assert_eq!(of_long.len(), of_short.len(), "one layout");
        long.load_state(&of_short).unwrap();
        assert_eq!(long.save_data().len(), 0x1_0000);
        assert_eq!(banks(&mut *long), [8, 0, 0, 0, 0, 0, 0, 0], "the state's");
        assert!(long.save_data()[0x2000..].iter().all(|&b| b == 0));
        short.load_state(&of_long).unwrap();
        assert_eq!(short.save_data(), [0x64; 0x2000]);
        assert_eq!(banks(&mut *short), [0x64; 8]);
    }

    /// A start without the save is the same for every player, whatever save each has.
    #[test]
    fn a_cleared_save_leaves_nothing_of_either_length() {
        let fresh = battery_board(false).save_state();
        for len in [0x1_0000, 0x2000] {
            let mut m = battery_board(false);
            assert!(m.load_save_data(&vec![0x5A; len]));
            m.cpu_write(0x5113, 5);
            m.cpu_write(0x6000, 1);
            m.cpu_write(0x5113, 0);
            m.clear_save_data();
            assert_eq!(m.save_state(), fresh);
            assert_eq!(m.save_data(), [0; 0x2000]);
        }
    }

    #[test]
    fn superset_pages_survive_a_save_state_and_old_blobs_are_refused() {
        let mut m = with_ram(0x2000);
        m.cpu_write(0x5113, 6);
        m.cpu_write(0x6000, 0x66);
        let blob = m.save_state();
        assert_eq!(blob[0], SAVE_STATE_VERSION);
        let mut n = with_ram(0x2000);
        n.load_state(&blob).unwrap();
        n.cpu_write(0x5113, 6);
        assert_eq!(n.cpu_read(0x6000), 0x66, "the superset page round-trips");
        // A v4 blob (no superset tail) is refused since v2.9.8 (ADR 0042); it
        // used to load with those pages zeroed.
        let mut v4 = blob.clone();
        v4.truncate(blob.len() - (n.prg_ram.len() - n.stated_ram));
        v4[0] = 4;
        let mut o = with_ram(0x2000);
        assert!(matches!(
            o.load_state(&v4),
            Err(MapperError::UnsupportedVersion(4))
        ));
    }

    #[test]
    fn prg_ram_banked_into_8000_uses_its_own_register() {
        // "Uncharted Waters ... writes to PRG-RAM at one CPU address and
        // expects to read the same data back via a different CPU address."
        let mut m = with_ram(0x8000);
        m.cpu_write(0x5100, 0x03); // PRG mode 3: 4 x 8 KiB
        m.cpu_write(0x5113, 0);
        m.cpu_write(0x6000, 0x11);
        m.cpu_write(0x5113, 2);
        m.cpu_write(0x6000, 0x5E);
        m.cpu_write(0x5114, 0x02); // $8000 = RAM page 2 (bit 7 clear)
        assert_eq!(m.cpu_read(0x8000), 0x5E, "same page seen through $8000");
        m.cpu_write(0x5114, 0x00);
        assert_eq!(m.cpu_read(0x8000), 0x11, "and page 0 is a different page");
        m.cpu_write(0x5114, 0x02);
        m.cpu_write(0x8001, 0x6F);
        assert_eq!(m.cpu_read(0x6001), 0x6F, "and written back through it");
    }

    #[test]
    fn prg_ram_in_a_16k_window_takes_a13_from_the_cpu() {
        // In a 16 KiB window, register bit 0 is ignored and CPU A13 drives
        // PRG A13: value $02 at $8000-$BFFF shows page 2 then page 3.
        let mut m = with_ram(0x8000);
        m.cpu_write(0x5100, 0x01); // PRG mode 1: 16 K + 16 K
        m.cpu_write(0x5113, 2);
        m.cpu_write(0x6000, 0x22);
        m.cpu_write(0x5113, 3);
        m.cpu_write(0x6000, 0x33);
        m.cpu_write(0x5115, 0x03); // RAM, low bit ignored
        assert_eq!(m.cpu_read(0x8000), 0x22);
        assert_eq!(m.cpu_read(0xA000), 0x33);
    }

    // -----------------------------------------------------------------
    // MMC5A (v3.7.4, wave 5 AO-12), `nesdev_wiki/MMC5.xhtml` "MMC5A" and
    // `MMC5_audio.xhtml` "PCM Mode/IRQ ($5010)".
    // -----------------------------------------------------------------

    fn mmc5a() -> Mmc5 {
        let mut m = fresh(8, 8);
        m.set_revision(Mmc5Revision::Mmc5A);
        m
    }

    /// `$5010` read bit 0: "Revision (0 = Letterless MMC5. 1 = MMC5A.)".
    #[test]
    fn mmc5a_5010_bit_0_reads_the_revision() {
        let mut m = fresh(8, 8);
        assert_eq!(m.revision(), Mmc5Revision::Mmc5, "the default");
        assert_eq!(m.cpu_read(0x5010) & 0x01, 0);
        assert_eq!(m.cpu_peek(0x5010) & 0x01, 0);
        let mut a = mmc5a();
        assert_eq!(a.cpu_read(0x5010) & 0x01, 1);
        assert_eq!(a.cpu_peek(0x5010) & 0x01, 1);
        // Bit 7 (trip AND enable) is unaffected by the revision bit.
        a.cpu_write(0x5010, 0x80);
        a.cpu_write(0x5011, 0x00);
        assert_eq!(a.cpu_read(0x5010), 0x81);
        assert_eq!(a.cpu_read(0x5010), 0x01, "the read acknowledged the trip");
    }

    /// "The timer automatically starts when writing any value to register
    /// $5209 ... decrements each CPU cycle ... The transition from counter
    /// value $0001 to $0000 generates an IRQ and sets the hardware timer IRQ
    /// flag. The timer stops at this point. Reading this register reports the
    /// IRQ flag, then automatically clears the IRQ and IRQ flag."
    #[test]
    fn mmc5a_timer_counts_m2_and_raises_its_irq_at_zero() {
        let mut m = mmc5a();
        m.cpu_write(0x520A, 0x00);
        m.cpu_write(0x5209, 0x03);
        m.notify_cpu_cycle();
        m.notify_cpu_cycle();
        assert!(!m.irq_pending(), "two of three cycles");
        assert_eq!(m.cpu_read(0x5209), 0x00, "running: reads $00");
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "$0001 -> $0000 raises the IRQ");
        assert_eq!(m.cpu_peek(0x5209), 0x80, "a peek does not acknowledge");
        assert!(m.irq_pending());
        assert_eq!(m.cpu_read(0x5209), 0x80, "bit 7 = the timer IRQ flag");
        assert!(!m.irq_pending(), "the read acknowledged");
        assert_eq!(m.cpu_read(0x5209), 0x00);
        for _ in 0..70_000 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "the timer stopped at $0000");
    }

    /// "to write value $0100, you would first write $01 (MSB) to register
    /// $520A, which does not start the timer. Then write $00 (LSB) to
    /// register $5209, which at that point will start the timer".
    #[test]
    fn mmc5a_520a_loads_the_high_byte_without_starting() {
        let mut m = mmc5a();
        m.cpu_write(0x520A, 0x01);
        for _ in 0..1000 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "a $520A write alone does not start it");
        m.cpu_write(0x5209, 0x00); // $0100, starts
        for _ in 0..255 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending());
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "the 256th M2 rise");
        // A $5209 write of a zero count does not start it.
        let mut z = mmc5a();
        z.cpu_write(0x5209, 0x00);
        for _ in 0..70_000 {
            z.notify_cpu_cycle();
        }
        assert!(!z.irq_pending(), "$0000 does not start");
    }

    /// "This register's IRQ operation is completely independent from
    /// register $5204. Disabling interrupts through $5204 has no effect on,
    /// and reading $5204 does not report on, IRQs generated these
    /// registers."
    #[test]
    fn mmc5a_timer_irq_is_independent_of_5204() {
        let mut m = mmc5a();
        m.cpu_write(0x5204, 0x00); // scanline IRQ disabled
        m.cpu_write(0x5209, 0x01);
        m.notify_cpu_cycle();
        assert!(m.irq_pending());
        assert_eq!(m.cpu_read(0x5204) & 0x80, 0, "$5204 does not report it");
        assert!(m.irq_pending(), "nor does reading $5204 acknowledge it");
    }

    /// "If the MMC5 detects a reset, it clears the timer if active, and it
    /// clears the IRQ and IRQ flag if set."
    #[test]
    fn mmc5a_reset_clears_the_timer_and_its_irq() {
        let mut m = mmc5a();
        m.cpu_write(0x5209, 0x01);
        m.notify_cpu_cycle();
        assert!(m.irq_pending());
        m.reset();
        assert!(!m.irq_pending());
        m.cpu_write(0x5209, 0x05);
        m.reset();
        for _ in 0..10 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "an active timer is cleared");
    }

    /// The letterless MMC5 (the default) has none of it: "Registers $5207,
    /// $5208, $5209, $520A, and range $5800-$5BFF are present only in
    /// MMC5A." A timer write changes nothing; the state stays byte-identical.
    #[test]
    fn letterless_mmc5_has_no_timer() {
        let mut m = fresh(8, 8);
        let before = m.save_state();
        m.cpu_write(0x520A, 0x00);
        m.cpu_write(0x5209, 0x02);
        assert_eq!(m.save_state(), before, "the writes land nowhere");
        for _ in 0..4 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending());
        assert_eq!(m.cpu_read(0x5209), 0x00);
    }

    /// The v9 tail carries a running timer; a v8 state loads with it
    /// stopped and clear; a running timer at `$0000` is refused.
    #[test]
    fn mmc5a_timer_survives_a_save_state_and_v8_loads_it_clear() {
        let mut src = mmc5a();
        src.cpu_write(0x520A, 0x12);
        src.cpu_write(0x5209, 0x34);
        src.notify_cpu_cycle();
        let blob = src.save_state();
        assert_eq!(blob[0], SAVE_STATE_VERSION);
        let mut dst = mmc5a();
        dst.load_state(&blob).unwrap();
        assert_eq!(dst.save_state(), blob);
        // Saved at $1233 after one M2 rise: $1233 more to the IRQ, not one
        // fewer.
        for _ in 0..0x1232 {
            dst.notify_cpu_cycle();
        }
        assert!(!dst.irq_pending(), "one rise short");
        dst.notify_cpu_cycle();
        assert!(dst.irq_pending(), "it resumed where it was saved");

        let mut v8 = blob[..blob.len() - V9_TAIL_LEN].to_vec();
        v8[0] = 8;
        let mut old = mmc5a();
        old.cpu_write(0x5209, 0x01);
        old.notify_cpu_cycle();
        old.load_state(&v8).expect("a v8 state loads");
        assert!(
            !old.irq_pending(),
            "v8 restores the timer stopped and clear"
        );

        let mut bad = blob;
        let at = bad.len() - V9_TAIL_LEN;
        bad[at..at + 2].copy_from_slice(&[0, 0]); // count 0 but running
        assert!(matches!(
            mmc5a().load_state(&bad),
            Err(MapperError::Invalid(_))
        ));
    }

    /// Antigravity / Codex on #729: timer state from the MMC5A must not
    /// survive onto the letterless chip, whose `$5209` cannot acknowledge it.
    /// Both paths: switching the revision, and restoring a state saved under
    /// the MMC5A.
    #[test]
    fn mmc5a_timer_state_does_not_reach_the_letterless_chip() {
        let mut m = mmc5a();
        m.cpu_write(0x5209, 0x01);
        m.notify_cpu_cycle();
        assert!(m.irq_pending());
        let pending = m.save_state();
        m.set_revision(Mmc5Revision::Mmc5);
        assert!(!m.irq_pending(), "switching drops the timer IRQ");

        let mut running = mmc5a();
        running.cpu_write(0x5209, 0x10);
        let running = running.save_state();
        for blob in [&pending, &running] {
            let mut l = fresh(8, 8);
            l.load_state(blob).unwrap();
            assert!(!l.irq_pending());
            for _ in 0..0x20 {
                l.notify_cpu_cycle();
            }
            assert!(!l.irq_pending(), "no timer runs on the letterless chip");
            let saved = l.save_state();
            assert_eq!(
                &saved[saved.len() - V9_TAIL_LEN..],
                &[0, 0, 0, 0],
                "the timer tail is cleared"
            );
        }
    }

    /// A restart before the acknowledge keeps `$5209` and `/IRQ` in step:
    /// the read reports the flag it clears.
    #[test]
    fn mmc5a_5209_reports_the_flag_it_acknowledges() {
        let mut m = mmc5a();
        m.cpu_write(0x5209, 0x01);
        m.notify_cpu_cycle(); // expired, flag set
        m.cpu_write(0x5209, 0x05); // restarted, not acknowledged
        assert!(m.irq_pending());
        assert_eq!(m.cpu_peek(0x5209), 0x80);
        assert_eq!(m.cpu_read(0x5209), 0x80);
        assert!(!m.irq_pending());
    }

    /// "Additional writes while the timer is running will directly overwrite
    /// that portion of the counter", and a count overwritten to `$0000`
    /// stops it without an IRQ (no `$0001` -> `$0000` transition).
    #[test]
    fn mmc5a_writes_overwrite_a_running_timer() {
        let mut m = mmc5a();
        m.cpu_write(0x520A, 0x01);
        m.cpu_write(0x5209, 0x00); // $0100
        m.notify_cpu_cycle(); // $00FF
        m.cpu_write(0x520A, 0x00); // still $00FF, running
        m.cpu_write(0x5209, 0x02); // $0002
        m.notify_cpu_cycle();
        assert!(!m.irq_pending());
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "the overwritten count ran out");
        let _ = m.cpu_read(0x5209);
        m.cpu_write(0x5209, 0x09); // running again
        m.cpu_write(0x5209, 0x00); // overwritten to $0000
        for _ in 0..0x20 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "stopped at $0000 without an IRQ");
    }
}
