// SPDX-License-Identifier: GPL-3.0-or-later
//! A synthetic FDS game that saves to its disk once, for the hosts' tests of what
//! becomes of a disk save (v3.8.2). The desktop's and the mobile bridge's test
//! builds include this file by path.
//!
//! Synthetic data only: no FDS BIOS and no disk image. The program is that of
//! `fds_autosave.rs`. It reads up to the one file on the disk, writes [`NEW`] over
//! its data, block CRC included, and idles.

use rustynes_core::Nes;

/// What the game writes, and what stood there.
pub const NEW: u8 = 0xE5;
const OLD: u8 = 0xA1;
const SIZE: usize = 0x300;
const FILE: usize = 56 + 2;

/// A one-side disk with one file.
pub fn disk() -> Vec<u8> {
    let mut d = vec![0x01];
    d.extend_from_slice(b"*NINTENDO-HVC*");
    d.resize(56, 0x00);
    d.extend_from_slice(&[0x02, 0x01, 0x03]);
    d.resize(FILE + 13, 0x00);
    d.extend_from_slice(&u16::try_from(SIZE).unwrap().to_le_bytes());
    d.extend_from_slice(&[0x00, 0x04]);
    d.resize(d.len() + SIZE, OLD);
    d.resize(65_500, 0x00);
    d
}

const IDLE: u16 = 0xE062;

/// The program, in the BIOS's place.
pub fn bios() -> Vec<u8> {
    #[rustfmt::skip]
    let program = [
        0xA9, 0x01, 0x8D, 0x23, 0x40, // LDA #$01, STA $4023
        0xA9, 0x65, 0x8D, 0x25, 0x40, // LDA #$65, STA $4025: read
        // 324 bytes: blocks 1 to 3 with their CRCs, gaps and marks.
        0xA0, 0x44, 0xA2, 0x02, // LDY #68, LDX #2
        0x2C, 0x30, 0x40, 0x10, 0xFB, // $E00E BIT $4030, BPL $E00E
        0xAD, 0x31, 0x40, // LDA $4031
        0x88, 0xD0, 0xF5, 0xCA, 0xD0, 0xF2, // DEY, BNE, DEX, BNE $E00E
        0xA9, 0x25, 0x8D, 0x25, 0x40, // CRC unit off and on: the next block
        0xA9, 0x65, 0x8D, 0x25, 0x40,
        0x2C, 0x30, 0x40, 0x10, 0xFB, 0xAD, 0x31, 0x40, // its code byte
        0xA9, 0x61, 0x8D, 0x25, 0x40, // LDA #$61, STA $4025: write
        0xA2, 0x03, 0xA0, 0x00, // LDX #3, LDY #0: 768 bytes
        0xA9, NEW, 0x8D, 0x24, 0x40, // $E037 LDA #NEW, STA $4024
        0x2C, 0x30, 0x40, 0x10, 0xFB, // BIT $4030, BPL
        0x88, 0xD0, 0xF3, 0xCA, 0xD0, 0xF0, // DEY, BNE, DEX, BNE $E037
        0x8D, 0x24, 0x40, // STA $4024
        0xA9, 0x71, 0x8D, 0x25, 0x40, // LDA #$71, STA $4025: the CRC
        0x2C, 0x30, 0x40, 0x10, 0xFB, 0x8D, 0x24, 0x40, // its low byte
        0x2C, 0x30, 0x40, 0x10, 0xFB, // its high byte
        0xA9, 0x25, 0x8D, 0x25, 0x40, // LDA #$25, STA $4025: motor still on
        0xEA, 0x4C, 0x62, 0xE0, // NOP, JMP $E062
    ];
    let mut bios = vec![0u8; 0x2000];
    bios[..program.len()].copy_from_slice(&program);
    bios[0x80] = 0x40; // RTI
    bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
    bios
}

/// Play until the game has saved.
pub fn play(nes: &mut Nes) {
    assert!(!is_saved(&nes.disk_image_bytes()), "fixture: a blank disk");
    for _ in 0..2_000_000 {
        if nes.cpu_snapshot().pc == IDLE {
            assert!(is_saved(&nes.disk_image_bytes()), "fixture: it saves");
            return;
        }
        nes.step_instruction();
    }
    panic!("fixture: the program never finished");
}

/// Whether the disk image (without its header) holds what the game saved.
pub fn is_saved(image: &[u8]) -> bool {
    image[FILE + 16 + 1..][..SIZE].iter().all(|&b| b == NEW)
}
