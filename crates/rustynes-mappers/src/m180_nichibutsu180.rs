// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: mapper 180 (v1.2.0) is recorded as ported from GeraNES (GPL-3.0-only) and Mesen2 (GPL-3.0-or-later), by this project's own documents of the time; taken at their word, at the maintainer's direction, 2026-12-19 (ADR 0054). Which board came from which is not recorded. This is why the file is GPL-3.0-only; a later "cross-referenced, not copied" or "verified against" below does not withdraw it. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Nichibutsu / Hokutosha (mapper 180) -- Crazy Climber.
//!
//! An inverted `UxROM` board: the *low* 16 KiB is fixed and the *high* 16 KiB
//! switchable, the opposite of stock `UxROM`. That inversion is not a design
//! flourish -- Crazy Climber ships with a special controller, and the board is
//! wired so the fixed half holds the code that must always be reachable.
//! Writes are subject to a bus conflict, as on any ungated discrete board.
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

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 1;

// ---------------------------------------------------------------------------
// Shared nametable helper (mirrors the one in the other simple-mapper modules).
// ---------------------------------------------------------------------------

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Mapper 180 (Nichibutsu `UNROM`-inverted, Crazy Climber).
pub struct Nichibutsu180 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,
    prg_bank: u8,
    mirroring: Mirroring,
}

impl Nichibutsu180 {
    /// Construct a new mapper 180 board.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when PRG is not a non-zero multiple of
    /// 16 KiB, or CHR-ROM (when present) is not 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 180 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; CHR_BANK_8K].into_boxed_slice()
        } else if chr_rom.len() == CHR_BANK_8K {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "mapper 180 expects 8 KiB CHR (RAM or ROM); got {} bytes",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            prg_bank: 0,
            mirroring,
        })
    }

    fn read_prg(&self, bank: usize, offset_in_bank: usize) -> u8 {
        let count = (self.prg_rom.len() / PRG_BANK_16K).max(1);
        let bank = bank % count;
        self.prg_rom[bank * PRG_BANK_16K + offset_in_bank]
    }
}

impl Mapper for Nichibutsu180 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    /// Fixed mirroring (v2.7.2, core audit §5.6): `nesdev_wiki/INES_Mapper_180: "Fixed H or V, controlled by solder pads"`, so a
    /// per-game database correction of a wrong header bit is safe here.
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xBFFF => self.read_prg(0, addr as usize - 0x8000),
            0xC000..=0xFFFF => self.read_prg(self.prg_bank as usize, addr as usize - 0xC000),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x8000..=0xFFFF).contains(&addr) {
            // Bus conflict: AND with the byte currently visible at addr.
            let prg_byte = self.cpu_read_at_for_conflict(addr);
            let effective = value & prg_byte;
            // `INES_Mapper_180`: the register is `xxxx xPPP` on the board
            // Crazy Climber shipped on, and the infobox gives the mapper's
            // PRG capacity as "128K/4096K": past 128 KiB it follows the
            // oversize convention (`Oversize`, and `UxROM`'s "To make use of
            // all 8-bits for a 4 MB PRG ROM, an NES 2.0 header must be
            // used"). Wave 5 (v3.7.4, AO-15) keeps the three bits for an
            // image of 128 KiB or less, where the board has nothing wider,
            // so every such image banks exactly as before, and widens to
            // the full byte only past 128 KiB, which used to wrap at bank 7.
            let mask = if self.prg_rom.len() > 8 * PRG_BANK_16K {
                0xFF
            } else {
                0x07
            };
            self.prg_bank = effective & mask;
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[addr as usize],
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[addr as usize],
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    self.chr[addr as usize] = value;
                }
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
        let chr_extra = if self.chr_is_ram { self.chr.len() } else { 0 };
        let mut out = Vec::with_capacity(2 + self.vram.len() + chr_extra);
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_bank);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_extra = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 2 + self.vram.len() + chr_extra;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        self.prg_bank = data[1];
        let mut cursor = 2;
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

impl Nichibutsu180 {
    /// The byte currently visible at `addr` in the $8000-$FFFF window, used for
    /// bus-conflict masking (mirrors the active `cpu_read` banking).
    fn cpu_read_at_for_conflict(&self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xBFFF => self.read_prg(0, addr as usize - 0x8000),
            _ => self.read_prg(self.prg_bank as usize, addr as usize - 0xC000),
        }
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    fn synth_prg_16k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0xFFu8; banks * PRG_BANK_16K];
        for b in 0..banks {
            v[b * PRG_BANK_16K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn m180_fixes_low_switches_high() {
        let mut m =
            Nichibutsu180::new(synth_prg_16k(8), Box::new([]), Mirroring::Vertical).unwrap();
        // $8000-$BFFF is fixed to bank 0.
        assert_eq!(m.cpu_read(0x8000), 0);
        // Write at $C001 (PRG byte 0xFF -> no masking) selects $C000 bank 3.
        m.cpu_write(0xC001, 3);
        assert_eq!(m.cpu_read(0xC000), 3);
        // $8000 still fixed.
        assert_eq!(m.cpu_read(0x8000), 0);
    }

    #[test]
    fn m180_bus_conflict() {
        // $C000 bank 0 offset 0 holds the bank index (0). Writing 3 there ANDs
        // with 0 -> bank 0.
        let mut m =
            Nichibutsu180::new(synth_prg_16k(8), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC000, 3);
        assert_eq!(m.cpu_read(0xC000), 0);
    }

    /// Wave 5 (v3.7.4, AO-15): an oversize image (here 512 KiB, 32 banks)
    /// reaches every bank through the full byte; before, the three-bit mask
    /// wrapped bank 9 to bank 1.
    #[test]
    fn m180_oversize_image_banks_past_128k() {
        let mut m =
            Nichibutsu180::new(synth_prg_16k(32), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC001, 9); // PRG byte $FF: no conflict masking
        assert_eq!(m.cpu_read(0xC000), 9);
        m.cpu_write(0xC001, 0x1F);
        assert_eq!(m.cpu_read(0xC000), 0x1F);
    }

    /// An image of 128 KiB or less keeps the board's three bits. With a
    /// power-of-two bank count the wrap hides the mask, so a 96 KiB image
    /// (six banks) shows it: a write of 9 is bank `9 & 7 = 1`, as it always
    /// was, where the full byte would give `9 % 6 = 3`.
    #[test]
    fn m180_small_image_keeps_three_bank_bits() {
        let mut m =
            Nichibutsu180::new(synth_prg_16k(6), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC001, 9);
        assert_eq!(m.cpu_read(0xC000), 1);
    }

    /// An oversize bank (`>= 8`) survives a save-state round trip unmasked.
    #[test]
    fn m180_oversize_bank_round_trips() {
        let mut m =
            Nichibutsu180::new(synth_prg_16k(32), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC001, 0x13);
        let blob = m.save_state();
        let mut n =
            Nichibutsu180::new(synth_prg_16k(32), Box::new([]), Mirroring::Vertical).unwrap();
        n.load_state(&blob).unwrap();
        assert_eq!(n.cpu_read(0xC000), 0x13);
    }
}
