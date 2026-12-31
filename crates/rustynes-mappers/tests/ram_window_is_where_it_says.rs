// SPDX-License-Identifier: GPL-3.0-or-later
//! `Mapper::sram_cpu_window` names the address the cartridge's RAM is at (v3.8.4).
//!
//! The libretro memory map, `RetroAchievements` and cheat searches go by it, and so does the
//! place of a trainer. A board that inherits `$6000` and has its RAM elsewhere shows them the
//! wrong bytes. Where a board's RAM answers at power-on, or after the writes that open it on
//! some boards, its first bytes have to be found at the address the board names.

// Byte and address patterns: keeping the low bits is the intent.
#![allow(clippy::cast_possible_truncation)]

use rustynes_mappers::{Mapper, parse};

fn image(mapper: u16, submapper: u8, prg16: u8) -> Vec<u8> {
    let mut v = vec![0u8; 16 + usize::from(prg16) * 0x4000 + 0x8000];
    v[..4].copy_from_slice(b"NES\x1A");
    v[4] = prg16;
    v[5] = 4;
    v[6] = (mapper as u8) << 4 | 0x02;
    v[7] = (mapper as u8 & 0xF0) | 0x08;
    v[8] = (mapper >> 8) as u8 | submapper << 4;
    v[10] = 0x70;
    v
}

/// The writes that open a RAM which is closed at power-on, by board.
fn open(mapper: u16, m: &mut dyn Mapper) {
    let writes: &[(u16, u8)] = match mapper {
        4 => &[(0x8000, 0x20), (0xA001, 0xF0)],
        80 | 207 => &[(0x7EF8, 0xA3), (0x7EF9, 0xA3)],
        82 => &[(0x7EF7, 0xCA), (0x7EF8, 0x69), (0x7EF9, 0x84)],
        _ => &[],
    };
    for &(addr, value) in writes {
        m.cpu_write(addr, value);
    }
}

#[test]
fn a_board_s_ram_is_at_the_address_it_names() {
    const MARK: [u8; 8] = [0x5A, 0xC3, 0x17, 0xE8, 0x2D, 0x94, 0x71, 0xBE];
    let mut wrong = Vec::new();
    let mut seen = 0;
    for mapper in 0..700u16 {
        for submapper in 0..3 {
            for prg16 in [2, 8] {
                let Ok((_, mut m)) = parse(&image(mapper, submapper, prg16)) else {
                    continue;
                };
                if m.sram().len() < MARK.len() {
                    continue;
                }
                m.sram_mut()[..MARK.len()].copy_from_slice(&MARK);
                open(mapper, &mut *m);
                let at = |m: &mut dyn Mapper, start: u16| {
                    (0u16..).zip(MARK).all(|(i, b)| m.cpu_peek(start + i) == b)
                };
                let (named, len) = m.sram_cpu_window();
                if at(&mut *m, named) {
                    seen += 1;
                    // As many bytes from there as it says are the RAM's, in its order.
                    let len = len.min(m.sram().len());
                    assert!(len > 0, "{mapper}/{submapper} names an empty window");
                    let last = m.sram().get(len - 1).copied();
                    let end = named + (len - 1) as u16;
                    m.sram_mut()[len - 1] = 0xA6;
                    if Some(m.cpu_peek(end)) != Some(0xA6) {
                        wrong.push(format!("{mapper}/{submapper}: {len} bytes, {last:?}"));
                    }
                } else if let Some(found) = (0x4020..=0xFFF8u16)
                    .step_by(8)
                    .find(|&start| at(&mut *m, start))
                {
                    wrong.push(format!(
                        "{mapper}/{submapper}, {prg16} x 16K: at ${found:04X}, not ${named:04X}"
                    ));
                }
            }
        }
    }
    wrong.dedup();
    assert!(
        wrong.is_empty(),
        "{} of them:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(seen > 300, "the RAM must answer: {seen}");
}
