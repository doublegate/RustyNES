// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.3, emulation epoch 16: what Reset drops, what a power-on fill reaches, and what the
//! host's settings do and do not change in the machine.

use rustynes_core::data_recorder::TapeMode;
use rustynes_core::{Nes, PowerOnConfig, PowerOnRam, VsDualSystem};

/// 16 KiB of PRG whose last 8 KiB, at `$E000`, are `code` at the offsets given; the
/// vectors are NMI, reset and IRQ. White tiles.
fn rom(mapper: u8, code: &[(usize, &[u8])], vectors: [u16; 3]) -> Vec<u8> {
    let mut rom = vec![0xEAu8; 16 + 0x4000 + 0x2000];
    rom[..16].fill(0);
    rom[..6].copy_from_slice(b"NES\x1A\x01\x01");
    rom[6] = mapper << 4;
    rom[7] = mapper & 0xF0;
    for (at, code) in code {
        rom[16 + 0x2000 + at..][..code.len()].copy_from_slice(code);
    }
    for (n, vector) in vectors.into_iter().enumerate() {
        rom[16 + 0x3FFA + n * 2..][..2].copy_from_slice(&vector.to_le_bytes());
    }
    rom[16 + 0x4000..].fill(0xFF);
    rom
}

/// Reset at each instruction of a program that enables an interrupt and is taken by it:
/// the first instruction after it is always the reset handler's, with nothing pushed.
/// Without the Reset the interrupt is taken at one of them.
#[test]
fn an_interrupt_latched_before_reset_is_gone() {
    // LDA #$80; STA $2000; JMP $E000: the NMI of the vertical blank.
    let nmi: &[u8] = &[0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x00, 0xE0];
    // CLI; the counter of mapper 69 to 8, then counting and its interrupt on; JMP *.
    let mut irq = vec![0x58];
    for (command, value) in [(0x0E, 0x08), (0x0F, 0x00), (0x0D, 0x81)] {
        irq.extend([
            0xA9, command, 0x8D, 0x00, 0x80, 0xA9, value, 0x8D, 0x00, 0xA0,
        ]);
    }
    irq.extend([0x4C, 0x1F, 0xE0]);
    let vectors = [0xE100, 0xE000, 0xE200];
    let handlers: [(usize, &[u8]); 2] = [(0x100, &[0x40]), (0x200, &[0x40])];
    for (mapper, main, handler) in [(0, nmi, 0xE100), (69, &irq, 0xE200)] {
        let image = rom(mapper, &[(0, main), handlers[0], handlers[1]], vectors);
        let mut nes = Nes::from_rom(&image).expect("the program");
        if mapper == 0 {
            for _ in 0..3 {
                nes.run_frame();
            }
            while nes.bus().ppu().scanline() != 240 {
                nes.step_instruction();
            }
        }
        let first = 0xE000 + if mapper == 0 { 2 } else { 1 };
        let mut taken = 0;
        for _ in 0..200 {
            let state = nes.snapshot();
            nes.reset();
            let s = nes.cpu().s;
            nes.step_instruction();
            assert_eq!((nes.cpu().pc, nes.cpu().s), (first, s), "mapper {mapper}");
            nes.restore(&state).expect("its own state");
            nes.step_instruction();
            taken += u32::from(nes.cpu().pc == handler);
        }
        assert!(
            taken > 0,
            "mapper {mapper}: no interrupt in the time looked at"
        );
    }
}

/// The mode of the frame counter is written again by Reset, and a state holds which it was.
#[test]
fn a_loaded_state_resets_as_the_machine_it_is_of() {
    for value in [0x00, 0x40, 0x80, 0xC0] {
        resets_as_the_machine_that_wrote(value);
    }
}

fn resets_as_the_machine_that_wrote(value: u8) {
    // LDX $00; BNE +7; INC $00; LDA #value; STA $4017; JMP *: once, for RAM outlives a Reset.
    let main: &[u8] = &[
        0xA6, 0x00, 0xD0, 0x07, 0xE6, 0x00, 0xA9, value, 0x8D, 0x17, 0x40, 0x4C, 0x0B, 0xE0,
    ];
    let image = rom(0, &[(0, main)], [0xE000; 3]);
    let mut nes = Nes::from_rom(&image).expect("NROM");
    for _ in 0..3 {
        nes.run_frame();
    }
    let mut other = Nes::from_rom(&image).expect("NROM");
    other.restore(&nes.snapshot()).expect("the same game");
    for nes in [&mut nes, &mut other] {
        nes.reset();
    }
    assert!(nes.snapshot() == other.snapshot());
    // Five steps have no interrupt: the flag tells the two sequences apart. Reset writes the
    // mode again and not the inhibit bit, so $40 has its interrupt back, in both machines
    // (blargg's `4017_timing` needs that). The program does not write $4017 again.
    let flag = if value & 0x80 == 0 { 0x40 } else { 0 };
    for nes in [&mut nes, &mut other] {
        for _ in 0..3 {
            nes.run_frame();
        }
        assert_eq!(nes.cpu_bus_peek(0x4015) & 0x40, flag, "{value:#04x}");
    }
}

/// The reset vector is read after the RAM came up, so what is on the bus before the first
/// instruction is the vector's high byte, however the console was built.
#[test]
fn a_power_on_fill_does_not_reach_the_bus() {
    // Nothing answers at $4018: the first opcode is what is on the bus, $40, an RTI.
    let image = rom(0, &[], [0x4018; 3]);
    for ram in [
        PowerOnRam::Zeroed,
        PowerOnRam::Filled(2),
        PowerOnRam::Seeded(7),
    ] {
        let config = PowerOnConfig { ram };
        let mut built = Nes::from_rom_with_power_on_config(&image, config).expect("NROM");
        let mut cycled = Nes::from_rom_with_power_on_config(&image, config).expect("NROM");
        cycled.power_cycle();
        assert_eq!(built.wram(), cycled.wram(), "{ram:?}");
        for nes in [&mut built, &mut cycled] {
            nes.step_instruction();
            assert!(!nes.is_jammed(), "{ram:?}");
        }
        assert!(built.snapshot() == cycled.snapshot(), "{ram:?}");
    }
}

fn idle() -> Vec<u8> {
    rom(0, &[(0, &[0x4C, 0x00, 0xE0])], [0xE000; 3])
}

/// As many lines more as were asked for, one included.
#[test]
fn extra_scanlines_are_as_many_as_asked_for() {
    let cycles = |lines: u16| {
        let mut nes = Nes::from_rom(&idle()).expect("NROM");
        nes.set_extra_scanlines(lines);
        nes.run_frame();
        let start = nes.cycle();
        for _ in 0..30 {
            nes.run_frame();
        }
        nes.cycle() - start
    };
    for lines in [1, 2, 7, 80] {
        let more = (cycles(lines) - cycles(0)) * 3;
        let want = u64::from(lines) * 341 * 30;
        assert!(more.abs_diff(want) <= 24, "{lines}: {more} dots for {want}");
    }
}

/// A Dendy's sound is as long as its picture.
#[test]
fn a_dendy_makes_its_sound_at_its_own_clock() {
    let mut image = idle();
    image[7] |= 0x08;
    image[12] = 3;
    let mut nes = Nes::from_rom_with_sample_rate(&image, 48_000).expect("NROM");
    let old = {
        // The rate a state of v3.8.2 has: the NTSC console's.
        let ntsc = Nes::from_rom_with_sample_rate(&idle(), 48_000).expect("NROM");
        let find = |s: &[u8], hz: f64| {
            let hz = hz.to_le_bytes();
            s.windows(8).position(|w| w == hz)
        };
        let mut state = nes.snapshot();
        let at = find(&state, 1_773_447.5).expect("the Dendy's clock");
        assert_eq!(find(&ntsc.snapshot(), 1_789_773.0).map(|_| ()), Some(()));
        state[at..at + 8].copy_from_slice(&1_789_773.0f64.to_le_bytes());
        state
    };
    for state in [None, Some(old)] {
        if let Some(state) = state {
            nes.restore(&state).expect("an older state");
        }
        let start = nes.cycle();
        let mut samples = 0;
        let mut buffer = vec![0.0; 8192];
        for _ in 0..100 {
            nes.run_frame();
            samples += nes.drain_audio_into(&mut buffer);
        }
        #[allow(clippy::cast_precision_loss)]
        let (want, samples) = (
            (nes.cycle() - start) as f64 * 48_000.0 / 1_773_447.5,
            samples as f64,
        );
        assert!((samples - want).abs() < 40.0, "{samples} for {want}");
    }
}

/// An overclocked CPU does not wind the tape faster.
#[test]
fn the_tape_runs_in_console_time() {
    let positions = |change: bool, overclock: u8| {
        let mut nes = Nes::from_rom(&idle()).expect("NROM");
        if !change {
            nes.set_cpu_overclock(overclock);
        }
        nes.set_data_recorder_attached(true);
        nes.set_tape_mode(TapeMode::Recording);
        let mut places = Vec::new();
        for n in 0..40 {
            if change && n % 10 == 0 {
                nes.set_cpu_overclock(if n % 20 == 0 { overclock } else { 1 });
            }
            nes.run_frame();
            if n == 25 {
                let state = nes.snapshot();
                nes.restore(&state).expect("its own state");
            }
            let cycle = nes.cycle();
            places.push(nes.data_recorder().expect("attached").position_at(cycle));
        }
        places
    };
    let stock = positions(false, 1);
    assert!(stock[39] > 25_000);
    for (change, overclock) in [(false, 2), (false, 4), (true, 3)] {
        for (n, (a, b)) in stock.iter().zip(positions(change, overclock)).enumerate() {
            assert!(a.abs_diff(b) <= 4, "x{overclock}, frame {n}: {a} and {b}");
        }
    }
}

/// The colours a player looks through are not what a light gun sees.
#[test]
fn a_palette_file_does_not_change_what_a_zapper_sees() {
    // Both backdrops: LDA $2002; BPL; the palette at $3F00 to the byte at $E100; show the
    // background; JMP *.
    let code: &[u8] = &[
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0xA9, 0x3F, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x06, 0x20, 0xAD, 0x00, 0xE1, 0x8D, 0x07, 0x20, 0xA9, 0x00, 0x8D, 0x06,
        0x20, 0x8D, 0x06, 0x20, 0x4C, 0x22, 0xE0,
    ];
    for (colour, light) in [(0x30u8, true), (0x0F, false)] {
        let image = rom(0, &[(0, code), (0x100, &[colour])], [0xE000; 3]);
        for temporal in [false, true] {
            let seen = |palette: Option<[[u8; 3]; 64]>, reload: bool| {
                let mut nes = Nes::from_rom(&image).expect("NROM");
                nes.set_custom_palette(palette);
                nes.set_zapper_temporal_light(temporal);
                let mut seen = Vec::new();
                for _ in 0..8 {
                    nes.set_zapper(1, 128, 100, false);
                    nes.run_frame();
                }
                while nes.bus().ppu().scanline() != 102 {
                    nes.step_instruction();
                }
                if reload {
                    let state = nes.snapshot();
                    nes.power_cycle();
                    nes.set_zapper(1, 128, 100, false);
                    nes.restore_quiet(&state).expect("its own state");
                }
                while nes.bus().ppu().scanline() != 130 {
                    nes.step_instruction();
                    seen.push(nes.cpu_bus_peek(0x4017) & 0x18);
                }
                seen
            };
            let plain = seen(None, false);
            assert_eq!(plain.contains(&0), light, "{colour:x}, {temporal}");
            // 64 dark colours and 64 bright ones: a state holds the picture in them.
            let dark = core::array::from_fn(|i| [u8::try_from(i).unwrap(), 0, 0]);
            let bright = core::array::from_fn(|i| [0xFF, 0xFF, 0xC0 + u8::try_from(i).unwrap()]);
            for palette in [dark, bright] {
                for reload in [false, true] {
                    assert!(
                        seen(Some(palette), reload) == plain,
                        "{colour:x}, {temporal}"
                    );
                }
            }
        }
    }
}

/// A frame of an overclocked cabinet is a whole one, and no part of one is kept to go back
/// to.
#[test]
fn an_overclocked_cabinet_finishes_its_frames() {
    let mut image = vec![0u8; 16 + 0x1_0000];
    image[..16].copy_from_slice(&[
        0x4E, 0x45, 0x53, 0x1A, 4, 0, 0x30, 0x69, 0, 0, 0, 7, 0, 0x50, 0, 0,
    ]);
    for half in image[16..].as_chunks_mut::<0x8000>().0 {
        half[..3].copy_from_slice(&[0x4C, 0x00, 0x80]);
        half[0x7FFB] = 0x80;
        half[0x7FFD] = 0x80;
        half[0x7FFF] = 0x80;
    }
    // The two are set one by one, so they may differ too.
    for (main, sub) in [(4, 4), (1, 4), (4, 1)] {
        let mut dual = VsDualSystem::from_rom(&image).expect("a cabinet");
        dual.main_mut().set_cpu_overclock(main);
        dual.main_mut().set_extra_scanlines(80);
        dual.sub_mut().set_cpu_overclock(sub);
        dual.sub_mut().set_extra_scanlines(80);
        dual.run_frame();
        for _ in 0..3 {
            let frame = dual.main().frame();
            dual.run_frame();
            assert_eq!(dual.main().frame(), frame + 1, "{main}, {sub}");
            assert!(dual.sub().frame() > frame, "{main}, {sub}");
        }
    }
}
