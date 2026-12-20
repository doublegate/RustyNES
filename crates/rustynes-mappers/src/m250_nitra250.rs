// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: mapper 250 (v1.5.0) is recorded as ported from GeraNES (GPL-3.0-only), Mesen2 (GPL-3.0-or-later) and puNES (GPL-2.0-or-later), by this project's own documents of the time; taken at their word, at the maintainer's direction, 2026-12-19 (ADR 0054). Which board came from which is not recorded. This is why the file is GPL-3.0-only; a later "cross-referenced, not copied" or "verified against" below does not withdraw it. Also: the Nitra address decode (register data from A0-A7, the MMC3 even/odd line from A10) is derived from Mesen2 (GPL-3.0-or-later), `MMC3_250`, alongside the NESdev "INES Mapper 250" documentation. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Nitra (mapper 250) -- Time Diver Avenger.
//!
//! An MMC3 work-alike that moves the register interface into the *address*:
//! the value written is ignored, and the low byte of the address supplies
//! the data instead. The underlying bank/IRQ behaviour is MMC3's, which is
//! why this board carries an A12-driven scanline IRQ counter where the rest
//! of its size class carries none.
//!
//! A best-effort (Tier-2) board: register-decode correctness verified against
//! the `GeraNES` reference emulator (cross-referenced, not copied)
//! and the nesdev wiki, with no commercial-oracle ROM in the tree. Banking math
//! is direct slice indexing and every bank select wraps with `% count`, so a
//! register write can never index out of bounds -- required for the `#![no_std]`
//! chip stack, which cannot afford a panic on a register access.
//!
//! Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) the `GeraNES` words above were
//! "the `GeraNES` reference (`GeraNES/src/GeraNES/Mappers/Mapper0NN.h`)".
//! The file name was removed then, and "not copied" added; that nothing was copied is not
//! established.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`,
//! and `docs/mappers.md` §Mapper coverage matrix.

use crate::a12_filter::A12RiseFilter;
use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// v2 (v2.9.7): the IRQ counter counts scanlines (MMC3), not CPU cycles, and
/// the A12 filter byte follows the IRQ flags. A v1 counter meant cycles, so a
/// v1 state is refused (as `UnsupportedVersion`) rather than reinterpreted.
const SAVE_STATE_VERSION: u8 = 2;

// ---------------------------------------------------------------------------
// Shared nametable helper (mirrors the one in the other simple-mapper modules).
// ---------------------------------------------------------------------------

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Mapper 250 (Nitra, *Time Diver Avenger*).
// Independent banking / mode / IRQ flags; grouping them would obscure the
// MMC3-equivalent register decode for no gain (mirrors `MapperCaps`).
#[allow(clippy::struct_excessive_bools)]
pub struct Nitra250 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    reg_index: u8,
    bank_regs: [u8; 8],
    prg_mode: bool,
    chr_mode: bool,
    horizontal_mirroring: bool,
    irq_latch: u8,
    irq_counter: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_pending: bool,
    /// v2.9.7 — MMC3's A12 rise filter (see `a12_filter`).
    a12: A12RiseFilter,
}

impl Nitra250 {
    /// Construct a new mapper 250 board.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when PRG is not a non-zero multiple of
    /// 8 KiB or CHR-ROM is empty / not a multiple of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 250 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 250 CHR-ROM size {} is not a non-zero multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            reg_index: 0,
            bank_regs: [0; 8],
            prg_mode: false,
            chr_mode: false,
            horizontal_mirroring: mirroring == Mirroring::Horizontal,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_pending: false,
            a12: A12RiseFilter::new(),
        })
    }

    fn read_prg(&self, bank: usize, addr: u16) -> u8 {
        let count = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let bank = bank % count;
        self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
    }

    fn prg_bank_for(&self, addr: u16) -> usize {
        let last = (self.prg_rom.len() / PRG_BANK_8K).max(1) - 1;
        // `saturating_sub`, not `last - 1`: `new()` accepts any non-zero 8 KiB
        // multiple, so an 8 KiB PRG gives `last == 0` and the fixed second-last
        // slot underflows on an ordinary `$C000` read — a panic under overflow
        // checks, contradicting this module's own "cannot afford a panic on a
        // register access" invariant. `m004_mmc3` uses the same guard.
        let second_last = last.saturating_sub(1);
        let r6 = self.bank_regs[6] as usize;
        let r7 = self.bank_regs[7] as usize;
        match (self.prg_mode, addr) {
            (false, 0x8000..=0x9FFF) | (true, 0xC000..=0xDFFF) => r6,
            (false, 0xC000..=0xDFFF) | (true, 0x8000..=0x9FFF) => second_last,
            (_, 0xA000..=0xBFFF) => r7,
            _ => last,
        }
    }

    fn read_chr(&self, addr: u16) -> u8 {
        let count1k = (self.chr_rom.len() / CHR_BANK_1K).max(1);
        // MMC3-style: chr_mode swaps the two 2 KiB and four 1 KiB regions.
        let region = (addr >> 10) & 0x07;
        let region = if self.chr_mode { region ^ 0x04 } else { region };
        let bank1k = match region {
            0 => self.bank_regs[0] as usize & !1,
            1 => (self.bank_regs[0] as usize & !1) + 1,
            2 => self.bank_regs[1] as usize & !1,
            3 => (self.bank_regs[1] as usize & !1) + 1,
            4 => self.bank_regs[2] as usize,
            5 => self.bank_regs[3] as usize,
            6 => self.bank_regs[4] as usize,
            _ => self.bank_regs[5] as usize,
        };
        let bank = bank1k % count1k;
        self.chr_rom[bank * CHR_BANK_1K + (addr as usize & 0x03FF)]
    }
}

impl Mapper for Nitra250 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if (0x8000..=0xFFFF).contains(&addr) {
            let bank = self.prg_bank_for(addr);
            self.read_prg(bank, addr)
        } else {
            0
        }
    }

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        // The MMC3-equivalent "data" is the low byte of the address (A0-A7); the
        // MMC3 even/odd register line is carried by A10 (bit 10 of the address),
        // not A8 — Mesen2 MMC3_250 decodes `(addr & 0xE000) | ((addr & 0x0400)
        // >> 10)`. A8 left the bank-select / mirroring writes mis-routed, so the
        // reset vector landed in the wrong PRG bank → blank boot.
        let value = (addr & 0x00FF) as u8;
        let odd = (addr & 0x0400) != 0;
        match addr & 0xE000 {
            0x8000 => {
                if odd {
                    self.bank_regs[self.reg_index as usize] = value;
                } else {
                    self.reg_index = value & 0x07;
                    self.prg_mode = (value & 0x40) != 0;
                    self.chr_mode = (value & 0x80) != 0;
                }
            }
            0xA000 => {
                if !odd {
                    self.horizontal_mirroring = (value & 0x01) != 0;
                }
            }
            0xC000 => {
                if odd {
                    self.irq_reload = true;
                } else {
                    self.irq_latch = value;
                }
            }
            0xE000 => {
                if odd {
                    self.irq_enabled = true;
                } else {
                    self.irq_enabled = false;
                    self.irq_pending = false;
                }
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.read_chr(addr),
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.current_mirroring())],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.read_chr(addr),
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.current_mirroring())],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if (0x2000..=0x3EFF).contains(&addr) {
            let off = nametable_offset(addr, self.current_mirroring());
            self.vram[off] = value;
        }
    }

    fn notify_cpu_cycle(&mut self) {
        self.a12.tick();
    }

    /// The MMC3 scanline counter (v2.9.7). `INES_Mapper_250.md`: "regular MMC3
    /// chip connected in \[a\] different way", where the difference is only in
    /// how the registers are addressed. Until v2.9.7 this was an 8-bit counter
    /// decremented every CPU cycle, which nothing on the page supports; the
    /// splits of *Time Diver Avenger* landed at arbitrary points and its
    /// playfield drew from the wrong CHR banks (`T-COMMERCIAL-GARBLE`).
    /// Reload on zero or a pending reload, else decrement; assert at zero when
    /// enabled. A rise counts only through MMC3's filter.
    fn notify_a12(&mut self, level: bool) {
        if !self.a12.edge(level) {
            return;
        }
        if self.irq_counter == 0 || self.irq_reload {
            self.irq_counter = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enabled {
            self.irq_pending = true;
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn irq_acknowledge(&mut self) {
        self.irq_pending = false;
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.horizontal_mirroring {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(19 + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.reg_index);
        out.extend_from_slice(&self.bank_regs);
        out.push(u8::from(self.prg_mode));
        out.push(u8::from(self.chr_mode));
        out.push(u8::from(self.horizontal_mirroring));
        out.push(self.irq_latch);
        out.push(self.irq_counter);
        out.push(u8::from(self.irq_reload));
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_pending));
        out.push(self.a12.to_byte());
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // The version is checked BEFORE the length: a v1 state is one byte
        // shorter, and must be reported as the version it is rather than as a
        // truncated v2 (agy on #577).
        match data.first() {
            None => {
                return Err(MapperError::WrongLength {
                    expected: 1,
                    got: 0,
                });
            }
            Some(&v) if v != SAVE_STATE_VERSION => {
                return Err(MapperError::UnsupportedVersion(v));
            }
            Some(_) => {}
        }
        let expected = 19 + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        self.reg_index = data[1] & 0x07;
        self.bank_regs.copy_from_slice(&data[2..10]);
        self.prg_mode = data[10] != 0;
        self.chr_mode = data[11] != 0;
        self.horizontal_mirroring = data[12] != 0;
        self.irq_latch = data[13];
        self.irq_counter = data[14];
        self.irq_reload = data[15] != 0;
        self.irq_enabled = data[16] != 0;
        self.irq_pending = data[17] != 0;
        self.a12 = A12RiseFilter::from_byte(data[18]);
        self.vram.copy_from_slice(&data[19..19 + self.vram.len()]);
        Ok(())
    }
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

    fn synth_chr_1k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_1K];
        for b in 0..banks {
            v[b * CHR_BANK_1K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn m250_address_encoded_mmc3_banking() {
        let mut m = Nitra250::new(synth_prg_8k(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        // A10 (0x0400) carries the MMC3 even/odd line; A0-A7 carry the data.
        // Even $8000 (A10=0), data 0x06 -> reg select index 6.
        m.cpu_write(0x8000 | 0x06, 0);
        // Odd $8000 (A10=1), data 0x03 -> bank_regs[6] = 3.
        m.cpu_write(0x8000 | 0x400 | 0x03, 0);
        assert_eq!(m.cpu_read(0x8000), 3);
        // Mirroring via even $A000 (A10=0), data bit0 = 1.
        m.cpu_write(0xA000 | 0x01, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    /// v2.9.7 (`T-COMMERCIAL-GARBLE`): `INES_Mapper_250.md` says the board is
    /// a "regular MMC3 chip connected in \[a\] different way" (A10 selects the
    /// register, A7-A0 carry the data), so its IRQ is the MMC3 scanline
    /// counter clocked by filtered A12 rises. It was an 8-bit M2 cycle counter,
    /// which nothing on the page supports: splits landed at arbitrary points,
    /// and *Time Diver Avenger* drew its playfield from the wrong CHR banks.
    /// Latch 7 through the address-encoded registers (`$C007` = latch 7,
    /// `$C400` reload, `$E400` enable): once per eight scanlines.
    #[test]
    fn m250_irq_is_the_mmc3_scanline_counter() {
        let mut m = Nitra250::new(synth_prg_8k(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC000 | 0x07, 0);
        m.cpu_write(0xC000 | 0x400, 0);
        m.cpu_write(0xE000 | 0x400, 0);
        let mut irqs = 0;
        for _ in 0..16 {
            for _ in 0..85 {
                m.notify_cpu_cycle();
            }
            for _ in 0..8 {
                m.notify_a12(true);
                m.notify_cpu_cycle();
                m.notify_a12(false);
                m.notify_cpu_cycle();
            }
            if m.irq_pending() {
                irqs += 1;
                m.irq_acknowledge();
            }
        }
        assert_eq!(irqs, 2, "once per eight scanlines, as an MMC3");
    }

    #[test]
    fn m250_save_state_round_trip() {
        let mut m = Nitra250::new(synth_prg_8k(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000 | 0x06, 0);
        m.cpu_write(0x8000 | 0x400 | 0x02, 0);
        m.cpu_write(0xC000 | 0x05, 0);
        m.cpu_write(0xC000 | 0x400, 0);
        m.cpu_write(0xE000 | 0x400, 0);
        m.notify_a12(true);
        m.notify_cpu_cycle();
        let blob = m.save_state();
        let mut m2 = Nitra250::new(synth_prg_8k(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), m.cpu_read(0x8000));
    }

    /// A v1 state (v2.9.6 and earlier: 18 bytes plus the nametables, its IRQ
    /// counter in CPU cycles) is refused by VERSION, not reported as a
    /// truncated v2.
    #[test]
    fn m250_v1_state_is_refused_by_version() {
        let mut m = Nitra250::new(synth_prg_8k(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        let mut v1 = m.save_state();
        v1[0] = 1;
        v1.remove(18);
        assert!(matches!(
            m.load_state(&v1),
            Err(MapperError::UnsupportedVersion(1))
        ));
        assert!(matches!(
            m.load_state(&[]),
            Err(MapperError::WrongLength { .. })
        ));
    }
}
