// SPDX-License-Identifier: GPL-3.0-or-later
//! What a chip smaller than its board's window shows (v3.8.4).
//!
//! `parse` fills such a chip up for the boards that would read past its end, and only for
//! those (`least_rom`). The others wrap it themselves, in two ways, and a chip filled up for
//! them would turn one into the other: a change of the picture of images that ran before.

use rustynes_mappers::{Mapper, parse};

/// An NES 2.0 image whose sizes are `2^e * (2m + 1)`: every 1 KiB is full of its own number.
fn board(mapper: u16, submapper: u8, prg: (u8, u8), chr: (u8, u8)) -> Box<dyn Mapper> {
    let [lo, hi] = mapper.to_le_bytes();
    let mut v = vec![0u8; 16];
    v[..4].copy_from_slice(b"NES\x1A");
    v[4] = prg.0 << 2 | prg.1;
    v[5] = chr.0 << 2 | chr.1;
    v[6] = lo << 4;
    v[7] = lo & 0xF0 | 0x08;
    v[8] = hi | submapper << 4;
    v[9] = 0xFF;
    v[10] = 7;
    for (e, m) in [prg, chr] {
        let kib = (1usize << (e - 10)) * (2 * usize::from(m) + 1);
        v.extend((0..kib).flat_map(|k| [u8::try_from(k % 251).unwrap(); 1024]));
    }
    parse(&v).expect("a board").1
}

/// Three banks of CHR-ROM on an MMC3: `ABCC`, as three banks of anything are on it.
#[test]
fn an_mmc3_shows_three_banks_as_before() {
    let mut m = board(4, 0, (15, 0), (10, 1));
    let seen: Vec<u8> = (0..8)
        .map(|bank| {
            m.cpu_write(0x8000, 2);
            m.cpu_write(0x8001, bank);
            m.ppu_read(0x1000)
        })
        .collect();
    assert_eq!(seen, [0, 1, 2, 2, 0, 1, 2, 2]);
}

/// The same chip on a board that counts banks modulo their number: `ABCABC`.
#[test]
fn a_vrc_shows_three_banks_as_before() {
    let mut m = board(23, 3, (15, 0), (10, 1));
    let seen: Vec<u8> = (0..6)
        .map(|bank| {
            m.cpu_write(0xB000, bank);
            m.ppu_read(0)
        })
        .collect();
    assert_eq!(seen, [0, 1, 2, 0, 1, 2]);
}

/// The offsets an HD pack names tiles by stay inside the chip.
#[test]
fn a_small_chip_keeps_its_offsets() {
    let m = board(4, 0, (15, 0), (12, 0));
    for addr in (0..0x2000).step_by(0x100) {
        assert!(m.chr_phys(addr).expect("CHR-ROM") < 0x1000, "${addr:04X}");
    }
}

/// A board that needs the chip filled up: three banks and the last one again, and the 8 KiB
/// of an NROM twice.
#[test]
fn a_chip_that_is_filled_up_is_mirrored() {
    let mut m = board(46, 0, (15, 0), (10, 1));
    let seen: Vec<u8> = (0..8u16).map(|k| m.ppu_read(k * 0x400)).collect();
    assert_eq!(seen, [0, 1, 2, 2, 0, 1, 2, 2]);
    let mut m = board(0, 0, (13, 0), (13, 0));
    let seen = [0x8000, 0xA000, 0xBC00, 0xC000, 0xE000, 0xFC00].map(|at| m.cpu_read(at));
    assert_eq!(seen, [0, 0, 7, 0, 0, 7]);
}
