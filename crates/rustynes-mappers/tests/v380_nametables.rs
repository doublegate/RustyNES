// SPDX-License-Identifier: GPL-3.0-or-later
//! The nametables of every v3.8.0 board, through the hooks the PPU uses.
//!
//! The PPU owns 2 KiB of CIRAM. It asks the board first (`nametable_fetch`,
//! `nametable_write`) and, when the board declines, reads or writes CIRAM at
//! `nametable_address`. A board's own `$2000-$3EFF` arm in `ppu_read` is not part
//! of that path, so a test through `ppu_read` can pass while a game sees
//! something else: mapper 262 reported four screens and gave two.

use rustynes_mappers::{Mapper, Mirroring, parse};

/// Every family added in v3.8.0, and an image shape each of them accepts, as
/// 16 KiB PRG-ROM and 8 KiB CHR-ROM units. 27 is two boards, told apart by size.
const BOARDS: &[(u16, u8, u8)] = &[
    (14, 16, 32),
    (27, 2, 2),
    (27, 16, 64),
    (55, 3, 1),
    (103, 8, 0),
    (106, 16, 16),
    (117, 16, 32),
    (123, 16, 32),
    (125, 8, 0),
    (126, 16, 32),
    (144, 8, 16),
    (155, 16, 0),
    (167, 64, 0),
    (168, 4, 0),
    (171, 8, 16),
    (187, 16, 32),
    (188, 16, 0),
    (190, 16, 16),
    (198, 40, 0),
    (236, 8, 16),
    (262, 16, 64),
    (263, 16, 32),
    (264, 16, 32),
    (265, 32, 0),
    (266, 16, 16),
    (283, 20, 0),
    (285, 32, 0),
    (287, 64, 64),
    (298, 16, 16),
    (300, 8, 8),
    (302, 8, 0),
    (304, 3, 0),
    (314, 64, 64),
    (329, 64, 0),
    (331, 32, 32),
    (332, 8, 16),
    (346, 4, 0),
    (389, 8, 16),
    (512, 16, 32),
    (516, 16, 16),
    (521, 16, 0),
    (522, 8, 0),
    (529, 16, 16),
    (530, 16, 16),
];

/// An NES 2.0 image; `flags6` is the low nibble of header byte 6.
fn image(mapper: u16, prg16: u8, chr8: u8, flags6: u8) -> Vec<u8> {
    let m = mapper.to_le_bytes();
    let mut rom = vec![0u8; 16 + usize::from(prg16) * 0x4000 + usize::from(chr8) * 0x2000];
    rom[..4].copy_from_slice(b"NES\x1a");
    rom[4] = prg16;
    rom[5] = chr8;
    rom[6] = (m[0] << 4) | flags6;
    rom[7] = (m[0] & 0xF0) | 0x08;
    rom[8] = m[1] & 0x0F;
    if chr8 == 0 {
        rom[11] = 0x07; // 8 KiB of CHR-RAM
    }
    rom
}

/// The PPU's side of the hooks, as `Ppu::read_vram` and `Ppu::write_vram` have it.
struct Ciram([u8; 0x800]);

impl Ciram {
    fn write(&mut self, board: &mut dyn Mapper, addr: u16, value: u8) {
        if !board.nametable_write(addr, value) {
            self.0[usize::from(board.nametable_address(addr)) & 0x7FF] = value;
        }
    }

    fn read(&self, board: &mut dyn Mapper, addr: u16) -> u8 {
        board
            .nametable_fetch(addr)
            .unwrap_or_else(|| self.0[usize::from(board.nametable_address(addr)) & 0x7FF])
    }
}

/// Which of the four tables hold the same memory under `mirroring`: for each, the
/// last one written that it shares.
fn promised(mirroring: Mirroring) -> [u8; 4] {
    match mirroring {
        Mirroring::Horizontal => [1, 1, 3, 3],
        Mirroring::Vertical => [2, 3, 2, 3],
        Mirroring::SingleScreenA | Mirroring::SingleScreenB => [3; 4],
        Mirroring::FourScreen => [0, 1, 2, 3],
        Mirroring::MapperControlled => panic!("a board reports no arrangement"),
    }
}

/// Write the four tables in order and compare what reads back with the
/// arrangement the board reports.
fn check(board: &mut dyn Mapper) -> Result<(), String> {
    let mut ciram = Ciram([0; 0x800]);
    let mirroring = board.current_mirroring();
    for offset in [0u16, 0x3FF] {
        for table in 0..4u8 {
            ciram.write(board, 0x2000 + u16::from(table) * 0x400 + offset, table);
        }
        let seen = [0u16, 1, 2, 3].map(|t| ciram.read(board, 0x2000 + t * 0x400 + offset));
        if seen != promised(mirroring) {
            return Err(format!("{mirroring:?} at +{offset:#05x} reads {seen:?}"));
        }
    }
    Ok(())
}

/// Writes that reach every register these boards have: their decoded address
/// lines, with the values that flip the bits a mirroring select can sit in.
fn register_writes() -> impl Iterator<Item = (u16, u8)> {
    let windows = [
        0x4100u16, 0x4120, 0x4800, 0x5000, 0x5800, 0x6000, 0x6800, 0x7000, 0x8000, 0x8800, 0x9000,
        0x9800, 0xA000, 0xB000, 0xC000, 0xD000, 0xE000, 0xF000,
    ];
    windows.into_iter().flat_map(|base| {
        (0..16u16)
            .chain([0x20, 0x40, 0x80, 0x100])
            .flat_map(move |low| {
                [0x01u8, 0x00, 0x02, 0x03, 0x20, 0x10, 0x40].map(|v| (base + low, v))
            })
    })
}

#[test]
fn every_v3_8_0_board_gives_the_arrangement_it_reports() {
    let mut wrong = Vec::new();
    for &(mapper, prg16, chr8) in BOARDS {
        for (header, flags6) in [("horizontal", 0u8), ("vertical", 1), ("four-screen", 8)] {
            let what = format!("mapper {mapper}, {header} header");
            let (_, mut board) = parse(&image(mapper, prg16, chr8, flags6))
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            let board = board.as_mut();
            if let Err(e) = check(board) {
                wrong.push(format!("{what}, power-on: {e}"));
                continue;
            }
            let mut seen = vec![board.current_mirroring()];
            for (addr, value) in register_writes() {
                board.cpu_write(addr, value);
                if !seen.contains(&board.current_mirroring()) {
                    seen.push(board.current_mirroring());
                    if let Err(e) = check(board) {
                        wrong.push(format!("{what}, ${addr:04X} = {value:#04x}: {e}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A four-screen bit must not freeze a board whose register selects the
/// arrangement: the MMC3 ignores `$A000` when it is built with four screens.
#[test]
fn a_four_screen_header_leaves_the_mirroring_register_working() {
    for mapper in [14u16, 123, 126, 187, 198, 263, 287, 512, 516] {
        let &(_, prg16, chr8) = BOARDS.iter().find(|b| b.0 == mapper).unwrap();
        let (_, mut board) = parse(&image(mapper, prg16, chr8, 8)).unwrap();
        if mapper == 14 {
            board.cpu_write(0xA131, 0x02); // the MMC3 half of the board
        }
        // 263 reorders the data bus: the chip's D0 is the written D1.
        let horizontal = if mapper == 263 { 2 } else { 1 };
        for (value, want) in [
            (horizontal, Mirroring::Horizontal),
            (0, Mirroring::Vertical),
        ] {
            board.cpu_write(0xA000, value);
            assert_eq!(board.current_mirroring(), want, "mapper {mapper}");
        }
    }
}

/// `T-FOUR-SCREEN-HOOKS`: released boards with the fault 262 had, which have
/// cartridges with four screens. Their own four pages never reach the PPU.
#[test]
#[ignore = "T-FOUR-SCREEN-HOOKS: the fix changes the picture of released boards"]
fn older_boards_with_four_screen_cartridges() {
    let mut wrong = Vec::new();
    for (mapper, prg16, chr8) in [(4u16, 8, 8), (99, 2, 2), (151, 8, 16), (206, 8, 8)] {
        let (_, mut board) = parse(&image(mapper, prg16, chr8, 8)).unwrap();
        assert_eq!(board.current_mirroring(), Mirroring::FourScreen);
        if let Err(e) = check(board.as_mut()) {
            wrong.push(format!("mapper {mapper}: {e}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
