// SPDX-License-Identifier: GPL-3.0-or-later
//! The save of an MMC5 game whose iNES 1.0 header cannot say how much RAM there is (v3.8.4).
//!
//! For such a game this project's `MiSTer` core writes all 64 KiB, bank 0 first, and up to
//! v3.8.3 `RustyNES` took 8 KiB alone. The length of the file that was loaded decides now: a
//! game that came with 64 KiB is saved with 64 KiB, and every other one as before. Here the
//! whole console does it, with a program that writes into bank 0 and bank 5.

// Byte patterns: keeping the low bits is the intent.
#![allow(clippy::cast_possible_truncation)]

use rustynes_core::{BoardDescription, MovieRecorder, Nes, power_on_for_movie};

const BANK: usize = 0x2000;
const ALL: usize = 8 * BANK;

/// 32 KiB of PRG-ROM. The program unlocks the RAM, writes $C0 to `$6001` of bank 0 and $C5
/// to `$6010` of bank 5, and stops.
fn rom() -> Vec<u8> {
    let mut v = b"NES\x1A".to_vec();
    v.extend_from_slice(&[2, 1, 0x52, 0]);
    v.resize(16, 0);
    let mut prg = vec![0xEAu8; 0x8000];
    let mut code = Vec::new();
    for (value, at) in [
        (2u8, 0x5102u16),
        (1, 0x5103),
        (0, 0x5113),
        (0xC0, 0x6001),
        (5, 0x5113),
        (0xC5, 0x6010),
    ] {
        let [lo, hi] = at.to_le_bytes();
        code.extend_from_slice(&[0xA9, value, 0x8D, lo, hi]);
    }
    let end = 0xE000 + code.len() as u16;
    let [lo, hi] = end.to_le_bytes();
    code.extend_from_slice(&[0x4C, lo, hi]);
    prg[0x6000..0x6000 + code.len()].copy_from_slice(&code);
    for at in [0x7FFA, 0x7FFC, 0x7FFE] {
        prg[at..at + 2].copy_from_slice(&[0x00, 0xE0]);
    }
    v.extend_from_slice(&prg);
    v.resize(v.len() + 0x2000, 0);
    v
}

/// A file as the `MiSTer` core writes it, with another byte at every address.
fn file() -> Vec<u8> {
    (0..ALL).map(|at| (at ^ at >> 8 ^ 0x5A) as u8).collect()
}

/// What the program makes of `file`.
fn played(mut file: Vec<u8>) -> Vec<u8> {
    file[1] = 0xC0;
    if let Some(byte) = file.get_mut(5 * BANK + 0x10) {
        *byte = 0xC5;
    }
    file
}

fn console(save: &[u8]) -> Nes {
    let mut nes = Nes::from_rom(&rom()).expect("an MMC5");
    assert!(nes.load_save_data(save), "{} bytes", save.len());
    nes
}

#[test]
fn a_save_of_either_length_makes_the_round_trip() {
    for len in [ALL, BANK] {
        let first = file()[..len].to_vec();
        let mut nes = console(&first);
        assert_eq!(nes.save_data(), first, "as it came");
        nes.run_frame();
        nes.run_frame();
        let saved = nes.save_data().to_vec();
        assert_eq!(saved.len(), len);
        assert!(saved == played(first), "{len}: every byte but the two");
        let again = console(&saved);
        assert!(again.save_data() == saved, "{len}: and back");
        // The memory maps and searches see what they saw.
        assert_eq!(nes.sram(), &saved[..BANK]);
        assert_eq!(nes.sram_cpu_window(), (0x6000, BANK));
    }
    let nes = Nes::from_rom(&rom()).expect("an MMC5");
    assert_eq!(nes.save_data().len(), BANK, "without a save");
}

/// The battery outlives the power, all of it.
#[test]
fn a_power_cycle_keeps_all_of_the_save() {
    for len in [ALL, BANK] {
        let mut nes = console(&file()[..len]);
        nes.power_cycle();
        assert!(nes.save_data() == &file()[..len], "{len}");
    }
}

/// A state, also one from before, leaves the length of the file alone.
#[test]
fn a_state_leaves_the_length_alone() {
    let (mut long, mut short) = (console(&file()), console(&file()[..BANK]));
    let (of_long, of_short) = (long.snapshot(), short.snapshot());
    long.run_frame();
    long.run_frame();
    long.restore(&of_short).expect("one layout");
    assert_eq!(long.save_data().len(), ALL);
    assert_eq!(&long.save_data()[..BANK], &file()[..BANK]);
    short.restore(&of_long).expect("one layout");
    assert_eq!(short.save_data(), &file()[..BANK]);
}

/// A start from power-on is the same whichever save the player has: to the console, to a
/// movie, and to what two players compare.
#[test]
fn a_start_without_the_save_is_one_for_all() {
    let start = |save: Option<usize>| {
        let mut nes = Nes::from_rom(&rom()).expect("an MMC5");
        if let Some(len) = save {
            assert!(nes.load_save_data(&file()[..len]));
        }
        nes.run_frame();
        nes.run_frame();
        power_on_for_movie(&mut nes);
        let board = BoardDescription::capture(&nes);
        let mut movie = MovieRecorder::power_on(&nes);
        let first = nes.snapshot();
        for _ in 0..3 {
            movie.capture(&nes);
            nes.run_frame();
        }
        (
            first,
            nes.snapshot(),
            movie.finish().serialize(),
            board,
            nes.save_data().len(),
        )
    };
    let none = start(None);
    assert!(start(Some(BANK)) == none, "8 KiB");
    assert!(start(Some(ALL)) == none, "64 KiB");
}
