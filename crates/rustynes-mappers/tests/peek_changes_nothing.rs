// SPDX-License-Identifier: GPL-3.0-or-later
//! `Mapper::cpu_peek` answers what a read would and leaves the board as it was (v3.8.3).
//!
//! The debugger, the disassembler, cheats that compare and an HD pack that watches
//! memory all look at the CPU's address space through it, some of them every frame. On a
//! board whose reads do something (an interrupt acknowledged, an address latch that steps
//! on, a bank chosen by the address) the default, which is a read, let the onlooker
//! change the game. Every board is asked here, with registers in use, so one added later
//! is too.

#![allow(clippy::cast_possible_truncation)]

use std::panic::{self, AssertUnwindSafe};

use rustynes_mappers::{Mapper, parse};

/// NES 2.0 image of no board yet ([`put_board`]): 256 KiB of PRG-ROM and 128 KiB of
/// CHR-ROM, or 8 KiB of CHR-RAM, with 8 KiB of PRG-RAM.
fn image(chr_rom: bool) -> Vec<u8> {
    let mut h = [0u8; 16];
    h[0..4].copy_from_slice(b"NES\x1A");
    h[4] = 16;
    h[5] = if chr_rom { 16 } else { 0 };
    h[10] = 0x07;
    h[11] = if chr_rom { 0 } else { 0x07 };
    let mut v = h.to_vec();
    v.extend((0..16 * 0x4000usize).map(|i| (i ^ (i >> 8) ^ (i >> 13)) as u8));
    if chr_rom {
        v.extend((0..16 * 0x2000usize).map(|i| (i ^ (i >> 7)) as u8));
    }
    v
}

const fn put_board(image: &mut [u8], mapper: u16, sub: u8) {
    image[6] = ((mapper & 0x0F) as u8) << 4;
    image[7] = (mapper & 0xF0) as u8 | 0x08;
    image[8] = ((mapper >> 8) as u8 & 0x0F) | (sub << 4);
}

struct Lfsr(u64);
impl Lfsr {
    const fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Writes all over the register space, with time passing.
fn use_registers(m: &mut dyn Mapper, rng: &mut Lfsr) {
    for _ in 0..200 {
        let r = rng.next();
        let addr = match r & 3 {
            0 => 0x4020 + (r >> 8) as u16 % if r & 4 == 0 { 0x10 } else { 0x1FE0 },
            1 => 0x6000 + (r >> 8) as u16 % 0x2000,
            _ => 0x8000 | (r >> 8) as u16,
        };
        m.cpu_write(addr, (r >> 32) as u8);
        for _ in 0..(r >> 40) & 7 {
            m.notify_cpu_cycle();
        }
    }
    // An interrupt that a read acknowledges has to be waiting to be lost.
    for _ in 0..0x1_0000 {
        if m.irq_pending() {
            break;
        }
        m.notify_cpu_cycle();
    }
}

/// The addresses looked at: every register in reach, and enough of the plain memory.
fn addresses() -> impl Iterator<Item = u16> {
    let register = |a: u16| matches!(a, 0x4020..=0x40FF | 0x5000..=0x51FF | 0xFF80..=0xFFFF);
    let sample = |a: u16| {
        a & 0xFF == 0xFF
            || if a < 0x8000 {
                a & 0x0F < 4
            } else {
                a & 0xFF < 2
            }
    };
    (0x4020..=0xFFFFu16).filter(move |&a| register(a) || sample(a))
}

/// What a peek at any address changed on the board, or a different answer from the read
/// that follows it.
fn offence(m: &mut dyn Mapper) -> Option<String> {
    let state = |m: &dyn Mapper| (m.save_state(), m.irq_pending());
    let before = state(m);
    for addr in addresses() {
        m.cpu_peek(addr);
    }
    if state(m) != before {
        m.load_state(&before.0).expect("its own state");
        let first = addresses().find(|&addr| {
            m.cpu_peek(addr);
            state(m) != before
        });
        return Some(format!("a peek at {first:04X?} changed the board"));
    }
    for addr in addresses() {
        let peeked = m.cpu_peek(addr);
        let unmapped = m.cpu_read_unmapped(addr);
        let read = m.cpu_read(addr);
        if !unmapped && peeked != read {
            return Some(format!(
                "a peek at ${addr:04X} says {peeked:02X}, a read {read:02X}"
            ));
        }
    }
    None
}

#[test]
fn a_peek_changes_no_board() {
    let mut asked = 0;
    let mut wrong = Vec::new();
    let mut images = [true, false].map(image);
    for mapper in 0u16..4096 {
        for sub in 0..16 {
            for img in &mut images {
                put_board(img, mapper, sub);
                let Ok(Ok((_, mut m))) = panic::catch_unwind(|| parse(img)) else {
                    continue;
                };
                asked += 1;
                let mut rng = Lfsr(0x9E37_79B9 ^ u64::from(mapper) << 20 ^ u64::from(sub));
                let found = panic::catch_unwind(AssertUnwindSafe(|| {
                    use_registers(&mut *m, &mut rng);
                    offence(&mut *m)
                }));
                match found {
                    Ok(None) => {}
                    Ok(Some(what)) => wrong.push(format!("{mapper}.{sub}: {what}")),
                    Err(_) => wrong.push(format!("{mapper}.{sub}: a panic")),
                }
            }
        }
    }
    assert!(asked > 400, "only {asked} boards were asked");
    wrong.dedup();
    assert!(
        wrong.is_empty(),
        "{} of {asked}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
