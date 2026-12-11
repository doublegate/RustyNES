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

const SAVE_STATE_VERSION: u8 = 1;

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

#[derive(Default, Clone)]
struct TxcChip {
    accumulator: u8,
    inverter: u8,
    staging: u8,
    output: u8,
    increase: bool,
    invert: bool,
}

impl TxcChip {
    const MASK: u8 = 0x07;
    const SAVE_LEN: usize = 6;

    fn read(&self) -> u8 {
        (self.accumulator & Self::MASK)
            | ((self.inverter ^ if self.invert { 0xFF } else { 0 }) & !Self::MASK)
    }

    fn write(&mut self, addr: u16, value: u8) {
        if addr < 0x8000 {
            match addr & 0xE103 {
                0x4100 => {
                    if self.increase {
                        self.accumulator = self.accumulator.wrapping_add(1);
                    } else {
                        self.accumulator = ((self.accumulator & !Self::MASK)
                            | (self.staging & Self::MASK))
                            ^ if self.invert { 0xFF } else { 0 };
                    }
                }
                0x4101 => self.invert = value & 0x01 != 0,
                0x4102 => {
                    self.staging = value & Self::MASK;
                    self.inverter = value & !Self::MASK;
                }
                0x4103 => self.increase = value & 0x01 != 0,
                _ => {}
            }
        } else {
            self.output = (self.accumulator & 0x0F) | ((self.inverter & 0x08) << 1);
        }
    }

    fn save(&self, out: &mut Vec<u8>) {
        out.push(self.accumulator);
        out.push(self.inverter);
        out.push(self.staging);
        out.push(self.output);
        out.push(u8::from(self.increase));
        out.push(u8::from(self.invert));
    }

    fn load(&mut self, d: &[u8]) {
        self.accumulator = d[0];
        self.inverter = d[1];
        self.staging = d[2];
        self.output = d[3];
        self.increase = d[4] != 0;
        self.invert = d[5] != 0;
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
                let v = self.peek_port(addr);
                // The pre-v3.7.4 model replays a `$00` write on a read of the
                // OLD read decode (`addr & $0103 == $0100`, the `$4100`
                // mirrors), which the page does not describe. It is kept only
                // there, exactly as before, so no existing behaviour moves;
                // the addresses v3.7.4 newly decodes (`$4101-$4103` and their
                // mirrors) read without it, so a read of `$4102` cannot clear
                // Input (review of #709). The replay itself is a recorded
                // follow-up in `docs/mappers.md`, ticket
                // `T-M136-TXC-FOLLOWUPS` (`to-dos/ROADMAP.md`).
                if addr & 0x0103 == 0x0100 {
                    self.txc.write(addr, 0);
                }
                v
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
                self.prg_rom[(addr as usize & 0x7FFF) % self.prg_rom.len()]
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
                let bank = (self.txc.output as usize) % self.chr_count_8k;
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
                let bank = (self.txc.output as usize) % self.chr_count_8k;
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
        self.txc.load(&data[c..c + TxcChip::SAVE_LEN]);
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
}
