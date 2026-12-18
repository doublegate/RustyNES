//! Fuzz target for the EPSM's YMF288 (`rustynes_apu::ymf288`), v3.7.5 gate G8.
//!
//! A game reaches the chip through four addresses, and anything it writes there
//! must be safe: this drives a bare chip with an arbitrary stream of register
//! writes (both banks, address and data ports), clock runs of arbitrary length,
//! status and interrupt reads, rhythm-ROM and mute changes and save/restore
//! round trips.
//! It also hands the raw input to `Ymf288::restore`, the parser of a save
//! state's untrusted chip section. Checked on every step:
//!
//! - no panic, no out-of-range index, no arithmetic overflow (fuzz builds keep
//!   overflow checks on);
//! - every output stays within the 16 bits the chip clips to;
//! - a state the chip saves loads back, sounds the same with voices muted, and
//!   saves again byte for byte;
//! - a refused state leaves the chip exactly as it was.
//!
//! The rhythm ROM is synthetic data made here: Yamaha's ROM is the user's own
//! and never in the repository.
//!
//! Run with:
//!     cargo +nightly fuzz run epsm_registers
//!
//! Per `docs/testing-strategy.md` Layer 5.

#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use rustynes_apu::ymf288::{EPSM_CLOCK_HZ, RHYTHM_ROM_SIZE, Ymf288};

fn in_range(chip: &Ymf288) {
    for side in chip.output().into_iter().chain(chip.audible_output()) {
        assert!((-0x8000..=0x7FFF).contains(&side), "output {side}");
    }
}

fuzz_target!(|data: &[u8]| {
    // The raw input as a saved chip: refused or taken, never a panic, and a
    // refusal changes nothing.
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    let fresh = chip.snapshot();
    if chip.restore(data).is_err() {
        assert_eq!(chip.snapshot(), fresh, "a refused state changed the chip");
    } else {
        assert_eq!(chip.snapshot(), data, "a loaded state saves back unchanged");
    }

    // Random bytes rarely have a state's length, so most stop at the length
    // check. The input laid over a real state instead reaches every field's own
    // range check.
    if !data.is_empty() {
        let mut damaged = fresh.clone();
        for (i, b) in data.iter().enumerate() {
            damaged[i % fresh.len()] ^= b;
        }
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        match chip.restore(&damaged) {
            Err(_) => assert_eq!(chip.snapshot(), fresh, "a refused state changed the chip"),
            Ok(()) => {
                assert_eq!(chip.snapshot(), damaged, "a loaded state saves back unchanged");
                chip.run(144 * 64);
                in_range(&chip);
            }
        }
    }

    // The input as a program. Each step is an opcode byte and an argument byte.
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    let rom: Arc<[u8; RHYTHM_ROM_SIZE]> =
        Arc::new(core::array::from_fn(|i| (i as u8).wrapping_mul(97) ^ 0x5A));
    for step in data.chunks_exact(2) {
        let (op, arg) = (step[0], step[1]);
        match op % 8 {
            // Writes dominate, as in a game: address then data, either bank.
            0..=3 => chip.write(op & 0x10 != 0, op & 0x20 != 0, arg),
            // A run of up to 255 samples, at the sample size or arbitrary.
            4 => chip.run(u32::from(arg) * if op & 0x10 != 0 { 144 } else { 37 }),
            5 => {
                let _ = (chip.status(), chip.irq(), chip.device_id());
            }
            // The host's settings: the rhythm ROM and the listening mutes.
            6 if op & 0x10 == 0 => chip.set_rhythm_rom((arg & 1 == 0).then(|| rom.clone())),
            6 => chip.set_muted(u16::from(arg) << (op >> 5)),
            _ => {
                // Save and load mid-stream: the copy plays on identically.
                let saved = chip.snapshot();
                let mut copy = Ymf288::new(EPSM_CLOCK_HZ);
                copy.set_rhythm_rom(chip.has_rhythm_rom().then(|| rom.clone()));
                copy.set_muted(chip.muted());
                copy.restore(&saved).expect("the chip loads its own state");
                assert_eq!(copy.audible_output(), chip.audible_output());
                assert_eq!(copy.snapshot(), saved, "a round trip changed the state");
                chip = copy;
            }
        }
        in_range(&chip);
    }
});
