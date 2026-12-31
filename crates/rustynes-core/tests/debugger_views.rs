// SPDX-License-Identifier: GPL-3.0-or-later
//! What the debugger is told of a frame is what happened in it (v3.8.4): the event
//! breakpoints' categories, the peeks of the ports and of `$4015`, and the trace over a power
//! cycle.
#![cfg(feature = "debug-hooks")]

use rustynes_core::{Buttons, EventBpKind, Nes};

/// NROM, 16 KiB: `code` at `$C000`, an RTI for NMI and IRQ at `$F000`, one solid tile.
fn console(code: &[u8]) -> Nes {
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..6].copy_from_slice(b"NES\x1A\x01\x01");
    rom[16..16 + code.len()].copy_from_slice(code);
    rom[16 + 0x3000] = 0x40;
    rom[16 + 0x3FFA..16 + 0x4000].copy_from_slice(&[0x00, 0xF0, 0x00, 0xC0, 0x00, 0xF0]);
    rom[16 + 0x4000..].fill(0xFF);
    Nes::from_rom(&rom).expect("the program")
}

/// The first hit of `kind` alone within ten frames.
fn hit(code: &[u8], kind: EventBpKind) -> Option<(EventBpKind, u16)> {
    let mut nes = console(code);
    nes.set_event_breakpoints(kind.bit());
    for _ in 0..10 {
        nes.run_frame();
        if let Some(hit) = nes.take_event_break_hit() {
            return Some((hit.kind, hit.addr));
        }
    }
    None
}

/// Sprites and background on, then read `reg` over and over.
fn poll_after_sprite_zero(reg: u16) -> Vec<u8> {
    let [lo, hi] = reg.to_le_bytes();
    // LDA #$20 / STA $0200 / STA $0203 (sprite 0 at line 33) / LDA #2 / STA $4014 /
    // loop: LDA #$1E / STA $2001 (the first ones come too early) / LDA `reg` / JMP loop
    vec![
        0xA9, 0x20, 0x8D, 0x00, 0x02, 0x8D, 0x03, 0x02, 0xA9, 0x02, 0x8D, 0x14, 0x40, 0xA9, 0x1E,
        0x8D, 0x01, 0x20, 0xAD, lo, hi, 0x4C, 0x0D, 0xC0,
    ]
}

#[test]
fn an_event_that_belongs_to_two_categories_stops_for_either() {
    // Every read here is of $200A, a mirror of $2002: the hit is seen there too.
    let mirror = poll_after_sprite_zero(0x200A);
    assert_eq!(
        hit(&mirror, EventBpKind::Sprite0Hit),
        Some((EventBpKind::Sprite0Hit, 0x200A))
    );
    // LDA #$02 / STA $4014 / JMP *: the OAM DMA's register is one of $4000-$4017.
    let dma = [0xA9, 0x02, 0x8D, 0x14, 0x40, 0x4C, 0x05, 0xC0];
    for kind in [EventBpKind::OamDma, EventBpKind::ApuWrite] {
        assert_eq!(hit(&dma, kind), Some((kind, 0x4014)));
    }
}

/// A status read that shows a sprite hit is a PPU read like any other.
#[test]
fn a_status_read_with_the_sprite_hit_is_a_ppu_read() {
    let mut nes = console(&poll_after_sprite_zero(0x2002));
    for _ in 0..10 {
        nes.run_frame();
    }
    for _ in 0..20_000 {
        if nes.peek(0x2002) & 0x40 != 0 {
            break;
        }
        nes.step_instruction();
    }
    nes.set_event_breakpoints(EventBpKind::PpuRead.bit());
    while nes.cpu().pc != 0xC012 {
        nes.step_instruction();
    }
    let _ = nes.take_event_break_hit();
    nes.step_instruction();
    assert_ne!(nes.cpu().a & 0x40, 0, "the read shows the hit");
    assert_eq!(
        nes.take_event_break_hit().map(|h| (h.kind, h.addr)),
        Some((EventBpKind::PpuRead, 0x2002))
    );
}

#[test]
fn a_dmc_fetch_is_an_event() {
    // LDA #$4F / STA $4010 (looped, fastest) / LDA #$10 / STA $4015 / JMP *
    let code = [
        0xA9, 0x4F, 0x8D, 0x10, 0x40, 0xA9, 0x10, 0x8D, 0x15, 0x40, 0x4C, 0x0A, 0xC0,
    ];
    assert_eq!(
        hit(&code, EventBpKind::DmcDma),
        Some((EventBpKind::DmcDma, 0xC000))
    );
}

/// A step back draws the picture in a frame nobody asked to run: no event of it is a hit.
#[test]
fn a_step_back_leaves_no_event_behind() {
    // STA $2000 for ever.
    let mut nes = console(&[0x8D, 0x00, 0x20, 0x4C, 0x00, 0xC0]);
    nes.enable_rewind();
    for _ in 0..4 {
        nes.run_frame();
    }
    let mask = EventBpKind::PpuWrite.bit();
    nes.set_event_breakpoints(mask);
    assert!(nes.rewind_step_back());
    assert!(nes.take_event_break_hit().is_none());
    assert_eq!(nes.bus().event_breakpoints(), mask, "still armed");
    nes.run_frame();
    // A hit nobody took is gone when a frame runs with the breakpoint off.
    nes.set_event_breakpoints(0);
    nes.run_frame();
    assert!(nes.take_event_break_hit().is_none());
}

#[test]
fn the_trace_starts_again_with_a_power_cycle() {
    let mut nes = console(&[0x4C, 0x00, 0xC0]);
    nes.set_trace_enabled(true);
    nes.run_frame();
    nes.run_frame();
    nes.power_cycle();
    nes.run_frame();
    nes.run_frame();
    let cycles: Vec<u64> = nes.trace_records().iter().map(|r| r.cycle).collect();
    assert!(cycles.len() > 100 && cycles.is_sorted());
}

/// Between two reads the peek shows what the second one gets, over the whole Four Score
/// chain.
#[test]
fn a_peek_of_a_port_is_the_next_read() {
    // LDA #1 / STA $4016 / LDA #0 / STA $4016 / loop: LDA $4016 / JMP loop
    let code = [
        0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40, 0xAD, 0x16, 0x40, 0x4C, 0x0A,
        0xC0,
    ];
    let mut nes = console(&code);
    nes.set_four_score(true);
    nes.set_buttons(0, Buttons::from_bits_truncate(0b0101_0011));
    nes.set_buttons(2, Buttons::from_bits_truncate(0b1010_0110));
    let mut read = Vec::new();
    while read.len() < 26 {
        if nes.cpu().pc == 0xC00A {
            let peeked = nes.peek(0x4016) & 1;
            nes.step_instruction();
            read.push(nes.cpu().a & 1);
            assert_eq!(peeked, nes.cpu().a & 1, "read {}", read.len());
        } else {
            nes.step_instruction();
        }
    }
    assert!(read[..8] != read[8..16], "the two pads differ");
}

/// `$4015` peeks as it reads, the DMC's bit and the silent halves of a pulse included.
#[test]
fn a_peek_of_the_sound_status_is_a_read_of_it() {
    // Pulse 1 and a looped DMC on; loop: LDA $4015 / JMP loop
    let code = [
        0xA9, 0x4F, 0x8D, 0x10, 0x40, 0xA9, 0x11, 0x8D, 0x15, 0x40, 0xA9, 0xBF, 0x8D, 0x00, 0x40,
        0xA9, 0x08, 0x8D, 0x03, 0x40, 0xAD, 0x15, 0x40, 0x4C, 0x14, 0xC0,
    ];
    let mut nes = console(&code);
    let mut reads = 0;
    let mut same = 0;
    let mut seen = 0;
    while reads < 200 {
        let at_the_read = nes.cpu().pc == 0xC014;
        let peeked = nes.peek(0x4015);
        nes.step_instruction();
        if at_the_read {
            // Bit 5 is the bus's, which the instruction's own fetches change.
            same += u32::from(peeked & 0xDF == nes.cpu().a & 0xDF);
            seen |= peeked;
            reads += 1;
        }
    }
    // The read comes three cycles after the peek, and a channel may start in between.
    assert!(same >= 198, "{same} of {reads}");
    assert_eq!(seen & 0x11, 0x11, "pulse 1 and the DMC were on");
}

/// The shared RAM of a Vs. `DualSystem` answers one console at a time. For the other the
/// address floats, and what the peek shows is no value of the RAM's.
#[test]
fn a_cabinet_s_ram_floats_for_the_console_without_it() {
    let mut image = vec![0u8; 16 + 0x1_0000];
    image[..16].copy_from_slice(&[
        0x4E, 0x45, 0x53, 0x1A, 4, 0, 0x30, 0x69, 0, 0, 0, 7, 0, 0x50, 0, 0,
    ]);
    for half in image[16..].as_chunks_mut::<0x8000>().0 {
        half[..3].copy_from_slice(&[0x4C, 0x00, 0x80]);
        half[0x7FFD] = 0x80;
    }
    let mut dual = rustynes_core::VsDualSystem::from_rom(&image).expect("a cabinet");
    dual.run_frame();
    let main = dual.main_mut().cpu_bus_peek_driven(0x6000).is_some();
    let sub = dual.sub_mut().cpu_bus_peek_driven(0x6000).is_some();
    assert!(main != sub, "main {main}, sub {sub}");
}
