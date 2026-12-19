// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 283: the GS-2004 and GS-2013 multicart boards (UNIF BMC-GS-2004,
//! BMC-GS-2013) (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_283` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB PRG-ROM: the additional 8 KiB chip if present, else
//!                     the last 8 KiB bank within the first 256 KiB
//!   CPU $8000-$FFFF: 32 KiB switchable PRG-ROM bank
//!   PPU $0000-$1FFF:  8 KiB CHR-RAM
//!
//!   $8000-$FFFF write  D~[PPPP PPPP]  32 KiB bank
//! ```
//!
//! **Address arithmetic.** The additional chip (GS-2004) is "present and located in
//! the very last PRG-ROM bank if the number of PRG-ROM banks is a power of two
//! _plus one_. Its data is repeated once since the iNES format only allows for
//! 16 KiB PRG-ROM banks." So an image of 16 + 1 banks of 16 KiB is 256 KiB of
//! switchable ROM plus that chip, and the 32 KiB bank number wraps within the
//! switchable part only. UNIF dumps carry the chip as an 8 KiB chunk, which
//! `unif.rs` repeats. An image of exactly two banks is 32 KiB of ROM, not one
//! bank plus a chip: the board's window is 32 KiB.
//!
//! "Mirroring is fixed and denoted in the NES header."
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const PRG_BANK_32K: usize = 0x8000;
const PRG_BANK_8K: usize = 0x2000;
/// Without the extra chip, `$6000` is the end of the first 256 KiB.
const FIRST_BLOCK: usize = 256 * 1024;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 2;

/// Mapper 283 (BMC-GS-2004 / BMC-GS-2013).
pub struct BmcGs2004 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// The header's mirroring; no register changes it.
    mirroring: Mirroring,
    /// The 32 KiB PRG bank.
    bank: u8,
}

impl BmcGs2004 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero number of 32 KiB banks,
    /// with or without the doubled chip after them, or the image carries CHR-ROM.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        // An odd number of 16 KiB banks that is not "a power of two plus one"
        // has no chip to set apart and would leave 16 KiB no bank number reaches.
        if prg_rom.len() < PRG_BANK_32K
            || !prg_rom.len().is_multiple_of(PRG_BANK_16K)
            || !Self::switchable_len(prg_rom.len()).is_multiple_of(PRG_BANK_32K)
        {
            return Err(MapperError::Invalid(format!(
                "mapper 283 PRG-ROM size {} is not a number of 32 KiB banks, \
                 with or without a 16 KiB chip bank after a power of two of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 283 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            mirroring,
            bank: 0,
        })
    }

    /// Bytes of switchable PRG-ROM in an image of `len`: all of it, less the
    /// doubled 8 KiB chip.
    const fn switchable_len(len: usize) -> usize {
        let banks = len / PRG_BANK_16K;
        if banks > 2 && (banks - 1).is_power_of_two() {
            len - PRG_BANK_16K
        } else {
            len
        }
    }

    /// Image offset of the 8 KiB at `$6000`.
    fn low_window(&self) -> usize {
        let main = Self::switchable_len(self.prg_rom.len());
        if main < self.prg_rom.len() {
            main
        } else {
            main.min(FIRST_BLOCK) - PRG_BANK_8K
        }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for BmcGs2004 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// "Mirroring is fixed and denoted in the NES header"
    /// (`NES_2.0_Mapper_283`).
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.prg_rom[self.low_window() + usize::from(addr - 0x6000)],
            0x8000..=0xFFFF => {
                let banks = Self::switchable_len(self.prg_rom.len()) / PRG_BANK_32K;
                let bank = usize::from(self.bank) % banks;
                self.prg_rom[bank * PRG_BANK_32K + usize::from(addr - 0x8000)]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if addr >= 0x8000 {
            self.bank = value;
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
        self.mirroring
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 283,
            name: "BMC-GS-2004/2013 (283)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("bank".into(), format!("{:#04x}", self.bank)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.bank);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.chr_ram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.chr_ram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        self.bank = data[1];
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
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

    fn with(len: usize) -> BmcGs2004 {
        BmcGs2004::new(banked(len, PRG_BANK_8K), &[], Mirroring::Vertical).unwrap()
    }

    fn board() -> BmcGs2004 {
        with(272 * 1024)
    }

    /// GS-2004: 256 KiB plus the 8 KiB chip, repeated once.
    #[test]
    fn m283_the_extra_chip_is_at_6000() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x6000), 32, "the 17th 16 KiB bank");
        m.cpu_write(0x8000, 7);
        assert_eq!(m.cpu_read(0x8000), 28);
        m.cpu_write(0xFFFF, 8);
        assert_eq!(m.cpu_read(0x8000), 0, "the chip is not a switchable bank");
        assert_eq!(m.cpu_read(0x6000), 32);
    }

    /// GS-2013: no chip, so `$6000` is the end of the first 256 KiB.
    #[test]
    fn m283_without_the_chip_6000_is_the_end_of_the_first_256k() {
        let mut m = with(320 * 1024);
        assert_eq!(m.cpu_read(0x6000), 31);
        m.cpu_write(0x8000, 9);
        assert_eq!(
            m.cpu_read(0x8000),
            36,
            "all ten 32 KiB banks are switchable"
        );
        assert_eq!(
            with(64 * 1024).cpu_read(0x6000),
            7,
            "a smaller image's last 8 KiB"
        );
        assert_eq!(
            with(32 * 1024).cpu_read(0x6000),
            3,
            "32 KiB is ROM, not a chip"
        );
    }

    #[test]
    fn m283_header_mirroring_and_refusals() {
        assert_eq!(board().current_mirroring(), Mirroring::Vertical);
        let new = |prg, chr: &[u8]| BmcGs2004::new(prg, chr, Mirroring::Vertical);
        assert!(new(banked(0x4000, 0x2000), &[]).is_err());
        assert!(new(banked(0x8000, 0x2000), &[0; 0x2000]).is_err());
        // Seven 16 KiB banks: no chip to set apart, and half a 32 KiB bank left
        // that no register value could reach.
        assert!(new(banked(7 * 0x4000, 0x2000), &[]).is_err());
    }

    #[test]
    fn m283_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 5);
        m.ppu_write(0x0007, 0x42);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 20);
        assert_eq!(m2.ppu_read(0x0007), 0x42);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
    }
}
