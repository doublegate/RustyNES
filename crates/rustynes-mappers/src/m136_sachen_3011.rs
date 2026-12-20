// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: mapper 136 is derived from Mesen2 (GPL-3.0-or-later): until v2.2.3 (`2db927c7`) the batch file it came from said "Ported from `Mesen2 Sachen/Sachen_136.h` + `Txc/TxcChip.h`". "Verified against" below does not withdraw it; only the read decode was re-derived from the wiki, in v3.7.4 (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Sachen `3011` (mapper 136).
//!
//! Drives its CHR select through a TXC-style accumulator chip -- the same
//! two-stage arrangement modelled in `txc.rs`, where a value is assembled in
//! the `$4100-$4103` window and only latched into the banking registers on a
//! subsequent write. The chip state is duplicated here rather than shared
//! because the two boards clock it differently.
//!
//! A best-effort (Tier-2) board: register-decode correctness verified against
//! the reference emulators (`Mesen2`, `GeraNES`) and the nesdev wiki, with no
//! commercial-oracle ROM in the tree.
//!
//! v3.7.4 re-derived the READ decode from `nesdev_wiki/INES_Mapper_136.xhtml`
//! alone ("Mask: $E103 / Read $4100-$4103: [..RR RRRR] ... Bits 6-7 are open
//! bus"): the port answers on all four register addresses (`addr & $E100 ==
//! $4100`) and drives D5-D0 only. The paragraph above is kept as written; it
//! records how the rest of the module was checked when it landed. Banking math is direct slice indexing and
//! every bank select wraps with `% count`, so a register write can never index
//! out of bounds -- required for the `#![no_std]` chip stack, which cannot
//! afford a panic on a register access.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`,
//! and `docs/mappers.md` §Mapper coverage matrix.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::match_same_arms,
    clippy::doc_markdown,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::missing_const_for_fn,
    clippy::struct_excessive_bools,
    clippy::bool_to_int_with_if,
    clippy::unreadable_literal
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// v2 (v3.7.4): the JV001 registers as the wiki names them (Register, Input,
/// Output, Mode, Invert; five bytes). A v1 state held the previous model's
/// six (a 3-bit accumulator and a separate inverter byte) and is refused:
/// the two models disagree on what the chip holds.
const SAVE_STATE_VERSION: u8 = 2;

// ---------------------------------------------------------------------------
// Shared nametable + mirroring helpers (mirror the other simple-mapper modules).
// ---------------------------------------------------------------------------

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

const fn mirroring_to_byte(m: Mirroring) -> u8 {
    match m {
        Mirroring::Horizontal => 0,
        Mirroring::Vertical => 1,
        Mirroring::SingleScreenA => 2,
        Mirroring::SingleScreenB => 3,
        Mirroring::FourScreen => 4,
        Mirroring::MapperControlled => 5,
    }
}

const fn byte_to_mirroring(b: u8, fallback: Mirroring) -> Mirroring {
    match b {
        0 => Mirroring::Horizontal,
        1 => Mirroring::Vertical,
        2 => Mirroring::SingleScreenA,
        3 => Mirroring::SingleScreenB,
        4 => Mirroring::FourScreen,
        5 => Mirroring::MapperControlled,
        _ => fallback,
    }
}

/// Validate a PRG-ROM image is a non-zero multiple of 8 KiB.
fn check_prg(prg: &[u8], id: u16) -> Result<(), MapperError> {
    if prg.is_empty() || !prg.len().is_multiple_of(PRG_BANK_8K) {
        return Err(MapperError::Invalid(format!(
            "mapper {id} PRG-ROM size {} is not a non-zero multiple of 8 KiB",
            prg.len()
        )));
    }
    Ok(())
}

/// The JV001 chip, as `nesdev_wiki/INES_Mapper_136.xhtml` describes it:
/// "five registers: Input (6 bits), Output (6 bits), Register (6 bits), Mode
/// (1 bit) and Invert (1 bit)".
///
/// v3.7.4 (wave 5, the mapper-136 follow-up from wave 2A) re-derived the chip
/// from that page. The model it replaced was the mapper-132 (three adder
/// bits) shape: a 3-bit accumulator read back in D2-D0, D5-D3 taken live from
/// the last `$4102` write (inverted at read time), a whole-byte increment, an
/// Output whose bit 4 was Input bit 3, and a `$00` write replayed on every
/// read of the `$4100` mirrors. The page gives mapper 136 "four ...
/// adder bits" (its "Similar Mappers" note against mapper 132's three), a
/// Register latched only by the `$4100` write, and a read with no side
/// effect, which is what this struct does now.
#[derive(Default, Clone)]
struct TxcChip {
    /// Register (6 bits): what `$4100-$4103` read back and what a
    /// `$8000-$FFFF` write copies to Output.
    register: u8,
    /// Input (6 bits): `$4102`'s bits 0-5.
    input: u8,
    /// Output (6 bits): the banking value. CHR A13-A15 = bits 0-2, PRG A15 =
    /// bit 4.
    output: u8,
    /// Mode (`$4103` bit 0): 0 = a `$4100` write loads Register from Input,
    /// 1 = it increments Register bits 0-3.
    increment: bool,
    /// Invert (`$4101` bit 0).
    invert: bool,
}

impl TxcChip {
    const SAVE_LEN: usize = 5;

    /// "Read $4100-$4103: [..RR RRRR]: Read Register. Bits 4-5 are inverted
    /// if Invert==1." D7-D6 are open bus (the caller's driven mask).
    fn read(&self) -> u8 {
        (self.register ^ if self.invert { 0x30 } else { 0 }) & 0x3F
    }

    fn write(&mut self, addr: u16, value: u8) {
        if addr < 0x8000 {
            match addr & 0xE103 {
                // "Write $4100: When Mode==0: Bits 0-5 of Register := Input,
                // bits 0-3 being inverted if Invert==1. When Mode==1: Bits 0-3
                // of Register incremented by one, bits 4-5 unaffected."
                0x4100 => {
                    self.register = if self.increment {
                        (self.register & 0x30) | (self.register.wrapping_add(1) & 0x0F)
                    } else {
                        (self.input ^ if self.invert { 0x0F } else { 0 }) & 0x3F
                    };
                }
                // "Write $4101: Invert := Written value bit 0."
                0x4101 => self.invert = value & 0x01 != 0,
                // "Write $4102: Input := Written value bits 0-5."
                0x4102 => self.input = value & 0x3F,
                // "Write $4103: Mode := Written value bit 0."
                0x4103 => self.increment = value & 0x01 != 0,
                _ => {}
            }
        } else {
            // "Write $8000-$FFFF: Output := Register; written value is
            // ignored."
            self.output = self.register;
        }
    }

    /// "8 KiB CHR ROM bank number := (Output &7)".
    const fn chr_bank(&self) -> usize {
        (self.output & 0x07) as usize
    }

    /// "32 KiB PRG ROM bank number := (Output >>4) &1".
    const fn prg_bank(&self) -> usize {
        ((self.output >> 4) & 0x01) as usize
    }

    fn save(&self, out: &mut Vec<u8>) {
        out.push(self.register);
        out.push(self.input);
        out.push(self.output);
        out.push(u8::from(self.increment));
        out.push(u8::from(self.invert));
    }

    fn load(&mut self, d: &[u8]) -> Result<(), MapperError> {
        // Three 6-bit registers and two flags; anything wider is a state
        // the chip cannot hold, refused rather than masked.
        if d[0] > 0x3F || d[1] > 0x3F || d[2] > 0x3F || d[3] > 1 || d[4] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 136 JV001 state out of range: {:02X?}",
                &d[..Self::SAVE_LEN]
            )));
        }
        self.register = d[0];
        self.input = d[1];
        self.output = d[2];
        self.increment = d[3] != 0;
        self.invert = d[4] != 0;
        Ok(())
    }
}

/// Sachen 3011 (mapper 136): TXC protection chip driving an 8 KiB CHR select.
pub struct Sachen3011 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    mirroring: Mirroring,
    chr_count_8k: usize,
    txc: TxcChip,
}

impl Sachen3011 {
    /// Whether a CPU read at `addr` reaches the chip's read port. The page
    /// gives "Mask: $E103" with "Read $4100-$4103", so every one of the four
    /// register addresses reads the register and only A15-A13 and A8 are
    /// compared: `addr & $E100 == $4100` (v3.7.4; the 136 half of synthesis
    /// MP-2 / D6, whose 132 half landed in wave 1C).
    const fn read_port_decoded(addr: u16) -> bool {
        addr & 0xE100 == 0x4100
    }

    /// The read port's `[..RR RRRR]` at `addr` (`$4100-$5FFF`), or `$00`
    /// where it is not decoded (the bus treats those as open bus).
    fn peek_port(&self, addr: u16) -> u8 {
        if Self::read_port_decoded(addr) {
            self.txc.read() & 0x3F
        } else {
            0
        }
    }

    fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        check_prg(&prg_rom, 136)?;
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; CHR_BANK_8K].into_boxed_slice()
        } else {
            chr_rom
        };
        let chr_count_8k = (chr.len() / CHR_BANK_8K).max(1);
        Ok(Self {
            prg_rom,
            chr,
            chr_is_ram,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            mirroring,
            chr_count_8k,
            txc: TxcChip::default(),
        })
    }
}

impl Mapper for Sachen3011 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x4100..=0x5FFF => {
                // The read port, `[..RR RRRR]` in D5-D0
                // (`nesdev_wiki/INES_Mapper_136.xhtml`: "Mask: $E103 / Read
                // $4100-$4103"). All four register addresses read the
                // register, so the decode is `addr & $E100 == $4100`; until
                // v3.7.4 the read used the write decode (`addr & $0103 ==
                // $0100`) and `$4101-$4103` read as open bus. D7-D6 are open
                // bus (`cpu_read_driven_mask`).
                // The read has no side effect. Until v3.7.4 a read of the
                // `$4100` mirrors (`addr & $0103 == $0100`) replayed a `$00`
                // write to `$4100`, which the page does not describe; wave 2A
                // recorded it as a follow-up (`T-M136-TXC-FOLLOWUPS`) and
                // wave 5 removed it with the register model (`TxcChip`).
                self.peek_port(addr)
            }
            0x8000..=0xFFFF => {
                // Wrap against the ACTUAL image length, not a rounded-up bank
                // count. `check_prg` admits any non-zero multiple of 8 KiB, so a
                // 16 KiB PRG yields `count == 1` and a modulus of 32768 — and
                // `$C000` then resolves to offset 16384, one past the end of a
                // 16 KiB slice. `% len()` is what actually upholds this crate's
                // "a register write can never index out of bounds" invariant on
                // ROM-parsed (untrusted) sizes. `check_prg` guarantees non-empty,
                // so the modulus cannot divide by zero.
                self.prg_rom
                    [((self.txc.prg_bank() << 15) | (addr as usize & 0x7FFF)) % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    /// Side-effect-free read for the debugger: the port's value without the
    /// legacy write replay `cpu_read` performs.
    fn cpu_peek(&mut self, addr: u16) -> u8 {
        match addr {
            0x4100..=0x5FFF => self.peek_port(addr),
            _ => self.cpu_read(addr),
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // v2.7.2 (core audit §5.5): with no save RAM, nothing drives
        // `$6000-$7FFF` and it floats; see `Mapper::cpu_read_unmapped`.
        // `$4020-$5FFF` floats except where the read port answers (A8 set).
        (matches!(addr, 0x6000..=0x7FFF) && self.sram().is_empty())
            || (matches!(addr, 0x4020..=0x5FFF) && !Self::read_port_decoded(addr))
    }

    // "Bits 6-7 are open bus" (`INES_Mapper_136`): the chip drives D5-D0
    // only, and the CPU's data-bus latch supplies D7-D6.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if Self::read_port_decoded(addr) {
            0x3F
        } else {
            0xFF
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x4100..=0xFFFF).contains(&addr) {
            self.txc.write(addr, value & 0x3F);
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let bank = self.txc.chr_bank() % self.chr_count_8k;
                self.chr[bank * CHR_BANK_8K + (addr as usize & 0x1FFF)]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let bank = self.txc.chr_bank() % self.chr_count_8k;
                self.chr[bank * CHR_BANK_8K + (addr as usize & 0x1FFF)]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF if self.chr_is_ram => {
                self.chr[addr as usize & (CHR_BANK_8K - 1)] = value;
            }
            0x2000..=0x3EFF => {
                let off = nametable_offset(addr, self.mirroring);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn save_state(&self) -> Vec<u8> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let mut out = Vec::with_capacity(1 + TxcChip::SAVE_LEN + 1 + self.vram.len() + chr_ram);
        out.push(SAVE_STATE_VERSION);
        self.txc.save(&mut out);
        out.push(mirroring_to_byte(self.mirroring));
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 1 + TxcChip::SAVE_LEN + 1 + self.vram.len() + chr_ram;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let mut c = 1;
        self.txc.load(&data[c..c + TxcChip::SAVE_LEN])?;
        c += TxcChip::SAVE_LEN;
        self.mirroring = byte_to_mirroring(data[c], self.mirroring);
        c += 1;
        self.vram.copy_from_slice(&data[c..c + self.vram.len()]);
        c += self.vram.len();
        if self.chr_is_ram {
            self.chr.copy_from_slice(&data[c..c + self.chr.len()]);
        }
        Ok(())
    }
}

/// Mapper 136 (Sachen 3011, TXC protection CHR select).
///
/// # Errors
/// [`MapperError::Invalid`] on a bad PRG size.
pub fn new_m136(
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    mirroring: Mirroring,
) -> Result<Sachen3011, MapperError> {
    Sachen3011::new(prg_rom, chr_rom, mirroring)
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    fn synth_prg_8k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0xFFu8; banks * PRG_BANK_8K];
        for b in 0..banks {
            v[b * PRG_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn synth_chr_8k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            v[b * CHR_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn sachen3011_txc_chr_select() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        // Stage a value into the accumulator, then latch it via $8000 to output.
        m.cpu_write(0x4102, 0x03); // staging = 3
        m.cpu_write(0x4103, 0x00); // increase = false
        m.cpu_write(0x4100, 0x00); // accumulator = staging
        m.cpu_write(0x8000, 0x00); // refresh output
        // output low nibble = accumulator low nibble (3) -> CHR bank 3.
        assert_eq!(m.ppu_read(0x0000), 3);
    }

    /// v3.7.4 (wave 2A, the 136 half of synthesis MP-2 / D6).
    /// `nesdev_wiki/INES_Mapper_136.xhtml`, "Registers": "Mask: $E103 /
    /// Read $4100-$4103: [..RR RRRR] ... Bits 6-7 are open bus." Every one of
    /// the four register addresses reads the register, so the read port
    /// answers wherever `addr & $E100 == $4100` (all of `$4000-$5FFF` with A8
    /// set). Before v3.7.4 the read compared `addr & $0103 == $0100`, the
    /// write decode, so `$4101-$4103` (and their mirrors) read as open bus
    /// and the chip drove D7-D6 low.
    #[test]
    fn m136_reads_decode_on_all_four_register_addresses() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4103, 0x00); // Mode 0: $4100 copies Input
        m.cpu_write(0x4101, 0x00); // Invert off
        m.cpu_write(0x4102, 0x05); // Input = 5
        m.cpu_write(0x4100, 0x00); // Register <- Input
        let expected = m.cpu_read(0x4100) & 0x3F;
        for addr in [0x4101u16, 0x4102, 0x4103, 0x41FF, 0x4301, 0x5F02, 0x5FFF] {
            assert!(
                !m.cpu_read_unmapped(addr),
                "{addr:#06x} is a register address"
            );
            assert_eq!(m.cpu_read(addr) & 0x3F, expected, "read at {addr:#06x}");
        }
        // A8 clear: not decoded, open bus.
        for addr in [0x4020u16, 0x40FF, 0x4200, 0x5E03] {
            assert!(m.cpu_read_unmapped(addr), "{addr:#06x} is open bus");
        }
    }

    /// "Bits 6-7 are open bus": the chip drives D5-D0 only on its read port.
    #[test]
    fn m136_read_port_drives_d5_to_d0_only() {
        let m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        for addr in [0x4100u16, 0x4101, 0x4102, 0x4103, 0x5DFF] {
            assert_eq!(
                m.cpu_read_driven_mask(addr),
                0x3F,
                "D7-D6 float at {addr:#06x}"
            );
        }
        assert_eq!(m.cpu_read_driven_mask(0x8000), 0xFF);
    }

    /// Review of #709: reads at the newly decoded addresses must not replay a
    /// write. CodeRabbit's case: Input = `$2D` and Register <- Input, then a
    /// read of `$4102`; a later copy still takes `$2D`, so CHR bank 5.
    #[test]
    fn m136_new_read_addresses_have_no_write_side_effect() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x2D);
        m.cpu_write(0x4100, 0x00);
        let _ = m.cpu_read(0x4102);
        let _ = m.cpu_read(0x4101);
        let _ = m.cpu_read(0x4103);
        m.cpu_write(0x4100, 0x00);
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.ppu_read(0x0000), 5, "a $4102 read must not clear Input");
    }

    /// The debugger's peek reads the port without mutating the chip, at
    /// `$4100` too.
    #[test]
    fn m136_cpu_peek_is_side_effect_free() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x03);
        m.cpu_write(0x4100, 0x00);
        let blob = m.save_state();
        for addr in [0x4100u16, 0x4101, 0x4102, 0x4103, 0x5100] {
            let v = m.cpu_peek(addr);
            assert_eq!(v, m.peek_port(addr));
        }
        assert_eq!(m.save_state(), blob, "peeks left the chip unchanged");
    }

    #[test]
    fn sachen3011_save_state_round_trip() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x02);
        m.cpu_write(0x4100, 0x00);
        m.cpu_write(0x8000, 0x00);
        m.ppu_write(0x2003, 0x11);
        let blob = m.save_state();
        let mut m2 = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.ppu_read(0x0000), m.ppu_read(0x0000));
        assert_eq!(m2.ppu_read(0x2003), 0x11);
    }

    /// Wave 5 (v3.7.4), `INES_Mapper_136` "Write $4100": in Mode 1 "Bits 0-3
    /// of Register incremented by one, bits 4-5 unaffected" -- four adder
    /// bits ("Similar Mappers": mapper 136 has four, mapper 132 three). The
    /// pre-v3.7.4 model wrapped at three bits.
    #[test]
    fn m136_increment_is_four_bits_and_keeps_bits_4_and_5() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x3E); // Input = $3E
        m.cpu_write(0x4100, 0x00); // Mode 0: Register = $3E
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x3E);
        m.cpu_write(0x4103, 0x01); // Mode 1
        m.cpu_write(0x4100, 0x00); // $3F
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x3F, "bit 3 is an adder bit");
        m.cpu_write(0x4100, 0x00); // bits 0-3 wrap to 0, bits 4-5 kept
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x30);
        m.cpu_write(0x4100, 0x00);
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x31);
    }

    /// "bits 0-3 being inverted if Invert==1" on the `$4100` load, and "Bits
    /// 4-5 are inverted if Invert==1" on the read.
    #[test]
    fn m136_invert_flips_bits_0_to_3_on_load_and_4_to_5_on_read() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4101, 0x01); // Invert
        m.cpu_write(0x4102, 0x25); // Input = %10_0101
        m.cpu_write(0x4100, 0x00); // Register = $25 ^ $0F = $2A
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x1A, "read flips bits 4-5");
        m.cpu_write(0x4101, 0x00);
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x2A, "the Register itself");
        m.cpu_write(0x8000, 0x00); // Output = $2A
        assert_eq!(m.ppu_read(0x0000), 2, "CHR bank = Output & 7");
    }

    /// Register is latched by the `$4100` write; a later `$4102` changes
    /// Input only. The pre-v3.7.4 model read D5-D3 live from the last `$4102`.
    #[test]
    fn m136_register_is_latched_not_the_live_input() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x38);
        m.cpu_write(0x4100, 0x00);
        m.cpu_write(0x4102, 0x00);
        assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x38);
    }

    /// "Read $4100-$4103: ... Read Register": no side effect. The
    /// pre-v3.7.4 model replayed a `$4100` write on a read of `$4100`, which
    /// in Mode 1 incremented the Register on every read.
    #[test]
    fn m136_reading_4100_does_not_clock_the_register() {
        let mut m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4102, 0x04);
        m.cpu_write(0x4100, 0x00);
        m.cpu_write(0x4103, 0x01); // Mode 1
        for _ in 0..3 {
            assert_eq!(m.cpu_read(0x4100) & 0x3F, 0x04);
            assert_eq!(m.cpu_read(0x5100) & 0x3F, 0x04, "a $4100 mirror");
        }
    }

    /// "32 KiB PRG ROM bank number := (Output >>4) &1" (*Mahjong Companion*).
    #[test]
    fn m136_prg_a15_follows_output_bit_4() {
        let mut m = new_m136(synth_prg_8k(8), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        assert_eq!(m.cpu_read(0x8000), 0, "power-on: the first 32 KiB");
        m.cpu_write(0x4102, 0x10);
        m.cpu_write(0x4100, 0x00);
        assert_eq!(m.cpu_read(0x8000), 0, "Output moves only on a $8000 write");
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.cpu_read(0x8000), 4, "the second 32 KiB (8 KiB bank 4)");
        assert_eq!(m.ppu_read(0x0000), 0, "CHR bank = Output & 7 = 0");
    }

    /// A v1 state (the previous model's six chip bytes) and a state whose
    /// registers the chip cannot hold are both refused.
    #[test]
    fn m136_load_state_refuses_v1_and_out_of_range_registers() {
        let m = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        let blob = m.save_state();
        let mut m2 = new_m136(synth_prg_8k(4), synth_chr_8k(8), Mirroring::Vertical).unwrap();
        // A real v1 layout: version 1, six chip bytes, then the same tail.
        let mut v1 = vec![1u8, 0, 0, 0, 0, 0, 0];
        v1.extend_from_slice(&blob[1 + TxcChip::SAVE_LEN..]);
        assert!(m2.load_state(&v1).is_err(), "v1 refused");
        let before = m2.save_state();
        let mut wide = blob;
        wide[1] = 0x40; // Register is six bits
        assert!(m2.load_state(&wide).is_err(), "a 7-bit Register refused");
        assert_eq!(m2.save_state(), before, "a refused load changes nothing");
    }
}
