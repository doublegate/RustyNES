// SPDX-License-Identifier: GPL-3.0-or-later
//! No board may index past the end of a ROM that is smaller than its bank.
//!
//! NES 2.0 states a ROM's size as `2^e * m`, so a file may honestly declare 8 KiB of PRG-ROM
//! or 1 KiB of CHR-ROM, and a hostile one may declare anything down to a byte. A board that
//! works its bank count out as `(len / BANK).max(1)` and then reads `bank * BANK + offset`
//! runs off the end of such a chip: a panic in the first frame (v3.8.4; 30 mapper and size
//! pairs did it, the reset vector among the reads).
//!
//! [`rustynes_mappers::parse`] fills the chip up for the boards that need it (`least_rom`), and
//! this sweep is what finds one that is missing there: every mapper number, with many sizes of
//! both chips, driven through register writes and reads over the whole of both buses. A board
//! may refuse an image; it may not panic. That the others are left alone is in
//! `small_rom_banks.rs`.

// Byte and address patterns: keeping the low bits is the intent.
#![allow(clippy::cast_possible_truncation)]

use std::panic::{self, AssertUnwindSafe};

use rustynes_mappers::{Mapper, MapperFrameEvents, parse};

/// Every mapper number a board is built for lies below this (682 is the highest).
const MAPPERS: u16 = 700;

/// `2^e * (2m + 1)` as the header's size byte.
const fn exp(e: u8, m: u8) -> u8 {
    e << 2 | m
}

/// PRG-ROM sizes: a byte, and from 512 bytes up through odd bank counts to 160 KiB.
const PRG: [u8; 20] = [
    exp(0, 0),
    exp(9, 0),
    exp(10, 0),
    exp(10, 1),
    exp(11, 0),
    exp(12, 0),
    exp(12, 1),
    exp(13, 0),
    exp(11, 3),
    exp(12, 2),
    exp(12, 3),
    exp(13, 1),
    exp(13, 2),
    exp(13, 3),
    exp(14, 0),
    exp(14, 1),
    exp(14, 2),
    exp(15, 0),
    exp(15, 1),
    exp(15, 2),
];

/// CHR-ROM sizes; the last, 0, is no CHR-ROM at all.
const CHR: [u8; 20] = [
    exp(0, 0),
    exp(3, 0),
    exp(4, 1),
    exp(8, 0),
    exp(9, 0),
    exp(10, 0),
    exp(10, 1),
    exp(11, 0),
    exp(11, 1),
    exp(12, 0),
    exp(12, 1),
    exp(8, 3),
    exp(11, 2),
    exp(12, 2),
    exp(10, 3),
    exp(13, 0),
    exp(13, 1),
    exp(13, 3),
    exp(15, 1),
    0xFF,
];

const fn size_of(code: u8) -> usize {
    if code == 0xFF {
        0
    } else {
        (1usize << (code >> 2)) * (2 * (code & 3) as usize + 1)
    }
}

fn image(mapper: u16, submapper: u8, prg: u8, chr: u8, flags6: u8) -> Vec<u8> {
    let mut h = [0u8; 16];
    h[..4].copy_from_slice(b"NES\x1A");
    h[4] = prg;
    h[5] = if chr == 0xFF { 0 } else { chr };
    h[6] = ((mapper & 0x0F) as u8) << 4 | flags6;
    h[7] = (mapper & 0xF0) as u8 | 0x08;
    h[8] = (mapper >> 8) as u8 | submapper << 4;
    h[9] = if chr == 0xFF { 0x0F } else { 0xFF };
    h[10] = 0x07;
    h[11] = if chr == 0xFF { 0x07 } else { 0 };
    let mut v = h.to_vec();
    v.extend((0..size_of(prg)).map(prg_byte));
    v.extend((0..size_of(chr)).map(chr_byte));
    v
}

const fn prg_byte(i: usize) -> u8 {
    (i ^ (i >> 8) ^ (i >> 13)) as u8
}

const fn chr_byte(i: usize) -> u8 {
    (i ^ (i >> 7)) as u8
}

/// Xorshift64: a fixed, dependency-free stimulus sequence.
struct Rng(u64);

impl Rng {
    const fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn read_both_buses(m: &mut dyn Mapper) {
    for a in (0x4020..=0xFFFFu16).step_by(0x3FD).chain([0xFFFC, 0xFFFF]) {
        let _ = m.cpu_peek(a);
        let _ = m.cpu_read(a);
    }
    for a in (0..=0x2FFFu16).step_by(0xFB).chain([0x1FFF, 0x2FFF]) {
        let _ = m.ppu_peek(a);
        let _ = m.ppu_read(a);
        let _ = m.ppu_read_sprite(a);
        let _ = m.chr_phys(a);
        let _ = m.nametable_fetch(a | 0x2000);
        let _ = m.bg_pattern_peek(a & 0x1FFF);
    }
}

fn drive(m: &mut dyn Mapper) {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    read_both_buses(m);
    for round in 0..160u32 {
        let r = rng.next();
        // Registers sit all over $4020-$FFFF; most of them at the bottom of a page, and most
        // boards' in $8000-$FFFF.
        let addr = r as u16;
        let addr = if r & 1 << 20 == 0 {
            addr & 0xF0FF
        } else {
            addr
        };
        let addr = if addr < 0x4020 { addr | 0x8000 } else { addr };
        let value = match r >> 24 & 3 {
            0 => 0xFF,
            1 => 1 << (r >> 32 & 7),
            _ => (r >> 40) as u8,
        };
        m.cpu_write(addr, value);
        m.ppu_write((r >> 48) as u16 & 0x2FFF, value);
        for _ in 0..4 {
            m.notify_cpu_cycle();
        }
        m.notify_a12(round & 1 == 0);
        m.notify_scanline_start();
        m.notify_frame_event(MapperFrameEvents::default());
        let _ = m.mix_audio();
        let _ = m.irq_pending();
        if round % 4 == 0 {
            read_both_buses(m);
        }
    }
    let _ = m.debug_info();
    let state = m.save_state();
    let _ = m.load_state(&state);
    read_both_buses(m);
}

#[test]
fn no_board_reads_past_a_small_rom() {
    // Keep the default hook quiet while each board runs under `catch_unwind`; the failures
    // are collected and reported together below.
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let mut failures = Vec::new();
    let (mut ran, mut refused) = (0u32, 0u32);
    for mapper in 0..MAPPERS {
        // Each size of one chip against a plain size of the other, then both small.
        let pairs = PRG
            .iter()
            .flat_map(|&p| [(p, exp(13, 0)), (p, 0xFF)])
            .chain(CHR.iter().map(|&c| (exp(15, 0), c)))
            .chain(CHR.iter().map(|&c| (exp(17, 0), c)))
            .chain([(exp(13, 0), exp(9, 0)), (exp(13, 1), exp(10, 1))]);
        for (i, (p, c)) in pairs.enumerate() {
            // All 16 submappers, each with other sizes from one mapper number to the next.
            let submapper = ((i + usize::from(mapper)) % 16) as u8;
            let img = image(mapper, submapper, p, c, (i % 2) as u8);
            let run = panic::catch_unwind(AssertUnwindSafe(|| match parse(&img) {
                Ok((_cart, mut m)) => {
                    drive(&mut *m);
                    true
                }
                Err(_) => false,
            }));
            match run {
                Ok(true) => ran += 1,
                Ok(false) => refused += 1,
                Err(e) => failures.push(format!(
                    "{mapper}/{submapper}: PRG {} CHR {}: {}",
                    size_of(p),
                    size_of(c),
                    e.downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| e.downcast_ref::<&str>().copied())
                        .unwrap_or("")
                )),
            }
        }
    }
    panic::set_hook(default_hook);
    println!("{ran} images ran, {refused} refused");
    assert!(
        failures.is_empty(),
        "{} of {} images panicked:\n{}",
        failures.len(),
        ran + refused,
        failures.join("\n")
    );
    assert!(ran > 5_000, "the sweep must reach the boards: {ran}");
}
