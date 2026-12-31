// SPDX-License-Identifier: GPL-3.0-or-later
//! A console runs a cartridge whose ROM is smaller than its board's bank (v3.8.4).
//!
//! `rustynes-mappers`' `odd_rom_sizes.rs` sweeps the boards by themselves; here the whole
//! console starts them: the reset vector, the fetches of a rendering PPU, the peeks.

// Byte patterns: keeping the low bits is the intent.
#![allow(clippy::cast_possible_truncation)]

use rustynes_core::Nes;

/// 8 KiB of PRG-ROM (`prg_exp` 13) or 32 (15), and `2^chr_exp` bytes of CHR-ROM.
fn image(mapper: u16, prg_exp: u8, chr_exp: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 16];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = prg_exp << 2;
    rom[5] = chr_exp << 2;
    rom[6] = (mapper as u8) << 4;
    rom[7] = (mapper as u8 & 0xF0) | 0x08;
    rom[8] = (mapper >> 8) as u8;
    rom[9] = 0xFF;
    let mut prg = vec![0xEAu8; 1 << prg_exp];
    // LDA #$1E / STA $2001 / STA $8000 / INC $8000 / JMP $E005, in the last 8 KiB.
    let code = [
        0xA9, 0x1E, 0x8D, 0x01, 0x20, 0x8D, 0x00, 0x80, 0xEE, 0x00, 0x80, 0x4C, 0x05, 0xE0,
    ];
    let last = prg.len() - 0x2000;
    prg[last..last + code.len()].copy_from_slice(&code);
    let end = prg.len();
    prg[end - 4..end - 2].copy_from_slice(&[0x00, 0xE0]);
    rom.extend(prg);
    rom.extend((0..1usize << chr_exp).map(|i| i as u8));
    rom
}

#[test]
fn a_console_runs_a_rom_smaller_than_its_bank() {
    let mut ran = 0;
    for mapper in 0..700u16 {
        for (prg_exp, chr_exp) in [(13, 13), (15, 10)] {
            let Ok(mut nes) = Nes::from_rom(&image(mapper, prg_exp, chr_exp)) else {
                continue;
            };
            nes.run_frame();
            for a in (0x6000..=0xFFFFu32).step_by(0x3FF) {
                let _ = nes.peek(a as u16);
            }
            ran += 1;
        }
    }
    assert!(ran > 200, "the images must run: {ran}");
}

/// The chip answers over the whole window: 8 KiB of PRG-ROM is the same at `$8000`, `$A000`,
/// `$C000` and `$E000`.
#[test]
fn a_small_chip_is_mirrored_not_padded() {
    let mut nes = Nes::from_rom(&image(0, 13, 10)).unwrap();
    for bank in [0x8000u16, 0xA000, 0xC000, 0xE000] {
        assert_eq!(nes.peek(bank), 0xA9, "${bank:04X}");
        assert_eq!(nes.peek(bank + 0x1FFD), 0xE0, "${bank:04X}");
    }
    assert_eq!(nes.bus().prg_rom_len(), 0x2000, "the file's size is kept");
}
