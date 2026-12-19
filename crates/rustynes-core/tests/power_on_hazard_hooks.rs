//! v3.8.0 (`T-HOMEBREW-HAZARDS`) — the analysis hooks the hazard finder stands
//! on: the aligned power cycle, the undriven-bit map and the undriven-bit flip.
//!
//! The finder's verdicts are only as good as these. A map that missed an
//! undriven bit would hide a hazard, one that named a driven bit would invent
//! one, and a hook that changed a run while idle would change emulation.

#![cfg(feature = "debug-hooks")]

use rustynes_core::{AccessRec, Nes};

/// A controller-polling, vblank-waiting program with an NMI handler (mapper 0,
/// no cartridge RAM), whose first instructions the tests replace.
const CLEAN: &[u8] = include_bytes!("../../../tests/roms/hazards/clean.nes");

/// Execute `code` at `$8000` from power-on with the flip armed, and return the
/// last access of its last instruction.
fn last_access(code: &[u8], instructions: usize, flip: u8) -> AccessRec {
    let mut rom = CLEAN.to_vec();
    rom[16..16 + code.len()].copy_from_slice(code);
    let mut nes = Nes::from_rom(&rom).expect("the ROM loads");
    nes.set_access_logging(true);
    nes.set_open_bus_flip(flip);
    let mut accesses = Vec::new();
    for _ in 0..instructions {
        nes.step_instruction();
        nes.drain_accesses(&mut accesses);
    }
    *accesses.last().expect("an instruction has accesses")
}

/// The bits the flip changes in a read of every register and of each kind of
/// cartridge address, from the nesdev wiki ("Open bus behavior"; "PPU
/// registers"; "APU", `$4015`; "Standard controller").
#[test]
fn the_flip_changes_exactly_the_undriven_bits() {
    let nes = Nes::from_rom(CLEAN).unwrap();
    for addr in (0x2000..0x2008)
        .chain(0x4000..0x4020)
        .chain([0x0000, 0x1FFF, 0x4020, 0x5000, 0x8000, 0xFFFF])
    {
        let expected = match addr {
            0x2002 => 0x1F,
            0x4015 => 0x20,
            0x4016 | 0x4017 => 0xE0,
            0x2000 | 0x2001 | 0x2003 | 0x2005 | 0x2006 | 0x4000..=0x5000 => 0xFF,
            _ => 0x00,
        };
        assert_eq!(nes.undriven_read_bits(addr), expected, "${addr:04X}");
        let [low, high] = addr.to_le_bytes();
        let lda = [0xAD, low, high];
        let (plain, flipped) = (last_access(&lda, 1, 0), last_access(&lda, 1, 0xFF));
        assert_eq!((plain.addr, flipped.addr), (addr, addr));
        assert_eq!(plain.value ^ flipped.value, expected, "${addr:04X}");
    }
}

/// The PPU registers' undriven bits hold the PPU's own latch, so a different
/// byte left there (a write to `$2002` does nothing else) changes those bits of
/// the next read and no others. This is the map against the emulation, not
/// against a table.
#[test]
fn the_ppu_registers_undriven_bits_follow_the_ppu_latch() {
    let nes = Nes::from_rom(CLEAN).unwrap();
    for reg in 0x2000..0x2008u16 {
        let read = |latch: u8| {
            let [low, high] = reg.to_le_bytes();
            // LDA #latch, STA $2002, LDA reg
            let code = [0xA9, latch, 0x8D, 0x02, 0x20, 0xAD, low, high];
            last_access(&code, 3, 0).value
        };
        assert_eq!(
            read(0x00) ^ read(0xFF),
            nes.undriven_read_bits(reg),
            "${reg:04X}"
        );
    }
}

/// `$2007` drives six bits when it reads the palette, and eight elsewhere. The
/// RGB PPUs of the Vs. System cannot read the palette: there the whole read
/// buffer comes back, so nothing floats (nesdev wiki, "PPU variants"). The map
/// must say what the read does, on both kinds.
#[test]
fn a_palette_read_leaves_two_bits_undriven_where_there_is_one() {
    let read = |vs_ppu: Option<u8>, high: u8, flip: u8| {
        // The PPU ignores $2006 until it has warmed up, so idle first
        // (JMP $8000), then run the code from RAM.
        let mut rom = CLEAN.to_vec();
        if let Some(ppu) = vs_ppu {
            // NES 2.0, a Vs. System, with this PPU in byte 13.
            rom[7] = (rom[7] & 0xF0) | 0x09;
            rom[8..16].copy_from_slice(&[0, 0, 0, 0, 0, ppu, 0, 0]);
        }
        rom[16..19].copy_from_slice(&[0x4C, 0x00, 0x80]);
        let mut nes = Nes::from_rom(&rom).unwrap();
        for _ in 0..3 {
            nes.run_frame();
        }
        let code = [
            0xA9, high, 0x8D, 0x06, 0x20, // LDA #high, STA $2006
            0xA9, 0x00, 0x8D, 0x06, 0x20, // LDA #0, STA $2006
            0xAD, 0x07, 0x20, // LDA $2007
        ];
        for (addr, byte) in (0x0200..).zip(code) {
            nes.poke_ram(addr, byte);
        }
        nes.debug_set_cpu_state(0, 0, 0, 0xFD, 0x24, 0x0200);
        nes.set_open_bus_flip(flip);
        for _ in 0..4 {
            nes.step_instruction();
        }
        let undriven = nes.undriven_read_bits(0x2007);
        nes.step_instruction();
        (nes.cpu().a, undriven)
    };
    // The 2C03, the four 2C04s and the 2C05-01 to -04.
    let rgb = [0x0, 0x2, 0x3, 0x4, 0x5, 0x8, 0x9, 0xA, 0xB].map(Some);
    for ppu in std::iter::once(None).chain(rgb) {
        for high in [0x3F, 0x20] {
            let floats = if ppu.is_none() && high == 0x3F {
                0xC0
            } else {
                0x00
            };
            let (plain, undriven) = read(ppu, high, 0);
            let (flipped, _) = read(ppu, high, 0xFF);
            assert_eq!(undriven, floats, "PPU {ppu:X?}, ${high:02X}00");
            assert_eq!(plain ^ flipped, floats, "PPU {ppu:X?}, ${high:02X}00");
        }
    }
}

/// `LDA abs,X` with a carry reads the bus twice running, a dummy read and then
/// the real one. Both are flipped once: the second does not undo the first.
#[test]
fn a_flip_is_not_undone_by_a_second_read() {
    // LDX #$FF, LDA $5001,X: reads $5000, then $5100. The operand's high
    // byte, $50, is what floats.
    let code = [0xA2, 0xFF, 0xBD, 0x01, 0x50];
    assert_eq!(last_access(&code, 2, 0).value, 0x50);
    assert_eq!(last_access(&code, 2, 0x0F).value, 0x5F);
}

fn after_frames(nes: &mut Nes, n: usize) -> (u64, Vec<u8>) {
    for _ in 0..n {
        nes.run_frame();
    }
    (nes.cycle(), nes.snapshot())
}

/// The default position is the plain power cycle, every other one differs from
/// it, and none outlives the next power cycle.
#[test]
fn an_aligned_power_cycle_is_one_power_cycle() {
    let mut nes = Nes::from_rom(CLEAN).unwrap();
    nes.power_cycle();
    let plain = after_frames(&mut nes, 3);
    assert_eq!(nes.ppu_alignments(), 4, "NTSC: the PPU divides by four");
    for ppu in 0..4 {
        for apu in 0..2 {
            nes.power_cycle_aligned(ppu, apu);
            let same = after_frames(&mut nes, 3).1 == plain.1;
            assert_eq!(same, (ppu, apu) == (0, 0), "({ppu}, {apu})");
        }
    }
    nes.power_cycle();
    assert!(after_frames(&mut nes, 3) == plain, "back to the default");
}

/// A power cycle starts a new history: nothing logged before it is drained as
/// if it came after, and the flip is gone with the rest.
#[test]
fn a_power_cycle_leaves_no_old_accesses_and_no_flip() {
    let mut nes = Nes::from_rom(CLEAN).unwrap();
    nes.set_access_logging(true);
    nes.set_open_bus_flip(0xFF);
    for _ in 0..100 {
        nes.step_instruction();
    }
    nes.power_cycle();
    let mut accesses = Vec::new();
    nes.drain_accesses(&mut accesses);
    assert!(accesses.len() < 10, "{} accesses", accesses.len());
    let reset: Vec<u16> = accesses.iter().rev().take(2).map(|a| a.addr).collect();
    assert_eq!(reset, [0xFFFD, 0xFFFC], "the reset's own are kept");
    // LDA $5000 from RAM: the operand's high byte floats, unflipped.
    for (addr, byte) in (0x0200..).zip([0xAD, 0x00, 0x50]) {
        nes.poke_ram(addr, byte);
    }
    nes.debug_set_cpu_state(0, 0, 0, 0xFD, 0x24, 0x0200);
    nes.step_instruction();
    assert_eq!(nes.cpu().a, 0x50);
}

/// Stepping with the log drained after each instruction runs the same frames
/// as `run_frame`, divided at the same instructions.
#[test]
fn stepping_divides_the_run_into_the_same_frames() {
    let mut whole = Nes::from_rom(CLEAN).unwrap();
    let mut stepped = Nes::from_rom(CLEAN).unwrap();
    stepped.set_access_logging(true);
    let mut accesses = Vec::new();
    for frame in 0..4 {
        whole.run_frame();
        // A frame is under 30,000 cycles and an instruction at least two.
        let mut left = 20_000;
        while !stepped.take_frame_complete() {
            stepped.step_instruction();
            stepped.drain_accesses(&mut accesses);
            left -= 1;
            assert!(left > 0, "frame {frame} never ended");
        }
        assert_eq!(stepped.cycle(), whole.cycle(), "frame {frame}");
    }
}
