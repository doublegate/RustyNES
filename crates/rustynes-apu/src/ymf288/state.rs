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
