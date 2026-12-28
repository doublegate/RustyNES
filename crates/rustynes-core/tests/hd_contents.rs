// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.3 (`T-HDPACK-CONTENT-AT-FETCH`): the bytes an HD pack names a tile by are those the
//! PPU fetched, and the debugger's record of a pixel names the tile and the row it is of.
#![cfg(all(feature = "hd-pack", feature = "debug-hooks"))]

use std::path::Path;

use rustynes_core::rustynes_ppu::HD_TILE_NONE;
use rustynes_core::{Buttons, Nes};

/// NROM with CHR-RAM: the background on, tile 0 everywhere.
fn chr_ram() -> Nes {
    let mut rom = vec![0u8; 16 + 0x4000];
    rom[..5].copy_from_slice(b"NES\x1A\x01");
    // Two vertical blanks, then $2001 = $0A; JMP *.
    let code = [
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0xA9, 0x0A, 0x8D, 0x01, 0x20,
        0x4C, 0x0F, 0xC0,
    ];
    rom[16..16 + code.len()].copy_from_slice(&code);
    rom[16 + 0x3FFD] = 0xC0;
    let mut nes = Nes::from_rom(&rom).expect("NROM");
    for addr in 0..16 {
        nes.debug_poke_ppu(addr, 0xF1);
    }
    for _ in 0..5 {
        nes.run_frame();
    }
    nes
}

/// A tile is written over in the middle of the picture, as a game that switches CHR banks
/// there does to it. The top is of the old one, the bottom of the new one.
#[test]
fn a_tile_changed_in_mid_picture_is_two_tiles() {
    let mut nes = chr_ram();
    while nes.bus().ppu().scanline() != 100 {
        nes.step_instruction();
    }
    for addr in 0..16 {
        nes.debug_poke_ppu(addr, 0xF2);
    }
    nes.run_frame();
    let shown = |line: usize| {
        let rec = nes.hd_tile_source()[line * 256 + 96];
        assert_eq!(rec.chr_addr, 0, "one address");
        nes.hd_tile_contents()[usize::from(rec.content)]
    };
    // Line 0 is the next picture's by now.
    for line in (1..240).filter(|&line| line != 100) {
        let want = if line < 100 { 0xF1 } else { 0xF2 };
        assert_eq!(shown(line), [want; 16], "line {line}");
    }
}

/// The two records of a background pixel, the HD pack's and the debugger's, name one tile,
/// in every column and at every fine scroll.
#[test]
fn both_records_name_the_same_tile_and_row() {
    let rom = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/ghost/ghost_demo.nes");
    let mut nes = Nes::from_rom(&std::fs::read(rom).expect("the demo")).expect("loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    nes.set_pixel_provenance(true);
    let mut scrolls = std::collections::BTreeSet::new();
    let mut compared = 0;
    for _ in 0..200 {
        nes.set_buttons(0, Buttons::RIGHT);
        nes.run_frame();
        let prov = nes.pixel_provenance().expect("armed");
        for y in 1..240u16 {
            for x in 0..256u16 {
                let hd = nes.hd_tile_source()[usize::from(y) * 256 + usize::from(x)];
                if hd.is_sprite || hd.chr_addr == HD_TILE_NONE {
                    continue;
                }
                let p = prov.get(x.into(), y.into()).expect("on screen");
                assert_eq!(
                    p.pattern_addr,
                    hd.chr_addr | u16::from(hd.offset_y),
                    "{x},{y}"
                );
                assert_eq!(p.fine_y, hd.offset_y, "{x},{y}");
                assert_eq!(u16::from(p.fine_y), y % 8, "the demo scrolls sideways only");
                let column = (p.nt_addr & 31) * 8 + u16::from(hd.offset_x);
                assert_eq!(column % 8, (x + u16::from(p.fine_x)) % 8);
                scrolls.insert(p.fine_x);
                compared += 1;
            }
        }
    }
    assert!(
        compared > 100_000 && scrolls.len() == 8,
        "{compared} {scrolls:?}"
    );
}

/// v3.8.3: after a load the debugger's record names the tiles that were fetched before it,
/// not those of the moment that was left.
#[test]
fn the_debugger_names_the_waiting_tiles_after_a_load() {
    let rom = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/ghost/ghost_demo.nes");
    let mut nes = Nes::from_rom(&std::fs::read(rom).expect("the demo")).expect("loads");
    nes.set_hd_tile_telemetry(false);
    nes.set_pixel_provenance(true);
    for _ in 0..12 {
        nes.run_frame();
    }
    for column in 0..32 {
        nes.debug_poke_ppu(0x2000 + column, 2 + u8::try_from(column).unwrap() % 4);
    }
    while nes.bus().ppu().scanline() != 261 || nes.bus().ppu().dot() <= 336 {
        nes.step_instruction();
    }
    let state = nes.snapshot();
    let line = |nes: &mut Nes| {
        while nes.bus().ppu().scanline() != 1 {
            nes.step_instruction();
        }
        let prov = nes.pixel_provenance().expect("armed");
        (0..256)
            .map(|x| {
                prov.get(x, 0)
                    .map(|p| (p.nt_addr, p.at_addr, p.pattern_addr))
            })
            .collect::<Vec<_>>()
    };
    let whole = line(&mut nes);
    while nes.bus().ppu().scanline() != 100 {
        nes.step_instruction();
    }
    nes.restore(&state).expect("its own state");
    assert_eq!(line(&mut nes), whole);
}
