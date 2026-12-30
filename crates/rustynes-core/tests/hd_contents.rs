// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.3 (`T-HDPACK-CONTENT-AT-FETCH`): the bytes an HD pack names a tile by are those the
//! PPU fetched, and the debugger's record of a pixel names the tile and the row it is of.
#![cfg(all(feature = "hd-pack", feature = "debug-hooks"))]

use std::path::Path;

use rustynes_core::rustynes_ppu::HD_TILE_NONE;
use rustynes_core::{Buttons, Nes};

/// NROM with CHR-RAM: the background on, tile 0 everywhere.
fn chr_ram() -> Nes {
    let mut nes = nrom(false);
    for addr in 0..16 {
        nes.debug_poke_ppu(addr, 0xF1);
    }
    for _ in 0..5 {
        nes.run_frame();
    }
    nes
}

/// The same program, with CHR-RAM or with CHR-ROM, not run yet.
fn nrom(chr_rom: bool) -> Nes {
    let mut rom = vec![0u8; 16 + 0x4000];
    rom[..5].copy_from_slice(b"NES\x1A\x01");
    // Two vertical blanks, then $2001 = $0A; JMP *.
    let code = [
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0xA9, 0x0A, 0x8D, 0x01, 0x20,
        0x4C, 0x0F, 0xC0,
    ];
    rom[16..16 + code.len()].copy_from_slice(&code);
    rom[16 + 0x3FFD] = 0xC0;
    if chr_rom {
        rom[5] = 1;
        rom.resize(16 + 0x4000 + 0x2000, 0xF1);
    }
    Nes::from_rom(&rom).expect("NROM")
}

/// The bytes of the tile that pixel `at` shows.
fn tile_at(nes: &Nes, at: usize) -> [u8; 16] {
    nes.hd_tile_contents()[usize::from(nes.hd_tile_content_ids()[at])]
}

/// The debugger's ROM editor changes a tile of CHR-ROM, which keeps its number. What was
/// drawn before keeps its bytes.
#[test]
fn an_edited_tile_of_chr_rom_is_read_again() {
    let mut nes = nrom(true);
    for _ in 0..5 {
        nes.run_frame();
    }
    while nes.bus().ppu().scanline() != 100 {
        nes.step_instruction();
    }
    for offset in 0..16 {
        nes.debug_poke_rom(rustynes_core::RomSpace::Chr, offset, 0xF2)
            .expect("NROM offers its CHR-ROM");
    }
    nes.run_frame();
    for (line, want) in [(50, 0xF1), (99, 0xF1), (110, 0xF2), (239, 0xF2)] {
        let at = line * 256 + 96;
        assert_eq!(nes.hd_tile_source()[at].chr_tile_index, 0, "one number");
        assert_eq!(tile_at(&nes, at), [want; 16], "line {line}");
    }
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
        let at = line * 256 + 96;
        assert_eq!(nes.hd_tile_source()[at].chr_addr, 0, "one address");
        tile_at(&nes, at)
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

/// Review on #859: the tiles that wait in the shifters are named after a load only if they
/// are the ones there now. One written over since, or taken from the other table, is no
/// tile rather than a wrong one.
#[test]
fn a_tile_changed_after_its_prefetch_is_not_named_by_what_replaced_it() {
    let line_end = |nes: &mut Nes| {
        while !(nes.bus().ppu().scanline() == 261 && nes.bus().ppu().dot() > 336) {
            nes.step_instruction();
        }
    };
    let change: [fn(&mut Nes); 4] = [
        |_| {},
        |nes| (0..16).for_each(|a| nes.debug_poke_ppu(a, 0xF2)),
        |nes| (8..16).for_each(|a| nes.debug_poke_ppu(a, 0xF2)),
        |nes| rustynes_core::rustynes_cpu::Bus::write(nes.bus_mut(), 0x2000, 0x10),
    ];
    for (n, change) in change.into_iter().enumerate() {
        let mut nes = chr_ram();
        nes.set_pixel_provenance(true);
        line_end(&mut nes);
        change(&mut nes);
        let state = nes.snapshot();
        nes.restore(&state).expect("its own");
        while nes.bus().ppu().scanline() != 1 {
            nes.step_instruction();
        }
        let rec = nes.hd_tile_source()[1];
        let prov = nes.pixel_provenance().expect("armed").get(1, 0);
        let pattern = prov.expect("on screen").pattern_addr;
        if n == 0 {
            assert_eq!((rec.chr_addr, pattern & 0x1FF0), (0, 0), "unchanged: named");
            let tile = tile_at(&nes, 1);
            assert_eq!(tile, [0xF1; 16]);
        } else {
            assert_eq!(rec.chr_addr, HD_TILE_NONE, "case {n}");
            // The one behind it waited in the latches.
            let next = nes.hd_tile_source()[9];
            assert_eq!(next.chr_addr, HD_TILE_NONE, "case {n}: the second");
            assert_eq!(
                pattern,
                rustynes_core::rustynes_ppu::PATTERN_ADDR_NONE,
                "case {n}"
            );
        }
    }
}

/// Review on #859: a sprite's tile is one of the sprites' own banks, which an MMC5 has for
/// 8x16 sprites. Two sprites and the background there all use tile 0 of the same table.
#[test]
fn an_mmc5_sprites_bytes_are_from_its_own_banks() {
    // MMC5, 16 KiB PRG, 16 KiB CHR-ROM: 8 KiB of $11 and 8 KiB of $22.
    let mut rom = vec![0u8; 16 + 0x4000];
    rom[..8].copy_from_slice(b"NES\x1A\x01\x02\x50\x00");
    let store = |a: u8, addr: u16| [0xA9, a, 0x8D, addr.to_le_bytes()[0], addr.to_le_bytes()[1]];
    let mut code = vec![0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB];
    // 8 KiB CHR banks: set A (sprites) bank 1, set B (background) bank 0; all of OAM at
    // line 0, tile 0; then 8x16 sprites and both on.
    for (a, addr) in [
        (0, 0x5101),
        (1, 0x5127),
        (0, 0x512B),
        (0x20, 0x2000),
        (0x1E, 0x2001),
    ] {
        code.extend(store(a, addr));
    }
    let here = 0xE000 + u16::try_from(code.len()).expect("short");
    code.push(0x4C);
    code.extend(here.to_le_bytes());
    rom[16 + 0x2000..16 + 0x2000 + code.len()].copy_from_slice(&code);
    rom[16 + 0x3FFD] = 0xE0;
    rom.extend([[0x11u8; 0x2000], [0x22; 0x2000]].concat());
    let mut nes = Nes::from_rom(&rom).expect("MMC5");
    for _ in 0..5 {
        nes.run_frame();
    }
    for byte in 0..4 {
        nes.bus_mut()
            .debug_poke_oam(byte, [100, 0, 0, 80][usize::from(byte)]);
    }
    nes.run_frame();
    nes.run_frame();
    let line = 104 * 256;
    let tile = |sprite| {
        let at = (line..line + 256).find(|&at| {
            let rec = nes.hd_tile_source()[at];
            rec.is_sprite == sprite && rec.chr_addr != HD_TILE_NONE
        });
        tile_at(&nes, at.expect("drawn"))
    };
    assert_eq!((tile(false), tile(true)), ([0x11; 16], [0x22; 16]));
}
