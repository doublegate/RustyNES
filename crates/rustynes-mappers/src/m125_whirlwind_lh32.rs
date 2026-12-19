// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 125: Whirlwind Manu's LH32 (UNIF UNL-LH32), an FDS-to-cartridge
//! conversion (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_125` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF: 8 KiB switchable PRG-ROM bank
//!   CPU $8000-$9FFF: 8 KiB PRG-ROM bank #12
//!   CPU $A000-$BFFF: 8 KiB PRG-ROM bank #13
//!   CPU $C000-$DFFF: 8 KiB unbanked PRG-RAM
//!   CPU $E000-$FFFF: 8 KiB PRG-ROM bank #15
//!   PPU $0000-$1FFF: 8 KiB unbanked CHR-RAM
//!
//!   $6000-$7FFF write (mask "probably $E000")  D~[.... PPPP]  bank at $6000
//! ```
//!
//! Bank 14 is never mapped at `$C000`, where the RAM is; it stays reachable
//! through the `$6000` window like the other fifteen.
//!
//! "Mirroring is hard-wired (to Vertical)", whatever the header says. The page
//! notes that the conversion still writes the FDS sound registers, which the
//! cartridge does not have; no expansion sound is modelled.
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

const PRG_BANK_8K: usize = 0x2000;
const WRAM_SIZE: usize = 0x2000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 2;

/// Mapper 125 (UNL-LH32): an FDS conversion with RAM at `$C000`.
pub struct WhirlwindLh32 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 8 KiB of PRG-RAM at `$C000-$DFFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The 8 KiB PRG-ROM bank at `$6000`.
    prg_6000: u8,
}

impl WhirlwindLh32 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 8 KiB of at least
    /// 128 KiB, or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8], battery: bool) -> Result<Self, MapperError> {
        if prg_rom.len() < 128 * 1024 || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 125 PRG-ROM size {} is not a multiple of 8 KiB of at least 128 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 125 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            prg_6000: 0,
        })
    }

    /// The 8 KiB PRG-ROM bank behind `addr` (`$C000-$DFFF` is RAM).
    fn prg_bank(&self, addr: u16) -> usize {
        match addr & 0xE000 {
            0x6000 => usize::from(self.prg_6000),
            0x8000 => 12,
            0xA000 => 13,
            _ => 15,
        }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for WhirlwindLh32 {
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

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        let local = usize::from(addr) & (PRG_BANK_8K - 1);
        match addr {
            0xC000..=0xDFFF => self.wram[local],
            // The constructor guarantees sixteen banks.
            0x6000..=0xFFFF => self.prg_rom[self.prg_bank(addr) * PRG_BANK_8K + local],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => self.prg_6000 = value & 0x0F,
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

    /// "Mirroring is hard-wired (to Vertical)" (`INES_Mapper_125`).
    fn current_mirroring(&self) -> Mirroring {
        Mirroring::Vertical
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 125,
            name: "UNL-LH32 (125)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("prg_6000".into(), format!("{:#04x}", self.prg_6000)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_6000);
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
        if data[1] > 0x0F {
            return Err(MapperError::Invalid(format!(
                "mapper 125 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.prg_6000 = data[1];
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

    fn board() -> WhirlwindLh32 {
        WhirlwindLh32::new(banked(128 * 1024, PRG_BANK_8K), &[], true).unwrap()
    }

    #[test]
    fn m125_fixed_banks_and_ram() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x8000), 12);
        assert_eq!(m.cpu_read(0xA000), 13);
        assert_eq!(m.cpu_read(0xE000), 15);
        m.cpu_write(0xC000, 0x5A);
        m.cpu_write(0xDFFF, 0xA5);
        assert_eq!((m.cpu_read(0xC000), m.cpu_read(0xDFFF)), (0x5A, 0xA5));
        assert_eq!(m.sram()[0], 0x5A);
        assert_eq!(m.sram_cpu_window(), (0xC000, 0x2000));
    }

    #[test]
    fn m125_bank_register_is_the_6000_window() {
        let mut m = board();
        m.cpu_write(0x7FFF, 0xFE);
        assert_eq!(m.cpu_read(0x6000), 14, "only D3-D0 select the bank");
        m.cpu_write(0x8000, 3);
        m.cpu_write(0xE000, 3);
        assert_eq!(m.cpu_read(0x6000), 14, "no register above $8000");
        assert_eq!(m.cpu_read(0x8000), 12);
    }

    /// "Mirroring is hard-wired (to Vertical)", whatever the header says.
    #[test]
    fn m125_mirroring_is_vertical_under_either_header() {
        for flags6 in [0xD0, 0xD1u8] {
            let mut img = vec![0u8; 16 + 128 * 1024];
            img[..8].copy_from_slice(&[0x4E, 0x45, 0x53, 0x1A, 8, 0, flags6, 0x70]);
            let (_cart, mut m) = crate::parse(&img).unwrap();
            assert_eq!(m.current_mirroring(), Mirroring::Vertical, "{flags6:#04x}");
            m.ppu_write(0x2000, 0x77);
            assert_eq!((m.ppu_read(0x2800), m.ppu_read(0x2400)), (0x77, 0));
            assert!(!m.has_hardwired_mirroring(), "no header bit to correct");
        }
    }

    #[test]
    fn m125_refuses_bad_images() {
        let new = |prg, chr: &[u8]| WhirlwindLh32::new(prg, chr, false);
        assert!(new(banked(0x1_E000, PRG_BANK_8K), &[]).is_err());
        assert!(new(banked(0x2_0000, PRG_BANK_8K), &[0; 0x2000]).is_err());
    }

    #[test]
    fn m125_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xC001, 0xA5);
        m.cpu_write(0x6000, 7);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0xC001), 0xA5);
        assert_eq!(m2.cpu_read(0x6000), 7);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 0x10;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
