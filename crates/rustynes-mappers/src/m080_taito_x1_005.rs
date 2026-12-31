// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): the third PRG register and the mirroring polarity, "verified against the Mesen2 `TaitoX1005` board"; both are also on the board's NESdev page (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Taito X1-005 (iNES mapper 80) implementation.
//!
//! A Taito ASIC board (Kyonshiizu 2, Kyuukyoku Harikiri Koushien on the
//! related X1-017 board, Bakushou!! Jinsei Gekijou, etc.). The chip exposes a
//! small register window high in the `$6000-$7FFF` space plus an on-cart
//! 128-byte battery RAM. There is **no IRQ**.
//!
//! Register map (nesdev `INES_Mapper_080.xhtml`):
//!
//! ```text
//!   $7EF0 [CCCC CCCM]  2 KiB CHR bank -> PPU $0000-$07FF (value & 0xFE)
//!   $7EF1 [CCCC CCCM]  2 KiB CHR bank -> PPU $0800-$0FFF (value & 0xFE)
//!   $7EF2 [CCCC CCCC]  1 KiB CHR bank -> PPU $1000-$13FF
//!   $7EF3 [CCCC CCCC]  1 KiB CHR bank -> PPU $1400-$17FF
//!   $7EF4 [CCCC CCCC]  1 KiB CHR bank -> PPU $1800-$1BFF
//!   $7EF5 [CCCC CCCC]  1 KiB CHR bank -> PPU $1C00-$1FFF
//!   $7EF6 [.... ...M]  M = mirroring (0 = Horizontal, 1 = Vertical)
//!   $7EF7              nothing known; not a mirror of $7EF6
//!   $7EF8 [VVVV VVVV]  RAM enable port A (write $A3 to enable)
//!   $7EF9 [VVVV VVVV]  RAM enable port B (write $A3 to enable)
//!   $7EFA/$7EFB [PPPP PPPP]  8 KiB PRG bank -> $8000-$9FFF
//!   $7EFC/$7EFD [PPPP PPPP]  8 KiB PRG bank -> $A000-$BFFF
//!   $7EFE/$7EFF [PPPP PPPP]  8 KiB PRG bank -> $C000-$DFFF
//!   $7F00-$7FFF        128-byte battery RAM (mirrored every $80) — enabled by
//!                      writing $A3 to BOTH $7EF8 and $7EF9.
//! ```
//!
//! "All registers exist at $7EFx and mirrored at $7E7x because the CPU A7 line is
//! ignored. All registers are write-only." (`Taito_X1_005`, v3.8.3.)
//!
//! The two 2 KiB CHR registers ($7EF0/$7EF1) carry the CHR bank in the upper
//! seven bits; the standard board ignores the low "nametable" bit and uses the
//! `$7EF6` software H/V control for CIRAM mirroring, which is what we model.
//! There are THREE switchable 8 KiB PRG banks ($8000/$A000/$C000) selected by
//! `$7EFA`/`$7EFC`/`$7EFE` (each with an odd-address alias); only `$E000` is
//! fixed to the last bank. (nesdev `INES_Mapper_080`, verified against the
//! Mesen2 `TaitoX1005` board: missing the `$7EFE` $C000 register stranded the
//! reset bank and blanked `Kyonshiizu 2`; `$7EF6` polarity is 0=Horz/1=Vert.)
//!
//! See `docs/mappers.md` §Mapper coverage matrix.
//!
//! # Mapper 207 (*Fudou Myouou Den*)
//!
//! Built with [`TaitoX1005::new_m207`]. Per `nesdev_wiki/INES_Mapper_207.xhtml`
//! the board "modifies Taito's X1-005 (80) in the exact same way that TLSROM
//! (118) differs from MMC3 (4)": the chip's CHR A17 output drives CIRAM A10.
//! The page's register list gives `$7EF0` and `$7EF1` as `[MCCC CCCC]`, with M
//! (bit 7, which is CHR A17 of the 2 KiB bank) selecting the CIRAM page for
//! the top (`$7EF0`: `$2000`, `$2400`) and bottom (`$7EF1`: `$2800`,
//! `$2C00`) nametable rows, "thus [achieving] 1scA/1scB/H controllable
//! mirroring". `$7EF6`, the "old mirroring control register", is ignored. Everything else is mapper 80's. The variant is a construction-time
//! property, not state, so the save-state layout is unchanged.

#![allow(clippy::cast_possible_truncation, clippy::doc_markdown)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;
const RAM_LEN: usize = 0x80; // 128-byte on-cart battery RAM
const RAM_MAGIC: u8 = 0xA3;

// Bumped 1 -> 2 when the switchable PRG bank array grew from 2 to 3 entries
// (the `$7EFE/$7EFF` $C000 register was added): the header layout changed size,
// so a version-1 blob is structurally incompatible and is rejected cleanly via
// `UnsupportedVersion` rather than surfacing a confusing length mismatch.
const SAVE_STATE_VERSION: u8 = 2;

/// Taito X1-005 mapper (iNES mapper 80).
pub struct TaitoX1005 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    vram: Box<[u8]>,
    ram: [u8; RAM_LEN],
    chr_is_ram: bool,
    /// 1 KiB CHR bank registers for PPU `$0000-$1FFF` (eight 1 KiB windows).
    chr_1k: [u8; 8],
    /// 8 KiB PRG banks for `$8000`, `$A000` and `$C000` (`$E000` is fixed).
    prg_bank: [u8; 3],
    mirroring: Mirroring,
    /// `$7EF8` / `$7EF9` enable-latch; RAM is readable/writable only when both
    /// hold `$A3`.
    ram_enable: [u8; 2],
    /// Mapper 207: CIRAM A10 is CHR A17 (bit 7 of `$7EF0` / `$7EF1`), and
    /// `$7EF6-$7EF7` are not connected.
    ciram_from_chr_a17: bool,
}

impl TaitoX1005 {
    /// Construct a new Taito X1-005 mapper.
    ///
    /// `prg_rom` must be a non-zero multiple of 8 KiB. CHR-RAM is selected when
    /// `chr_rom` is empty; otherwise CHR-ROM length must be a multiple of 1 KiB.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when sizes don't match the constraints.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "Taito-X1-005 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "Taito-X1-005 expects a 1 KiB multiple of CHR; got {} bytes",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            ram: [0u8; RAM_LEN],
            chr_is_ram,
            chr_1k: [0, 1, 2, 3, 4, 5, 6, 7],
            prg_bank: [0, 1, 2],
            mirroring,
            ram_enable: [0, 0],
            ciram_from_chr_a17: false,
        })
    }

    /// Construct the mapper 207 board (*Fudou Myouou Den*): an X1-005 whose
    /// CHR A17 output selects the CIRAM page per nametable row (see the module
    /// docs). The header's mirroring does not apply and is not taken.
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn new_m207(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        let mut m = Self::new(prg_rom, chr_rom, Mirroring::MapperControlled)?;
        m.ciram_from_chr_a17 = true;
        Ok(m)
    }

    const fn ram_enabled(&self) -> bool {
        self.ram_enable[0] == RAM_MAGIC && self.ram_enable[1] == RAM_MAGIC
    }

    const fn nametable_offset(&self, addr: u16) -> usize {
        let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
        let local = (addr as usize) & (NAMETABLE_SIZE - 1);
        let physical = if self.ciram_from_chr_a17 {
            // Mapper 207: rows 0-1 follow $7EF0 bit 7 (CHR slot 0), rows
            // 2-3 follow $7EF1 bit 7 (CHR slot 2).
            let reg = self.chr_1k[if table < 2 { 0 } else { 2 }];
            (reg >> 7) as usize
        } else {
            self.mirroring.physical_bank(table)
        };
        physical * NAMETABLE_SIZE + local
    }

    fn read_prg(&self, addr: u16) -> u8 {
        let bank_count = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let slot = (addr >> 13) & 0x03; // 0=$8000,1=$A000,2=$C000,3=$E000
        let bank = match slot {
            0 => self.prg_bank[0] as usize,
            1 => self.prg_bank[1] as usize,
            2 => self.prg_bank[2] as usize,
            // $E000-$FFFF is hard-wired to the last 8 KiB bank (the reset
            // vector lives here).
            _ => bank_count - 1,
        } % bank_count;
        let off = (addr as usize) & (PRG_BANK_8K - 1);
        self.prg_rom[bank * PRG_BANK_8K + off]
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let len = self.chr.len().max(1);
        let idx = ((addr >> 10) & 0x07) as usize; // 0..=7 over $0000-$1FFF
        let base = (self.chr_1k[idx] as usize) * CHR_BANK_1K;
        (base + (addr as usize & (CHR_BANK_1K - 1))) % len
    }
}

impl Mapper for TaitoX1005 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    // Battery save: the 128-byte on-chip RAM at `$7F00-$7FFF` (core audit
    // IMP-09). Exposed whatever the `$7EF8/$7EF9 = $A3` enable says -- the
    // enable gates CPU access, not the battery-backed contents.
    fn sram(&self) -> &[u8] {
        &self.ram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// The chip's 128 bytes at `$7F00` (v3.8.4; it named `$6000`).
    fn sram_cpu_window(&self) -> (u16, usize) {
        (0x7F00, 0x0080)
    }

    // v2.8.0 Phase 4 — no per-cycle hooks (no IRQ, no audio): the bus
    // skips all four per-CPU-cycle dispatches for this board.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x7F00..=0x7FFF => {
                if self.ram_enabled() {
                    self.ram[(addr as usize) & (RAM_LEN - 1)]
                } else {
                    0
                }
            }
            0x8000..=0xFFFF => self.read_prg(addr),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        // The registers do not decode A7, so $7E7x is $7EFx.
        let addr = if matches!(addr, 0x7E70..=0x7E7F) {
            addr | 0x80
        } else {
            addr
        };
        match addr {
            // Register window. The chip decodes $7EF0-$7EFF; the 128-byte RAM
            // occupies $7F00-$7FFF. The two 2 KiB registers each drive a pair
            // of adjacent 1 KiB slots (value & 0xFE = even base, +1 for the
            // second half).
            0x7EF0 => {
                let base = value & 0xFE;
                self.chr_1k[0] = base;
                self.chr_1k[1] = base | 1;
            }
            0x7EF1 => {
                let base = value & 0xFE;
                self.chr_1k[2] = base;
                self.chr_1k[3] = base | 1;
            }
            0x7EF2 => self.chr_1k[4] = value,
            0x7EF3 => self.chr_1k[5] = value,
            0x7EF4 => self.chr_1k[6] = value,
            0x7EF5 => self.chr_1k[7] = value,
            // Mapper 207: the old mirroring register is ignored.
            0x7EF6 if self.ciram_from_chr_a17 => {}
            // "This register is not mirrored at $7EF7", which does nothing known.
            0x7EF6 => {
                // $7EF6 bit 0: 0 = Horizontal, 1 = Vertical (nesdev mapper 080;
                // Mesen2 TaitoX1005).
                self.mirroring = if (value & 0x01) != 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            0x7EF8 => self.ram_enable[0] = value,
            0x7EF9 => self.ram_enable[1] = value,
            0x7EFA | 0x7EFB => self.prg_bank[0] = value,
            0x7EFC | 0x7EFD => self.prg_bank[1] = value,
            0x7EFE | 0x7EFF => self.prg_bank[2] = value,
            0x7F00..=0x7FFF if self.ram_enabled() => {
                self.ram[(addr as usize) & (RAM_LEN - 1)] = value;
            }
            _ => {}
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    let off = self.chr_offset(addr);
                    self.chr[off] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        // Identical to the trait default on mapper 80; mapper 207 needs its
        // per-row CIRAM page.
        u16::try_from(self.nametable_offset(addr)).unwrap_or(0)
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.ciram_from_chr_a17 {
            Mirroring::MapperControlled
        } else {
            self.mirroring
        }
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: if self.ciram_from_chr_a17 { 207 } else { 80 },
            name: if self.ciram_from_chr_a17 {
                "Taito X1-005, CHR A17 mirroring (207)".into()
            } else {
                "Taito X1-005 (80)".into()
            },
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, b) in self.prg_bank.iter().enumerate() {
            info.prg_banks
                .push((format!("PRG{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.chr_1k.iter().enumerate() {
            info.chr_banks
                .push((format!("CHR{i}"), format!("{b:#04x}")));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        // Header: 1 (version) + 8 (chr_1k) + 3 (prg_bank) + 1 (mirroring) +
        // 2 (ram_enable) = 15 bytes.
        let mut out = Vec::with_capacity(
            15 + RAM_LEN + self.vram.len() + if self.chr_is_ram { self.chr.len() } else { 0 },
        );
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.chr_1k);
        out.extend_from_slice(&self.prg_bank);
        out.push(match self.mirroring {
            Mirroring::Horizontal => 1,
            _ => 0,
        });
        out.extend_from_slice(&self.ram_enable);
        out.extend_from_slice(&self.ram);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Check the version byte FIRST: a version-1 blob has a different length
        // (the PRG bank array grew 2 -> 3), so checking length first would mask
        // the real cause with a `WrongLength` error. An empty blob has no version
        // byte to read, so fall through to the length check in that case.
        if let Some(&ver) = data.first()
            && ver != SAVE_STATE_VERSION
        {
            return Err(MapperError::UnsupportedVersion(ver));
        }
        let need_chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 15 + RAM_LEN + self.vram.len() + need_chr;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        self.chr_1k.copy_from_slice(&data[1..9]);
        self.prg_bank.copy_from_slice(&data[9..12]);
        self.mirroring = if data[12] == 1 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        self.ram_enable.copy_from_slice(&data[13..15]);
        let mut cursor = 15;
        self.ram.copy_from_slice(&data[cursor..cursor + RAM_LEN]);
        cursor += RAM_LEN;
        self.vram
            .copy_from_slice(&data[cursor..cursor + self.vram.len()]);
        cursor += self.vram.len();
        if self.chr_is_ram {
            self.chr
                .copy_from_slice(&data[cursor..cursor + self.chr.len()]);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * PRG_BANK_8K];
        for b in 0..banks_8k {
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
    fn prg_banks_and_fixed_tail() {
        let mut m = TaitoX1005::new(synth_prg(8), synth_chr_1k(8), Mirroring::Vertical).unwrap();
        // Default: $8000 = bank 0, $A000 = bank 1, $C000 = bank 2, $E000 = {-1} = 7.
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xA000), 1);
        assert_eq!(m.cpu_read(0xC000), 2);
        assert_eq!(m.cpu_read(0xE000), 7);
        // All three switchable banks ($7EFA/$7EFC/$7EFE) select independently;
        // only $E000 is hard-wired to the last bank.
        m.cpu_write(0x7EFA, 3);
        m.cpu_write(0x7EFC, 5);
        m.cpu_write(0x7EFE, 4);
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.cpu_read(0xA000), 5);
        assert_eq!(m.cpu_read(0xC000), 4);
        assert_eq!(m.cpu_read(0xE000), 7);
        // Odd-address aliases hit the same registers.
        m.cpu_write(0x7EFB, 1);
        m.cpu_write(0x7EFD, 2);
        m.cpu_write(0x7EFF, 6);
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(m.cpu_read(0xA000), 2);
        assert_eq!(m.cpu_read(0xC000), 6);
    }

    #[test]
    fn chr_2k_and_1k_banks() {
        let mut m = TaitoX1005::new(synth_prg(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        // 2K register $7EF0 (value & 0xFE) -> slots 0/1; value 4 keeps bank 4.
        m.cpu_write(0x7EF0, 4);
        assert_eq!(m.ppu_read(0x0000), 4);
        assert_eq!(m.ppu_read(0x0400), 5); // adjacent 1K slot is bank+1
        // Second 2K register $7EF1 -> slots 2/3.
        m.cpu_write(0x7EF1, 8);
        assert_eq!(m.ppu_read(0x0800), 8);
        assert_eq!(m.ppu_read(0x0C00), 9);
        // 1K registers $7EF2-$7EF5 -> slots 4..7.
        m.cpu_write(0x7EF2, 11);
        assert_eq!(m.ppu_read(0x1000), 11);
        m.cpu_write(0x7EF5, 13);
        assert_eq!(m.ppu_read(0x1C00), 13);
    }

    #[test]
    fn mirroring_register() {
        let mut m = TaitoX1005::new(synth_prg(4), synth_chr_1k(8), Mirroring::Vertical).unwrap();
        // $7EF6 bit 0: 1 = Vertical, 0 = Horizontal (nesdev mapper 080).
        m.cpu_write(0x7EF6, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x7EF6, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn battery_ram_needs_both_magic_writes() {
        let mut m = TaitoX1005::new(synth_prg(4), synth_chr_1k(8), Mirroring::Vertical).unwrap();
        // Not enabled: writes are dropped, reads return 0.
        m.cpu_write(0x7F00, 0x55);
        assert_eq!(m.cpu_read(0x7F00), 0);
        // Only one magic latch -> still disabled.
        m.cpu_write(0x7EF8, RAM_MAGIC);
        m.cpu_write(0x7F00, 0x55);
        assert_eq!(m.cpu_read(0x7F00), 0);
        // Both magic latches -> enabled.
        m.cpu_write(0x7EF9, RAM_MAGIC);
        m.cpu_write(0x7F00, 0x55);
        assert_eq!(m.cpu_read(0x7F00), 0x55);
        // Mirrors every 128 bytes within $7F00-$7FFF.
        assert_eq!(m.cpu_read(0x7F80), 0x55);
    }

    #[test]
    fn load_state_rejects_old_version_cleanly() {
        // A version-1 blob (the pre-fix 2-entry PRG layout) is one byte shorter
        // than the current version-2 header. The version byte is checked first,
        // so it must surface a clean `UnsupportedVersion(1)` rather than a
        // confusing `WrongLength` length mismatch.
        let mut m = TaitoX1005::new(synth_prg(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        let mut blob = m.save_state();
        blob[0] = 1; // masquerade as a legacy version-1 state
        match m.load_state(&blob) {
            Err(MapperError::UnsupportedVersion(1)) => {}
            other => panic!("expected UnsupportedVersion(1), got {other:?}"),
        }
    }

    #[test]
    fn save_state_round_trip() {
        let mut m = TaitoX1005::new(synth_prg(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        m.cpu_write(0x7EFA, 5);
        m.cpu_write(0x7EFC, 6);
        m.cpu_write(0x7EF0, 4);
        m.cpu_write(0x7EF6, 0x01);
        m.cpu_write(0x7EF8, RAM_MAGIC);
        m.cpu_write(0x7EF9, RAM_MAGIC);
        m.cpu_write(0x7F10, 0xAB);
        let blob = m.save_state();
        let mut m2 = TaitoX1005::new(synth_prg(8), synth_chr_1k(16), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m.cpu_read(0x8000), m2.cpu_read(0x8000));
        assert_eq!(m.cpu_read(0xA000), m2.cpu_read(0xA000));
        assert_eq!(m.ppu_read(0x0000), m2.ppu_read(0x0000));
        assert_eq!(m.current_mirroring(), m2.current_mirroring());
        assert_eq!(m2.cpu_read(0x7F10), 0xAB);
    }

    // --- Mapper 207 (Fudou Myouou Den) ----------------------------------

    /// A mapper 207 image through `crate::parse`: 256 KiB PRG, 128 KiB CHR,
    /// header says vertical.
    fn m207() -> Box<dyn Mapper> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 16;
        v[5] = 16;
        v[6] = 0xF1; // 207 = 0xCF: low nibble 0xF, vertical
        v[7] = 0xC0;
        v.extend_from_slice(&synth_prg(32));
        v.extend_from_slice(&synth_chr_1k(128));
        crate::parse(&v)
            .unwrap_or_else(|e| panic!("mapper 207 must parse: {e:?}"))
            .1
    }

    fn pages(m: &dyn Mapper) -> [u16; 4] {
        [0u16, 1, 2, 3].map(|n| m.nametable_address(0x2000 + n * 0x400 + 0x21) >> 10)
    }

    #[test]
    fn m207_7ef0_bit7_pages_the_top_row_and_7ef1_the_bottom() {
        let mut m = m207();
        assert_eq!(m.current_mirroring(), Mirroring::MapperControlled);
        m.cpu_write(0x7EF0, 0x80);
        m.cpu_write(0x7EF1, 0x00);
        assert_eq!(pages(m.as_ref()), [1, 1, 0, 0], "horizontal");
        m.cpu_write(0x7EF0, 0x02);
        assert_eq!(pages(m.as_ref()), [0, 0, 0, 0], "1scA");
        m.cpu_write(0x7EF0, 0xFE);
        m.cpu_write(0x7EF1, 0x81);
        assert_eq!(pages(m.as_ref()), [1, 1, 1, 1], "1scB");
        assert_eq!(m.nametable_address(0x2C21) & 0x3FF, 0x21);
        // The CHR banks are still the 2 KiB banks mapper 80 decodes.
        m.cpu_write(0x7EF0, 0x86);
        assert_eq!(
            m.ppu_read(0x0000),
            6,
            "$86 -> 1 KiB bank 134, wrapped to 6 of 128"
        );
        assert_eq!(m.ppu_read(0x0400), 7);
    }

    #[test]
    fn m207_ignores_the_old_mirroring_register() {
        let mut m = m207();
        m.cpu_write(0x7EF0, 0x00);
        m.cpu_write(0x7EF1, 0x80);
        m.cpu_write(0x7EF6, 0x01);
        m.cpu_write(0x7EF7, 0x00);
        assert_eq!(pages(m.as_ref()), [0, 0, 1, 1]);
        assert_eq!(m.current_mirroring(), Mirroring::MapperControlled);
    }

    #[test]
    fn m207_state_round_trips_and_mapper_80_keeps_7ef6() {
        let mut a = m207();
        a.cpu_write(0x7EF1, 0x80);
        a.ppu_write(0x2800, 0x3C);
        let blob = a.save_state();
        let mut b = m207();
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.ppu_read(0x2800), 0x3C);
        assert_eq!(pages(b.as_ref()), [0, 0, 1, 1]);
        let mut m80 =
            TaitoX1005::new(synth_prg(16), synth_chr_1k(128), Mirroring::Horizontal).unwrap();
        m80.cpu_write(0x7EF6, 0x01);
        assert_eq!(m80.current_mirroring(), Mirroring::Vertical);
        m80.cpu_write(0x7EF0, 0x80);
        assert_eq!(m80.nametable_address(0x2000) >> 10, 0, "80 ignores bit 7");
        assert_eq!(m80.nametable_address(0x2400) >> 10, 1);
    }
}
