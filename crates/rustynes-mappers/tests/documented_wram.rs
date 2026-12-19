// SPDX-License-Identifier: GPL-3.0-or-later
//! Boards whose nesdev wiki page documents `$6000-$7FFF` RAM must have it.
//!
//! v2.7.2 made a board with nothing at `$6000-$7FFF` read open bus there
//! instead of a made-up `$00` (core audit §5.5). Comparing the commercial-ROM
//! suite on `main` and on that change exposed five boards whose MODEL had no
//! RAM there while the hardware does. For them `$00` and open bus are equally
//! wrong -- writes vanished either way -- and the fix is the RAM:
//!
//! | mapper | wiki (`nesdev_wiki/INES_Mapper_NNN.xhtml`) | save |
//! | --- | --- | --- |
//! | 156 | "CPU $6000-$7FFF: 8 KiB RAM" | if the header says battery |
//! | 177 | "8 KiB of battery-backed WRAM at CPU $6000-$7FFF" | always |
//! | 227 | the FW-01 variant "adds 8 KiB battery-backed WRAM" | present only with a battery header |
//! | 241 | "8 KiB of WRAM at CPU $6000-$7FFF that can be battery-backed" | if the header says battery |
//! | 245 | "an MMC3 clone with 8 KiB of battery-backed WRAM" | always |

// Byte patterns: keeping the low byte is the intent.
#![allow(clippy::cast_possible_truncation)]

use rustynes_mappers::parse;

/// iNES 1.0 image, 256 KiB PRG, with or without the battery bit, and either
/// CHR-RAM or 128 KiB of CHR-ROM (mapper 156 requires ROM).
fn image(mapper: u8, battery: bool, chr_rom: bool) -> Vec<u8> {
    let mut h = [0u8; 16];
    h[0..4].copy_from_slice(b"NES\x1A");
    h[4] = 16;
    h[5] = if chr_rom { 16 } else { 0 };
    h[6] = ((mapper & 0x0F) << 4) | if battery { 0x02 } else { 0 };
    h[7] = mapper & 0xF0;
    let mut v = h.to_vec();
    v.extend((0..16usize * 0x4000).map(|i| (i as u8) | 0x80));
    if chr_rom {
        v.extend((0..16usize * 0x2000).map(|i| i as u8));
    }
    v
}

fn build(mapper: u8, battery: bool) -> Box<dyn rustynes_mappers::Mapper> {
    parse(&image(mapper, battery, false))
        .or_else(|_| parse(&image(mapper, battery, true)))
        .map_or_else(|e| panic!("mapper {mapper}: {e:?}"), |(_c, m)| m)
}

fn holds_writes(m: &mut Box<dyn rustynes_mappers::Mapper>) -> bool {
    for a in 0x6000u16..=0x7FFF {
        m.cpu_write(a, (a as u8) ^ 0x3C);
    }
    (0x6000u16..=0x7FFF).all(|a| !m.cpu_read_unmapped(a) && m.cpu_read(a) == (a as u8) ^ 0x3C)
}

#[test]
fn documented_wram_holds_writes_and_is_saved_per_the_wiki() {
    // (mapper, RAM without a battery header?, saved without a battery header?)
    for (n, ram_always, saved_always) in [
        (156u8, true, false),
        (177, true, true),
        (227, false, false),
        (241, true, false),
        (245, true, true),
    ] {
        let mut m = build(n, true);
        assert!(
            holds_writes(&mut m),
            "mapper {n}: battery header -> RAM at $6000"
        );
        assert_eq!(
            m.sram().len(),
            0x2000,
            "mapper {n}: battery header -> 8 KiB save"
        );

        let mut m = build(n, false);
        assert_eq!(
            holds_writes(&mut m),
            ram_always,
            "mapper {n}: RAM without a battery header"
        );
        assert_eq!(
            m.sram().len(),
            if saved_always { 0x2000 } else { 0 },
            "mapper {n}: save without a battery header"
        );
    }
}

#[test]
fn a_save_state_from_before_the_ram_is_refused() {
    for n in [156u8, 177, 227, 241, 245] {
        let mut m = build(n, true);
        m.cpu_write(0x6000, 0x5A);
        let blob = m.save_state();
        let mut fresh = build(n, true);
        fresh
            .load_state(&blob)
            .unwrap_or_else(|e| panic!("{n}: current blob: {e:?}"));
        assert_eq!(fresh.cpu_read(0x6000), 0x5A, "mapper {n}: RAM round-trips");

        // The same blob without its trailing 8 KiB, stamped with the previous
        // version where the board versions its blob (227 shares a file-wide
        // version and is told apart by length).
        let mut old = blob[..blob.len() - 0x2000].to_vec();
        if n == 245 {
            // The MMC3-clone family's pre-RAM format is v1. It is no longer
            // "current minus one": v2.9.7 moved the family to v3 (the A12
            // filter byte), and v2 already carried the RAM.
            old[0] = 1;
        } else if n != 227 {
            old[0] -= 1;
        }
        // It loaded with the RAM zeroed until v2.9.8, which reads the current
        // layout only (ADR 0042).
        let mut o = build(n, true);
        assert!(
            o.load_state(&old).is_err(),
            "mapper {n}: a pre-v2.7.2 blob must be refused"
        );
    }
}

/// The v3.8.0 boards whose page documents PRG-RAM without saying a battery
/// keeps it: the RAM is always there, and always described to a host, but is a
/// save only when the header says so.
///
/// `sram()` is "the RAM in the `$6000` window", which the libretro memory map
/// publishes (achievements and cheat searches read it); `save_data()` is what a
/// battery save persists. A board without a battery still has the first.
#[test]
fn v3_8_0_work_ram_is_exposed_and_saved_only_with_a_battery() {
    // (mapper, PRG KiB, CHR-ROM KiB, RAM bytes, CPU address of its first byte)
    const CASES: &[(u16, usize, usize, usize, u16)] = &[
        (55, 48, 8, 0x0800, 0x7000),
        (103, 128, 0, 0x4000, 0x6000),
        (125, 128, 0, 0x2000, 0xC000),
        (167, 1024, 0, 0x2000, 0x6000),
        (190, 256, 128, 0x2000, 0x6000),
        (329, 1024, 0, 0x8000, 0x6000),
        (346, 64, 0, 0x2000, 0x6000),
        (522, 128, 0, 0x2000, 0xC000),
    ];
    for &(mapper, prg_kib, chr_kib, ram, base) in CASES {
        for battery in [false, true] {
            let mut img = vec![0u8; 16 + (prg_kib + chr_kib) * 1024];
            img[..4].copy_from_slice(b"NES\x1A");
            img[4] = u8::try_from(prg_kib / 16).unwrap();
            img[5] = u8::try_from(chr_kib / 8).unwrap();
            let m = mapper.to_le_bytes();
            img[6] = (m[0] << 4) | (u8::from(battery) << 1);
            img[7] = (m[0] & 0xF0) | 0x08; // NES 2.0
            img[8] = m[1];
            img[11] = if chr_kib == 0 { 0x07 } else { 0 };
            let (_cart, mut b) = parse(&img).unwrap_or_else(|e| panic!("mapper {mapper}: {e}"));
            let what = format!("mapper {mapper}, battery {battery}");

            assert_eq!(b.sram().len(), ram, "{what}: the RAM a host sees");
            assert_eq!(b.sram_mut().len(), ram, "{what}: the same, mutable");
            // The window never claims more than the CPU sees from `base`: 103
            // splits its 16 KiB and 329 banks its 32 KiB, both past 8 KiB.
            assert_eq!(b.sram_cpu_window(), (base, ram.min(0x2000)), "{what}");
            b.cpu_write(base, 0x5A);
            assert_eq!(b.cpu_read(base), 0x5A, "{what}: RAM at {base:#06x}");
            assert_eq!(b.sram()[0], 0x5A, "{what}: the RAM the CPU writes");

            // 190's page: its RAM "is not battery backed".
            let saved = if battery && mapper != 190 { ram } else { 0 };
            assert_eq!(b.save_data().len(), saved, "{what}: the save");
            assert_eq!(b.save_data_mut().len(), saved, "{what}: the save, mutable");
        }
    }
}

/// Mapper 52's work RAM is a save only when the header has the battery bit. A
/// header that declares volatile RAM gets the RAM, and nothing to write to a
/// battery file.
#[test]
fn mapper_52_saves_its_ram_only_with_a_battery() {
    for (battery, ram_byte) in [(false, 0x07u8), (true, 0x70)] {
        let mut img = vec![0u8; 16 + 256 * 1024];
        img[..4].copy_from_slice(b"NES\x1A");
        img[4] = 8;
        img[5] = 16;
        img[6] = 0x40 | (u8::from(battery) << 1);
        img[7] = 0x38; // NES 2.0
        img[10] = ram_byte;
        let (_cart, mut b) = parse(&img).unwrap();
        b.cpu_write(0x7123, 0x5A);
        assert_eq!(b.cpu_read(0x7123), 0x5A, "battery {battery}");
        assert_eq!(b.sram()[0x1123], 0x5A, "battery {battery}: a host sees it");
        let saved = if battery { 0x2000 } else { 0 };
        assert_eq!(b.save_data().len(), saved, "battery {battery}");
        assert_eq!(b.save_data_mut().len(), saved, "battery {battery}, mutable");
    }
}
