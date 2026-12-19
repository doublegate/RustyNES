// SPDX-License-Identifier: GPL-3.0-or-later
//! What each v3.8.0 board keeps without power, against its `NESdev` page.
//!
//! A frontend writes a battery file, and a power cycle keeps the bytes, only when
//! the cartridge says it has a battery *and* the board has `save_data()`. Both are
//! checked here: a chip that keeps its data whatever the header says must raise the
//! flag itself, and a board whose page gives it no such memory must offer nothing.

use rustynes_mappers::{Cartridge, Mapper, parse};

/// (mapper, 16 KiB PRG units, 8 KiB CHR units, bytes kept with the header's battery
/// bit clear, bytes kept with it set). 27 is two boards, told apart by size.
///
/// 168's second CHR-RAM chip is battery-backed on every board (`INES_Mapper_168`).
/// 190's RAM "is not battery backed". The other RAM is a save when the header says
/// so; most pages leave that open. 171 is an MMC1, which this crate gives 8 KiB
/// when the header sizes none, as on mapper 1.
const BOARDS: &[(u16, u8, u8, usize, usize)] = &[
    (14, 16, 32, 0x0000, 0x0000),
    (27, 2, 2, 0x0000, 0x0000),
    (27, 16, 64, 0x0000, 0x2000),
    (55, 3, 1, 0x0000, 0x0800),
    (103, 8, 0, 0x0000, 0x4000),
    (106, 16, 16, 0x0000, 0x2000),
    (117, 16, 32, 0x0000, 0x0000),
    (123, 16, 32, 0x0000, 0x0000),
    (125, 8, 0, 0x0000, 0x2000),
    (126, 16, 32, 0x0000, 0x0000),
    (144, 8, 16, 0x0000, 0x0000),
    (155, 16, 0, 0x0000, 0x2000),
    (167, 64, 0, 0x0000, 0x2000),
    (168, 4, 0, 0x8000, 0x8000),
    (171, 8, 16, 0x0000, 0x2000),
    (187, 16, 32, 0x0000, 0x0000),
    (188, 16, 0, 0x0000, 0x0000),
    (190, 16, 16, 0x0000, 0x0000),
    (198, 40, 0, 0x0000, 0x2000),
    (236, 8, 16, 0x0000, 0x0000),
    (262, 16, 64, 0x0000, 0x0000),
    (263, 16, 32, 0x0000, 0x0000),
    (264, 16, 32, 0x0000, 0x0000),
    (265, 32, 0, 0x0000, 0x0000),
    (266, 16, 16, 0x0000, 0x0000),
    (283, 20, 0, 0x0000, 0x0000),
    (285, 32, 0, 0x0000, 0x0000),
    (287, 64, 64, 0x0000, 0x0000),
    (298, 16, 16, 0x0000, 0x0000),
    (300, 8, 8, 0x0000, 0x0000),
    (302, 8, 0, 0x0000, 0x0000),
    (304, 3, 0, 0x0000, 0x0000),
    (314, 64, 64, 0x0000, 0x0000),
    (329, 64, 0, 0x0000, 0x8000),
    (331, 32, 32, 0x0000, 0x0000),
    (332, 8, 16, 0x0000, 0x0000),
    (346, 4, 0, 0x0000, 0x2000),
    (389, 8, 16, 0x0000, 0x0000),
    (512, 16, 32, 0x0000, 0x2000),
    (516, 16, 16, 0x0000, 0x0000),
    (521, 16, 0, 0x0000, 0x0000),
    (522, 8, 0, 0x0000, 0x2000),
    (529, 16, 16, 0x0000, 0x0100),
    (530, 16, 16, 0x0000, 0x0000),
];

fn image(mapper: u16, prg16: u8, chr8: u8, battery: bool) -> Vec<u8> {
    let m = mapper.to_le_bytes();
    let mut rom = vec![0u8; 16 + usize::from(prg16) * 0x4000 + usize::from(chr8) * 0x2000];
    rom[..4].copy_from_slice(b"NES\x1a");
    rom[4] = prg16;
    rom[5] = chr8;
    rom[6] = (m[0] << 4) | (u8::from(battery) << 1);
    rom[7] = (m[0] & 0xF0) | 0x08;
    rom[8] = m[1] & 0x0F;
    if mapper == 155 {
        // The MMC1's RAM is sized by the header: 8 KiB, volatile or not.
        rom[10] = if battery { 0x70 } else { 0x07 };
    }
    if chr8 == 0 {
        rom[11] = 0x07;
    }
    rom
}

/// What outlives the power: the save, if the cartridge is known to have one.
fn kept(cart: &Cartridge, board: &dyn Mapper) -> Vec<u8> {
    if cart.has_battery {
        board.save_data().to_vec()
    } else {
        Vec::new()
    }
}

#[test]
fn each_board_keeps_what_its_page_says_and_nothing_else() {
    for &(mapper, prg16, chr8, without, with) in BOARDS {
        for (battery, size) in [(false, without), (true, with)] {
            let what = format!("mapper {mapper} ({prg16}+{chr8}), battery {battery}");
            let rom = image(mapper, prg16, chr8, battery);
            let (cart, mut board) = parse(&rom).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(kept(&cart, board.as_ref()).len(), size, "{what}");

            let pattern: Vec<u8> = (0..size).map(|i| i.to_le_bytes()[0] ^ 0xA5).collect();
            board.save_data_mut()[..size].copy_from_slice(&pattern);
            let (_, mut again) = parse(&rom).unwrap();
            assert!(
                again.load_save_data(&kept(&cart, board.as_ref())) || size == 0,
                "{what}"
            );
            assert_eq!(&again.save_data()[..size], pattern, "{what}: it came back");
        }
    }
}

/// The save of 168 is the memory the PPU writes: CHR banks 8-15.
#[test]
fn mapper_168_keeps_its_second_chr_chip_under_any_header() {
    let rom = image(168, 4, 0, false);
    let (cart, mut board) = parse(&rom).unwrap();
    for bank in [1u8, 9] {
        board.cpu_write(0xC000, 0x04); // hold, then release: the chip unlocks
        board.cpu_write(0xC000, 0x00);
        board.cpu_write(0x8000, bank);
        board.ppu_write(0x1034, 0x50 | bank);
    }
    let save = kept(&cart, board.as_ref());
    assert!(save.contains(&0x59), "bank 9 is on the backed chip");
    assert!(!save.contains(&0x51), "bank 1 is not");
}

/// 529's EEPROM needs no battery. NES 2.0 declares it as PRG-NVRAM, and then the
/// cartridge must say that it keeps a save.
#[test]
fn mapper_529_keeps_its_eeprom_without_a_battery_bit() {
    for (nvram, battery, size) in [(0x00u8, false, 0), (0x20, false, 256), (0x20, true, 256)] {
        let what = format!("PRG-NVRAM {nvram:#04x}, battery {battery}");
        let mut rom = image(529, 16, 0, battery);
        rom[10] = nvram;
        let (cart, mut board) = parse(&rom).unwrap();
        assert_eq!(kept(&cart, board.as_ref()).len(), size, "{what}");
        let save = vec![0x3C; size];
        assert!(board.load_save_data(&save), "{what}");
        assert_eq!(kept(&cart, board.as_ref()), save, "{what}");
    }
}
