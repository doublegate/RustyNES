// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 329: the UNL-EDU2000 educational-computer board (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_329` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! "It's basically BNROM with 32 KiB WRAM and selectable mirroring."
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB switchable PRG-RAM bank, of 32 KiB
//!   CPU $8000-$FFFF: 32 KiB switchable PRG-ROM bank
//!   PPU $0000-$1FFF:  8 KiB unbanked CHR-RAM
//!
//!   $8000-$FFFF write (mask $8000)  D~[WWMP PPPP]
//!      PPPPP  32 KiB PRG-ROM bank
//!      M      0 = vertical, 1 = horizontal mirroring
//!      WW     8 KiB PRG-RAM bank
//! ```
//!
//! The RAM is always 32 KiB, whatever an iNES 1.0 or UNIF header can say about it.
//!
//! Choices the page does not make:
//!
//! - **No bus conflicts**: the page does not mention any. The register fills the
//!   whole byte, so a board with conflicts would lose RAM bank bits to the ROM.
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_32K: usize = 0x8000;
const WRAM_BANK_8K: usize = 0x2000;
const WRAM_SIZE: usize = 4 * WRAM_BANK_8K;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 2;

/// Mapper 329 (UNL-EDU2000).
pub struct Edu2000 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 32 KiB of PRG-RAM, banked into `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The data latch, `WWMP PPPP`.
    latch: u8,
}

impl Edu2000 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 32 KiB
    /// or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8], battery: bool) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_32K) {
            return Err(MapperError::Invalid(format!(
                "mapper 329 PRG-ROM size {} is not a non-zero multiple of 32 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 329 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            latch: 0,
        })
    }

    /// The PRG-RAM offset behind `addr` (`$6000-$7FFF`).
    fn ram_offset(&self, addr: u16) -> usize {
        usize::from(self.latch >> 6) * WRAM_BANK_8K + (usize::from(addr) & (WRAM_BANK_8K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Edu2000 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    /// The work RAM, with or without a battery: a host's memory map shows it.
    fn sram(&self) -> &[u8] {
        &self.wram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

    /// The same RAM, when the header says a battery keeps it.
    fn save_data(&self) -> &[u8] {
        if self.battery { &self.wram } else { &[] }
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        if self.battery {
            &mut self.wram
        } else {
            &mut []
        }
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[self.ram_offset(addr)],
            0x8000..=0xFFFF => {
                let bank = usize::from(self.latch & 0x1F) % (self.prg_rom.len() / PRG_BANK_32K);
                self.prg_rom[bank * PRG_BANK_32K + usize::from(addr - 0x8000)]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => {
                let off = self.ram_offset(addr);
                self.wram[off] = value;
            }
            0x8000..=0xFFFF => self.latch = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[usize::from(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[usize::from(addr)] = value,
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.latch & 0x20 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 329,
            name: "UNL-EDU2000 (329)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("latch".into(), format!("{:#04x}", self.latch)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.latch);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.wram);
        out.extend_from_slice(&self.chr_ram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        self.latch = data[1];
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
        let (head, tail) = rest.split_at(self.wram.len());
        self.wram.copy_from_slice(head);
        rest = tail;
        self.chr_ram.copy_from_slice(rest);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of `len` bytes whose every `unit` bytes open with their index.
    fn banked(len: usize, unit: usize) -> Box<[u8]> {
        let mut v = vec![0u8; len];
        for (i, bank) in v.chunks_mut(unit).enumerate() {
            bank[0] = i as u8;
        }
        v.into_boxed_slice()
    }

    fn board() -> Edu2000 {
        Edu2000::new(banked(1024 * 1024, PRG_BANK_32K), &[], true).unwrap()
    }

    #[test]
    fn m329_prg_bank_is_five_bits() {
        let mut m = board();
        m.cpu_write(0xFFFF, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 31);
        m.cpu_write(0x8000, 0x12);
        assert_eq!(m.cpu_read(0x8000), 18);
    }

    /// Four separate 8 KiB RAM banks, all in the save.
    #[test]
    fn m329_ram_banks() {
        let mut m = board();
        for w in 0..4u8 {
            m.cpu_write(0x8000, w << 6);
            m.cpu_write(0x6005, 0x10 + w);
        }
        for w in 0..4u8 {
            m.cpu_write(0x8000, w << 6);
            assert_eq!(m.cpu_read(0x6005), 0x10 + w);
            assert_eq!(m.sram()[usize::from(w) * 0x2000 + 5], 0x10 + w);
        }
        assert_eq!(m.sram().len(), 0x8000);
    }

    #[test]
    fn m329_mirroring_and_refusals() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x8000, 0x20);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert!(Edu2000::new(banked(0x4000, 0x4000), &[], false).is_err());
        assert!(Edu2000::new(banked(0x8000, 0x8000), &[0; 0x2000], false).is_err());
    }

    #[test]
    fn m329_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 0xA3);
        m.cpu_write(0x6001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 3);
        assert_eq!(m2.cpu_read(0x6001), 0xA5);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
    }
}
