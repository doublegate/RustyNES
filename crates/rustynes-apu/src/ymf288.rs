//! Yamaha YMF288 (OPN3-L), the sound chip of the EPSM (Expansion Port Sound
//! Module): register interface, timers and the documented formulas.
//!
//! # Scope of this module (v3.7.5)
//!
//! This file is the chip's *interface* half: the two register banks and their
//! address latches, the busy windows, timers A and B with their flags and
//! `/IRQ` output, and observers that turn register contents into the
//! frequencies the Yamaha documents state. The sound units are in
//! submodules: FM (D1, [`Ymf288::fm_output`]), SSG (D2,
//! [`Ymf288::ssg_output`]) and rhythm (D3, [`Ymf288::rhythm_output`]).
//! [`Ymf288::output`] sums the three; the bus plays it. The G1 tests at the
//! bottom of this file pin the documents' numbers.
//!
//! # Provenance
//!
//! Written from Yamaha's YMF288 data sheet and YM2608 application manual and
//! the nesdev wiki's EPSM pages, as specified in `docs/epsm.md`, which cites
//! each behaviour; the FM unit adds black-box measurements, described in its
//! own preamble. No emulator source was consulted. Where the documents are
//! silent the behaviour chosen here is marked "not stated" and points at the
//! open question in `docs/epsm.md` that tracks it.
//!
//! # Clocking
//!
//! The chip runs from its own master clock `f_M` (8 MHz on the EPSM; Yamaha's
//! data sheet figures are printed at 7.9872 MHz). [`Ymf288::run`] advances it
//! by whole master cycles; the bus is responsible for converting CPU cycles
//! into master cycles without drift. Every period in this module is counted
//! in master cycles, which is what keeps it independent of the NES region.
//!
//! # Determinism
//!
//! All state is integer and advances only through [`Ymf288::write`] and
//! [`Ymf288::run`]; the floating-point observers are pure functions of the
//! registers and never feed back into the state.

use alloc::vec::Vec;

mod fm;
mod rhythm;
mod ssg;
mod state;

pub use rhythm::{RHYTHM_ROM_SIZE, RhythmRom};
pub use state::Ymf288StateError;

/// Voices [`Ymf288::set_muted`] can silence: six FM channels, three SSG
/// channels and six drums.
pub const VOICES: usize = 15;

/// The voices' names, in [`Ymf288::set_muted`]'s bit order.
pub const VOICE_NAMES: [&str; VOICES] = [
    "FM1",
    "FM2",
    "FM3",
    "FM4",
    "FM5",
    "FM6",
    "SSG A",
    "SSG B",
    "SSG C",
    "Bass drum",
    "Snare drum",
    "Top cymbal",
    "Hi-hat",
    "Tom",
    "Rim shot",
];

/// Each unit's first bit and count in the mute mask: FM, SSG, drums.
const MUTE_GROUPS: [(u16, u16); 3] = [(0, 6), (6, 3), (9, 6)];

/// Master cycles per output sample: the FM prescaler's 6 times 24 operator
/// slots [YMF288 data sheet: f_M / 144].
pub const SAMPLE_CYCLES: u32 = 144;

/// The EPSM board's master clock (`f_M`), in Hz [EPSM audio wiki page].
pub const EPSM_CLOCK_HZ: u32 = 8_000_000;

/// The YMF288 data sheet's nominal master clock, in Hz. The data sheet's
/// figures (55.5 kHz output, the busy times in microseconds) are printed at
/// this clock [YMF288 data sheet p.2-113, p.2-120].
pub const DATASHEET_CLOCK_HZ: u32 = 7_987_200;

/// LFO frequency for `$22` FREQ 0-7, in Hz [YM2608 manual section 2-6].
/// The manual prints no clock beside the table; G1 assumes its nominal 8 MHz.
pub const LFO_HZ: [f64; 8] = [3.98, 5.56, 6.02, 6.37, 6.88, 9.63, 48.1, 72.2];

/// Amplitude-modulation depth for AMS 0-3, in dB [YM2608 manual section 2-6].
pub const AMS_DB: [f64; 4] = [0.0, 1.4, 5.9, 11.8];

/// Phase-modulation depth for PMS 0-7, in cents [YM2608 manual section 2-6].
pub const PMS_CENTS: [f64; 8] = [0.0, 3.4, 6.7, 10.0, 14.0, 20.0, 40.0, 80.0];

/// Slot-1 self-feedback depth for FB 0-7, as multiples of pi/16; FB 0 is off
/// [YM2608 manual table 2-3: off, pi/16, pi/8, pi/4, pi/2, pi, 2pi, 4pi].
pub const FEEDBACK_PI_SIXTEENTHS: [u32; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

/// Busy window after an address write in YMF288 mode, in master cycles
/// [YMF288 data sheet p.2-123].
pub const BUSY_ADDRESS_CYCLES: u32 = 15;
/// Busy window after a data write in YMF288 mode, in master cycles
/// [YMF288 data sheet p.2-123].
pub const BUSY_DATA_CYCLES: u32 = 15;
/// Busy window after a data write to bank A `$10` (rhythm key) in YMF288
/// mode, in master cycles [YMF288 data sheet p.2-123, p.2-125].
pub const BUSY_RHYTHM_KEY_CYCLES: u32 = 180;
/// Busy window after a data write to `$28` (FM key on/off) in YMF288 mode,
/// and after any data write in YM2608B-compatible mode, in master cycles
/// [YMF288 data sheet p.2-123, p.2-125].
pub const BUSY_KEY_ON_CYCLES: u32 = 192;

/// Device ID read from status 2 (address `$FF`) in YM2608B-compatible mode
/// [YMF288 data sheet p.2-123].
pub const DEVICE_ID_COMPATIBLE: u8 = 0x01;
/// Device ID read from status 2 in YMF288 mode [YMF288 data sheet p.2-123].
pub const DEVICE_ID_YMF288: u8 = 0x02;

/// Status bit 7: busy.
pub const STATUS_BUSY: u8 = 0x80;
/// Status bit 1: timer B overflowed.
pub const STATUS_TIMER_B: u8 = 0x02;
/// Status bit 0: timer A overflowed.
pub const STATUS_TIMER_A: u8 = 0x01;

/// One of the chip's two register banks, selected by its A1 pin.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Bank {
    /// A1 = 0: SSG, rhythm, control and FM1-FM3.
    A,
    /// A1 = 1: flag control and FM4-FM6.
    B,
}

impl Bank {
    const fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
}

/// The YMF288's register interface and timers. See the module docs.
#[derive(Clone, Debug)]
pub struct Ymf288 {
    clock_hz: u32,
    regs: [[u8; 256]; 2],
    /// Per-bank address latch [EPSM audio wiki page; open question 18].
    address: [u8; 2],
    busy_remaining: u32,
    /// Frequency high bytes written to `$A4-$A6` / `$AC-$AE` and held until
    /// the matching low byte is written [YM2608 manual section 2-4].
    /// Index: `bank * 16 + (register - $A4)`: bank A `$A4-$A6` at 0-2 and
    /// `$AC-$AE` at 8-10, bank B `$A4-$A6` at 16-18. The stride is 16, not 8,
    /// so bank A's CH3-mode registers never share a slot with bank B's
    /// channels: a stride of 8 would put bank A `$AC` and bank B `$A4` both
    /// at slot 8.
    ///
    /// One held byte per register is this model's assumption: the manual
    /// gives only the write order (high byte first, then low), not whether
    /// the chip holds one high byte per channel or one shared by a bank, in
    /// which case `$A4` then `$A1` would latch `$A4`'s byte into channel 2.
    /// That is open question 19 in `docs/epsm.md`.
    pending_high: [u8; 32],
    /// Latched (effective) F-number/block high bytes, same indexing.
    ///
    /// Only 9 of the 32 slots in each array are used (0-2, 8-10, 16-18); the
    /// rest is padding from the stride-16 indexing. A save-state format
    /// (D7) should store the used slots, not the padding.
    latched_high: [u8; 32],
    timer_a_remaining: u32,
    timer_b_remaining: u32,
    flags: u8,
    /// Master cycles since the last output sample, below [`SAMPLE_CYCLES`].
    sample_phase: u32,
    /// The FM unit (D1): operators, envelopes and LFO.
    fm: fm::Fm,
    /// The SSG unit (D2): tones, noise and envelope.
    ssg: ssg::Ssg,
    /// The rhythm unit (D3): six ADPCM drums.
    rhythm: rhythm::Rhythm,
    /// Master cycles run since power-on, for the debugger and the clocking
    /// tests.
    elapsed: u64,
    /// Voices muted for listening ([`Self::set_muted`]). A setting of the
    /// host, like the console's channel mask: never saved, kept across loads
    /// and power cycles, and it changes only [`Self::audible_output`].
    muted: u16,
}

impl Default for Ymf288 {
    fn default() -> Self {
        Self::new(EPSM_CLOCK_HZ)
    }
}

impl Ymf288 {
    /// A chip in its power-on state, clocked at `clock_hz`.
    ///
    /// Reset values: the documents state only `$29` (SCH = 0, IRQ enables
    /// = 1) and `$12` = 0 [YM2608 manual]. Everything else is not stated
    /// (open question 16): this model clears it to 0, except `$B4-$B6`,
    /// which reset to `$C0` (L and R on) so a program that never writes them
    /// is audible (`docs/epsm.md` "Reset state").
    ///
    /// `clock_hz` = 0 is accepted on purpose: the timers and busy windows
    /// count master cycles and never read it, so the register model works
    /// unclocked (as the G1 tests of those paths do not need a clock), and
    /// every frequency observer then reads 0 Hz rather than dividing by it.
    #[must_use]
    pub fn new(clock_hz: u32) -> Self {
        let mut regs = [[0; 256]; 2];
        // $29: SCH = 0, IRQ enables (TB, TA) = 1 [YM2608 manual].
        regs[0][0x29] = 0x03;
        // $B4-$B6: L and R on, in both banks (this model's choice).
        for bank in &mut regs {
            bank[0xB4..=0xB6].fill(0xC0);
        }
        Self {
            clock_hz,
            regs,
            address: [0; 2],
            busy_remaining: 0,
            pending_high: [0; 32],
            latched_high: [0; 32],
            timer_a_remaining: 0,
            timer_b_remaining: 0,
            flags: 0,
            sample_phase: 0,
            fm: fm::Fm::new(),
            ssg: ssg::Ssg::new(),
            rhythm: rhythm::Rhythm::new(),
            elapsed: 0,
            muted: 0,
        }
    }

    /// Master cycles run since power-on.
    #[must_use]
    pub fn elapsed_cycles(&self) -> u64 {
        self.elapsed
    }

    /// The master clock this chip was built with, in Hz.
    #[must_use]
    pub fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    /// A write on the chip bus: `a1` selects the bank, `a0` selects address
    /// (`false`) or data (`true`).
    ///
    /// Raw pin levels rather than a [`Bank`] on purpose: the caller is the
    /// bus decoder, which holds the `A1`/`A0` bits of a `$401C-$401F` address
    /// or of a universal `$4016` write. The read side, [`Self::register`],
    /// takes a [`Bank`] because its callers are tests and debugger views.
    pub fn write(&mut self, a1: bool, a0: bool, data: u8) {
        let bank = usize::from(a1);
        if a0 {
            self.write_data(bank, data);
        } else {
            self.address[bank] = data;
            // Compatible mode raises BUSY only after data writes [YMF288
            // data sheet p.2-123].
            if self.is_ymf288_mode() {
                self.busy_remaining = self.busy_remaining.max(BUSY_ADDRESS_CYCLES);
            }
        }
    }

    fn write_data(&mut self, bank: usize, data: u8) {
        let index = self.address[bank];
        let ymf288_mode_before = self.is_ymf288_mode();
        match (bank, index) {
            // $27: RESET bits clear their flags and read back 0; a LOAD
            // rising edge (re)starts the counter [YM2608 manual 2-8-3].
            (0, 0x27) => {
                let old = self.regs[0][0x27];
                if data & 0x10 != 0 {
                    self.flags &= !STATUS_TIMER_A;
                }
                if data & 0x20 != 0 {
                    self.flags &= !STATUS_TIMER_B;
                }
                if data & 0x01 != 0 && old & 0x01 == 0 {
                    self.timer_a_remaining = self.timer_a_period();
                }
                if data & 0x02 != 0 && old & 0x02 == 0 {
                    self.timer_b_remaining = self.timer_b_period();
                }
                self.regs[0][0x27] = data & !0x30;
            }
            // Bank B $10: D7 clears every flag and leaves the masks; the
            // masks are D1/D0 [YMF288 data sheet p.2-118; YM2608 manual].
            (1, 0x10) => {
                if data & 0x80 != 0 {
                    self.flags = 0;
                } else {
                    self.regs[1][0x10] = data & 0x03;
                }
            }
            // F-number / block high bytes wait for the low byte [YM2608
            // manual section 2-4-1]: $A4-$A6 in both banks, $AC-$AE in A.
            (_, 0xA4..=0xA6) | (0, 0xAC..=0xAE) => {
                self.pending_high[bank * 16 + usize::from(index - 0xA4)] = data;
                self.regs[bank][usize::from(index)] = data;
            }
            (_, 0xA0..=0xA2) | (0, 0xA8..=0xAA) => {
                let slot = bank * 16 + usize::from(index - 0xA0);
                self.latched_high[slot] = self.pending_high[slot];
                self.regs[bank][usize::from(index)] = data;
            }
            // $28 keys FM slots on and off; the register itself is not latched
            // state, but the last write stays readable.
            (0, 0x28) => {
                self.regs[0][0x28] = data;
                self.fm.key(
                    data,
                    fm::Registers {
                        banks: &self.regs,
                        high: &self.latched_high,
                    },
                );
            }
            // $10 starts or stops drums; like $28 it is an event, kept readable.
            (0, 0x10) => {
                self.regs[0][0x10] = data;
                self.rhythm.key(data);
            }
            (0, 0x0D) => {
                self.regs[0][0x0D] = data;
                self.ssg.restart_envelope();
            }
            _ => self.regs[bank][usize::from(index)] = data,
        }
        self.fm.registers_changed();
        self.apply_masks();
        // The busy window follows the mode the chip was in when the write
        // arrived [YMF288 data sheet p.2-123].
        // A write inside a busy window never shortens it: what hardware does
        // with such a write is open question 5, and extending is the
        // conservative reading of BUSY.
        let window = if ymf288_mode_before {
            match (bank, index) {
                (0, 0x10) => BUSY_RHYTHM_KEY_CYCLES,
                (0, 0x28) => BUSY_KEY_ON_CYCLES,
                _ => BUSY_DATA_CYCLES,
            }
        } else {
            BUSY_KEY_ON_CYCLES
        };
        self.busy_remaining = self.busy_remaining.max(window);
    }

    /// A mask bit of 1 in bank B `$10` holds its flag at 0.
    fn apply_masks(&mut self) {
        self.flags &= !self.regs[1][0x10];
    }

    /// The stored value of register `index` in `bank`.
    ///
    /// Not uniformly masked: bank A `$27` reads back with its RESET bits
    /// (`$30`) clear, and bank B `$10` holds only its mask bits (D1-D0),
    /// unchanged by a write with D7 set. Every other register returns the
    /// byte last written, unused bits included (`$01`, `$03`, `$05`, `$06`,
    /// `$25`, ...).
    #[must_use]
    pub fn register(&self, bank: Bank, index: u8) -> u8 {
        self.regs[bank.index()][usize::from(index)]
    }

    /// Whether the chip is in YMF288 ("new") mode. The board's `/COM` pin is
    /// assumed low (open question 7), so this is `$20` bit 1.
    #[must_use]
    pub fn is_ymf288_mode(&self) -> bool {
        self.regs[0][0x20] & 0x02 != 0
    }

    /// Status 0 / status 1: BUSY in bit 7, timer B and A flags in bits 1-0.
    /// The two read alike on the YMF288 (status 1's ADPCM bits read 0).
    #[must_use]
    pub fn status(&self) -> u8 {
        let busy = if self.busy_remaining > 0 {
            STATUS_BUSY
        } else {
            0
        };
        busy | self.flags
    }

    /// Status 2, the device ID [YMF288 data sheet p.2-123].
    #[must_use]
    pub fn device_id(&self) -> u8 {
        if self.is_ymf288_mode() {
            DEVICE_ID_YMF288
        } else {
            DEVICE_ID_COMPATIBLE
        }
    }

    /// The `/IRQ` output: a timer flag that is set and enabled in `$29`.
    /// Whether the EPSM board connects it to the NES is open question 1.
    #[must_use]
    pub fn irq(&self) -> bool {
        self.flags & self.regs[0][0x29] & (STATUS_TIMER_A | STATUS_TIMER_B) != 0
    }

    /// Advance the chip by `master_cycles` cycles of `f_M`.
    ///
    /// Each timer counts down while its LOAD bit is set and reloads on
    /// overflow; whether hardware reloads is not stated (open question 14),
    /// and a reload is what lets software use the timer as a periodic tick.
    /// A write to `$24-$26` takes effect at the next reload.
    pub fn run(&mut self, master_cycles: u32) {
        let _ = self.run_and_tell(master_cycles);
    }

    /// v3.8.2 — [`Self::run`], and whether it made a sample, without which
    /// [`Self::output`] and [`Self::audible_output`] are what they were.
    pub fn run_and_tell(&mut self, master_cycles: u32) -> bool {
        let sounded = self.clock_samples(master_cycles);
        self.elapsed += u64::from(master_cycles);
        self.busy_remaining = self.busy_remaining.saturating_sub(master_cycles);
        let control = self.regs[0][0x27];
        if control & 0x01 != 0 {
            let period = self.timer_a_period();
            if Self::count(&mut self.timer_a_remaining, period, master_cycles)
                && control & 0x04 != 0
            {
                self.flags |= STATUS_TIMER_A;
            }
        }
        if control & 0x02 != 0 {
            let period = self.timer_b_period();
            if Self::count(&mut self.timer_b_remaining, period, master_cycles)
                && control & 0x08 != 0
            {
                self.flags |= STATUS_TIMER_B;
            }
        }
        self.apply_masks();
        sounded
    }

    /// Make one output sample for every 144 master cycles that pass; whether one did.
    fn clock_samples(&mut self, master_cycles: u32) -> bool {
        let (samples, phase) = samples_due(self.sample_phase, master_cycles);
        self.sample_phase = phase;
        for _ in 0..samples {
            self.fm.clock(fm::Registers {
                banks: &self.regs,
                high: &self.latched_high,
            });
            self.ssg.clock(&self.regs[0]);
            self.rhythm.clock(&self.regs[0]);
        }
        samples > 0
    }

    /// Count `cycles` down from `remaining`, reloading with `period` on each
    /// overflow; returns whether at least one overflow happened. O(1) in
    /// `cycles`, so a long `run` costs the same as a short one.
    fn count(remaining: &mut u32, period: u32, cycles: u32) -> bool {
        if cycles < *remaining {
            *remaining -= cycles;
            return false;
        }
        let after_first = cycles - *remaining;
        *remaining = period - after_first % period;
        true
    }

    /// The FM unit's latest output sample, left then right, clipped to 16 bits as
    /// if it were alone. [`Self::output`] clips only the sum of all three units.
    /// A new one is produced every 144 master cycles (`f_M / 144`, 55.56 kHz on
    /// the EPSM) [YMF288 data sheet].
    #[must_use]
    pub const fn fm_output(&self) -> [i32; 2] {
        let [left, right] = self.fm.output();
        [clip(left), clip(right)]
    }

    /// The chip's latest output sample, left then right: FM and the drums, panned,
    /// and the SSG on both sides, clipped to 16 bits [YMF288 data sheet p.2-115].
    #[must_use]
    pub const fn output(&self) -> [i32; 2] {
        let (fm, drums, ssg) = (self.fm.output(), self.rhythm.output(), self.ssg.output());
        [clip(fm[0] + drums[0] + ssg), clip(fm[1] + drums[1] + ssg)]
    }

    /// [`Self::output`] without the voices [`Self::set_muted`] names: what the
    /// console plays. Equal to the output while nothing is muted, and exact
    /// after a load too, since each voice's part of the sample is saved.
    #[must_use]
    pub fn audible_output(&self) -> [i32; 2] {
        let [fm, ssg, drums] = MUTE_GROUPS.map(|(first, count)| {
            // Masked to the group's width, so the cast keeps every bit.
            #[allow(clippy::cast_possible_truncation)]
            let bits = (self.muted >> first & ((1 << count) - 1)) as u8;
            bits
        });
        let (fm, drums, ssg) = (
            self.fm.audible(fm),
            self.rhythm.audible(drums),
            self.ssg.audible(ssg),
        );
        [clip(fm[0] + drums[0] + ssg), clip(fm[1] + drums[1] + ssg)]
    }

    /// Mute voices for listening, one bit each: FM1-FM6 in bits 0-5, SSG A-C in
    /// 6-8, the six drums in register order (bass drum first) in 9-14
    /// ([`VOICE_NAMES`]). A setting of the host: the chip plays on exactly as
    /// before and saves the same state; only [`Self::audible_output`] changes.
    pub const fn set_muted(&mut self, voices: u16) {
        self.muted = voices & ((1 << VOICES) - 1);
    }

    /// The voices muted by [`Self::set_muted`].
    #[must_use]
    pub const fn muted(&self) -> u16 {
        self.muted
    }

    /// Which of FM channel `channel`'s (0-5) four operators are keyed on, S1
    /// first, for the debugger; `None` for a channel the chip does not have.
    #[must_use]
    pub fn fm_keyed(&self, channel: usize) -> Option<[bool; 4]> {
        self.fm.keyed(channel)
    }

    /// Whether drum `number` (0-5, register order) is sounding, for the
    /// debugger; `None` for a drum the chip does not have.
    #[must_use]
    pub fn drum_playing(&self, number: usize) -> Option<bool> {
        self.rhythm.playing(number)
    }

    /// The SSG unit's latest output sample. The SSG is not panned: the same
    /// value goes to both sides [YMF288 data sheet p.2-115].
    #[must_use]
    pub const fn ssg_output(&self) -> i32 {
        self.ssg.output()
    }

    /// Give the rhythm unit its sample ROM, or take it away. RustyNES ships no
    /// such data; without it the drums are silent (decision D-1).
    pub fn set_rhythm_rom(&mut self, rom: Option<RhythmRom>) {
        self.rhythm.set_rom(rom);
    }

    /// The chip as it is after power-on, with the same clock and the same rhythm
    /// ROM: the ROM is the user's, not part of the console's state.
    #[must_use]
    pub fn power_cycled(&self) -> Self {
        let mut chip = Self::new(self.clock_hz);
        chip.set_rhythm_rom(self.rhythm.rom());
        chip.muted = self.muted;
        chip
    }

    /// The chip's whole state, always the same length. The clock and the user's
    /// rhythm ROM are not part of it.
    #[must_use]
    pub fn snapshot(&self) -> Vec<u8> {
        // Run-ahead saves every frame; one allocation is enough.
        let mut writer = state::Writer(Vec::with_capacity(1536));
        // `visit` serves both directions, so it takes `&mut`; the copy is small
        // and shares the ROM.
        let written = self.clone().visit(&mut writer);
        debug_assert!(written.is_ok(), "a writer refuses nothing: {written:?}");
        writer.0
    }

    /// Load a state from [`Self::snapshot`], keeping this chip's clock and ROM.
    ///
    /// # Errors
    ///
    /// Refuses data of the wrong length or with impossible values, and then
    /// leaves the chip as it was.
    pub fn restore(&mut self, data: &[u8]) -> Result<(), Ymf288StateError> {
        let mut loaded = self.clone();
        let mut reader = state::Reader(data);
        loaded.visit(&mut reader)?;
        if !reader.0.is_empty() {
            return Err(Ymf288StateError::TooLong);
        }
        // As after a write: masked flags cannot be up, and without the ROM no
        // drum can be sounding.
        loaded.apply_masks();
        loaded.rhythm.silence_without_rom();
        *self = loaded;
        Ok(())
    }

    fn visit(&mut self, c: &mut impl state::Codec) -> Result<(), Ymf288StateError> {
        let [bank_a, bank_b] = &mut self.regs;
        c.bytes(bank_a)?;
        c.bytes(bank_b)?;
        c.bytes(&mut self.address)?;
        c.u32("busy time", &mut self.busy_remaining, BUSY_KEY_ON_CYCLES)?;
        c.bytes(&mut self.pending_high)?;
        c.bytes(&mut self.latched_high)?;
        c.u32("timer A", &mut self.timer_a_remaining, 72 * 1024)?;
        c.u32("timer B", &mut self.timer_b_remaining, 1152 * 256)?;
        let flags = STATUS_TIMER_A | STATUS_TIMER_B;
        c.u8("timer flags", &mut self.flags, flags)?;
        c.u32("sample phase", &mut self.sample_phase, SAMPLE_CYCLES - 1)?;
        // Room to run on: 2^62 cycles are 18,000 years at 8 MHz.
        c.u64("elapsed cycles", &mut self.elapsed, 1 << 62)?;
        self.fm.visit(c)?;
        self.ssg.visit(c)?;
        self.rhythm.visit(c)
    }

    /// Whether the rhythm unit has its sample ROM.
    #[must_use]
    pub const fn has_rhythm_rom(&self) -> bool {
        self.rhythm.has_rom()
    }

    /// The rhythm unit's latest output sample, left then right: the sum of its
    /// voices, not yet clipped to the chip's 16 bits.
    #[must_use]
    pub const fn rhythm_output(&self) -> [i32; 2] {
        self.rhythm.output()
    }

    /// Timer A's period in master cycles: `72 * (1024 - NA)` [YM2608 manual
    /// section 2-8-1; YM2610 manual]. Open question 17 tracks whether
    /// hardware ticks at twice this period.
    #[must_use]
    pub fn timer_a_period(&self) -> u32 {
        let na = (u32::from(self.regs[0][0x24]) << 2) | u32::from(self.regs[0][0x25] & 0x03);
        72 * (1024 - na)
    }

    /// Timer B's period in master cycles: `1152 * (256 - NB)` [YM2608 manual
    /// section 2-8-2]; see [`Self::timer_a_period`] for open question 17.
    #[must_use]
    pub fn timer_b_period(&self) -> u32 {
        1152 * (256 - u32::from(self.regs[0][0x26]))
    }

    /// FM channel `channel` (0-5) frequency in Hz, from its latched F-number
    /// and block: `F * f_M / 144 / 2^20 * 2^(B-1)` [YM2608 manual section
    /// 2-4-1].
    ///
    /// A channel the chip does not have (6 or more) reads as 0 Hz. `$29`
    /// SCH (6-channel enable, 0 at reset) is not consulted: FM4-FM6 report
    /// their latched frequency either way. Whether SCH = 0 silences or
    /// ignores bank B is for D1's synthesis to decide.
    #[must_use]
    pub fn fm_channel_hz(&self, channel: usize) -> f64 {
        if channel >= 6 {
            return 0.0;
        }
        let (bank, offset) = (channel / 3, channel % 3);
        let high = self.latched_high[bank * 16 + offset];
        let fnum = (u32::from(high & 0x07) << 8) | u32::from(self.regs[bank][0xA0 + offset]);
        let block = (high >> 3) & 0x07;
        // F * f_M / (144 * 2^20) * 2^(B-1), with 2^(B-1) = 2^B / 2 so block
        // 0 needs no negative shift.
        f64::from(fnum) * f64::from(self.clock_hz) / (144.0 * 1_048_576.0)
            * f64::from(1_u32 << block)
            / 2.0
    }

    /// SSG tone channel `channel` (0-2) frequency in Hz: `f_M / (64 * Tp)`
    /// for Tp 8-4095, and 0 Hz (a DC level) for Tp 0-7 [YMF288 data sheet
    /// p.2-124].
    ///
    /// A channel the chip does not have (3 or more) reads as 0 Hz.
    #[must_use]
    pub fn ssg_tone_hz(&self, channel: usize) -> f64 {
        if channel >= 3 {
            return 0.0;
        }
        let fine = u32::from(self.regs[0][channel * 2]);
        let coarse = u32::from(self.regs[0][channel * 2 + 1] & 0x0F);
        let tp = (coarse << 8) | fine;
        if tp < 8 {
            0.0
        } else {
            f64::from(self.clock_hz) / (64.0 * f64::from(tp))
        }
    }

    /// SSG noise frequency in Hz: `f_M / (64 * NP)` [YM2608 manual section
    /// 3-2]; NP = 0 is not stated and is treated as 1.
    #[must_use]
    pub fn ssg_noise_hz(&self) -> f64 {
        let np = u32::from(self.regs[0][0x06] & 0x1F).max(1);
        f64::from(self.clock_hz) / (64.0 * f64::from(np))
    }

    /// SSG envelope frequency in Hz, one full ramp: `f_M / (1024 * EP)`
    /// [YM2608 manual section 3-5]; EP = 0 is not stated and is treated as 1.
    #[must_use]
    pub fn ssg_envelope_hz(&self) -> f64 {
        let ep = ((u32::from(self.regs[0][0x0C]) << 8) | u32::from(self.regs[0][0x0B])).max(1);
        f64::from(self.clock_hz) / (1024.0 * f64::from(ep))
    }
}

/// The F-number for `note_hz` in `block` at master clock `clock_hz`:
/// `(144 * f * 2^20 / f_M) / 2^(B-1)` [YM2608 manual section 2-4-1].
///
/// `None` for a block outside the chip's 3-bit range (0-7), a zero clock, a
/// `note_hz` that is NaN, infinite or negative, or a result too large for an
/// `f64`, so no input can shift out of range, divide by zero, or return a
/// non-finite number. A finite result is NOT checked against the 11-bit
/// register field (0-2047): a note too high for `block` gives an F-number
/// above 2047, and choosing a block that fits is the caller's job.
#[must_use]
pub fn fnumber_for_hz(note_hz: f64, block: u8, clock_hz: u32) -> Option<f64> {
    // A note frequency is a finite, non-negative number of Hz; NaN, an
    // infinity or a negative value has no F-number.
    if block > 7 || clock_hz == 0 || !note_hz.is_finite() || note_hz < 0.0 {
        return None;
    }
    // The constant part first, so a large but finite `note_hz` overflows only
    // in the final product, which the check below turns into `None`.
    let scale = 144.0 * 1_048_576.0 * 2.0 / f64::from(clock_hz) / f64::from(1_u32 << block);
    // `+ 0.0` turns a -0.0 input into 0.0, so 0 Hz has one F-number.
    let fnumber = note_hz * scale + 0.0;
    fnumber.is_finite().then_some(fnumber)
}

/// The output word is 16 bits; louder sums clip.
const fn clip(sample: i32) -> i32 {
    if sample < -0x8000 {
        -0x8000
    } else if sample > 0x7FFF {
        0x7FFF
    } else {
        sample
    }
}

/// How many output samples are due after `cycles` more master cycles, and the
/// cycles left over. `phase` is below [`SAMPLE_CYCLES`].
const fn samples_due(phase: u32, cycles: u32) -> (u32, u32) {
    // Split first: `phase + cycles` can exceed 32 bits.
    let rest = phase + cycles % SAMPLE_CYCLES;
    (
        cycles / SAMPLE_CYCLES + rest / SAMPLE_CYCLES,
        rest % SAMPLE_CYCLES,
    )
}

#[cfg(test)]
mod tests {
    //! G1: the numbers the Yamaha documents state, pinned before the
    //! synthesis exists. Each test names its source.

    use super::*;

    const A: bool = false;
    const B: bool = true;

    /// An address write then a data write, with no time passing: the model
    /// accepts writes inside a busy window (open question 5), and the
    /// timers must not advance between a test's writes.
    fn reg(chip: &mut Ymf288, bank_b: bool, index: u8, value: u8) {
        chip.write(bank_b, false, index);
        chip.write(bank_b, true, value);
    }

    /// v3.8.2 (S3.10) — what the FM unit keeps of the registers between samples is
    /// read again after a load: a chip that was playing one note plays the loaded one.
    #[test]
    fn a_loaded_note_is_played_with_its_own_registers() {
        // The signature is the one v3.8.1 published: `run_and_tell` was added beside it.
        let _: fn(&mut Ymf288, u32) = Ymf288::run;
        let note = |fnumber: u8| {
            let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
            // Algorithm 7, the fastest attack, four carriers, keyed.
            for (index, value) in [(0xB0, 7), (0x50, 0x1F), (0xA4, 0x22), (0xA0, fnumber)] {
                reg(&mut chip, A, index, value);
            }
            reg(&mut chip, A, 0x28, 0xF0);
            chip.run(144 * 50);
            chip
        };
        let heard = |chip: &mut Ymf288| -> Vec<[i32; 2]> {
            (0..200)
                .map(|_| {
                    chip.run(144);
                    chip.output()
                })
                .collect()
        };
        let (mut low, mut high) = (note(0x10), note(0xF0));
        low.restore(&high.snapshot()).expect("its state");
        let expected = heard(&mut high);
        assert!(expected.iter().any(|s| s[0] != 0));
        assert_eq!(heard(&mut low), expected);
        assert_ne!(heard(&mut note(0x10)), expected, "two notes");
    }

    fn close(actual: f64, expected: f64, tolerance: f64) -> bool {
        (actual - expected).abs() <= tolerance
    }

    /// YM2608 manual table 2-4, at f_M = 8 MHz, octave 4 (block 4):
    /// note frequency -> F-number as printed.
    #[test]
    fn fnumber_formula_matches_manual_table_2_4_at_8_mhz() {
        let table: [(f64, f64); 12] = [
            (277.2, 654.0),
            (293.7, 692.8),
            (311.1, 734.0),
            (329.6, 777.7),
            (349.2, 823.9),
            (370.0, 872.9),
            (392.0, 924.8),
            (415.3, 979.8),
            (440.0, 1038.1),
            (466.2, 1099.8),
            (493.9, 1165.2),
            (523.3, 1234.5),
        ];
        // The table prints each frequency rounded to 0.1 Hz (D4 is 293.665
        // Hz, printed 293.7); at block 4 one Hz is about 2.36 F-number units,
        // so the rounding alone moves the F-number by up to +-0.12. The
        // tolerance is that, not a looseness in the formula.
        for (hz, fnum) in table {
            let got = fnumber_for_hz(hz, 4, EPSM_CLOCK_HZ).unwrap();
            assert!(close(got, fnum, 0.15), "{hz} Hz: got {got}, table {fnum}");
        }
        assert_eq!(fnumber_for_hz(440.0, 8, EPSM_CLOCK_HZ), None);
        assert_eq!(fnumber_for_hz(440.0, 255, EPSM_CLOCK_HZ), None);
        assert_eq!(fnumber_for_hz(440.0, 4, 0), None);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            assert_eq!(fnumber_for_hz(bad, 4, EPSM_CLOCK_HZ), None, "{bad}");
        }
        assert_eq!(fnumber_for_hz(0.0, 4, EPSM_CLOCK_HZ), Some(0.0));
        let zero = fnumber_for_hz(-0.0, 4, EPSM_CLOCK_HZ).unwrap();
        assert!(
            zero == 0.0 && zero.is_sign_positive(),
            "-0.0 not normalized"
        );
        // Finite input whose F-number overflows an f64 (block 0 has the
        // largest scale, about 37.7 at 8 MHz).
        assert_eq!(fnumber_for_hz(f64::MAX, 0, EPSM_CLOCK_HZ), None);
        // Scaling the constant first keeps a merely huge input finite; the
        // earlier `144 * note_hz * 2^20` order overflowed here.
        assert!(fnumber_for_hz(1e300, 0, EPSM_CLOCK_HZ).is_some_and(f64::is_finite));
    }

    /// The latched F-number gives the channel's pitch, on both banks, and
    /// `$A4` alone does not change it: the high byte waits for `$A0`
    /// [YM2608 manual section 2-4-1].
    #[test]
    fn fm_pitch_uses_the_latched_fnumber_and_needs_the_low_byte() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        // A4 = F-number 1038 (0x40E), block 4: $A4 = (4 << 3) | 0x4, $A0 = 0x0E.
        reg(&mut chip, A, 0xA4, (4 << 3) | 0x04);
        assert_eq!(chip.fm_channel_hz(0), 0.0, "$A4 alone must not latch");
        reg(&mut chip, A, 0xA0, 0x0E);
        assert!(close(chip.fm_channel_hz(0), 440.0, 0.05));
        // FM5 is bank B, channel offset 1.
        reg(&mut chip, B, 0xA5, (4 << 3) | 0x04);
        reg(&mut chip, B, 0xA1, 0x0E);
        assert!(close(chip.fm_channel_hz(4), 440.0, 0.05));
        assert_eq!(chip.fm_channel_hz(1), 0.0, "bank B must not touch FM2");
    }

    /// Bank A's CH3-mode frequency registers (`$AC-$AE` / `$A8-$AA`) and
    /// bank B's FM4-FM6 registers (`$A4-$A6` / `$A0-$A2`) latch
    /// independently, and the CH3-mode pair is held in its own slots
    /// (8-10), ready for the operator frequencies D1 will read.
    #[test]
    fn ch3_mode_latches_do_not_touch_bank_b_channels() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        // FM4 (bank B, channel offset 0) = A4: F-number 1038, block 4.
        reg(&mut chip, B, 0xA4, (4 << 3) | 0x04);
        reg(&mut chip, B, 0xA0, 0x0E);
        assert!(close(chip.fm_channel_hz(3), 440.0, 0.05));
        // A CH3-mode pair in bank A ($AC then $A8), and the reverse order.
        reg(&mut chip, A, 0xAC, 0x3F);
        reg(&mut chip, A, 0xA8, 0xFF);
        assert!(
            close(chip.fm_channel_hz(3), 440.0, 0.05),
            "CH3 mode moved FM4"
        );
        // The CH3-mode pair itself is latched in slot 8, FM4's in slot 16.
        assert_eq!(chip.latched_high[8], 0x3F, "CH3-mode $AC not latched");
        assert_eq!(chip.latched_high[16], (4 << 3) | 0x04);
        reg(&mut chip, B, 0xA4, 0x00); // pending only: FM4 must not change
        reg(&mut chip, A, 0xA8, 0x01);
        assert!(
            close(chip.fm_channel_hz(3), 440.0, 0.05),
            "bank A $A8 latched FM4"
        );
        // $A8 re-latched bank A's own pending $AC byte, not bank B's $A4.
        assert_eq!(chip.latched_high[8], 0x3F);
        assert_eq!(chip.latched_high[16], (4 << 3) | 0x04);
    }

    /// Timer A: `72 * (1024 - NA)` master cycles; at 8 MHz the step is 9 us
    /// and the longest period 9216 us [YM2608 manual section 2-8-1].
    #[test]
    fn timer_a_period_and_flag() {
        for (na, cycles) in [(1023_u16, 72_u32), (0, 73_728)] {
            let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
            reg(&mut chip, A, 0x24, u8::try_from(na >> 2).unwrap());
            reg(&mut chip, A, 0x25, u8::try_from(na & 3).unwrap());
            assert_eq!(chip.timer_a_period(), cycles);
            // 9 us per step at 8 MHz.
            assert_eq!(
                u64::from(cycles) * 1_000_000 / 8_000_000,
                9 * u64::from(1024 - na)
            );
            chip.write(A, false, 0x27);
            chip.write(A, true, 0x05); // ENABLE A, LOAD A
            chip.run(cycles - 1);
            assert_eq!(chip.status() & STATUS_TIMER_A, 0, "NA={na}: early");
            chip.run(1);
            assert_ne!(chip.status() & STATUS_TIMER_A, 0, "NA={na}: late");
        }
    }

    /// Timer B: `1152 * (256 - NB)` master cycles; 144 us steps at 8 MHz
    /// [YM2608 manual section 2-8-2].
    #[test]
    fn timer_b_period_and_flag() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x26, 255);
        assert_eq!(chip.timer_b_period(), 1152);
        chip.write(A, false, 0x27);
        chip.write(A, true, 0x0A); // ENABLE B, LOAD B
        chip.run(1151);
        assert_eq!(chip.status() & STATUS_TIMER_B, 0);
        chip.run(1);
        assert_ne!(chip.status() & STATUS_TIMER_B, 0);
        reg(&mut chip, A, 0x26, 0);
        assert_eq!(chip.timer_b_period(), 1152 * 256);
    }

    /// ENABLE = 0 leaves the flag alone; RESET clears it; the bank B `$10`
    /// mask holds it at 0 and its D7 clears every flag; `/IRQ` follows the
    /// `$29` enables, which reset to 1 [YM2608 manual 2-8-3, `$10`, `$29`].
    #[test]
    fn timer_flag_enable_reset_mask_and_irq() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x24, 0xFF);
        reg(&mut chip, A, 0x25, 0x03);
        // LOAD without ENABLE: counts, never flags.
        reg(&mut chip, A, 0x27, 0x01);
        chip.run(72 * 3);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        // ENABLE: flags, and /IRQ follows ($29 TA defaults to 1).
        reg(&mut chip, A, 0x27, 0x05);
        chip.run(72);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        assert!(chip.irq());
        // RESET A clears the flag and reads back 0.
        reg(&mut chip, A, 0x27, 0x15);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        assert_eq!(chip.register(Bank::A, 0x27) & 0x30, 0);
        // $29 TA = 0: the flag sets but /IRQ stays high.
        reg(&mut chip, A, 0x29, 0x00);
        chip.run(72);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        assert!(!chip.irq());
        // Bank B $10 D7: clears every flag.
        reg(&mut chip, B, 0x10, 0x80);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        // Bank B $10 D0 = 1 masks timer A: the flag is held at 0.
        reg(&mut chip, B, 0x10, 0x01);
        chip.run(72 * 2);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
    }

    /// Timer B's RESET, its `$29` IRQ enable and its bank B `$10` mask; D7
    /// of bank B `$10` clears the flags and leaves the masks [YM2608 manual
    /// 2-8-3, `$10`, `$29`].
    #[test]
    fn timer_b_reset_irq_enable_and_mask() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x26, 0xFF); // 1152 cycles
        reg(&mut chip, A, 0x27, 0x0A); // ENABLE B, LOAD B
        chip.run(1152);
        assert_ne!(chip.status() & STATUS_TIMER_B, 0);
        assert!(chip.irq());
        reg(&mut chip, A, 0x29, 0x01); // TB IRQ off, TA on
        assert!(!chip.irq());
        reg(&mut chip, A, 0x27, 0x2A); // RESET B
        assert_eq!(chip.status() & STATUS_TIMER_B, 0);
        reg(&mut chip, B, 0x10, 0x02); // mask B
        chip.run(1152 * 2);
        assert_eq!(chip.status() & STATUS_TIMER_B, 0);
        reg(&mut chip, B, 0x10, 0x80); // D7: clear flags, keep the mask
        assert_eq!(chip.register(Bank::B, 0x10), 0x02);
        chip.run(1152);
        assert_eq!(chip.status() & STATUS_TIMER_B, 0, "the mask survived D7");
    }

    /// `run(0)` changes nothing, and one `run` spanning several periods
    /// leaves the counter at the right phase: the remainder past the last
    /// overflow carries into the next period (this model's O(1) count).
    #[test]
    fn timer_phase_across_long_runs_and_run_zero() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x24, 0xFF);
        reg(&mut chip, A, 0x25, 0x03); // NA = 1023: 72 cycles
        reg(&mut chip, A, 0x27, 0x05); // LOAD A, ENABLE A
        chip.run(0);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0, "run(0) overflowed");
        chip.run(72 * 2 + 5); // two overflows, 5 cycles into the third period
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        reg(&mut chip, A, 0x27, 0x15); // RESET A, keep running
        chip.run(0);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        chip.run(72 - 5 - 1);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0, "overflowed early");
        chip.run(1);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0, "phase lost");
    }

    /// Masking a flag that is already set clears it at once, and unmasking
    /// does not bring it back: the next overflow does. The manual says only
    /// that a mask holds its flag at 0, so this pins the model's reading.
    #[test]
    fn masking_a_set_flag_clears_it_until_the_next_overflow() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x24, 0xFF);
        reg(&mut chip, A, 0x25, 0x03); // 72 cycles
        reg(&mut chip, A, 0x27, 0x05);
        chip.run(72);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        reg(&mut chip, B, 0x10, 0x01); // mask A
        assert_eq!(chip.status() & STATUS_TIMER_A, 0, "mask left the flag set");
        assert!(!chip.irq());
        reg(&mut chip, B, 0x10, 0x00); // unmask A
        assert_eq!(chip.status() & STATUS_TIMER_A, 0, "unmask restored it");
        chip.run(72);
        assert_ne!(
            chip.status() & STATUS_TIMER_A,
            0,
            "the next overflow sets it"
        );
    }

    /// A noise period NP = 0 and an envelope period EP = 0 are not stated;
    /// both read as 1, so the observers never divide by zero.
    #[test]
    fn ssg_noise_and_envelope_treat_a_zero_period_as_one() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        let clock = f64::from(EPSM_CLOCK_HZ);
        assert_eq!(chip.ssg_noise_hz(), clock / 64.0); // NP = 0 at reset
        assert_eq!(chip.ssg_envelope_hz(), clock / 1024.0); // EP = 0 at reset
        reg(&mut chip, A, 0x06, 0x01);
        reg(&mut chip, A, 0x0B, 0x01);
        assert_eq!(chip.ssg_noise_hz(), clock / 64.0);
        assert_eq!(chip.ssg_envelope_hz(), clock / 1024.0);
        reg(&mut chip, A, 0x06, 0x02);
        assert_eq!(chip.ssg_noise_hz(), clock / 128.0);
    }

    /// The timer reloads on overflow and keeps counting, and a new period
    /// written mid-run takes effect at the next reload (this model's choice
    /// for open question 14).
    #[test]
    fn timer_reloads_and_takes_a_new_period_at_the_next_reload() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x24, 0xFF);
        reg(&mut chip, A, 0x25, 0x03); // NA = 1023: 72 cycles
        reg(&mut chip, A, 0x27, 0x05);
        chip.run(72);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        reg(&mut chip, A, 0x27, 0x15); // RESET A, keep running
        chip.run(71);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        chip.run(1); // the second period: reloaded at 72
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        reg(&mut chip, A, 0x27, 0x15);
        reg(&mut chip, A, 0x24, 0xFE); // NA = 1019: 360 cycles, from the next reload
        chip.run(72);
        assert_ne!(
            chip.status() & STATUS_TIMER_A,
            0,
            "the running period stays 72"
        );
        reg(&mut chip, A, 0x27, 0x15);
        chip.run(359);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        chip.run(1);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0, "then 360");
    }

    /// Rewriting `$27` with LOAD still set does not restart a running timer;
    /// only a LOAD rising edge does. The documents say only that LOAD 1
    /// starts and 0 stops the timer, so this pins the model's choice for
    /// open question 14 rather than a documented fact.
    #[test]
    fn rewriting_load_mid_period_does_not_restart_the_timer() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x24, 0xFF);
        reg(&mut chip, A, 0x25, 0x03); // NA = 1023: 72 cycles
        reg(&mut chip, A, 0x27, 0x01); // LOAD A, not enabled
        chip.run(40);
        reg(&mut chip, A, 0x27, 0x05); // ENABLE A, LOAD still 1
        chip.run(31);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        chip.run(1); // 72 cycles after the rising edge, not 72 after the rewrite
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
        // A LOAD 1 -> 0 -> 1 edge does restart it.
        reg(&mut chip, A, 0x27, 0x14); // RESET A, stop
        reg(&mut chip, A, 0x27, 0x05);
        chip.run(71);
        assert_eq!(chip.status() & STATUS_TIMER_A, 0);
        chip.run(1);
        assert_ne!(chip.status() & STATUS_TIMER_A, 0);
    }

    /// Busy windows in YMF288 mode: 15 cycles after an address or data
    /// write, 180 after `$10`, 192 after `$28`; compatible mode: 192 after
    /// any data write, none after an address write [YMF288 data sheet
    /// p.2-123, p.2-125].
    #[test]
    fn busy_windows_by_mode() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        // Compatible mode (reset): address writes are not busy.
        chip.write(A, false, 0x30);
        assert_eq!(chip.status() & STATUS_BUSY, 0);
        chip.write(A, true, 0x01);
        chip.run(BUSY_KEY_ON_CYCLES - 1);
        assert_ne!(chip.status() & STATUS_BUSY, 0);
        chip.run(1);
        assert_eq!(chip.status() & STATUS_BUSY, 0);
        // Enter YMF288 mode: NEW = $20 bit 1.
        reg(&mut chip, A, 0x20, 0x02);
        chip.run(BUSY_KEY_ON_CYCLES);
        assert!(chip.is_ymf288_mode());
        for (index, cycles) in [
            (0x30, BUSY_DATA_CYCLES),
            (0x10, BUSY_RHYTHM_KEY_CYCLES),
            (0x28, BUSY_KEY_ON_CYCLES),
        ] {
            chip.write(A, false, index);
            chip.run(BUSY_ADDRESS_CYCLES - 1);
            assert_ne!(chip.status() & STATUS_BUSY, 0, "address ${index:02X}");
            chip.run(1);
            assert_eq!(chip.status() & STATUS_BUSY, 0);
            chip.write(A, true, 0x00);
            chip.run(cycles - 1);
            assert_ne!(chip.status() & STATUS_BUSY, 0, "data ${index:02X}");
            chip.run(1);
            assert_eq!(chip.status() & STATUS_BUSY, 0);
        }
        // Bank B's $10 (flag control) and $28 are ordinary data writes: the
        // 180- and 192-cycle windows belong to bank A's rhythm key and FM key
        // registers only.
        for index in [0x10, 0x28] {
            reg(&mut chip, B, index, 0x00);
            chip.run(BUSY_DATA_CYCLES - 1);
            assert_ne!(chip.status() & STATUS_BUSY, 0, "bank B ${index:02X}");
            chip.run(1);
            assert_eq!(
                chip.status() & STATUS_BUSY,
                0,
                "bank B ${index:02X} used a bank A window"
            );
        }
        // Clearing NEW returns the compatible timings and device ID. The
        // write that clears it is timed by the mode it arrived in (YMF288).
        reg(&mut chip, A, 0x20, 0x00);
        chip.run(BUSY_DATA_CYCLES);
        assert!(!chip.is_ymf288_mode());
        assert_eq!(chip.device_id(), DEVICE_ID_COMPATIBLE);
        assert_eq!(chip.status() & STATUS_BUSY, 0);
        chip.write(A, false, 0x30);
        assert_eq!(chip.status() & STATUS_BUSY, 0, "compat address write");
        chip.write(A, true, 0x00);
        chip.run(BUSY_KEY_ON_CYCLES - 1);
        assert_ne!(chip.status() & STATUS_BUSY, 0, "compat data write");
        chip.run(1);
        assert_eq!(chip.status() & STATUS_BUSY, 0);
    }

    /// A write inside a busy window never shortens it, and the observers
    /// return 0 Hz for channels the chip does not have.
    #[test]
    fn busy_never_shortens_and_observers_bound_channels() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x20, 0x02); // YMF288 mode (192-cycle busy: compat)
        chip.run(BUSY_KEY_ON_CYCLES);
        reg(&mut chip, A, 0x28, 0x00); // 192 cycles
        reg(&mut chip, A, 0x30, 0x00); // 15 cycles: must not shorten it
        chip.run(BUSY_KEY_ON_CYCLES - 1);
        assert_ne!(chip.status() & STATUS_BUSY, 0);
        assert_eq!(chip.fm_channel_hz(6), 0.0);
        assert_eq!(chip.ssg_tone_hz(3), 0.0);
    }

    /// Device ID: `$01` in compatible mode, `$02` in YMF288 mode [YMF288
    /// data sheet p.2-123].
    #[test]
    fn device_id_by_mode() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        assert_eq!(chip.device_id(), DEVICE_ID_COMPATIBLE);
        reg(&mut chip, A, 0x20, 0x02);
        assert_eq!(chip.device_id(), DEVICE_ID_YMF288);
    }

    /// The two banks keep separate registers and address latches
    /// [EPSM audio wiki page; YMF288 data sheet p.2-116].
    #[test]
    fn banks_and_address_latches_are_independent() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        chip.write(A, false, 0x40);
        chip.write(B, false, 0x41);
        chip.write(A, true, 0x11);
        chip.write(B, true, 0x22);
        assert_eq!(chip.register(Bank::A, 0x40), 0x11);
        assert_eq!(chip.register(Bank::B, 0x41), 0x22);
        assert_eq!(chip.register(Bank::A, 0x41), 0x00);
        assert_eq!(chip.register(Bank::B, 0x40), 0x00);
    }

    /// Reset state: `$29` = `$03` (SCH = 0, IRQ enables = 1) [YM2608
    /// manual]; `$B4-$B6` = `$C0` in both banks (this model's choice).
    #[test]
    fn reset_values() {
        let chip = Ymf288::new(EPSM_CLOCK_HZ);
        assert_eq!(chip.register(Bank::A, 0x29), 0x03);
        for bank in [Bank::A, Bank::B] {
            for index in 0xB4..=0xB6 {
                assert_eq!(chip.register(bank, index), 0xC0);
            }
        }
        assert_eq!(chip.clock_hz(), EPSM_CLOCK_HZ);
    }

    /// SSG tone: `f_M / (64 * Tp)` for Tp 8-4095 and 0 Hz for Tp 0-7, at
    /// both clocks [YMF288 data sheet p.2-124].
    #[test]
    fn ssg_tone_formula() {
        for clock in [EPSM_CLOCK_HZ, DATASHEET_CLOCK_HZ] {
            let mut chip = Ymf288::new(clock);
            for (tp, coarse, fine) in [(8_u32, 0_u8, 8_u8), (0x1C3, 1, 0xC3), (4095, 0x0F, 0xFF)] {
                reg(&mut chip, A, 0x00, fine);
                reg(&mut chip, A, 0x01, coarse);
                let want = f64::from(clock) / (64.0 * f64::from(tp));
                assert!(close(chip.ssg_tone_hz(0), want, 1e-9), "Tp={tp}");
            }
            for tp in 0..8 {
                reg(&mut chip, A, 0x02, tp);
                reg(&mut chip, A, 0x03, 0);
                assert_eq!(chip.ssg_tone_hz(1), 0.0, "Tp={tp} is DC");
            }
        }
        // At 8 MHz, Tp = 8 is 15625 Hz.
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x04, 8);
        assert!(close(chip.ssg_tone_hz(2), 15_625.0, 1e-9));
    }

    /// SSG noise `f_M / (64 * NP)` and envelope `f_M / (1024 * EP)` [YM2608
    /// manual sections 3-2 and 3-5].
    #[test]
    fn ssg_noise_and_envelope_formulas() {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, A, 0x06, 31);
        assert!(close(
            chip.ssg_noise_hz(),
            8_000_000.0 / (64.0 * 31.0),
            1e-9
        ));
        reg(&mut chip, A, 0x0B, 0x34);
        reg(&mut chip, A, 0x0C, 0x12);
        assert!(close(
            chip.ssg_envelope_hz(),
            8_000_000.0 / (1024.0 * 4660.0),
            1e-9
        ));
    }

    /// The documented tables, pinned [YM2608 manual sections 2-3-2, 2-6].
    #[test]
    fn documented_tables() {
        assert_eq!(LFO_HZ, [3.98, 5.56, 6.02, 6.37, 6.88, 9.63, 48.1, 72.2]);
        assert_eq!(AMS_DB, [0.0, 1.4, 5.9, 11.8]);
        assert_eq!(PMS_CENTS, [0.0, 3.4, 6.7, 10.0, 14.0, 20.0, 40.0, 80.0]);
        assert_eq!(FEEDBACK_PI_SIXTEENTHS, [0, 1, 2, 4, 8, 16, 32, 64]);
    }
}
