//! Fuzz target for the save state of a Vs. `DualSystem` cabinet (`RVSD`), untrusted **file
//! input** (v3.8.3).
//!
//! The cabinet's container holds two consoles' states and the wiring between them, and its
//! frame loop runs one console until it has caught up with the other. `save_state` never
//! loads one. A case here is a list of patches, `(offset: u24 LE, value: u8)`, over a real
//! cabinet's state with both pictures cut out, as in that target. Accepted or refused, the
//! cabinet then runs a frame; one that does not come back is a libFuzzer timeout.
//!
//! Run with: `cargo +nightly fuzz run dual_save_state`

#![no_main]

use libfuzzer_sys::fuzz_target;
use rustynes_core::VsDualSystem;

/// A cabinet of two programs that strobe `$4016` for ever: NES 2.0, mapper 99, Vs.
/// hardware type 5, 32 KiB each.
fn rom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x1_0000];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 4;
    rom[6] = 0x30;
    rom[7] = 0x69;
    rom[11] = 0x07;
    rom[13] = 0x50;
    // LDA #2; STA $4016; ASL A; JMP $8002
    let code = [0xA9, 2, 0x8D, 0x16, 0x40, 0x0A, 0x4C, 0x02, 0x80];
    for half in rom[16..].chunks_exact_mut(0x8000) {
        half[..code.len()].copy_from_slice(&code);
        half[0x7FFB] = 0x80;
        half[0x7FFD] = 0x80;
        half[0x7FFF] = 0x80;
    }
    rom
}

/// The base state, and the offsets of the bytes outside the two pictures.
fn base() -> &'static (Vec<u8>, Vec<usize>) {
    static BASE: std::sync::OnceLock<(Vec<u8>, Vec<usize>)> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let mut dual = VsDualSystem::from_rom(&rom()).expect("the cabinet parses");
        for _ in 0..3 {
            dual.run_frame();
        }
        let state = dual.snapshot();
        let picture = dual.main_framebuffer().len();
        let mut offsets: Vec<usize> = (0..state.len()).collect();
        let sections: Vec<usize> = state
            .windows(4)
            .enumerate()
            .filter_map(|(at, w)| (w == b"APU ").then_some(at))
            .collect();
        // The picture ends the PPU section's fixed part: whatever its place, it is the
        // `picture` bytes within the 256 KiB before the next section.
        for end in sections {
            let from = end.saturating_sub(picture);
            offsets.retain(|at| !(from..end - 512).contains(at));
        }
        (state, offsets)
    })
}

fuzz_target!(|data: &[u8]| {
    let (state, offsets) = base();
    let mut state = state.clone();
    for p in data.chunks_exact(4) {
        let raw = u32::from_le_bytes([p[0], p[1], p[2], 0]);
        let at = offsets[usize::try_from(raw).expect("24 bits fit") % offsets.len()];
        state[at] = p[3];
    }
    if let Ok(mut dual) = VsDualSystem::from_rom(&rom()) {
        let _ = dual.restore(&state);
        dual.run_frame();
    }
});
