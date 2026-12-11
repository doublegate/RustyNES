//! v3.7.4 (AO-1, defect D2): the MMC5's audio frame clock is its own.
//!
//! `nesdev_wiki/MMC5_audio.xhtml` §"Pulse 1": "MMC5 does not have an
//! equivalent frame sequencer (APU $4017); envelope and length counter are
//! fixed to a 240Hz update rate. Based on die images, the exact rate appears to
//! be the M2 frequency divided by the simplified integer 7424". Until v3.7.4
//! the oracle clocked the MMC5 envelope on the 2A03 quarter frame and its
//! length on the half frame, so a length expired at a time that followed the
//! `$4017` mode.
//!
//! v3.7.4 (AO-2, defect D3) adds the PCM IRQ: a `$00` written to `$5011`
//! trips it, and with `$5010` bit 7 set it reaches the CPU on the cartridge
//! /IRQ line ("Cart /IRQ line= NOT(irqTrip AND irqEnable)").
//!
//! The clock tests run a whole console: a synthetic MMC5 program writes `$4017`,
//! loads pulse 1's length with 2 and spins on `$5015` until bit 0 clears. The
//! number of CPU cycles that spin takes must not depend on the `$4017` value,
//! and it must fit the divider: two ticks of an M2/7424 clock land between
//! 7,425 and 14,848 cycles after the load, never later.

use rustynes_core::Nes;

/// Ticks of the MMC5 frame clock are this many M2 (CPU) cycles apart.
const DIVIDER: u64 = 7424;

/// A 32 KiB PRG / 8 KiB CHR mapper-5 image with `program` at `$E000` and every
/// vector pointing at `$E000` (the program masks IRQs and never enables NMI).
fn mmc5_rom(program: &[u8]) -> Vec<u8> {
    let mut rom = Vec::with_capacity(16 + 0x8000 + 0x2000);
    rom.extend_from_slice(b"NES\x1A");
    rom.extend_from_slice(&[2, 1, 0x50, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut prg = vec![0xEAu8; 0x8000];
    prg[0x6000..0x6000 + program.len()].copy_from_slice(program);
    for v in [0x7FFA, 0x7FFC, 0x7FFE] {
        prg[v] = 0x00;
        prg[v + 1] = 0xE0;
    }
    rom.extend_from_slice(&prg);
    rom.extend_from_slice(&[0u8; 0x2000]);
    rom
}

/// The program, plus the addresses of its spin loop and of its final idle.
fn program(frame_counter: u8) -> (Vec<u8>, u16, u16) {
    let code = vec![
        0x78, // E000 SEI
        0xD8, // E001 CLD
        0xA2,
        0xFF, // E002 LDX #$FF
        0x9A, // E004 TXS
        0xA9,
        frame_counter, // E005 LDA #mode
        0x8D,
        0x17,
        0x40, // E007 STA $4017
        0xA9,
        0x01, // E00A LDA #$01
        0x8D,
        0x15,
        0x50, // E00C STA $5015   pulse 1 length enabled
        0xA9,
        0x00, // E00F LDA #$00
        0x8D,
        0x00,
        0x50, // E011 STA $5000   halt 0
        0xA9,
        0x10, // E014 LDA #$10
        0x8D,
        0x02,
        0x50, // E016 STA $5002
        0xA9,
        0x18, // E019 LDA #$18
        0x8D,
        0x03,
        0x50, // E01B STA $5003   length index 3 -> 2
        0xAD,
        0x15,
        0x50, // E01E LDA $5015   spin:
        0x29,
        0x01, // E021 AND #$01
        0xD0,
        0xF9, // E023 BNE spin
        0x4C,
        0x25,
        0xE0, // E025 JMP $E025 (idle)
    ];
    (code, 0xE01E, 0xE025)
}

/// CPU cycles from the length load to the spin loop seeing it expire.
fn spin_cycles(frame_counter: u8) -> u64 {
    let (code, spin, idle) = program(frame_counter);
    let mut nes = Nes::from_rom(&mmc5_rom(&code)).expect("synthetic MMC5 image parses");
    let mut start = None;
    for _ in 0..200_000 {
        nes.step_instruction();
        let cpu = nes.cpu_snapshot();
        if start.is_none() && cpu.pc == spin {
            start = Some(cpu.cycles);
        }
        if cpu.pc == idle {
            return cpu.cycles - start.expect("the spin loop ran first");
        }
    }
    panic!("$4017 = {frame_counter:#04x}: the MMC5 length never expired");
}

#[test]
fn mmc5_length_expiry_does_not_follow_the_4017_mode() {
    let reference = spin_cycles(0x00);
    for mode in [0x40u8, 0x80, 0xC0] {
        assert_eq!(
            spin_cycles(mode),
            reference,
            "$4017 = {mode:#04x}: the MMC5 has no frame sequencer of its own to follow it"
        );
    }
}

#[test]
fn mmc5_length_expires_within_two_divider_ticks() {
    // Two ticks of an M2/7424 clock, whatever its phase, are at least one
    // full period and at most two periods after the load, plus the loop's
    // latency: if the second tick lands just after `LDA $5015` has read the
    // register, the loop still runs AND (2) + taken BNE (3) + LDA (4) +
    // AND (2) + BNE not taken (2) = 13 cycles before it reaches the idle
    // (this said "10 cycles at most" until the v3.7.4 audit of #712's final
    // Antigravity round). The 2A03's half frame is about 14,915 cycles
    // apart, so the old clock needed between 14,915 and 29,830.
    let n = spin_cycles(0x00);
    let max_cycles = 2 * DIVIDER + 13;
    assert!(
        (DIVIDER..=max_cycles).contains(&n),
        "the length expired {n} CPU cycles after the load; two 240 Hz ticks \
         take {DIVIDER}..={max_cycles} cycles"
    );
}

#[test]
fn mmc5_pcm_zero_write_interrupts_the_cpu_and_5010_acknowledges() {
    // Reset at $E000: inhibit the APU frame IRQ (the only other IRQ source),
    // enable the PCM IRQ, write $40 then (after CLI) $00 to $5011, then spin. The IRQ handler at $E020 reads $5010 (acknowledging), stores
    // what it read at $0010, and idles at $E02A.
    let code = vec![
        0x78, // E000 SEI
        0xD8, // E001 CLD
        0xA2, 0xFF, // E002 LDX #$FF
        0x9A, // E004 TXS
        0xA9, 0x40, // E005 LDA #$40
        0x8D, 0x17, 0x40, // E007 STA $4017   APU frame IRQ inhibited
        0xA9, 0x80, // E00A LDA #$80
        0x8D, 0x10, 0x50, // E00C STA $5010   PCM IRQ enabled, write mode
        0xA9, 0x40, // E00F LDA #$40
        0x8D, 0x11, 0x50, // E011 STA $5011   DAC = $40
        0x58, // E014 CLI
        0xA9, 0x00, // E015 LDA #$00
        0x8D, 0x11, 0x50, // E017 STA $5011   $00: DAC kept, IRQ tripped
        0x4C, 0x1A, 0xE0, // E01A JMP $E01A
        0xEA, 0xEA, 0xEA, // E01D-E01F
        0xAD, 0x10, 0x50, // E020 LDA $5010 (acknowledge)
        0x85, 0x10, // E023 STA $10
        0xAD, 0x10, 0x50, // E025 LDA $5010 (now clear)
        0x85, 0x11, // E028 STA $11
        0x4C, 0x2A, 0xE0, // E02A JMP $E02A
    ];
    let mut rom = mmc5_rom(&code);
    // IRQ/BRK vector -> $E020 (header 16 bytes + PRG offset $7FFE).
    rom[16 + 0x7FFE] = 0x20;
    rom[16 + 0x7FFF] = 0xE0;
    let mut nes = Nes::from_rom(&rom).expect("synthetic MMC5 image parses");
    // 100,000 instructions is far past an APU frame, so a frame IRQ would
    // have fired by then had $4017 not inhibited it.
    for _ in 0..100_000 {
        nes.step_instruction();
        if nes.cpu_snapshot().pc == 0xE02A {
            assert_eq!(nes.peek(0x0010), 0x80, "$5010 bit 7: trip AND enable");
            assert_eq!(nes.peek(0x0011), 0x00, "the first read acknowledged");
            return;
        }
    }
    panic!("the PCM IRQ never reached the CPU");
}

#[test]
fn mmc5_read_mode_zero_byte_interrupts_the_cpu() {
    // Read mode: a CPU read of $8000-$BFFF feeds the DAC, and a $00 byte
    // trips the IRQ as a $00 write does in write mode. PRG bank 0 is mapped
    // at $8000 and holds $55 at $8100 and $00 at $8101.
    let code = vec![
        0x78, // E000 SEI
        0xD8, // E001 CLD
        0xA2, 0xFF, // E002 LDX #$FF
        0x9A, // E004 TXS
        0xA9, 0x40, // E005 LDA #$40
        0x8D, 0x17, 0x40, // E007 STA $4017   APU frame IRQ inhibited
        0xA9, 0x80, // E00A LDA #$80
        0x8D, 0x14, 0x51, // E00C STA $5114   ROM bank 0 at $8000-$9FFF
        0xA9, 0x81, // E00F LDA #$81
        0x8D, 0x10, 0x50, // E011 STA $5010   read mode, PCM IRQ enabled
        0x58, // E014 CLI
        0xAD, 0x00, 0x81, // E015 LDA $8100   DAC = $55
        0xAD, 0x01, 0x81, // E018 LDA $8101   $00: IRQ tripped
        0x4C, 0x1B, 0xE0, // E01B JMP $E01B
        0xEA, 0xEA, // E01E-E01F
        0xAD, 0x10, 0x50, // E020 LDA $5010 (acknowledge)
        0x85, 0x10, // E023 STA $10
        0x4C, 0x25, 0xE0, // E025 JMP $E025
    ];
    let mut rom = mmc5_rom(&code);
    rom[16 + 0x7FFE] = 0x20;
    rom[16 + 0x7FFF] = 0xE0;
    rom[16 + 0x0100] = 0x55;
    rom[16 + 0x0101] = 0x00;
    let mut nes = Nes::from_rom(&rom).expect("synthetic MMC5 image parses");
    for _ in 0..100_000 {
        nes.step_instruction();
        if nes.cpu_snapshot().pc == 0xE025 {
            assert_eq!(nes.peek(0x0010), 0x80, "$5010 bit 7: trip AND enable");
            return;
        }
    }
    panic!("a $00 read in PCM read mode never interrupted the CPU");
}
