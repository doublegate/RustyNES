// SPDX-License-Identifier: GPL-3.0-or-later
//! `rn_step_instruction` returns the cycles that went by, a DMA's among them (v3.8.4).

// The C functions are what is tested.
#![allow(unsafe_code)]

use rustynes_cosim::{rn_close, rn_cycle, rn_open, rn_step_instruction};

#[test]
fn a_step_is_the_difference_of_the_cycle_counter() {
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..6].copy_from_slice(b"NES\x1A\x01\x01");
    // LDA #$02 / STA $4014 / NOP / JAM
    rom[16..23].copy_from_slice(&[0xA9, 0x02, 0x8D, 0x14, 0x40, 0xEA, 0x02]);
    rom[16 + 0x3FFD] = 0xC0;
    // SAFETY: the pointer and length are the vector's, which outlives the call.
    let handle = unsafe { rn_open(rom.as_ptr(), rom.len(), 0) };
    assert!(!handle.is_null());
    let mut steps = Vec::new();
    for _ in 0..6 {
        // SAFETY: `handle` is live until `rn_close` below.
        let (before, took, after) = unsafe {
            (
                rn_cycle(handle),
                rn_step_instruction(handle),
                rn_cycle(handle),
            )
        };
        assert_eq!(u64::from(took), after - before);
        steps.push(took);
    }
    // SAFETY: opened above and closed once.
    unsafe { rn_close(handle) };
    assert_eq!(steps[..2], [2, 4]);
    assert!(
        (515..=516).contains(&steps[2]),
        "NOP behind the DMA: {steps:?}"
    );
    assert_eq!(steps[4..], [0, 0], "jammed");
}
