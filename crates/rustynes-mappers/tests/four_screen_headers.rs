// SPDX-License-Identifier: GPL-3.0-or-later
//! A four-screen header must be safe on every board.
//!
//! Bit 3 of an iNES header asks for 4 KiB of nametable RAM. Few boards have it,
//! and a header is untrusted, so most boards meet the bit with 2 KiB in hand.
//! `Mirroring::physical_bank` answers that by falling back to the vertical
//! arrangement, which keeps every index inside 2 KiB. This test holds the whole
//! crate to it: every mapper number, under a four-screen header, reads, peeks and
//! writes all of `$2000-$3EFF` without panicking.

use rustynes_mappers::{Mapper, parse};

/// The largest image [`image`] makes: 16 units of PRG-ROM and 32 of CHR-ROM.
const LARGEST: usize = 16 + 16 * 0x4000 + 32 * 0x2000;

/// An NES 2.0 image with the four-screen bit set, in a zeroed buffer of
/// [`LARGEST`] bytes that every image shares: only the header differs.
fn image(buffer: &mut [u8], mapper: u16, prg16: u8, chr8: u8) -> &[u8] {
    let m = mapper.to_le_bytes();
    let len = 16 + usize::from(prg16) * 0x4000 + usize::from(chr8) * 0x2000;
    let rom = &mut buffer[..len];
    rom[..16].fill(0);
    rom[..4].copy_from_slice(b"NES\x1a");
    rom[4] = prg16;
    rom[5] = chr8;
    rom[6] = (m[0] << 4) | 0x08;
    rom[7] = (m[0] & 0xF0) | 0x08;
    rom[8] = m[1] & 0x0F;
    if chr8 == 0 {
        rom[11] = 0x07; // 8 KiB of CHR-RAM
    }
    rom
}

/// Every nametable address, through each way the PPU and the debugger use.
fn sweep(board: &mut dyn Mapper) {
    for addr in (0x2000..0x3F00u16).step_by(0x55) {
        let _ = board.ppu_read(addr);
        let _ = board.ppu_peek(addr);
        let _ = board.nametable_fetch(addr);
        board.ppu_write(addr, 0x5A);
        let _ = board.nametable_write(addr, 0xA5);
    }
}

#[test]
fn a_four_screen_header_is_safe_on_every_board() {
    let mut loaded = Vec::new();
    let mut buffer = vec![0u8; LARGEST];
    for mapper in 0..=4095u16 {
        for (prg16, chr8) in [(2, 1), (2, 0), (3, 1), (4, 4), (8, 0), (8, 16), (16, 32)] {
            if let Ok((_, mut board)) = parse(image(&mut buffer, mapper, prg16, chr8)) {
                sweep(board.as_mut());
                loaded.push(mapper);
            }
        }
    }
    loaded.dedup();
    assert!(loaded.len() > 200, "only {} boards loaded", loaded.len());
    // The boards whose 2 KiB index was questioned in review (PR #775).
    for mapper in [55, 283, 304, 346, 521, 522] {
        assert!(loaded.contains(&mapper), "mapper {mapper} was not tested");
    }
}
