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

use std::sync::{Arc, LazyLock};

use libfuzzer_sys::fuzz_target;
use rustynes_apu::ymf288::{EPSM_CLOCK_HZ, RHYTHM_ROM_SIZE, Ymf288};

fn in_range(chip: &Ymf288) {
    for side in chip.output().into_iter().chain(chip.audible_output()) {
        assert!((-0x8000..=0x7FFF).contains(&side), "output {side}");
    }
}

/// Offer `state` to a chip that has been running. A refusal changes nothing. A
/// state that loads is tidied as a write would leave it (a masked timer flag is
/// down, no drum sounds without a ROM), so what it saves may differ from what
/// was offered, but that loads and saves back unchanged.
fn offer(state: &[u8], used: &Ymf288) {
    let mut chip = used.clone();
    let before = chip.snapshot();
    if chip.restore(state).is_err() {
        assert_eq!(chip.snapshot(), before, "a refused state changed the chip");
        return;
    }
    in_range(&chip);
    let tidied = chip.snapshot();
    chip.restore(&tidied).expect("a saved state loads");
    assert_eq!(
        chip.snapshot(),
        tidied,
        "a saved state saves back unchanged"
    );
    chip.run(144 * 64);
    in_range(&chip);
}

/// What every input starts from, built once: synthetic rhythm data, a chip that
/// has been running, and one with that ROM and a drum sounding.
static CHIPS: LazyLock<(Arc<[u8; RHYTHM_ROM_SIZE]>, Ymf288, Ymf288)> = LazyLock::new(|| {
    // A chip that is not in its power-on state, so that a refusal that resets
    // anything shows.
    let rom: Arc<[u8; RHYTHM_ROM_SIZE]> =
        Arc::new(core::array::from_fn(|i| (i as u8).wrapping_mul(97) ^ 0x5A));
    let mut used = Ymf288::new(EPSM_CLOCK_HZ);
    for (register, value) in [
        (0x07, 0x38),
        (0x08, 0x0F),
        (0x24, 0x80),
        (0x27, 0x05),
        (0x11, 0x3F),
        (0x18, 0xDF),
    ] {
        used.write(false, false, register);
        used.write(false, true, value);
    }
    used.run(144 * 32);

    // With the ROM and a drum sounding, so that a damaged drum position reads it.
    let mut drumming = used.clone();
    drumming.set_rhythm_rom(Some(rom.clone()));
    drumming.write(false, false, 0x10);
    drumming.write(false, true, 0x01);
    drumming.run(144 * 8);
    (rom, used, drumming)
});

fuzz_target!(|data: &[u8]| {
    let (rom, used, drumming) = &*CHIPS;

    // The raw input as a saved chip. Random bytes rarely have a state's length,
    // so most stop at the length check; the input laid over a real state
    // instead reaches every field's own range check.
    offer(data, used);
    if !data.is_empty() {
        for chip in [used, drumming] {
            let mut damaged = chip.snapshot();
            let len = damaged.len();
            for (i, b) in data.iter().enumerate() {
                damaged[i % len] ^= b;
            }
            offer(&damaged, chip);
        }
    }

    // The input as a program. Each step is an opcode byte and an argument byte.
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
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
            6 => chip.set_muted(chip.muted() ^ (u16::from(arg) << (op >> 5))),
            _ => {
                // Save and load mid-stream: the copy plays on identically.
                let saved = chip.snapshot();
                let mut copy = Ymf288::new(EPSM_CLOCK_HZ);
                copy.set_rhythm_rom(chip.has_rhythm_rom().then(|| rom.clone()));
                copy.set_muted(chip.muted());
                copy.restore(&saved).expect("the chip loads its own state");
                assert_eq!(copy.snapshot(), saved, "a round trip changed the state");
                for _ in 0..4 {
                    assert_eq!(copy.output(), chip.output());
                    assert_eq!(copy.audible_output(), chip.audible_output());
                    copy.run(144);
                    chip.run(144);
                }
                assert_eq!(copy.snapshot(), chip.snapshot(), "the copy drifted");
                chip = copy;
            }
        }
        in_range(&chip);
    }
});
