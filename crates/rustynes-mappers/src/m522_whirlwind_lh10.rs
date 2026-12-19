// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 522: Whirlwind Manu's LH10 (UNIF UNL-LH10), an FDS-to-cartridge
//! conversion on a sparsely wired MMC3 clone (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_522` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF: 8 KiB PRG-ROM, the second-to-last bank
//!   CPU $8000-$9FFF: 8 KiB PRG-ROM, switchable (register 6)
//!   CPU $A000-$BFFF: 8 KiB PRG-ROM, switchable (register 7)
//!   CPU $C000-$DFFF: 8 KiB PRG-RAM
//!   CPU $E000-$FFFF: 8 KiB PRG-ROM, the last bank
//!   PPU $0000-$1FFF: 8 KiB unbanked CHR-RAM
//!
//!   $8000-$9FFE even  bank register number (0-5 have no function)
//!   $8001-$9FFF odd   data for the selected register
//! ```
//!
//! "The register layout indicates that an MMC3 clone is being used, connected in a
//! restricted manner." Only the two registers the page lists are modelled, not an
//! MMC3 core: the page gives no IRQ, no PRG mode bit and no CHR banking, and a core
//! would add them.
//!
//! "Mirroring is hard-wired", so it is the header's.
//!
//! Choices the page does not make:
//!
//! - **The register number** is D2-D0, the MMC3's field; the page lists 0-7.
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const WRAM_SIZE: usize = 0x2000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 4;

/// Mapper 522 (UNL-LH10).
pub struct WhirlwindLh10 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 8 KiB of PRG-RAM at `$C000-$DFFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The header's mirroring; no register changes it.
    mirroring: Mirroring,
    /// The selected bank register.
    select: u8,
    /// Register 6: the 8 KiB bank at `$8000`.
    prg_8000: u8,
    /// Register 7: the 8 KiB bank at `$A000`.
    prg_a000: u8,
}

impl WhirlwindLh10 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 8 KiB of at least
    /// 32 KiB, or the image carries CHR-ROM.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
        battery: bool,
    ) -> Result<Self, MapperError> {
        if prg_rom.len() < 32 * 1024 || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 522 PRG-ROM size {} is not a multiple of 8 KiB of at least 32 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 522 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            mirroring,
            select: 0,
            prg_8000: 0,
            prg_a000: 0,
        })
    }

    /// The 8 KiB PRG-ROM bank behind `addr` (`$C000-$DFFF` is RAM).
    fn prg_bank(&self, addr: u16) -> usize {
        let count = self.prg_rom.len() / PRG_BANK_8K;
        match addr & 0xE000 {
            0x6000 => count - 2,
            0x8000 => usize::from(self.prg_8000) % count,
            0xA000 => usize::from(self.prg_a000) % count,
            _ => count - 1,
        }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for WhirlwindLh10 {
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

    fn sram_cpu_window(&self) -> (u16, usize) {
        (0xC000, WRAM_SIZE)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// "Mirroring is hard-wired" (`NES_2.0_Mapper_522`).
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        let local = usize::from(addr) & (PRG_BANK_8K - 1);
        match addr {
            0xC000..=0xDFFF => self.wram[local],
            0x6000..=0xFFFF => self.prg_rom[self.prg_bank(addr) * PRG_BANK_8K + local],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0x9FFF if addr & 1 == 0 => self.select = value & 0x07,
            0x8000..=0x9FFF => match self.select {
                6 => self.prg_8000 = value,
                7 => self.prg_a000 = value,
                _ => {}
            },
            0xC000..=0xDFFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)] = value,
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
        self.mirroring
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 522,
            name: "UNL-LH10 (522)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("select".into(), format!("{:#04x}", self.select)));
        info.prg_banks
            .push(("prg_8000".into(), format!("{:#04x}", self.prg_8000)));
        info.prg_banks
            .push(("prg_a000".into(), format!("{:#04x}", self.prg_a000)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.select);
        out.push(self.prg_8000);
        out.push(self.prg_a000);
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
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if data[1] > 0x07 {
            return Err(MapperError::Invalid(format!(
                "mapper 522 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.select = data[1];
        self.prg_8000 = data[2];
        self.prg_a000 = data[3];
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

    fn board() -> WhirlwindLh10 {
        WhirlwindLh10::new(
            banked(128 * 1024, PRG_BANK_8K),
            &[],
            Mirroring::Vertical,
            true,
        )
        .unwrap()
    }

    #[test]
    fn m522_fixed_banks_and_ram() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x6000), 14, "second-to-last");
        assert_eq!(m.cpu_read(0xE000), 15, "last");
        m.cpu_write(0xC000, 0x5A);
        assert_eq!(m.cpu_read(0xC000), 0x5A);
        assert_eq!(m.sram()[0], 0x5A);
        assert_eq!(m.sram_cpu_window(), (0xC000, 0x2000));
    }

    /// Registers 6 and 7 bank `$8000` and `$A000`; 0-5 do nothing.
    #[test]
    fn m522_bank_registers() {
        let mut m = board();
        for r in 0..6 {
            m.cpu_write(0x8000, r);
            m.cpu_write(0x8001, 9);
        }
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xA000)), (0, 0));
        m.cpu_write(0x9FFE, 6);
        m.cpu_write(0x9FFF, 3);
        m.cpu_write(0x8000, 7);
        m.cpu_write(0x8001, 4);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xA000)), (3, 4));
        m.cpu_write(0xA001, 5);
        m.cpu_write(0xE001, 5);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xA000)), (3, 4));
    }

    #[test]
    fn m522_mirroring_and_refusals() {
        assert_eq!(board().current_mirroring(), Mirroring::Vertical);
        let new = |prg, chr: &[u8]| WhirlwindLh10::new(prg, chr, Mirroring::Vertical, false);
        assert!(new(banked(0x4000, 0x2000), &[]).is_err());
        assert!(new(banked(0x8000, 0x2000), &[0; 0x2000]).is_err());
    }

    #[test]
    fn m522_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 7);
        m.cpu_write(0x8001, 4);
        m.cpu_write(0xC001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0xA000), 4);
        assert_eq!(m2.cpu_read(0xC001), 0xA5);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 8;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
