//! The YMF288's SSG unit (v3.7.5, deliverable D2): three square waves, one
//! noise generator and one envelope generator.
//!
//! # Sources
//!
//! Registers, frequencies, the mixing level and the DC output for tone periods
//! 0-7 come from Yamaha's documents. What those leave out, the noise shift
//! register, the 1.5 dB level step, the treatment of period 0 and the
//! envelope's phases, follows the nesdev wiki's Sunsoft 5B audio page, the
//! reference the wiki's EPSM page names for the SSG's internal operation.
//! `docs/epsm.md` ("SSG unit") cites each.
//!
//! # Output
//!
//! The YMF288 has no separate SSG converter: the SSG is added digitally to FM
//! at the same 55.5 kHz rate. How it gets from its faster generators to that
//! rate is not stated. This model averages each output sample over its 144
//! master cycles, which keeps high tones from folding back as false low ones.

use super::Ymf288StateError;
use super::state::Codec;

/// Every generator is clocked from the master clock divided by 32: a tone flips
/// every `Tp` of these, an envelope step lasts `EP` and a noise bit `2 * NP`.
const TICK_CYCLES: u32 = 32;

/// The SSG is worked out in units of 16 master cycles, the largest step that
/// divides both [`TICK_CYCLES`] and one output sample.
const UNIT_CYCLES: u32 = TICK_CYCLES / 2;
const UNITS_PER_SAMPLE: i32 = (super::SAMPLE_CYCLES / UNIT_CYCLES).cast_signed();

/// Output for each 5-bit level of a channel held high, 1.5 dB apart; levels 0
/// and 1 are silent. A square wave swings between 0 and this, so its amplitude
/// is half of it: 1021 at the top, a quarter of one FM slot at TL 0 (4084)
/// [YMF288 data sheet p.2-123].
#[rustfmt::skip]
const LEVEL: [i32; 32] = [
    0, 0, 14, 16, 19, 23, 27, 32,
    38, 46, 54, 65, 77, 91, 108, 129,
    153, 182, 216, 257, 306, 363, 432, 513,
    610, 725, 861, 1023, 1216, 1446, 1718, 2042,
];

#[derive(Clone, Copy, Debug)]
struct Tone {
    counter: u16,
    high: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Ssg {
    tones: [Tone; 3],
    noise_counter: u8,
    /// 17 bits; never zero.
    noise_shift: u32,
    envelope_counter: u32,
    /// Steps since `$0D` was written, 0-31 within a ramp.
    envelope_step: u8,
    /// Ramps finished since `$0D` was written, kept to "none", odd or even.
    envelope_ramp: u8,
    /// Which half of a tick comes next.
    half_tick: bool,
    /// Each channel's levels over the latest sample's units of time, before
    /// they are averaged. Saved in parts, not as a total, so that what is heard
    /// with voices muted can be rebuilt exactly after a load (run-ahead loads a
    /// state every frame).
    parts: [i32; 3],
}

impl Ssg {
    pub(super) const fn new() -> Self {
        Self {
            tones: [Tone {
                counter: 0,
                high: false,
            }; 3],
            noise_counter: 0,
            noise_shift: 1,
            envelope_counter: 0,
            envelope_step: 0,
            envelope_ramp: 0,
            half_tick: false,
            parts: [0; 3],
        }
    }

    pub(super) const fn output(&self) -> i32 {
        self.audible(0)
    }

    /// [`Self::output`] without the channels whose bits are set in `muted`.
    pub(super) const fn audible(&self, muted: u8) -> i32 {
        let (mut heard, mut channel) = (0, 0);
        while channel < 3 {
            if muted >> channel & 1 == 0 {
                heard += self.parts[channel];
            }
            channel += 1;
        }
        heard / UNITS_PER_SAMPLE
    }

    /// Save or load; see the `state` module.
    pub(super) fn visit(&mut self, c: &mut impl Codec) -> Result<(), Ymf288StateError> {
        for tone in &mut self.tones {
            c.u16("SSG tone counter", &mut tone.counter, 0x0FFF)?;
            c.flag("SSG tone level", &mut tone.high)?;
        }
        c.u8("SSG noise counter", &mut self.noise_counter, 2 * 0x1F)?;
        c.u32("SSG noise register", &mut self.noise_shift, 0x1_FFFF)?;
        // From zero the register would never leave zero.
        c.check("SSG noise register", self.noise_shift != 0)?;
        c.u32("SSG envelope counter", &mut self.envelope_counter, 0xFFFF)?;
        c.u8("SSG envelope step", &mut self.envelope_step, 31)?;
        c.u8("SSG envelope ramp", &mut self.envelope_ramp, 2)?;
        c.flag("SSG clock phase", &mut self.half_tick)?;
        for part in &mut self.parts {
            let most = UNITS_PER_SAMPLE.unsigned_abs() * LEVEL[31].unsigned_abs();
            c.i32("SSG output", part, most)?;
            c.check("SSG output", *part >= 0)?;
        }
        Ok(())
    }

    /// Writing `$0D`, even with the same value, restarts the envelope.
    pub(super) const fn restart_envelope(&mut self) {
        self.envelope_counter = 0;
        self.envelope_step = 0;
        self.envelope_ramp = 0;
    }

    /// Make the next output sample from bank A's registers.
    pub(super) fn clock(&mut self, registers: &[u8; 256]) {
        let mut parts = [0; 3];
        for _ in 0..UNITS_PER_SAMPLE {
            if self.half_tick {
                self.tick(registers);
            }
            self.half_tick = !self.half_tick;
            for (part, level) in parts.iter_mut().zip(self.levels(registers)) {
                *part += level;
            }
        }
        self.parts = parts;
    }

    fn tone_period(registers: &[u8; 256], channel: usize) -> u16 {
        u16::from(registers[channel * 2 + 1] & 0x0F) << 8 | u16::from(registers[channel * 2])
    }

    /// One [`TICK_CYCLES`] step of every generator. A counter that has reached
    /// its period starts over, so shortening a period can act at once; a period
    /// of 0 works as 1.
    fn tick(&mut self, registers: &[u8; 256]) {
        for (channel, tone) in self.tones.iter_mut().enumerate() {
            tone.counter += 1;
            if tone.counter >= Self::tone_period(registers, channel) {
                tone.counter = 0;
                tone.high = !tone.high;
            }
        }
        // The noise period is in double ticks.
        self.noise_counter += 1;
        if self.noise_counter >= (registers[0x06] & 0x1F).max(1) * 2 {
            self.noise_counter = 0;
            let bit = (self.noise_shift ^ self.noise_shift >> 3) & 1;
            self.noise_shift = self.noise_shift >> 1 | bit << 16;
        }
        self.envelope_counter += 1;
        let period = u32::from(registers[0x0C]) << 8 | u32::from(registers[0x0B]);
        if self.envelope_counter >= period.max(1) {
            self.envelope_counter = 0;
            self.envelope_step += 1;
            if self.envelope_step == 32 {
                self.envelope_step = 0;
                self.envelope_ramp = if self.envelope_ramp == 1 { 2 } else { 1 };
            }
        }
    }

    /// The envelope's 5-bit level for shape `$0D`.
    const fn envelope_level(&self, shape: u8) -> u8 {
        let (continues, attack) = (shape & 8 != 0, shape & 4 != 0);
        let (alternate, hold) = (shape & 2 != 0, shape & 1 != 0);
        let rising = if self.envelope_ramp == 0 {
            attack
        } else if !continues {
            return 0;
        } else if hold {
            return if attack == alternate { 0 } else { 31 };
        } else {
            // Only the odd ramps of an alternating shape run backwards.
            attack != (alternate && self.envelope_ramp == 1)
        };
        if rising {
            self.envelope_step
        } else {
            31 - self.envelope_step
        }
    }

    /// Each channel's level this unit of time.
    fn levels(&self, registers: &[u8; 256]) -> [i32; 3] {
        let disabled = registers[0x07];
        let noise = self.noise_shift & 1 != 0;
        let envelope = self.envelope_level(registers[0x0D]);
        let mut levels = [0; 3];
        for ((channel, tone), out) in self.tones.iter().enumerate().zip(&mut levels) {
            let volume = registers[0x08 + channel];
            let level = match (volume & 0x10 != 0, volume & 0x0F) {
                (true, _) => envelope,
                (false, 0) => 0,
                (false, fixed) => fixed * 2 + 1,
            };
            let level = LEVEL[usize::from(level)];
            let tone_off = disabled >> channel & 1 != 0;
            let noise_off = disabled >> (channel + 3) & 1 != 0;
            if !noise_off && !noise {
                continue;
            }
            if tone_off {
                *out = level;
            } else if Self::tone_period(registers, channel) < 8 {
                // The YMF288 sends a steady level instead of these tones, half
                // of what it sends with tone and noise both off [data sheet
                // p.2-124].
                *out = level / 2;
            } else if tone.high {
                *out = level;
            }
        }
        levels
    }
}

#[cfg(test)]
mod tests {
    //! Expected values come from the documents' formulas, not from the code.

    use super::super::{Bank, EPSM_CLOCK_HZ, SAMPLE_CYCLES, Ymf288};
    use super::LEVEL;
    use alloc::vec::Vec;

    fn chip(writes: &[(u8, u8)]) -> Ymf288 {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, 0x07, 0x3F);
        for &(r, v) in writes {
            reg(&mut chip, r, v);
        }
        chip
    }

    fn reg(chip: &mut Ymf288, r: u8, v: u8) {
        chip.write(false, false, r);
        chip.write(false, true, v);
    }

    fn samples(chip: &mut Ymf288, n: usize) -> Vec<i32> {
        (0..n)
            .map(|_| {
                chip.run(SAMPLE_CYCLES);
                chip.ssg_output()
            })
            .collect()
    }

    /// Rising edges through the middle of the range.
    fn edges(s: &[i32], middle: i32) -> u32 {
        s.windows(2)
            .map(|w| u32::from(w[0] < middle && w[1] >= middle))
            .sum()
    }

    /// Tone frequency is `f_M / (64 Tp)` [YMF288 data sheet p.2-124].
    #[test]
    fn tone_frequency() {
        for tp in [8_u16, 45, 284, 1000, 4095] {
            let [fine, coarse] = tp.to_le_bytes();
            let mut c = chip(&[(0x00, fine), (0x01, coarse), (0x08, 0x0F), (0x07, 0x3E)]);
            // Two seconds.
            let n = (2 * EPSM_CLOCK_HZ / SAMPLE_CYCLES) as usize;
            let got = f64::from(edges(&samples(&mut c, n), LEVEL[31] / 2)) / 2.0;
            let want = f64::from(EPSM_CLOCK_HZ) / 64.0 / f64::from(tp);
            assert!((got - want).abs() <= 1.0, "Tp {tp}: {got} Hz, want {want}");
        }
    }

    /// Periods 0-7 send a steady half of the level that tone and noise off
    /// send [YMF288 data sheet p.2-124].
    #[test]
    fn shortest_tone_periods_are_a_steady_level() {
        for tp in 0..8 {
            let mut c = chip(&[(0x00, tp), (0x08, 0x0F), (0x07, 0x3E)]);
            assert!(
                samples(&mut c, 100).iter().all(|&s| s == LEVEL[31] / 2),
                "Tp {tp}"
            );
            reg(&mut c, 0x07, 0x3F);
            assert!(
                samples(&mut c, 100).iter().all(|&s| s == LEVEL[31]),
                "Tp {tp}, off"
            );
        }
    }

    /// A square wave's amplitude at level 15 is a quarter of one FM slot's at
    /// TL 0 [YMF288 data sheet p.2-123], and one level is 3 dB [5B].
    #[test]
    fn levels() {
        let mut fm = Ymf288::new(EPSM_CLOCK_HZ);
        for (r, v) in [
            (0x40, 127),
            (0x48, 127),
            (0x44, 127),
            (0x4C, 0),
            (0x3C, 1),
            (0x5C, 31),
            (0x8C, 0x0F),
            (0xB0, 7),
            (0xA4, 0x22),
            (0xA0, 0x69),
            (0x28, 0xF0),
        ] {
            reg(&mut fm, r, v);
        }
        let slot = (0..2000)
            .map(|_| {
                fm.run(SAMPLE_CYCLES);
                fm.fm_output()[0]
            })
            .max()
            .unwrap();
        assert!(
            (LEVEL[31] / 2 - slot / 4).abs() <= 1,
            "{} and {slot}",
            LEVEL[31]
        );
        // Each level is the whole number nearest to 1.5 dB steps down from the top.
        let mut ideal = f64::from(LEVEL[31]);
        for n in (2..32).rev() {
            assert!(
                (f64::from(LEVEL[n]) - ideal).abs() <= 0.5,
                "level {n}: {ideal}"
            );
            ideal /= libm::pow(10.0, 1.5 / 20.0);
        }
        assert_eq!((LEVEL[0], LEVEL[1]), (0, 0));
        for volume in 0..16_u8 {
            let mut c = chip(&[(0x08, volume)]);
            let want = if volume == 0 {
                0
            } else {
                LEVEL[usize::from(volume) * 2 + 1]
            };
            assert_eq!(samples(&mut c, 2)[1], want, "volume {volume}");
        }
    }

    /// A new noise bit every `64 NP` cycles from a 17-bit register with taps 16
    /// and 13, which repeats after 2^17 - 1 bits [5B].
    #[test]
    fn noise() {
        // NP = 9 makes one bit exactly four output samples long.
        let mut c = chip(&[(0x06, 9), (0x08, 0x0F), (0x07, 0x37)]);
        let s = samples(&mut c, 4 * 3000 + 8);
        // The change falls inside one sample in four; the other three hold the
        // bit, so every fourth sample reads it.
        let bits: Vec<u8> = s
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| {
                assert!(b[0] == 0 || b[0] == LEVEL[31], "a bit lasts four samples");
                assert!(b[1] == b[0] && b[2] == b[0], "a bit lasts four samples");
                u8::from(b[0] != 0)
            })
            .collect();
        // The recurrence the taps give: each bit is the XOR of those 17 and 14
        // before it.
        for n in 17..bits.len() {
            assert_eq!(bits[n], bits[n - 17] ^ bits[n - 14], "bit {n}");
        }
        let ones: usize = bits.iter().map(|&b| usize::from(b)).sum();
        assert!(
            (1300..1700).contains(&ones),
            "{ones} ones in {}",
            bits.len()
        );
    }

    /// The same register, all the way round: 131,071 bits, and zero never.
    #[test]
    fn noise_comes_round_after_every_state() {
        let mut ssg = super::Ssg::new();
        let registers = [0; 256];
        let start = ssg.noise_shift;
        let mut bits = 0;
        loop {
            // Period 0 works as 1, which is two ticks to the bit.
            ssg.tick(&registers);
            ssg.tick(&registers);
            bits += 1;
            assert_ne!(ssg.noise_shift, 0);
            if ssg.noise_shift == start || bits > 1 << 17 {
                break;
            }
        }
        assert_eq!(bits, (1 << 17) - 1);
    }

    /// Noise and envelope periods of 0 work as 1 [5B], and 1 is not 2.
    #[test]
    fn period_zero_works_as_one() {
        let noise = |np: u8| {
            let mut c = chip(&[(0x06, np), (0x08, 0x0F), (0x07, 0x37)]);
            samples(&mut c, 500)
        };
        assert_eq!(noise(0), noise(1));
        assert_ne!(noise(1), noise(2));
        let envelope = |ep: u8| {
            let mut c = chip(&[(0x0B, ep), (0x08, 0x10), (0x0D, 0x0E)]);
            samples(&mut c, 500)
        };
        assert_eq!(envelope(0), envelope(1));
        assert_ne!(envelope(1), envelope(2));
    }

    /// Both envelope period bytes count: a ramp lasts `1024 EP` cycles [YM2608
    /// manual].
    #[test]
    fn envelope_period_is_sixteen_bits() {
        for ep in [0x0100_u16, 0x0A35, 0x8001] {
            let [fine, coarse] = ep.to_le_bytes();
            let mut c = chip(&[(0x0B, fine), (0x0C, coarse), (0x08, 0x10), (0x0D, 0x0D)]);
            let want = 31 * 32 * u64::from(ep) / u64::from(SAMPLE_CYCLES);
            let mut n = 0;
            while c.ssg_output() != LEVEL[31] {
                c.run(SAMPLE_CYCLES);
                n += 1;
                assert!(n < 2 * want + 10, "EP {ep:#06X}: never reaches the top");
            }
            assert!(
                n.abs_diff(want) <= 2,
                "EP {ep:#06X}: {n} samples, want {want}"
            );
        }
    }

    /// Shortening a period below the count already reached flips the tone at once
    /// [5B].
    #[test]
    fn a_shortened_period_acts_at_once() {
        let mut c = chip(&[(0x00, 0xFF), (0x01, 0x0F), (0x08, 0x0F), (0x07, 0x3E)]);
        // Half of the 4095 ticks of 32 cycles; the tone is still low.
        c.run(2000 * 32);
        assert_eq!(c.ssg_output(), 0);
        reg(&mut c, 0x01, 0x01);
        assert_eq!(samples(&mut c, 3)[2], LEVEL[31]);
    }

    /// Tone periods 0-7 send their steady half level only while the noise, if
    /// enabled, is high.
    #[test]
    fn noise_gates_the_steady_level() {
        let mut c = chip(&[(0x00, 3), (0x06, 31), (0x08, 0x0F), (0x07, 0x36)]);
        // Long enough for the noise, which starts with few ones, to even out.
        let s = samples(&mut c, 30_000);
        let (off, half) = (
            s.iter().filter(|&&x| x == 0).count(),
            s.iter().filter(|&&x| x == LEVEL[31] / 2).count(),
        );
        assert!(
            off > 900 && half > 900,
            "{off} silent, {half} at half level"
        );
        assert!(s.iter().all(|&x| x <= LEVEL[31] / 2));
    }

    /// With both enabled a channel sounds only where tone and noise are high.
    #[test]
    fn tone_and_noise_together_are_an_and() {
        let set = [(0x00, 200), (0x06, 20), (0x08, 0x0F)];
        let with = |mixer: u8| {
            let mut c = chip(&set);
            reg(&mut c, 0x07, mixer);
            samples(&mut c, 3000)
        };
        let (tone, noise, both) = (with(0x3E), with(0x37), with(0x36));
        for i in 0..both.len() {
            // Only where neither changes inside the sample.
            if [0, LEVEL[31]].contains(&tone[i]) && [0, LEVEL[31]].contains(&noise[i]) {
                assert_eq!(both[i], tone[i].min(noise[i]), "sample {i}");
            }
        }
    }

    /// The ten shapes [YM2608 manual; 5B], read at each step of three ramps.
    #[test]
    fn envelope_shapes() {
        let down: Vec<usize> = (0..32).rev().collect();
        let up: Vec<usize> = (0..32).collect();
        let flat = |v: usize| [v; 32].to_vec();
        for shape in 0..16_u8 {
            let ramps = match shape {
                0..=3 | 9 => [down.clone(), flat(0), flat(0)],
                4..=7 | 15 => [up.clone(), flat(0), flat(0)],
                8 => [down.clone(), down.clone(), down.clone()],
                10 => [down.clone(), up.clone(), down.clone()],
                11 => [down.clone(), flat(31), flat(31)],
                12 => [up.clone(), up.clone(), up.clone()],
                13 => [up.clone(), flat(31), flat(31)],
                _ => [up.clone(), down.clone(), up.clone()],
            };
            // EP = 45 makes one step ten samples: f_M / (1024 EP) per ramp.
            let mut c = chip(&[(0x0B, 45), (0x0C, 0), (0x08, 0x10), (0x0D, shape)]);
            let s = samples(&mut c, 960);
            for (step, &level) in ramps.iter().flatten().enumerate() {
                assert_eq!(
                    s[step * 10 + 5],
                    LEVEL[level],
                    "shape {shape:X} step {step}"
                );
            }
            // Writing $0D again starts over, even with the same shape, from the
            // middle of a ramp and of a step.
            samples(&mut c, 55);
            reg(&mut c, 0x0D, shape);
            assert_eq!(
                samples(&mut c, 6)[5],
                LEVEL[ramps[0][0]],
                "shape {shape:X} restarted"
            );
        }
    }

    /// Each channel has its own registers, and the three are added.
    #[test]
    fn channels_are_separate_and_summed() {
        let one = |channel: u8| {
            let mut c = chip(&[
                (channel * 2, 30 + 40 * channel),
                (0x08 + channel, 9 + channel),
            ]);
            reg(&mut c, 0x07, 0x3F & !(1 << channel));
            samples(&mut c, 2000)
        };
        let parts = [one(0), one(1), one(2)];
        let mut c = chip(&[
            (0, 30),
            (2, 70),
            (4, 110),
            (8, 9),
            (9, 10),
            (10, 11),
            (7, 0x38),
        ]);
        for (i, all) in samples(&mut c, 2000).into_iter().enumerate() {
            let sum: i32 = parts.iter().map(|p| p[i]).sum();
            // Three roundings down against one.
            assert!((all - sum).abs() <= 2, "sample {i}: {all} and {sum}");
        }
    }

    /// Registers stay readable and the FM unit is not disturbed.
    #[test]
    fn registers_are_kept() {
        let mut c = chip(&[(0x0D, 0x0A), (0x00, 0x55)]);
        samples(&mut c, 10);
        assert_eq!(c.register(Bank::A, 0x0D), 0x0A);
        assert_eq!(c.register(Bank::A, 0x00), 0x55);
        assert_eq!(c.fm_output(), [0, 0]);
    }
}
