//! Save states no console wrote (v3.8.3).
//!
//! Each one is a real state with one field replaced. Every section on its own is
//! well formed, so what refuses it is a check of the value against the rest of the
//! machine. Accepted, each of them stalls the emulator or panics later, in a place
//! that has nothing to do with the load.

use rustynes_core::Nes;
use rustynes_core::data_recorder::TapeMode;

/// NROM whose program strobes the controllers for ever.
fn rom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1;
    rom[5] = 1;
    // LDA #1; STA $4016; LSR A; STA $4016; JMP $C000
    let code = [
        0xA9, 1, 0x8D, 0x16, 0x40, 0x4A, 0x8D, 0x16, 0x40, 0x4C, 0, 0xC0,
    ];
    rom[16..16 + code.len()].copy_from_slice(&code);
    for v in [0x3FFA, 0x3FFC, 0x3FFE] {
        rom[16 + v + 1] = 0xC0;
    }
    rom
}

fn console() -> Nes {
    let mut nes = Nes::from_rom(&rom()).expect("the image parses");
    for _ in 0..3 {
        nes.run_frame();
    }
    nes
}

/// Where the body of section `tag` starts.
fn body(state: &[u8], tag: &str) -> usize {
    state
        .windows(4)
        .position(|w| w == tag.as_bytes())
        .expect("the section")
        + 9
}

fn refused(nes: &mut Nes, bad: &[u8], what: &str) {
    let before = nes.snapshot();
    assert!(before != bad, "{what}: fixture");
    assert!(nes.restore(bad).is_err(), "{what}: accepted");
    assert!(nes.snapshot() == before, "{what}: the console moved");
    nes.run_frame();
}

#[test]
fn a_cycle_counter_ahead_of_the_master_clock_is_refused() {
    let mut nes = console();
    let state = nes.snapshot();
    let at = body(&state, "BUS ");
    assert_eq!(state[at..at + 8], nes.cycle().to_le_bytes(), "fixture");
    for cycle in [nes.cpu().master_clock() + 1, 10_000_000_000, u64::MAX] {
        let mut bad = state.clone();
        bad[at..at + 8].copy_from_slice(&cycle.to_le_bytes());
        refused(&mut nes, &bad, "a cycle count no clock could have reached");
    }
}

#[test]
fn a_frame_counter_ahead_of_the_master_clock_is_refused() {
    let mut nes = console();
    let state = nes.snapshot();
    let ppu = body(&state, "PPU ");
    let frame = nes.frame().to_le_bytes();
    // Eight bytes in the section that read as the frame counter does, and move it.
    let at = (ppu..state.len() - 8)
        .filter(|&at| state[at..at + 8] == frame)
        .find(|&at| {
            let mut other = state.clone();
            other[at] ^= 0x40;
            let mut n = console();
            n.restore(&other).is_ok() && n.frame() == nes.frame() ^ 0x40
        })
        .expect("the frame counter");
    let mut bad = state;
    bad[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    refused(&mut nes, &bad, "a frame count no clock could have reached");
}

/// The recorder's clock check exists so that no one write to `$4016` fills an hour of
/// tape. A cycle counter from nowhere did the same.
#[test]
fn a_tape_recording_from_cycle_zero_to_nowhere_is_refused() {
    let mut nes = console();
    nes.set_data_recorder_attached(true);
    nes.set_tape_mode(TapeMode::Recording);
    nes.run_frame();
    let state = nes.snapshot();
    let mut bad = state;
    let at = body(&bad, "BUS ");
    bad[at..at + 8].copy_from_slice(&10_000_000_000u64.to_le_bytes());
    refused(&mut nes, &bad, "a recording with an hour still to store");
}

/// v3.8.3: a step back is one jump in time, for whoever counts them.
#[test]
fn a_step_back_is_one_jump() {
    let mut nes = console();
    nes.enable_rewind();
    for _ in 0..5 {
        nes.run_frame();
    }
    let before = nes.timeline_generation();
    let mut looked = 0;
    let mut at = 0;
    assert!(nes.rewind_step_back_with(|nes| {
        looked += 1;
        at = nes.frame();
    }));
    assert_eq!(nes.timeline_generation(), before + 1);
    assert_eq!((looked, at), (1, nes.frame() + 1), "at the picture's end");
}

/// v3.8.3 (review on #859): a breakpoint on the instruction a step back lands on does not
/// cut off the picture that is drawn for it, and stays set.
#[cfg(feature = "debug-hooks")]
#[test]
fn a_step_back_draws_its_picture_past_a_breakpoint() {
    let mut nes = console();
    nes.enable_rewind();
    for _ in 0..5 {
        nes.run_frame();
    }
    let mut twin = console();
    twin.enable_rewind();
    for _ in 0..5 {
        twin.run_frame();
    }
    assert!(twin.rewind_step_back());
    nes.add_breakpoint(twin.cpu().pc);
    let mut at = 0;
    assert!(nes.rewind_step_back_with(|nes| at = nes.frame()));
    assert_eq!((at, nes.frame()), (twin.frame() + 1, twin.frame()));
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(twin.cpu().pc), "still set");
}
