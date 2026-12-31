//! Fuzz target for mapper register writes.
//!
//! For every mapper number, synthesizes an NES 2.0 image with chips of a plain or an
//! odd size (v3.8.4; it was 23 mappers with one size each)
//! and then feeds arbitrary `(addr, value)` write sequences to the mapper.
//! Validates no panics / OOB indexing across bank-register, IRQ-counter, and
//! audio-register write paths.
//!
//! Particularly catches:
//!   - OOB indexing in mapper bank tables (PRG/CHR bank selectors).
//!   - Arithmetic overflow in IRQ counters (MMC3, MMC5, VRC4/6, FME-7, N163).
//!   - Bad mirroring / nametable layout writes.
//!
//! Run with:
//!     cargo install cargo-fuzz
//!     cargo +nightly fuzz run mapper_writes
//!
//! Per `docs/testing-strategy.md` §Layer 5.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rustynes_mappers::{parse, Mapper};

/// PRG-ROM and CHR-ROM sizes as NES 2.0 size bytes (`2^(b >> 2) * (2 * (b & 3) + 1)`): the
/// plain ones first, then chips smaller than a bank and odd bank counts (v3.8.4).
const PRG_SIZES: [u8; 8] = [15 << 2, 17 << 2, 14 << 2, 13 << 2, 14 << 2 | 1, 13 << 2 | 1, 9 << 2, 0];
const CHR_SIZES: [u8; 8] = [13 << 2, 16 << 2, 0xFF, 12 << 2, 10 << 2, 13 << 2 | 1, 9 << 2, 0];

/// The mapper numbers a board may have; an unassigned one is refused by `parse`.
const MAPPERS: u16 = 700;

const fn size_of(code: u8) -> usize {
    if code == 0xFF {
        0
    } else {
        (1 << (code >> 2)) * (2 * (code & 3) as usize + 1)
    }
}

/// An NES 2.0 image for any mapper number, with either chip in any of the sizes above; a
/// CHR-ROM size of `$FF` is 8 KiB of CHR-RAM.
fn synth_rom(mapper: u16, submapper: u8, prg: u8, chr: u8) -> Vec<u8> {
    let [lo, hi] = mapper.to_le_bytes();
    let no_chr = chr == 0xFF;
    let mut bytes = vec![0u8; 16 + size_of(prg) + size_of(chr)];
    bytes[..4].copy_from_slice(b"NES\x1A");
    bytes[4] = prg;
    bytes[5] = if no_chr { 0 } else { chr };
    bytes[6] = lo << 4;
    bytes[7] = (lo & 0xF0) | 0x08;
    bytes[8] = hi | submapper << 4;
    bytes[9] = if no_chr { 0x0F } else { 0xFF };
    bytes[10] = 0x07;
    bytes[11] = if no_chr { 0x07 } else { 0 };
    bytes
}

fn build_mapper(head: [u8; 4]) -> Option<Box<dyn Mapper>> {
    let mapper = u16::from_le_bytes([head[0], head[1]]) % MAPPERS;
    let prg = PRG_SIZES[usize::from(head[2] & 7)];
    let chr = CHR_SIZES[usize::from(head[2] >> 3 & 7)];
    let rom = synth_rom(mapper, head[3] & 0x0F, prg, chr);
    parse(&rom).ok().map(|(_cart, m)| m)
}

fuzz_target!(|data: &[u8]| {
    // Four bytes choose the board and its chips (`build_mapper`); the rest are
    // (addr_lo, addr_hi, value) triples.
    let Some(&head) = data.first_chunk::<4>() else {
        return;
    };
    let Some(mut mapper) = build_mapper(head) else {
        return;
    };

    let mut i = 4;
    while i + 2 < data.len() {
        let addr = u16::from(data[i]) | (u16::from(data[i + 1]) << 8);
        let value = data[i + 2];
        // Only $4020-$FFFF is the cartridge window on the CPU side; clip
        // there so we don't shoot into the PPU/APU register space.
        let addr_cpu = addr | 0x4020;
        mapper.cpu_write(addr_cpu, value);
        // Mix in a sprinkling of PPU bus pokes too (pattern table is $0000-$1FFF,
        // nametables $2000-$3EFF -- the mapper only writes CHR-RAM and some
        // mappers absorb nametable writes via `nametable_write`).
        let addr_ppu = addr & 0x3FFF;
        mapper.ppu_write(addr_ppu, value);
        // Tickle the IRQ-clocking notifications so VRC/N163/FME-7 IRQ
        // counters are exercised.
        mapper.notify_cpu_cycle();
        if (value & 0x80) != 0 {
            // Bit 7 of the data byte randomly drives A12 high; bit 6 low.
            mapper.notify_a12((value & 0x40) != 0);
        }
        if (value & 0x20) != 0 {
            mapper.notify_scanline_start();
        }
        if (value & 0x10) != 0 {
            mapper.notify_vblank();
        }
        // Periodic reads to flush bank-table accesses.
        let _ = mapper.cpu_read(addr_cpu);
        let _ = mapper.ppu_read(addr_ppu);
        i += 3;
    }
});
