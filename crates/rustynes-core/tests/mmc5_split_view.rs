// SPDX-License-Identifier: GPL-3.0-or-later
//! `T-DEBUGGER-MMC5-SPLIT-PEEK`: the debugger's nametable views during an MMC5
//! vertical split, checked against the picture the PPU drew.
//!
//! The MMC5 (nesdev "MMC5", "Vertical split mode") replaces the background's
//! nametable and CHR bank tile by tile. The view used to read through the state
//! left by whichever tile was being fetched, so stopping inside the split drew
//! all four nametables from `ExRAM`, and stopping outside it drew them properly.

use rustynes_core::Nes;

/// Columns left of this are in the split.
const SPLIT: usize = 10;

/// The first split column compared. The PPU fetches a line's columns 0 and 1 at
/// the end of the line before, and the emulation answers those two fetches with
/// the split row of the line they are made on, so the picture has them one line
/// late, as the chip does (`the_first_two_columns_of_a_split_are_a_line_late`). It is
/// not a property of the view, which draws the table as it is stored.
const FIRST: usize = 2;

/// A program that fills CIRAM and `ExRAM` with different tiles, turns the split
/// on over the ten left columns with CHR bank 3, shows the background and loops.
fn rom() -> Vec<u8> {
    #[rustfmt::skip]
    let code: Vec<u8> = vec![
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,             // SEI CLD LDX #$FF TXS
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // wait for vblank, twice
        0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA9, 0x00, 0x8D, 0x01, 0x51,             // $5101 = 0: 8 KiB CHR
        0x8D, 0x27, 0x51, 0x8D, 0x05, 0x51,       // $5127 = 0, $5105 = 0
        0x8D, 0x01, 0x52,                         // $5201 = 0: no scroll
        0xA9, 0x02, 0x8D, 0x04, 0x51,             // $5104 = 2: ExRAM writable
        0xA2, 0x00,                               // ExRAM[i] = i
        0x8A, 0x9D, 0x00, 0x5C, 0x9D, 0x00, 0x5D,
        0x9D, 0x00, 0x5E, 0x9D, 0x00, 0x5F, 0xE8, 0xD0, 0xF0,
        0xA9, 0x00, 0x8D, 0x04, 0x51,             // $5104 = 0: split allowed
        0xA9, 0x03, 0x8D, 0x02, 0x52,             // $5202 = 3
        0xA9, 0x8A, 0x8D, 0x00, 0x52,             // $5200 = on, left, 10
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA2, 0x00,                               // palette[i] = i + 1
        0xE8, 0x8E, 0x07, 0x20, 0xE0, 0x20, 0xD0, 0xF8,
        0xA9, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA0, 0x04, 0xA2, 0x00,                   // NT0[i] = i ^ $55
        0x8A, 0x49, 0x55, 0x8D, 0x07, 0x20, 0xE8, 0xD0, 0xF7, 0x88, 0xD0, 0xF4,
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // wait for vblank
        0xA9, 0x00, 0x8D, 0x00, 0x20,             // $2000 = 0
        0x8D, 0x05, 0x20, 0x8D, 0x05, 0x20,       // no scroll
        0xA9, 0x0A, 0x8D, 0x01, 0x20,             // background on
    ];
    let mut rom = vec![0u8; 16 + 0x8000 + 0x8000];
    rom[..8].copy_from_slice(b"NES\x1a\x02\x04\x50\x00");
    // The last 8 KiB bank, which the MMC5 maps at $E000 at power-on.
    let bank = 16 + 0x6000;
    rom[bank..bank + code.len()].copy_from_slice(&code);
    let loop_at = 0xE000 + u16::try_from(code.len()).unwrap();
    let [lo, hi] = loop_at.to_le_bytes();
    rom[bank + code.len()..bank + code.len() + 3].copy_from_slice(&[0x4C, lo, hi]);
    rom[bank + 0x1FFC..bank + 0x1FFE].copy_from_slice(&[0x00, 0xE0]);
    for (i, b) in rom[16 + 0x8000..].iter_mut().enumerate() {
        let [lo, hi, ..] = i.to_le_bytes();
        *b = lo.wrapping_mul(31) ^ hi.wrapping_mul(0x4D) ^ (lo >> 3);
    }
    rom
}

/// Step to line 100, within a few dots of `dot`.
fn stop_at(nes: &mut Nes, dot: u16) {
    for _ in 0..200_000 {
        nes.step_instruction();
        let p = nes.ppu_snapshot();
        if p.scanline == 100 && (dot..dot + 16).contains(&p.dot) {
            return;
        }
    }
    panic!("line 100 dot {dot} never reached");
}

/// The tiles of rows 2-27 in `cols`, as pixels.
fn tiles(picture: &[u8], cols: std::ops::Range<usize>) -> Vec<&[u8]> {
    (16..224)
        .map(|y| &picture[(y * 256 + cols.start * 8) * 4..(y * 256 + cols.end * 8) * 4])
        .collect()
}

#[test]
fn the_views_show_the_bytes_the_ppu_fetched() {
    let mut nes = Nes::from_rom(&rom()).expect("loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    let drawn = nes.framebuffer().to_vec();
    // Dot 24: the PPU is fetching tiles inside the split. Dot 200: outside.
    let views: Vec<_> = [24, 200]
        .into_iter()
        .map(|dot| {
            stop_at(&mut nes, dot);
            let before = nes.snapshot();
            let main = nes.nametable_rgba(0);
            let split = nes.split_nametable_rgba().expect("a split is on");
            assert!(nes.has_split_nametable());
            assert!(
                nes.snapshot() == before,
                "dot {dot}: the view changed the machine"
            );
            (main, split)
        })
        .collect();
    for (i, (main, split)) in views.iter().enumerate() {
        assert!(
            tiles(main, SPLIT..32) == tiles(&drawn, SPLIT..32),
            "stop {i}: the main table differs from the picture"
        );
        assert!(
            tiles(split, FIRST..SPLIT) == tiles(&drawn, FIRST..SPLIT),
            "stop {i}: the split's table differs from the picture"
        );
    }
    assert!(views[0] == views[1], "the views depend on the dot");
    assert!(
        tiles(&views[0].0, 0..SPLIT) != tiles(&views[0].1, 0..SPLIT),
        "the fixture must tell the two apart"
    );
}

/// `T-MMC5-SPLIT-PREFETCH-ROW`: a line's columns 0 and 1 are fetched at the end of the line
/// before, and the split's line counter goes up after that. The wiki's analysis of the chip
/// (`Talk:MMC5`, pin 30) puts it at PPU cycle 336, "Incrementing the V-Split Scanline
/// Counter". So the two columns show the split's row of the line before.
#[test]
fn the_first_two_columns_of_a_split_are_a_line_late() {
    let mut nes = Nes::from_rom(&rom()).expect("loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    let drawn = nes.framebuffer().to_vec();
    let split = nes.split_nametable_rgba().expect("a split is on");
    let row = |picture: &[u8], y: usize, x: std::ops::Range<usize>| {
        picture[(y * 256 + x.start) * 4..(y * 256 + x.end) * 4].to_vec()
    };
    let mut told_apart = 0;
    for y in 1..240 {
        assert!(
            row(&drawn, y, 0..16) == row(&split, y - 1, 0..16),
            "line {y}"
        );
        assert!(row(&drawn, y, 16..80) == row(&split, y, 16..80), "line {y}");
        told_apart += usize::from(row(&split, y, 0..16) != row(&split, y - 1, 0..16));
    }
    assert!(told_apart > 200, "the fixture must tell the lines apart");
}

/// Without a split there is nothing to draw.
#[test]
fn no_split_no_split_view() {
    let mut nes = Nes::from_rom(&rom()).expect("loads");
    assert!(!nes.has_split_nametable(), "not enabled at power-on");
    assert!(nes.split_nametable_rgba().is_none());
}
