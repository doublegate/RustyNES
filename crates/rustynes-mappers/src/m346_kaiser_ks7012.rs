// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 346: Kaiser's KS7012 (UNIF UNL-KS7012), an FDS-to-cartridge
//! conversion (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_346` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! It is kept out of `kaiser.rs`, whose header
//! records a derivation this board does not share.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB unbanked PRG-RAM
//!   CPU $8000-$FFFF: 32 KiB PRG-ROM bank, "defaults to #1"
//!   PPU $0000-$1FFF:  8 KiB unbanked CHR-RAM
//!
//!   $E0A0 write: 32 KiB PRG-ROM bank #0
//!   $EE36 write: 32 KiB PRG-ROM bank #1
//! ```
//!
//! The bank is chosen by which address is written, not by the data.
//!
//! Choices the page does not make:
//!
//! - **Address masks.** "The actual address masks are unknown", so only the two
//!   listed addresses answer.
//! - **Mirroring** "is hard-wired", so it is the header's.
//! - **Power-on** is bank 1, as the page says, and a console reset keeps the bank
//!   (the trait default).
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_32K: usize = 0x8000;
const WRAM_SIZE: usize = 0x2000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 2;

/// Mapper 346 (Kaiser KS7012).
pub struct KaiserKs7012 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 8 KiB of PRG-RAM at `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The header's mirroring; no register changes it.
    mirroring: Mirroring,
    /// The 32 KiB PRG bank.
    bank: u8,
}

impl KaiserKs7012 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 32 KiB
    /// or the image carries CHR-ROM.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
        battery: bool,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_32K) {
            return Err(MapperError::Invalid(format!(
                "mapper 346 PRG-ROM size {} is not a non-zero multiple of 32 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 346 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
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
            bank: 1,
        })
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for KaiserKs7012 {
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

    /// "Mirroring is hard-wired" (`NES_2.0_Mapper_346`).
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)],
            0x8000..=0xFFFF => {
                let bank = usize::from(self.bank) % (self.prg_rom.len() / PRG_BANK_32K);
                self.prg_rom[bank * PRG_BANK_32K + usize::from(addr - 0x8000)]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)] = value,
            0xE0A0 => self.bank = 0,
            0xEE36 => self.bank = 1,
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
            mapper_id: 346,
            name: "Kaiser KS7012 (346)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("bank".into(), format!("{:#04x}", self.bank)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.bank);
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
        if data[1] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 346 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.bank = data[1];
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

    fn board() -> KaiserKs7012 {
        KaiserKs7012::new(
            banked(64 * 1024, PRG_BANK_32K),
            &[],
            Mirroring::Horizontal,
            true,
        )
        .unwrap()
    }

    /// Bank 1 at power-on; the address picks the bank, the data does not.
    #[test]
    fn m346_bank_select() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x8000), 1, "defaults to #1");
        m.cpu_write(0xE0A0, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 0);
        m.cpu_write(0xE0A1, 1);
        m.cpu_write(0xE036, 1);
        assert_eq!(m.cpu_read(0x8000), 0, "only the two listed addresses");
        m.cpu_write(0xEE36, 0);
        assert_eq!(m.cpu_read(0x8000), 1);
    }

    #[test]
    fn m346_ram_mirroring_and_refusals() {
        let mut m = board();
        m.cpu_write(0x7FFF, 0x5A);
        assert_eq!(m.cpu_read(0x7FFF), 0x5A);
        assert_eq!(m.sram()[0x1FFF], 0x5A);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        let new = |prg, chr: &[u8]| KaiserKs7012::new(prg, chr, Mirroring::Vertical, false);
        assert!(new(banked(0x4000, 0x4000), &[]).is_err());
        assert!(new(banked(0x8000, 0x8000), &[0; 0x2000]).is_err());
    }

    #[test]
    fn m346_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xE0A0, 0);
        m.cpu_write(0x6001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 0);
        assert_eq!(m2.cpu_read(0x6001), 0xA5);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 2;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
