//! Saving and loading the chip's state (v3.7.5, deliverable D7).
//!
//! Each unit describes its fields once, in a `visit` method that works in both
//! directions: a [`Writer`] appends the fields, a [`Reader`] fills them in. One
//! description cannot disagree with itself about order or width. Every field has
//! a fixed width, so a state's length never changes (libretro needs that).
//!
//! A state is untrusted input. Each field that the model uses as an index, a
//! shift or a counter names its largest valid value, and loading refuses more.

use alloc::vec::Vec;
use thiserror::Error;

/// Why a saved chip state was refused.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum Ymf288StateError {
    /// The data ends too soon.
    #[error("the state is too short")]
    Truncated,
    /// Data is left over after the last field.
    #[error("the state is too long")]
    TooLong,
    /// A field holds a value the chip cannot have.
    #[error("{0} is out of range")]
    OutOfRange(&'static str),
}

type Visited = Result<(), Ymf288StateError>;

/// One direction of travel through the state.
pub(super) trait Codec {
    fn bytes<const N: usize>(&mut self, value: &mut [u8; N]) -> Visited;

    /// Refuse an impossible value while loading. Saving never stops short: it
    /// would leave a state of the wrong length, so a bad value is only asserted.
    fn check(&self, name: &'static str, ok: bool) -> Visited;

    fn u8(&mut self, name: &'static str, value: &mut u8, max: u8) -> Visited {
        let mut b = [*value];
        self.bytes(&mut b)?;
        self.check(name, b[0] <= max)?;
        *value = b[0];
        Ok(())
    }

    fn flag(&mut self, name: &'static str, value: &mut bool) -> Visited {
        let mut b = u8::from(*value);
        self.u8(name, &mut b, 1)?;
        *value = b != 0;
        Ok(())
    }

    fn u16(&mut self, name: &'static str, value: &mut u16, max: u16) -> Visited {
        let mut b = value.to_le_bytes();
        self.bytes(&mut b)?;
        let read = u16::from_le_bytes(b);
        self.check(name, read <= max)?;
        *value = read;
        Ok(())
    }

    fn u32(&mut self, name: &'static str, value: &mut u32, max: u32) -> Visited {
        let mut b = value.to_le_bytes();
        self.bytes(&mut b)?;
        let read = u32::from_le_bytes(b);
        self.check(name, read <= max)?;
        *value = read;
        Ok(())
    }

    fn u64(&mut self, name: &'static str, value: &mut u64, max: u64) -> Visited {
        let mut b = value.to_le_bytes();
        self.bytes(&mut b)?;
        let read = u64::from_le_bytes(b);
        self.check(name, read <= max)?;
        *value = read;
        Ok(())
    }

    /// A signed value no further than `limit` from zero.
    fn i32(&mut self, name: &'static str, value: &mut i32, limit: u32) -> Visited {
        let mut b = value.to_le_bytes();
        self.bytes(&mut b)?;
        let read = i32::from_le_bytes(b);
        self.check(name, read.unsigned_abs() <= limit)?;
        *value = read;
        Ok(())
    }
}

/// Saves: appends every field and changes none.
pub(super) struct Writer(pub(super) Vec<u8>);

impl Codec for Writer {
    fn bytes<const N: usize>(&mut self, value: &mut [u8; N]) -> Visited {
        self.0.extend_from_slice(value);
        Ok(())
    }

    fn check(&self, name: &'static str, ok: bool) -> Visited {
        debug_assert!(ok, "saving: {name} is out of range");
        Ok(())
    }
}

/// Loads: takes every field from the front of the data.
pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl Codec for Reader<'_> {
    fn bytes<const N: usize>(&mut self, value: &mut [u8; N]) -> Visited {
        let (field, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(Ymf288StateError::Truncated)?;
        *value = *field;
        self.0 = rest;
        Ok(())
    }

    fn check(&self, name: &'static str, ok: bool) -> Visited {
        if ok {
            Ok(())
        } else {
            Err(Ymf288StateError::OutOfRange(name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Bank, EPSM_CLOCK_HZ, SAMPLE_CYCLES, STATUS_BUSY, Ymf288, Ymf288StateError};
    use alloc::sync::Arc;
    use alloc::vec::Vec;

    /// A small deterministic generator for register traffic.
    struct Lcg(u32);

    impl Lcg {
        fn next(&mut self) -> u8 {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
            self.0.to_le_bytes()[2]
        }
    }

    fn rom() -> Arc<[u8; 8192]> {
        let mut g = Lcg(7);
        Arc::new(core::array::from_fn(|_| g.next()))
    }

    /// Random register writes that keep notes, drums, timers and the LFO busy.
    fn traffic(chip: &mut Ymf288, g: &mut Lcg, writes: usize) {
        for _ in 0..writes {
            let (bank_b, data) = (g.next().is_multiple_of(4), g.next());
            let register = match g.next() % 8 {
                0 => 0x28,
                1 => 0x10,
                2 => 0x18 + g.next() % 6,
                3 => g.next() % 14,
                4 => 0x22 + g.next() % 8,
                _ => 0x30 + g.next() % 0x88,
            };
            chip.write(bank_b, false, register);
            chip.write(bank_b, true, data);
            chip.run(u32::from(g.next()) * 7);
        }
    }

    fn busy(seed: u32) -> Ymf288 {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        chip.set_rhythm_rom(Some(rom()));
        chip.write(false, false, 0x29);
        chip.write(false, true, 0x83);
        traffic(&mut chip, &mut Lcg(seed), 600);
        chip
    }

    /// Everything a listener or the CPU can see of the chip.
    fn view(chip: &Ymf288) -> (Vec<u8>, u8, bool, [i32; 2], i32, [i32; 2], u64) {
        (
            (0..=255)
                .flat_map(|r| [chip.register(Bank::A, r), chip.register(Bank::B, r)])
                .collect(),
            chip.status(),
            chip.irq(),
            chip.fm_output(),
            chip.ssg_output(),
            chip.rhythm_output(),
            chip.elapsed_cycles(),
        )
    }

    /// v3.7.5 (D8) — muting changes what is heard and nothing else: the
    /// registers, status, interrupt, outputs and saved state are those of a
    /// chip with nothing muted.
    #[test]
    fn muting_changes_only_what_is_heard() {
        for seed in 1..20 {
            let (mut plain, mut muted) = (busy(seed), busy(seed));
            muted.set_muted(u16::MAX);
            let (mut g, mut h) = (Lcg(seed + 9), Lcg(seed + 9));
            for step in 0..40 {
                traffic(&mut plain, &mut g, 3);
                traffic(&mut muted, &mut h, 3);
                assert_eq!(view(&plain), view(&muted), "seed {seed} step {step}");
                assert_eq!(plain.audible_output(), plain.output());
                assert_eq!(muted.audible_output(), [0, 0]);
            }
            assert_eq!(plain.snapshot(), muted.snapshot(), "seed {seed}");
        }
    }

    /// Each voice is its own bit: the fifteen voices heard alone add up to the
    /// whole (the SSG to within its averaging's rounding), and each is heard
    /// somewhere, so the sum is not of silences.
    #[test]
    fn each_voice_is_its_own_bit() {
        use crate::ymf288::VOICES;
        let mut heard = [0_u32; VOICES];
        #[allow(clippy::cast_possible_truncation)] // masked to at most six bits
        let bits = |chip: &Ymf288, first: u16, count: u16| {
            (chip.muted() >> first & ((1 << count) - 1)) as u8
        };
        for seed in 1..30 {
            let mut whole = busy(seed);
            let mut solos: Vec<Ymf288> = (0..VOICES)
                .map(|voice| {
                    let mut chip = busy(seed);
                    chip.set_muted(!(1 << voice));
                    chip
                })
                .collect();
            let mut g = Lcg(seed + 77);
            let mut gs: Vec<Lcg> = (0..VOICES).map(|_| Lcg(seed + 77)).collect();
            for _ in 0..30 {
                traffic(&mut whole, &mut g, 2);
                for (chip, g) in solos.iter_mut().zip(&mut gs) {
                    traffic(chip, g, 2);
                }
                for s in 0..2 {
                    let fm: i32 = solos.iter().map(|c| c.fm.audible(bits(c, 0, 6))[s]).sum();
                    let drums: i32 = solos
                        .iter()
                        .map(|c| c.rhythm.audible(bits(c, 9, 6))[s])
                        .sum();
                    assert_eq!(fm, whole.fm.output()[s]);
                    assert_eq!(drums, whole.rhythm.output()[s]);
                }
                let ssg: i32 = solos.iter().map(|c| c.ssg.audible(bits(c, 6, 3))).sum();
                assert!(
                    (ssg - whole.ssg.output()).abs() <= 3,
                    "{ssg} {}",
                    whole.ssg.output()
                );
                for (count, chip) in heard.iter_mut().zip(&solos) {
                    *count += u32::from(chip.audible_output() != [0, 0]);
                }
            }
        }
        assert!(heard.iter().all(|&n| n > 0), "{heard:?}");
    }

    /// Each bit names its own voice: with one voice sounding, muting every
    /// other voice changes nothing, and muting that voice silences the chip.
    #[test]
    fn each_bit_names_its_voice() {
        fn reg(chip: &mut Ymf288, bank_b: bool, register: u8, data: u8) {
            chip.write(bank_b, false, register);
            chip.write(bank_b, true, data);
        }
        let check = |mut chip: Ymf288, voice: usize| {
            let (mut sounded, all) = (false, 0x7FFF_u16);
            for _ in 0..3000 {
                chip.set_muted(all & !(1 << voice));
                chip.run(SAMPLE_CYCLES);
                assert_eq!(chip.audible_output(), chip.output(), "voice {voice} alone");
                sounded |= chip.output() != [0, 0];
                chip.set_muted(1 << voice);
                chip.run(SAMPLE_CYCLES);
                assert_eq!(chip.audible_output(), [0, 0], "voice {voice} muted");
            }
            assert!(sounded, "voice {voice} never sounded");
        };
        // FM: all six play, only one is panned to either side.
        for channel in 0..6 {
            let mut chip = loud();
            for other in 0..6_u8 {
                let pan = if usize::from(other) == channel {
                    0xC0
                } else {
                    0
                };
                reg(&mut chip, other > 2, 0xB4 + other % 3, pan);
            }
            check(chip, channel);
        }
        // SSG: one channel at a fixed level, tones and noise off.
        for channel in 0..3_u8 {
            let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
            reg(&mut chip, false, 0x07, 0x3F);
            reg(&mut chip, false, 0x08 + channel, 0x0F);
            check(chip, 6 + usize::from(channel));
        }
        // Drums: one keyed, at full level on both sides.
        for drum in 0..6_u8 {
            let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
            chip.set_rhythm_rom(Some(rom()));
            reg(&mut chip, false, 0x11, 0x3F);
            reg(&mut chip, false, 0x18 + drum, 0xDF);
            reg(&mut chip, false, 0x10, 1 << drum);
            check(chip, 9 + usize::from(drum));
        }
    }

    /// Run-ahead loads a state every frame, so a muted voice must stay silent
    /// across a load: a chip saved and loaded after every step sounds exactly
    /// like one that ran straight through.
    #[test]
    fn mutes_hold_across_every_load() {
        for seed in 1..15 {
            let mask = 0x5A5A & 0x7FFF;
            let (mut steady, mut reloaded) = (busy(seed), busy(seed));
            steady.set_muted(mask);
            reloaded.set_muted(mask);
            let (mut g, mut h) = (Lcg(seed + 3), Lcg(seed + 3));
            for step in 0..60 {
                traffic(&mut steady, &mut g, 2);
                traffic(&mut reloaded, &mut h, 2);
                let state = reloaded.snapshot();
                let mut other = busy(seed + 500);
                other.set_muted(mask);
                other.restore(&state).unwrap();
                reloaded = other;
                assert_eq!(
                    reloaded.audible_output(),
                    steady.audible_output(),
                    "seed {seed} step {step}"
                );
            }
        }
    }

    /// Mutes are the host's: a load keeps the machine's own, as does a power
    /// cycle, and bits past the fifteen voices are ignored.
    #[test]
    fn mutes_outlast_loads_and_power_cycles() {
        let state = busy(3).snapshot();
        let mut chip = busy(4);
        chip.set_muted(0xFFFF);
        assert_eq!(chip.muted(), 0x7FFF);
        chip.set_muted(0x0205);
        chip.restore(&state).unwrap();
        assert_eq!(chip.muted(), 0x0205);
        assert_eq!(chip.power_cycled().muted(), 0x0205);
        // Right after a load, what is heard is the loaded chip's output, not
        // what the machine was playing before.
        let mut fresh = busy(4);
        fresh.restore(&state).unwrap();
        assert_ne!(busy(4).output(), fresh.output());
        assert_eq!(fresh.audible_output(), fresh.output());
    }

    #[test]
    fn a_loaded_chip_continues_exactly() {
        for seed in 1..40 {
            let mut original = busy(seed);
            let state = original.snapshot();
            // Into a chip that has been doing something else.
            let mut loaded = busy(seed + 1000);
            loaded.restore(&state).unwrap();
            assert_eq!(loaded.snapshot(), state, "seed {seed}");
            let (mut g, mut h) = (Lcg(seed + 5), Lcg(seed + 5));
            for step in 0..60 {
                traffic(&mut original, &mut g, 5);
                traffic(&mut loaded, &mut h, 5);
                assert_eq!(view(&original), view(&loaded), "seed {seed} step {step}");
            }
            assert_eq!(original.snapshot(), loaded.snapshot(), "seed {seed}");
        }
    }

    /// Six channels of four operators, all at full level and in step.
    fn loud() -> Ymf288 {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        let mut reg = |b: bool, r: u8, v: u8| {
            chip.write(b, false, r);
            chip.write(b, true, v);
        };
        reg(false, 0x29, 0x80);
        for channel in 0..6_u8 {
            let (b, c) = (channel > 2, channel % 3);
            for slot in [0, 4, 8, 12] {
                for (r, v) in [(0x30, 1), (0x40, 0), (0x50, 31), (0x80, 0x0F)] {
                    reg(b, r + slot + c, v);
                }
            }
            for (r, v) in [(0xB0, 7), (0xB4, 0xC0), (0xA4, 0x22), (0xA0, 0x69)] {
                reg(b, r + c, v);
            }
        }
        for channel in [0, 1, 2, 4, 5, 6] {
            reg(false, 0x28, 0xF0 | channel);
        }
        chip
    }

    /// Fields at their very largest are still saved and loaded: the slowest LFO's
    /// last count, and six full-level channels.
    #[test]
    fn the_largest_values_are_within_bounds() {
        let mut chip = loud();
        // The slowest LFO.
        chip.write(false, false, 0x22);
        chip.write(false, true, 0x08);
        let mut clipped = false;
        for _ in 0..400 {
            chip.run(SAMPLE_CYCLES);
            clipped |= chip.output() == [0x7FFF; 2];
            let mut other = Ymf288::new(EPSM_CLOCK_HZ);
            other.restore(&chip.snapshot()).unwrap();
            assert_eq!(other.output(), chip.output());
        }
        assert!(clipped, "never loud enough to clip");
    }

    /// The chip's output is the sum of its three units, clipped once at the end:
    /// where FM alone would clip, the others still count.
    #[test]
    fn the_output_sums_before_it_clips() {
        let mut chip = loud();
        chip.set_rhythm_rom(Some(rom()));
        for (register, data) in [
            (0x11, 0x3F),
            (0x1A, 0xDF),
            (0x10, 0x04),
            (0x08, 0x0F),
            (0x07, 0x3F),
        ] {
            chip.write(false, false, register);
            chip.write(false, true, data);
        }
        let clip = |v: i32| v.clamp(-0x8000, 0x7FFF);
        let (mut clipped, mut rescued) = (0, 0);
        for _ in 0..4000 {
            chip.run(SAMPLE_CYCLES);
            let rest = chip.rhythm_output()[0] + chip.ssg_output();
            let sum = chip.fm.output()[0] + rest;
            assert_eq!(chip.output()[0], clip(sum));
            clipped += u32::from(clip(sum) != sum);
            rescued += u32::from(clip(chip.fm_output()[0] + rest) != clip(sum));
        }
        assert!(
            clipped > 500 && rescued > 100,
            "{clipped} clipped, {rescued} rescued"
        );
    }

    /// The busy flag runs out at the same moment in a chip loaded while it is up.
    #[test]
    fn the_busy_time_is_saved() {
        let mut original = Ymf288::new(EPSM_CLOCK_HZ);
        original.write(false, false, 0x28);
        original.write(false, true, 0xF0);
        original.run(50);
        let mut loaded = Ymf288::new(EPSM_CLOCK_HZ);
        loaded.restore(&original.snapshot()).unwrap();
        assert_eq!(loaded.status() & STATUS_BUSY, STATUS_BUSY);
        while original.status() & STATUS_BUSY != 0 {
            assert_eq!(loaded.status(), original.status());
            original.run(1);
            loaded.run(1);
        }
        assert_eq!(loaded.status(), original.status());
    }

    #[test]
    fn the_length_never_changes() {
        let len = Ymf288::new(EPSM_CLOCK_HZ).snapshot().len();
        for seed in 1..40 {
            assert_eq!(busy(seed).snapshot().len(), len);
        }
    }

    /// The drum data is the user's: it is not in the state, and loading keeps it.
    #[test]
    fn the_rhythm_rom_is_not_in_the_state() {
        let state = busy(3).snapshot();
        assert!(state.len() < 2048, "{} bytes", state.len());
        let mut without = Ymf288::new(EPSM_CLOCK_HZ);
        without.restore(&state).unwrap();
        assert!(!without.has_rhythm_rom());
        let mut with = busy(4);
        with.restore(&state).unwrap();
        assert!(with.has_rhythm_rom());
    }

    #[test]
    fn a_wrong_length_is_refused_and_changes_nothing() {
        let state = busy(5).snapshot();
        let mut chip = busy(6);
        let before = chip.snapshot();
        for cut in 0..state.len() {
            assert_eq!(
                chip.restore(&state[..cut]),
                Err(Ymf288StateError::Truncated)
            );
        }
        let mut long = state;
        long.push(0);
        assert_eq!(chip.restore(&long), Err(Ymf288StateError::TooLong));
        assert_eq!(chip.snapshot(), before);
    }

    /// Values that a length check alone would let through.
    #[test]
    fn impossible_values_are_refused_or_put_right() {
        let chip = busy(8);
        let state = chip.snapshot();
        // Two banks, two address latches, the busy time, the two high-byte
        // latches and the two timers come before the flags.
        let flags = 512 + 2 + 4 + 32 + 32 + 4 + 4;
        let elapsed = flags + 1 + 4;
        let mut late = state.clone();
        late[elapsed..elapsed + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(chip.clone().restore(&late).is_err(), "elapsed cycles");
        // Both flags up, both masked by bank B `$10`: no interrupt.
        let mut masked = state;
        masked[flags] = 0x03;
        masked[256 + 0x10] = 0x03;
        masked[0x29] = 0x83;
        let mut loaded = chip;
        loaded.restore(&masked).unwrap();
        assert_eq!((loaded.status() & 0x03, loaded.irq()), (0, false));
    }

    /// Loaded without a ROM, a state with sounding drums is silent at once, and
    /// the drums do not come back on a machine that has one.
    #[test]
    fn drums_do_not_survive_a_machine_without_the_rom() {
        let mut source = Ymf288::new(EPSM_CLOCK_HZ);
        source.set_rhythm_rom(Some(rom()));
        for (register, data) in [(0x11, 0x3F), (0x18, 0xDF), (0x10, 0x01)] {
            source.write(false, false, register);
            source.write(false, true, data);
        }
        source.run(SAMPLE_CYCLES * 200);
        assert_ne!(source.rhythm_output(), [0, 0]);
        let mut without = Ymf288::new(EPSM_CLOCK_HZ);
        without.restore(&source.snapshot()).unwrap();
        assert_eq!(without.rhythm_output(), [0, 0]);
        source.restore(&without.snapshot()).unwrap();
        for _ in 0..100 {
            source.run(SAMPLE_CYCLES);
            assert_eq!(source.rhythm_output(), [0, 0]);
        }
    }

    /// Any single damaged byte is either refused or gives a chip that still runs.
    /// Debug builds check every index, shift and sum on the way.
    #[test]
    fn a_damaged_state_never_panics() {
        let state = busy(8).snapshot();
        let other = busy(9);
        let before = other.snapshot();
        let (mut refused, mut loaded) = (0, 0);
        for at in 0..state.len() {
            for value in [0x00, 0x7F, 0x80, 0xFF, state[at] ^ 1] {
                let mut damaged = state.clone();
                damaged[at] = value;
                let mut chip = other.clone();
                if chip.restore(&damaged).is_err() {
                    refused += 1;
                    assert_eq!(chip.snapshot(), before, "byte {at} = {value:02X}");
                } else {
                    loaded += 1;
                    chip.run(SAMPLE_CYCLES * 300);
                    // What it became can be saved and loaded again.
                    let again = chip.snapshot();
                    chip.restore(&again).unwrap();
                    assert_eq!(chip.snapshot(), again, "byte {at} = {value:02X}");
                }
            }
        }
        assert!(
            refused > 100 && loaded > 1000,
            "{refused} refused, {loaded} loaded"
        );
    }
}
