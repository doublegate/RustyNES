//! The YMF288's FM unit (v3.7.5, deliverable D1): six channels of four
//! operators, their envelopes, the LFO and channel 3's special mode.
//!
//! # Sources
//!
//! Yamaha's YM2608 manual documents the registers, the pitch formula, the
//! algorithms, the rates' arithmetic, the levels in dB and the LFO's speeds
//! and depths. It does not give the waveform tables, the bit widths, the
//! envelope's step patterns or the order of events inside a sample (open
//! question 12 in `docs/epsm.md`). Those were **measured on a black-box
//! emulator** (MAME 0.289, the released binary, fed register scripts written
//! for this project; hypotheses written down before each run), never read
//! from source. They are facts about that emulator, not proof about the chip,
//! so FM output is BestEffort. `docs/epsm.md` lists which is which.
//!
//! Where the two disagree the manual wins: the LFO steps every 109 samples at
//! the slowest speed as the manual's 3.98 Hz requires, not every 108, and one
//! sample later at the other seven speeds too; and FM4-FM6
//! cannot be keyed while `$29` D7 is clear, where the emulator only mutes them.
//!
//! # Order of events
//!
//! [`Fm::clock`] makes one output sample every 144 master cycles. It first
//! finishes the previous sample (SSG-type envelope turnover, then the phase
//! step, then the envelope step), then computes the new one. Register writes
//! arrive between samples, so a key-on still lets the old note's sample out
//! and is heard one sample later.

use super::Ymf288StateError;
use super::state::Codec;

/// Attenuation at which an operator is silent, in envelope units of 0.09375 dB.
const MAX_ATTENUATION: u16 = 0x3FF;
/// The largest output of [`operator`]: the table's 1023 and its implicit 1024,
/// shifted left by two, less the sine table's own last step.
const LOUDEST_OPERATOR: u32 = 8168;
/// The SSG-type envelope turns over at this attenuation.
const SSG_TURNOVER: u16 = 0x200;

/// `-log2(sin(x))` over a quarter wave, in 1/256 octave:
/// `round(-256 * log2(sin((2i + 1) * pi / 1024)))`.
#[rustfmt::skip]
const LOG_SINE: [u16; 256] = [
    2137, 1731, 1543, 1419, 1326, 1252, 1190, 1137, 1091, 1050, 1013, 979, 949, 920, 894, 869, 846,
    825, 804, 785, 767, 749, 732, 717, 701, 687, 672, 659, 646, 633, 621, 609, 598, 587, 576, 566,
    556, 546, 536, 527, 518, 509, 501, 492, 484, 476, 468, 461, 453, 446, 439, 432, 425, 418, 411,
    405, 399, 392, 386, 380, 375, 369, 363, 358, 352, 347, 341, 336, 331, 326, 321, 316, 311, 307,
    302, 297, 293, 289, 284, 280, 276, 271, 267, 263, 259, 255, 251, 248, 244, 240, 236, 233, 229,
    226, 222, 219, 215, 212, 209, 205, 202, 199, 196, 193, 190, 187, 184, 181, 178, 175, 172, 169,
    167, 164, 161, 159, 156, 153, 151, 148, 146, 143, 141, 138, 136, 134, 131, 129, 127, 125, 122,
    120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96, 94, 92, 91, 89, 87, 85, 83, 82,
    80, 78, 77, 75, 74, 72, 70, 69, 67, 66, 64, 63, 62, 60, 59, 57, 56, 55, 53, 52, 51, 49, 48, 47,
    46, 45, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 23,
    22, 21, 20, 20, 19, 18, 17, 17, 16, 15, 15, 14, 13, 13, 12, 12, 11, 10, 10, 9, 9, 8, 8, 7, 7, 7,
    6, 6, 5, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// The fraction of `2^x` over one octave: `round(1024 * (2^(i/256) - 1))`.
#[rustfmt::skip]
const EXPONENT: [u16; 256] = [
    0, 3, 6, 8, 11, 14, 17, 20, 22, 25, 28, 31, 34, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69,
    72, 75, 78, 81, 84, 87, 90, 93, 96, 99, 102, 105, 108, 111, 114, 117, 120, 123, 126, 130, 133,
    136, 139, 142, 145, 148, 152, 155, 158, 161, 164, 168, 171, 174, 177, 181, 184, 187, 190, 194,
    197, 200, 204, 207, 210, 214, 217, 220, 224, 227, 231, 234, 237, 241, 244, 248, 251, 255, 258,
    262, 265, 268, 272, 276, 279, 283, 286, 290, 293, 297, 300, 304, 308, 311, 315, 318, 322, 326,
    329, 333, 337, 340, 344, 348, 352, 355, 359, 363, 367, 370, 374, 378, 382, 385, 389, 393, 397,
    401, 405, 409, 412, 416, 420, 424, 428, 432, 436, 440, 444, 448, 452, 456, 460, 464, 468, 472,
    476, 480, 484, 488, 492, 496, 501, 505, 509, 513, 517, 521, 526, 530, 534, 538, 542, 547, 551,
    555, 560, 564, 568, 572, 577, 581, 585, 590, 594, 599, 603, 607, 612, 616, 621, 625, 630, 634,
    639, 643, 648, 652, 657, 661, 666, 670, 675, 680, 684, 689, 693, 698, 703, 708, 712, 717, 722,
    726, 731, 736, 741, 745, 750, 755, 760, 765, 770, 774, 779, 784, 789, 794, 799, 804, 809, 814,
    819, 824, 829, 834, 839, 844, 849, 854, 859, 864, 869, 874, 880, 885, 890, 895, 900, 906, 911,
    916, 921, 927, 932, 937, 942, 948, 953, 959, 964, 969, 975, 980, 986, 991, 996, 1002, 1007,
    1013, 1018,
];

/// Detune in phase steps per sample, by FD - 1 and key code. At 7.9872 MHz
/// these give the manual's printed Hz table exactly.
#[rustfmt::skip]
const DETUNE: [[u8; 32]; 3] = [
    [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 8, 8],
    [1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 16, 16, 16],
    [2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 20, 22, 22, 22, 22],
];

/// Samples per LFO counter step for `$22` FREQ 0-7: `f_M / 144 / 128 / Hz` for
/// the manual's eight frequencies.
const LFO_PERIOD: [u8; 8] = [109, 78, 72, 68, 63, 45, 9, 6];

/// Vibrato depth over a quarter cycle, in quarters of the F-number's top seven
/// bits, for PMS 1-7.
const VIBRATO: [[u8; 8]; 7] = [
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2, 3, 3],
    [0, 0, 1, 2, 2, 2, 3, 4],
    [0, 0, 2, 3, 4, 4, 5, 6],
    [0, 0, 2, 3, 4, 4, 5, 6],
    [0, 0, 2, 3, 4, 4, 5, 6],
];

/// Which of eight envelope steps move at rates below 48, by the rate's low two
/// bits; bit `n` is step `n`.
const SLOW_STEPS: [u8; 4] = [0b1010_1010, 0b1011_1010, 0b1110_1110, 0b1111_1110];
/// Which of four envelope steps are doubled at rates 48-59.
const FAST_DOUBLES: [u8; 4] = [0b0000, 0b1000, 0b1010, 0b1110];

/// Register offsets of S1, S2, S3 and S4 [YM2608 manual].
const SLOT_OFFSET: [usize; 4] = [0x0, 0x8, 0x4, 0xC];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    /// 20-bit phase; the top ten bits index the sine.
    phase: u32,
    /// Attenuation, 0 (loudest) to [`MAX_ATTENUATION`].
    envelope: u16,
    stage: Phase,
    keyed: bool,
    /// The SSG-type envelope is in its inverted half.
    inverted: bool,
}

impl Slot {
    const fn new() -> Self {
        Self {
            phase: 0,
            envelope: MAX_ATTENUATION,
            stage: Phase::Release,
            keyed: false,
            inverted: false,
        }
    }
}

/// What one operator's registers say this sample.
#[derive(Clone, Copy, Debug)]
struct Voice {
    step: u32,
    /// Effective rates for attack, decay, sustain and release.
    rates: [u8; 4],
    sustain_level: u16,
    total_level: u16,
    tremolo: bool,
    /// `$9x`: D3 enable, D2 attack, D1 alternate, D0 hold.
    ssg: u8,
}

#[derive(Clone, Debug)]
pub(super) struct Fm {
    slots: [[Slot; 4]; 6],
    /// S1's last two outputs, newest first, for its self-feedback.
    feedback: [[i32; 2]; 6],
    /// Counts 0-2; the envelopes step once every three samples.
    envelope_divider: u8,
    envelope_counter: u16,
    /// Samples into the current LFO step; `None` while `$22` D3 is off, so the
    /// sample that first sees it on starts the count and is not part of it.
    lfo_divider: Option<u8>,
    /// Seven bits: one tremolo cycle, and four per vibrato step.
    lfo_counter: u8,
    /// Each channel's part of the latest sample, left then right,
    /// after its panning (zero while the channel is off). Saved in parts, not as a
    /// total, so that what is heard with voices muted can be rebuilt exactly
    /// after a load (run-ahead loads a state every frame).
    parts: [[i32; 2]; 6],
    /// v3.8.2 — what the registers said when last read, and the vibrato step they were
    /// read at; `None` once a register was written. Not state: read again after a load.
    voices: [[Voice; 4]; 6],
    voices_at: Option<u8>,
    /// The vectors were recorded at the emulator's LFO speeds.
    #[cfg(test)]
    lfo_period: [u8; 8],
}

/// How far an envelope moves when the counter reads `counter`.
const fn envelope_step(rate: u8, counter: u16) -> u16 {
    if rate < 2 {
        return 0;
    }
    if rate >= 60 {
        return 8;
    }
    if rate >= 48 {
        let doubled = FAST_DOUBLES[(rate & 3) as usize] >> (counter & 3) & 1;
        return 1 << (rate / 4 - 12 + doubled);
    }
    let shift = 11 - rate / 4;
    if counter & ((1 << shift) - 1) != 0 {
        return 0;
    }
    // The slowest rates do not follow the low-two-bits rule.
    let pattern = match rate {
        2..=5 => 0,
        6 | 7 => 2,
        _ => rate & 3,
    };
    (SLOW_STEPS[pattern as usize] >> (counter >> shift & 7) & 1) as u16
}

/// One operator's 14-bit signed output for a 10-bit phase.
fn operator(phase: u32, attenuation: u16) -> i32 {
    let quarter = (phase & 0xFF) as usize;
    let index = if phase & 0x100 == 0 {
        quarter
    } else {
        255 - quarter
    };
    let level = LOG_SINE[index] + (attenuation << 2);
    let magnitude =
        (u32::from(EXPONENT[usize::from(!level & 0xFF)] | 0x400) << 2) >> (level >> 8).min(31);
    let magnitude = magnitude.cast_signed();
    if phase & 0x200 == 0 {
        magnitude
    } else {
        -magnitude
    }
}

/// The vibrato's change to the doubled F-number.
fn vibrato(fnumber: u32, depth: u8, step: u8) -> i32 {
    let Some(row) = usize::from(depth)
        .checked_sub(1)
        .and_then(|d| VIBRATO.get(d))
    else {
        return 0;
    };
    let quarter = if step & 8 == 0 {
        step & 7
    } else {
        7 - (step & 7)
    };
    let k = row[usize::from(quarter)];
    let top = fnumber >> 4;
    // Whole, half and quarter are cut separately, then scaled by depth.
    let mut delta = 0;
    if k & 4 != 0 {
        delta += top;
    }
    if k & 2 != 0 {
        delta += top >> 1;
    }
    if k & 1 != 0 {
        delta += top >> 2;
    }
    let delta = (delta
        >> match depth {
            7 => 0,
            6 => 1,
            _ => 2,
        })
    .cast_signed();
    if step & 16 == 0 { delta } else { -delta }
}

/// The key code: block, then two bits from the F-number's top four [YM2608
/// manual; `docs/epsm.md`, "Envelope"].
#[allow(clippy::cast_possible_truncation)] // a 3-bit block and two bits: below 32
const fn key_code(fnumber: u32, block: u32) -> u8 {
    let f11 = fnumber >> 10 & 1;
    let f10 = fnumber >> 9 & 1;
    let f9 = fnumber >> 8 & 1;
    let f8 = fnumber >> 7 & 1;
    let n3 = (f11 & (f10 | f9 | f8)) | ((f11 ^ 1) & f10 & f9 & f8);
    (block << 2 | f11 << 1 | n3) as u8
}

/// The register file as the FM unit reads it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Registers<'a> {
    pub(super) banks: &'a [[u8; 256]; 2],
    /// Latched frequency high bytes; see `Ymf288::latched_high`.
    pub(super) high: &'a [u8; 32],
}

impl Registers<'_> {
    /// F-number and block from the low byte at `low` and latch slot `high`.
    fn pitch(&self, bank: usize, low: usize, high: usize) -> (u32, u32) {
        let high = u32::from(self.high[high]);
        let fnumber = (high & 7) << 8 | u32::from(self.banks[bank][low]);
        (fnumber, high >> 3 & 7)
    }

    /// The pitch of operator `slot`. Channel 3's special mode (`$27` D6) gives
    /// S1 `$A9/$AD`, S2 `$AA/$AE` and S3 `$A8/$AC`; S4 keeps `$A2/$A6`
    /// [YM2608 manual].
    fn slot_pitch(&self, channel: usize, slot: usize) -> (u32, u32) {
        let (bank, within) = (channel / 3, channel % 3);
        if channel == 2 && self.banks[0][0x27] & 0x40 != 0 && slot < 3 {
            let offset = [1, 2, 0][slot];
            return self.pitch(0, 0xA8 + offset, 8 + offset);
        }
        self.pitch(bank, 0xA0 + within, bank * 16 + within)
    }

    fn voice(&self, channel: usize, slot: usize, vibrato_step: u8) -> Voice {
        let (bank, within) = (channel / 3, channel % 3);
        let bank_registers = &self.banks[bank];
        let at = |base: usize| bank_registers[base + SLOT_OFFSET[slot] + within];
        let (fnumber, block) = self.slot_pitch(channel, slot);
        let code = key_code(fnumber, block);

        // Pitch: the F-number doubled, so vibrato can move it by half steps.
        let depth = bank_registers[0xB4 + within] & 7;
        let bent = (fnumber * 2).wrapping_add_signed(vibrato(fnumber, depth, vibrato_step)) & 0xFFF;
        let mut step = (bent << block) >> 2;
        let detune = at(0x30) >> 4 & 7;
        if detune & 3 != 0 {
            let amount = u32::from(DETUNE[usize::from(detune & 3) - 1][usize::from(code)]);
            step = if detune & 4 == 0 {
                step.wrapping_add(amount)
            } else {
                step.wrapping_sub(amount)
            } & 0x1_FFFF;
        }
        let step = match u32::from(at(0x30) & 0x0F) {
            0 => step >> 1,
            multiple => step * multiple,
        };

        // Rates: 2R plus the key scale, 63 at most; R = 0 never moves.
        let scale = code >> (3 - (at(0x50) >> 6));
        let rate = |r: u8| {
            if r == 0 { 0 } else { (2 * r + scale).min(63) }
        };
        let sustain = u16::from(at(0x80) >> 4);
        Voice {
            step,
            rates: [
                rate(at(0x50) & 0x1F),
                rate(at(0x60) & 0x1F),
                rate(at(0x70) & 0x1F),
                rate(2 * (at(0x80) & 0x0F) + 1),
            ],
            // 3 dB a step, and 15 means 93 dB.
            sustain_level: if sustain == 15 { 0x3E0 } else { sustain << 5 },
            total_level: u16::from(at(0x40) & 0x7F) << 3,
            tremolo: at(0x60) & 0x80 != 0,
            ssg: at(0x90) & 0x0F,
        }
    }
}

impl Voice {
    /// Before the registers are read.
    const NONE: Self = Self {
        step: 0,
        rates: [0; 4],
        sustain_level: 0,
        total_level: 0,
        tremolo: false,
        ssg: 0,
    };

    const fn ssg_enabled(&self) -> bool {
        self.ssg & 8 != 0
    }

    const fn ssg_attack(&self) -> bool {
        self.ssg & 4 != 0
    }

    const fn ssg_alternate(&self) -> bool {
        self.ssg & 2 != 0
    }

    const fn ssg_hold(&self) -> bool {
        self.ssg & 1 != 0
    }
}

impl Slot {
    /// Whether the SSG-type envelope is being sent upside down.
    fn flipped(&self, voice: &Voice) -> bool {
        voice.ssg_enabled() && self.stage != Phase::Release && self.inverted != voice.ssg_attack()
    }

    /// The attenuation being sent, before total level and tremolo.
    fn heard(&self, voice: &Voice) -> u16 {
        if self.flipped(voice) {
            SSG_TURNOVER.wrapping_sub(self.envelope) & MAX_ATTENUATION
        } else {
            self.envelope
        }
    }

    fn key_on(&mut self, voice: &Voice) {
        self.phase = 0;
        self.stage = Phase::Attack;
        self.inverted = false;
        // The two fastest attacks are over at once.
        if voice.rates[0] >= 62 {
            self.envelope = 0;
        }
    }

    fn key_off(&mut self, voice: &Voice) {
        // The release carries on from the level being heard.
        self.envelope = self.heard(voice);
        self.stage = Phase::Release;
    }

    /// The SSG-type envelope at or past its turnover. Runs every sample.
    fn ssg_turnover(&mut self, voice: &Voice) {
        if !voice.ssg_enabled() || self.envelope < SSG_TURNOVER {
            return;
        }
        if self.stage == Phase::Release {
            self.envelope = MAX_ATTENUATION;
            return;
        }
        let attacking = self.stage == Phase::Attack;
        if voice.ssg_hold() {
            if voice.ssg_alternate() {
                self.inverted = true;
            }
            // Hold silence, or full level when inverted. A step may have jumped
            // past the turnover, which inverted would wrap round to silence.
            if !attacking {
                self.envelope = if self.flipped(voice) {
                    SSG_TURNOVER
                } else {
                    MAX_ATTENUATION
                };
            }
            return;
        }
        if voice.ssg_alternate() {
            self.inverted = !self.inverted;
        } else {
            self.phase = 0;
        }
        if !attacking {
            self.stage = Phase::Attack;
            if voice.rates[0] >= 62 {
                self.envelope = 0;
            }
        }
    }

    /// One step of the envelope clock.
    fn step_envelope(&mut self, voice: &Voice, counter: u16) {
        if self.stage == Phase::Decay && self.envelope >= voice.sustain_level {
            self.stage = Phase::Sustain;
        }
        let rate = match self.stage {
            Phase::Attack => voice.rates[0],
            Phase::Decay => voice.rates[1],
            Phase::Sustain => voice.rates[2],
            Phase::Release => voice.rates[3],
        };
        let step = envelope_step(rate, counter);
        if step == 0 {
            return;
        }
        if self.stage == Phase::Attack {
            // Exponential approach: each step removes a share of what is left,
            // rounded away from silence so that it reaches zero.
            // At most 1024 * 8, so 16 bits hold it.
            let share = ((self.envelope + 1) * step).div_ceil(16);
            self.envelope = self.envelope.saturating_sub(share);
        } else if !voice.ssg_enabled() {
            self.envelope = (self.envelope + step).min(MAX_ATTENUATION);
        } else if self.envelope < SSG_TURNOVER {
            self.envelope = (self.envelope + 4 * step).min(MAX_ATTENUATION);
        }
    }
}

impl Fm {
    pub(super) const fn new() -> Self {
        Self {
            slots: [[Slot::new(); 4]; 6],
            feedback: [[0; 2]; 6],
            envelope_divider: 0,
            envelope_counter: 0,
            lfo_divider: None,
            lfo_counter: 0,
            parts: [[0; 2]; 6],
            voices: [[Voice::NONE; 4]; 6],
            voices_at: None,
            #[cfg(test)]
            lfo_period: LFO_PERIOD,
        }
    }

    pub(super) const fn output(&self) -> [i32; 2] {
        self.audible(0)
    }

    /// Which of `channel`'s four operators are keyed on, S1 first.
    pub(super) fn keyed(&self, channel: usize) -> Option<[bool; 4]> {
        Some(self.slots.get(channel)?.map(|slot| slot.keyed))
    }

    /// [`Self::output`] without the voices whose bits are set in `muted`.
    pub(super) const fn audible(&self, muted: u8) -> [i32; 2] {
        let mut sum = [0; 2];
        let mut voice = 0;
        while voice < 6 {
            if muted >> voice & 1 == 0 {
                sum[0] += self.parts[voice][0];
                sum[1] += self.parts[voice][1];
            }
            voice += 1;
        }
        sum
    }

    /// A register was written: read them again for the next sample.
    pub(super) const fn registers_changed(&mut self) {
        self.voices_at = None;
    }

    /// Save or load; see the `state` module.
    pub(super) fn visit(&mut self, c: &mut impl Codec) -> Result<(), Ymf288StateError> {
        self.registers_changed(); // a load brings its own
        for slot in self.slots.iter_mut().flatten() {
            c.u32("FM phase", &mut slot.phase, 0xF_FFFF)?;
            c.u16("FM envelope", &mut slot.envelope, MAX_ATTENUATION)?;
            let mut stage = slot.stage as u8;
            c.u8("FM envelope stage", &mut stage, 3)?;
            slot.stage = match stage {
                0 => Phase::Attack,
                1 => Phase::Decay,
                2 => Phase::Sustain,
                _ => Phase::Release,
            };
            c.flag("FM key", &mut slot.keyed)?;
            c.flag("FM inversion", &mut slot.inverted)?;
        }
        for output in self.feedback.iter_mut().flatten() {
            // 13 bits and a sign.
            c.i32("FM feedback", output, 0x1FFF)?;
        }
        c.u8("FM envelope divider", &mut self.envelope_divider, 2)?;
        c.u16("FM envelope counter", &mut self.envelope_counter, 0x3FFF)?;
        // One byte: 0 while the LFO is off, else the count plus one.
        let longest = LFO_PERIOD[0];
        let mut divider = self.lfo_divider.map_or(0, |count| count + 1);
        c.u8("LFO divider", &mut divider, longest)?;
        self.lfo_divider = divider.checked_sub(1);
        c.u8("LFO counter", &mut self.lfo_counter, 0x7F)?;
        for side in self.parts.iter_mut().flatten() {
            // Four carriers, each halved before the sum.
            c.i32("FM output", side, 4 * (LOUDEST_OPERATOR / 2))?;
        }
        Ok(())
    }

    /// `$28`: bits 7-4 key S4-S1 and bits 2-0 name the channel (3 and 7 name
    /// none). Keying a slot that is already on does nothing. With `$29` D7 (SCH)
    /// clear, FM4-FM6 cannot be keyed on [YM2608 manual]; they can be keyed off.
    pub(super) fn key(&mut self, data: u8, registers: Registers<'_>) {
        let within = usize::from(data & 3);
        if within == 3 {
            return;
        }
        let channel = within + if data & 4 == 0 { 0 } else { 3 };
        let keyable = channel < 3 || registers.banks[0][0x29] & 0x80 != 0;
        for (index, slot) in self.slots[channel].iter_mut().enumerate() {
            let on = data >> (4 + index) & 1 != 0;
            if on != slot.keyed && (keyable || !on) {
                let voice = registers.voice(channel, index, 0);
                if on {
                    slot.key_on(&voice);
                } else {
                    slot.key_off(&voice);
                }
                slot.keyed = on;
            }
        }
    }

    /// Make the next output sample.
    pub(super) fn clock(&mut self, registers: Registers<'_>) {
        // `$22` D3 clear holds the LFO at its start, from this sample on.
        let control = registers.banks[0][0x22];
        let lfo_on = control & 8 != 0;
        if !lfo_on {
            self.lfo_divider = None;
            self.lfo_counter = 0;
        }
        let vibrato_step = self.lfo_counter >> 2;
        if self.voices_at != Some(vibrato_step) {
            self.voices_at = Some(vibrato_step);
            self.voices = core::array::from_fn(|channel| {
                core::array::from_fn(|slot| registers.voice(channel, slot, vibrato_step))
            });
        }
        let voices = self.voices;
        self.finish_sample(&voices);
        self.parts = self.mix(&voices, registers);
        if lfo_on {
            self.clock_lfo(control);
        }
    }

    /// Everything that happens between two samples.
    fn finish_sample(&mut self, voices: &[[Voice; 4]; 6]) {
        let envelope_clock = self.envelope_divider == 0;
        for (slot, voice) in self.slots.iter_mut().flatten().zip(voices.iter().flatten()) {
            slot.ssg_turnover(voice);
            slot.phase = (slot.phase + voice.step) & 0xF_FFFF;
            if slot.stage == Phase::Attack && slot.envelope == 0 {
                slot.stage = Phase::Decay;
            }
            if envelope_clock {
                slot.step_envelope(voice, self.envelope_counter);
            }
        }
        self.envelope_divider += 1;
        if self.envelope_divider == 3 {
            self.envelope_divider = 0;
            self.envelope_counter = self.envelope_counter.wrapping_add(1) & 0x3FFF;
        }
    }

    /// One sample of the running LFO; `$22` D2-D0 set its speed.
    fn clock_lfo(&mut self, control: u8) {
        #[cfg(test)]
        let periods = self.lfo_period;
        #[cfg(not(test))]
        let periods = LFO_PERIOD;
        let count = self.lfo_divider.map_or(0, |count| count + 1);
        if count >= periods[usize::from(control & 7)] {
            self.lfo_divider = Some(0);
            self.lfo_counter = (self.lfo_counter + 1) & 0x7F;
        } else {
            self.lfo_divider = Some(count);
        }
    }

    /// The tremolo's attenuation for AMS `depth`: a triangle from 11.8 dB to 0
    /// and back, cut to 5.9 or 1.4 dB.
    const fn tremolo(&self, depth: u8) -> u16 {
        let counter = self.lfo_counter as u16;
        let triangle = if counter < 64 {
            (63 - counter) * 2
        } else {
            (counter - 64) * 2
        };
        match depth {
            0 => 0,
            1 => triangle >> 3,
            2 => triangle >> 1,
            _ => triangle,
        }
    }

    fn mix(&mut self, voices: &[[Voice; 4]; 6], registers: Registers<'_>) -> [[i32; 2]; 6] {
        // `$29` D7 (SCH) enables FM4-FM6.
        let channels = if registers.banks[0][0x29] & 0x80 == 0 {
            3
        } else {
            6
        };
        let mut parts = [[0; 2]; 6];
        for (channel, row) in voices.iter().enumerate() {
            let (bank, within) = (channel / 3, channel % 3);
            let algorithm = registers.banks[bank][0xB0 + within];
            let routing = registers.banks[bank][0xB4 + within];
            let tremolo = self.tremolo(routing >> 4 & 3);
            let sample = self.channel(channel, row, algorithm, tremolo);
            if channel < channels {
                for (side, part) in parts[channel].iter_mut().enumerate() {
                    if routing & (0x80 >> side) != 0 {
                        *part = sample;
                    }
                }
            }
        }
        parts
    }

    /// One channel: S1 with its feedback, then the algorithm's wiring.
    fn channel(&mut self, channel: usize, row: &[Voice; 4], control: u8, tremolo: u16) -> i32 {
        let slots = &self.slots[channel];
        let play = |index: usize, modulation: i32| {
            let (slot, voice) = (&slots[index], &row[index]);
            let mut attenuation = slot.heard(voice) + voice.total_level;
            if voice.tremolo {
                attenuation += tremolo;
            }
            let phase = (slot.phase >> 10).wrapping_add_signed(modulation) & 0x3FF;
            operator(phase, attenuation.min(MAX_ATTENUATION))
        };
        let history = self.feedback[channel];
        let depth = control >> 3 & 7;
        let own = if depth == 0 {
            0
        } else {
            (history[0] + history[1]) >> (10 - depth)
        };
        let s1 = play(0, own);
        self.feedback[channel] = [s1, history[0]];
        // A modulator moves the phase by half its output.
        let by = |sum: i32| sum >> 1;
        // Carriers are halved one by one before they are added.
        let half = |x: i32| x >> 1;
        match control & 7 {
            0 => {
                let s2 = play(1, by(s1));
                let s3 = play(2, by(s2));
                half(play(3, by(s3)))
            }
            1 => {
                let s3 = play(2, by(s1 + play(1, 0)));
                half(play(3, by(s3)))
            }
            2 => {
                let s3 = play(2, by(play(1, 0)));
                half(play(3, by(s1 + s3)))
            }
            3 => half(play(3, by(play(1, by(s1)) + play(2, 0)))),
            4 => half(play(1, by(s1))) + half(play(3, by(play(2, 0)))),
            5 => half(play(1, by(s1))) + half(play(2, by(s1))) + half(play(3, by(s1))),
            6 => half(play(1, by(s1))) + half(play(2, 0)) + half(play(3, 0)),
            _ => half(s1) + half(play(1, 0)) + half(play(2, 0)) + half(play(3, 0)),
        }
    }
}

#[cfg(test)]
mod tests;
