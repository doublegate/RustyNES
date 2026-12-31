// SPDX-License-Identifier: GPL-3.0-or-later
//! A board's save state with one impossible field is refused, or harmless.
//!
//! A state is a file. A value no console can hold, restored raw, passes the load and fails on
//! a later clock or fetch, when the restore's rollback can no longer help. The cases in
//! `docs/mappers.md` (trap 12) were found one by one; this sweep (v3.8.4) sets one field at a
//! time to the ends of its range in every board's state and runs the board on. One at a
//! time, because a state that is wrong everywhere is refused by its first check, or has one
//! bad field hide another.

// Byte and address patterns: keeping the low bits is the intent.
#![allow(clippy::cast_possible_truncation)]

use std::panic::{self, AssertUnwindSafe};

use rustynes_mappers::{Mapper, MapperFrameEvents, parse};

/// How much of a state's two ends is swept. The registers are there; between them lie the
/// RAM chips, whose bytes may be anything.
const ENDS: usize = 420;

fn image(mapper: u16, submapper: u8, chr8: u8) -> Vec<u8> {
    let mut v = vec![0u8; 16];
    v[..4].copy_from_slice(b"NES\x1A");
    v[4] = 8;
    v[5] = chr8;
    v[6] = (mapper as u8) << 4;
    v[7] = (mapper as u8 & 0xF0) | 0x08;
    v[8] = (mapper >> 8) as u8 | submapper << 4;
    v[10] = 0x07;
    v[11] = if chr8 == 0 { 0x07 } else { 0 };
    let len = 8 * 0x4000 + usize::from(chr8) * 0x2000;
    v.extend((0..len).map(|i| (i ^ (i >> 9)) as u8));
    v
}

/// Registers written until interrupts, sound and banks are in use.
fn play(m: &mut dyn Mapper) {
    let mut r = 0x2545_F491_4F6C_DD1Du64;
    for _ in 0..600 {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        m.cpu_write((0x4020 | r as u16) & 0xF87F | 0x4020, (r >> 24) as u8);
        m.notify_cpu_cycle();
    }
}

fn run_on(m: &mut dyn Mapper) {
    for i in 0..48u16 {
        m.notify_cpu_cycle();
        m.notify_a12(i & 1 == 0);
        m.notify_scanline_start();
        m.notify_frame_event(MapperFrameEvents::default());
        let _ = m.mix_audio();
        let _ = m.irq_pending();
        let _ = m.cpu_read(0x5000 | i << 6);
        let _ = m.cpu_read(0x6000 + i * 0x355);
        let _ = m.ppu_read(i * 0xAB);
        let _ = m.nametable_fetch(0x2000 + i * 0x55);
    }
    let _ = m.cpu_read(0xFFFC);
    m.ppu_write(0x1234, 1);
    let _ = m.debug_info();
}

#[test]
fn a_board_state_with_one_impossible_field_does_not_panic() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let mut failures = Vec::new();
    let (mut boards, mut loaded) = (0u32, 0u32);
    for mapper in 0..700u16 {
        for (submapper, chr8) in [(0, 4), (1, 4), (0, 0)] {
            let img = image(mapper, submapper, chr8);
            let Ok((_, mut source)) = parse(&img) else {
                continue;
            };
            play(&mut *source);
            let good = source.save_state();
            boards += 1;
            let ends = (0..good.len().min(ENDS))
                .chain(good.len().saturating_sub(ENDS).max(ENDS)..good.len());
            for at in ends {
                for bytes in [&[0xFFu8][..], &[0x7F], &[0xFF; 4], &[0, 0, 0, 0x80]] {
                    let mut blob = good.clone();
                    let Some(field) = blob.get_mut(at..at + bytes.len()) else {
                        continue;
                    };
                    field.copy_from_slice(bytes);
                    let run = panic::catch_unwind(AssertUnwindSafe(|| {
                        let ok = source.load_state(&blob).is_ok();
                        if ok {
                            run_on(&mut *source);
                        }
                        ok
                    }));
                    match run {
                        Ok(ok) => loaded += u32::from(ok),
                        Err(e) => {
                            failures.push(format!(
                                "{mapper}/{submapper}, {chr8} CHR, byte {at} = {bytes:02X?}: {}",
                                e.downcast_ref::<String>()
                                    .map(String::as_str)
                                    .or_else(|| e.downcast_ref::<&str>().copied())
                                    .unwrap_or("")
                            ));
                            source = parse(&img).expect("built before").1;
                        }
                    }
                }
            }
        }
    }
    panic::set_hook(default_hook);
    println!("{boards} boards, {loaded} states loaded");
    assert!(
        failures.is_empty(),
        "{} states panicked:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(boards > 400 && loaded > 100_000, "{boards}, {loaded}");
}
