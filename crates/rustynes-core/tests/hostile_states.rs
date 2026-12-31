//! Save states no console wrote (v3.8.3).
//!
//! Each one is a real state with one field replaced. Every section on its own is
//! well formed, so what refuses it is a check of the value against the rest of the
//! machine. Accepted, each of them stalls the emulator or panics later, in a place
//! that has nothing to do with the load.

use rustynes_core::data_recorder::TapeMode;
use rustynes_core::{Nes, VsDualSystem};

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

/// v3.8.4: a jammed console stands still, and a frame that does not run is no history. It
/// filled the rewind buffer with one state and pushed out the play before the jam.
#[test]
fn a_jammed_console_keeps_its_rewind_history() {
    let mut image = rom();
    // INC $00 / BNE / INC $01 / BNE, about 17 frames of it, then a JAM.
    image[16..25].copy_from_slice(&[0xE6, 0, 0xD0, 0xFC, 0xE6, 1, 0xD0, 0xF8, 0x02]);
    let mut nes = Nes::from_rom(&image).expect("the program");
    nes.enable_rewind();
    while !nes.is_jammed() {
        nes.run_frame();
    }
    let (len, bytes) = (nes.rewind_len(), nes.rewind_bytes_used());
    assert!(len > 10, "the play before it: {len}");
    for _ in 0..100 {
        nes.run_frame();
    }
    assert_eq!((nes.rewind_len(), nes.rewind_bytes_used()), (len, bytes));
    // The newest entry is of the frame that jammed, the one before it of a running one.
    nes.rewind_step_back();
    assert!(nes.rewind_step_back() && !nes.is_jammed());
}

/// v3.8.4: a cabinet's step back brings both pictures, and their colour indices, which the
/// composite filters and the phones draw from, are of the same frame.
#[test]
fn a_cabinet_s_step_back_brings_the_colour_indices_too() {
    let mut image = vec![0u8; 16 + 0x1_0000];
    image[..16].copy_from_slice(&[
        0x4E, 0x45, 0x53, 0x1A, 4, 0, 0x30, 0x69, 0, 0, 0, 7, 0, 0x50, 0, 0,
    ]);
    // LDX #$3F / STX $2006 / LDX #0 / STX $2006 / STA $2007 / ADC #1 / JMP: the backdrop
    // changes all the time.
    let code = [
        0xA2, 0x3F, 0x8E, 0x06, 0x20, 0xA2, 0x00, 0x8E, 0x06, 0x20, 0x8D, 0x07, 0x20, 0x69, 0x01,
        0x4C, 0x00, 0x80,
    ];
    for half in image[16..].as_chunks_mut::<0x8000>().0 {
        half[..code.len()].copy_from_slice(&code);
        half[0x7FFB] = 0x80;
        half[0x7FFD] = 0x80;
        half[0x7FFF] = 0x80;
    }
    let mut dual = VsDualSystem::from_rom(&image).expect("a cabinet");
    dual.enable_rewind();
    let pictures = |dual: &VsDualSystem| {
        [dual.main(), dual.sub()].map(|nes| nes.bus().ppu().index_framebuffer().to_vec())
    };
    for _ in 0..5 {
        dual.run_frame();
    }
    // What a load of this moment shows. (The indices are worked out from the colours, and two
    // of the chip's colours may be one on the screen.)
    let mut loaded = VsDualSystem::from_rom(&image).expect("a cabinet");
    loaded.restore(&dual.snapshot()).expect("its own state");
    let then = pictures(&loaded);
    dual.run_frame();
    assert_ne!(pictures(&dual), then);
    assert!(dual.rewind_step_back() && dual.rewind_step_back());
    assert_eq!(pictures(&dual), then);
}

/// v3.8.4: a state taken anywhere in a line whose sprites are being looked for loads again:
/// the decoder's check of the evaluation's place knows every one a console stands at.
#[test]
fn a_state_inside_the_sprite_evaluation_loads() {
    let mut image = rom();
    // LDA #$1E / STA $2001 / JMP $C000: rendering on; OAM is zeros, so lines 1-8 are full.
    image[16..24].copy_from_slice(&[0xA9, 0x1E, 0x8D, 0x01, 0x20, 0x4C, 0x00, 0xC0]);
    let mut nes = Nes::from_rom(&image).expect("the image parses");
    for _ in 0..4 {
        nes.run_frame();
    }
    let mut states = 0;
    for _ in 0..3 {
        while nes.bus().ppu().scanline() != 0 {
            nes.step_instruction();
        }
        while nes.bus().ppu().scanline() < 12 {
            let state = nes.snapshot();
            nes.restore(&state).expect("its own state");
            states += 1;
            nes.step_instruction();
        }
    }
    assert!(states > 1_000, "{states}");
}

/// v3.8.4: a chip of another region does not go into this machine, whose clock divider stays
/// the cartridge's.
#[test]
fn a_state_of_another_region_is_refused() {
    let mut pal = rom();
    pal[7] = 0x08;
    pal[12] = 1;
    let mut pal = Nes::from_rom(&pal).expect("the image parses");
    pal.run_frame();
    let mut nes = console();
    refused(&mut nes, &pal.snapshot(), "a PAL console's state");
    refused(&mut pal, &nes.snapshot(), "an NTSC console's state");
}

/// v3.8.4: a host's nonsense sample rate is held to what the APU can make, so the console
/// can load its own state, before and after a power cycle.
#[test]
fn any_sample_rate_makes_a_console_that_loads_its_own_state() {
    for region in 0..=3 {
        let mut image = rom();
        image[7] = 0x08;
        image[12] = region;
        for rate in [0, 1, 1_662_607, 1_773_448, 1_789_774, u32::MAX] {
            let mut nes = Nes::from_rom_with_sample_rate(&image, rate).expect("parses");
            for _ in 0..2 {
                nes.run_frame();
                let state = nes.snapshot();
                nes.restore(&state).expect("its own state");
                nes.power_cycle();
            }
        }
    }
}

/// v3.8.4: the bus's own restore, public beside the console's, checks the PPU's clock too.
#[test]
fn the_bus_refuses_a_clock_without_room() {
    let mut nes = console();
    let good = nes.snapshot();
    // Where the clock stands is not known here: every eight bytes in turn, but for the RAM's.
    let at = body(&good, "BUS ");
    let mut refused = 0;
    for i in (at..at + 0x20).chain(at + 0x7F8..at + 0x880) {
        let mut bad = good.clone();
        bad[i..i + 8].copy_from_slice(&(u64::MAX - 8).to_le_bytes());
        if nes.bus_mut().restore(&bad).is_err() {
            refused += 1;
        } else {
            // Whatever it was, the PPU still runs.
            let dots = nes.bus().ppu().frame();
            nes.run_frame();
            nes.run_frame();
            assert!(nes.bus().ppu().frame() > dots, "byte {i}");
        }
        nes.restore(&good).expect("its own state");
    }
    assert!(refused > 0);
}
