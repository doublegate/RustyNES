// SPDX-License-Identifier: GPL-3.0-or-later
//! The boards built around a [`rustynes_mappers::Vrc4`] (266, 298, 529 and 530)
//! report where in CHR-ROM a pattern byte comes from. HD packs key a tile by that
//! offset, and fall back to a hash of its content when the board gives none.

use rustynes_mappers::parse;

/// An NES 2.0 image: 256 KiB of PRG-ROM, then `chr_kib` of CHR-ROM whose bytes
/// follow a generator, so that two banks do not hold the same data.
fn image(mapper: u16, chr_kib: usize) -> Vec<u8> {
    let m = mapper.to_le_bytes();
    let mut rom = vec![0u8; 16 + 256 * 1024];
    rom[..4].copy_from_slice(b"NES\x1a");
    rom[4] = 16;
    rom[5] = u8::try_from(chr_kib / 8).unwrap();
    rom[6] = m[0] << 4;
    rom[7] = (m[0] & 0xF0) | 0x08;
    rom[8] = m[1];
    rom[11] = if chr_kib == 0 { 0x07 } else { 0 };
    let mut x = 1u32;
    rom.extend((0..chr_kib * 1024).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        x.to_be_bytes()[0]
    }));
    rom
}

#[test]
fn the_offset_is_the_byte_the_ppu_reads() {
    for mapper in [266u16, 298, 529, 530] {
        let rom = image(mapper, 128);
        let chr = &rom[16 + 256 * 1024..];
        let (_, mut board) = parse(&rom).unwrap();
        // Every CHR register, through every address line a board may use, so the
        // banks end away from where they powered on.
        for addr in (0xB000..0xF000u16).filter(|a| a & 0x0FF0 == 0) {
            board.cpu_write(addr, addr.to_be_bytes()[0] >> 4 ^ addr.to_be_bytes()[1]);
        }
        let mut moved = false;
        for addr in (0..0x2000u16).step_by(0x33) {
            let at = board.chr_phys(addr).map(|o| o as usize);
            let at = at.unwrap_or_else(|| panic!("mapper {mapper}: no offset"));
            assert_eq!(chr[at], board.ppu_peek(addr), "mapper {mapper} {addr:#06x}");
            moved |= at != usize::from(addr);
        }
        assert!(moved, "mapper {mapper}: the registers moved no bank");
    }
}

#[test]
fn chr_ram_has_no_offset() {
    for mapper in [266u16, 298, 529, 530] {
        let (_, board) = parse(&image(mapper, 0)).unwrap();
        assert_eq!(board.chr_phys(0x0123), None, "mapper {mapper}");
    }
}
