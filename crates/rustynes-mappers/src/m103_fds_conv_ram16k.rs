// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 103: a discrete FDS-to-cartridge conversion with 16 KiB of PRG-RAM
//! under its ROM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_103` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB RAM, or an 8 KiB switchable ROM bank
//!   CPU $8000-$B7FF: 14 KiB ROM, from ROM offset $18000
//!   CPU $B800-$D7FF:  8 KiB RAM, or ROM from offset $1B800
//!   CPU $D800-$FFFF: 10 KiB ROM, from ROM offset $1D800
//!   PPU $0000-$1FFF:  8 KiB CHR-RAM
//!
//!   $8000-$8FFF (mask $F000)  D~[.... PPPP]  8 KiB PRG bank at $6000
//!   $E000-$EFFF (mask $F000)  D~[.... m...]  0 = vertical, 1 = horizontal
//!   $F000-$FFFF (mask $F000)  D~[...d ....]  0 = RAM readable in both windows,
//!                                            1 = ROM instead
//! ```
//!
//! "Writes to regions where RAM can be mapped will always write to RAM, even if
//! RAM isn't enabled for reading", and there are no bus conflicts.
//!
//! **Address arithmetic.** The three fixed ROM offsets are one run: CPU `$8000 + n`
//! reads ROM `$18000 + n`, and the RAM window is laid over part of it. The RAM is
//! 16 KiB, its first half at `$6000` and its second at `$B800`.
//!
//! Choices the page does not make:
//!
//! - **Power-on.** "Registers are not cleared on reset, and state is unknown on
//!   power-up": they start at 0 (bank 0, vertical, RAM readable) and a console
//!   reset keeps them.
//! - **CHR** is 8 KiB of RAM: the page lists none, and the conversion has no
//!   CHR-ROM to carry.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
/// ROM offset of CPU `$8000`.
const FIXED_ROM: usize = 0x1_8000;
/// Two 8 KiB halves: `$6000-$7FFF`, then `$B800-$D7FF`.
const WRAM_SIZE: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 4;

/// Mapper 103: an FDS conversion with 16 KiB of PRG-RAM.
pub struct FdsConv103 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 16 KiB of PRG-RAM: `$6000-$7FFF`, then `$B800-$D7FF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// `$8000` register: the 8 KiB ROM bank at `$6000`.
    prg_6000: u8,
    /// `$E000` bit 3.
    horizontal: bool,
    /// `$F000` bit 4: ROM, not RAM, is read in both windows.
    rom_mode: bool,
}

impl FdsConv103 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 8 KiB of at least
    /// 128 KiB, or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8], battery: bool) -> Result<Self, MapperError> {
        if prg_rom.len() < 128 * 1024 || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 103 PRG-ROM size {} is not a multiple of 8 KiB of at least 128 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 103 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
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
            horizontal: false,
            rom_mode: false,
        })
    }

    /// The RAM offset behind `addr`, if it is in either RAM window.
    fn ram_offset(addr: u16) -> Option<usize> {
        match addr {
            0x6000..=0x7FFF => Some(usize::from(addr - 0x6000)),
            0xB800..=0xD7FF => Some(PRG_BANK_8K + usize::from(addr - 0xB800)),
            _ => None,
        }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for FdsConv103 {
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
        if !self.rom_mode
            && let Some(off) = Self::ram_offset(addr)
        {
            return self.wram[off];
        }
        match addr {
            0x6000..=0x7FFF => {
                let bank = usize::from(self.prg_6000) % (self.prg_rom.len() / PRG_BANK_8K);
                self.prg_rom[bank * PRG_BANK_8K + usize::from(addr - 0x6000)]
            }
            0x8000..=0xFFFF => self.prg_rom[FIXED_ROM + usize::from(addr - 0x8000)],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if let Some(off) = Self::ram_offset(addr) {
            self.wram[off] = value;
            return;
        }
        match addr & 0xF000 {
            0x8000 => self.prg_6000 = value & 0x0F,
            0xE000 => self.horizontal = value & 0x08 != 0,
            0xF000 => self.rom_mode = value & 0x10 != 0,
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
        if self.horizontal {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 103,
            name: "FDS conversion, 16 KiB RAM (103)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("prg_6000".into(), format!("{:#04x}", self.prg_6000)));
        info.extra
            .push(("horizontal".into(), format!("{}", self.horizontal)));
        info.extra
            .push(("rom_mode".into(), format!("{}", self.rom_mode)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_6000);
        out.push(u8::from(self.horizontal));
        out.push(u8::from(self.rom_mode));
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
        if data[1] > 0x0F || data[2] > 1 || data[3] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 103 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.prg_6000 = data[1];
        self.horizontal = data[2] != 0;
        self.rom_mode = data[3] != 0;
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

    fn board() -> FdsConv103 {
        FdsConv103::new(banked(128 * 1024, 0x0800), &[], true).unwrap()
    }

    /// The three fixed windows read ROM offsets `$18000`, `$1B800` and `$1D800`.
    #[test]
    fn m103_fixed_rom_offsets() {
        let mut m = board();
        m.cpu_write(0xF000, 0x10);
        assert_eq!(m.cpu_read(0x8000), (0x1_8000 / 0x800) as u8);
        assert_eq!(m.cpu_read(0xB800), (0x1_B800 / 0x800) as u8);
        assert_eq!(m.cpu_read(0xD800), (0x1_D800 / 0x800) as u8);
    }

    /// `$8000-$8FFF`, mask `$F000`: the 8 KiB bank at `$6000`, in ROM mode.
    #[test]
    fn m103_prg_bank_register() {
        let mut m = board();
        m.cpu_write(0xF000, 0x10);
        m.cpu_write(0x8FFF, 0xF5);
        assert_eq!(m.cpu_read(0x6000), 5 * 4, "only D3-D0 select the bank");
        m.cpu_write(0x9000, 0x03);
        assert_eq!(m.cpu_read(0x6000), 5 * 4, "$9000 is not the register");
    }

    /// RAM in both windows, its halves separate, written even in ROM mode.
    #[test]
    fn m103_ram_is_always_written_and_read_only_when_enabled() {
        let mut m = board();
        m.cpu_write(0x6000, 0x11);
        m.cpu_write(0xB800, 0x22);
        assert_eq!((m.cpu_read(0x6000), m.cpu_read(0xB800)), (0x11, 0x22));
        m.cpu_write(0xF000, 0x10);
        assert_ne!(m.cpu_read(0xB800), 0x22, "ROM mode");
        m.cpu_write(0x6000, 0x33);
        m.cpu_write(0xD7FF, 0x44);
        m.cpu_write(0xF000, 0x00);
        assert_eq!((m.cpu_read(0x6000), m.cpu_read(0xD7FF)), (0x33, 0x44));
        assert_eq!(
            m.cpu_read(0xD800),
            (0x1_D800 / 0x800) as u8,
            "past the window"
        );
    }

    #[test]
    fn m103_mirroring_is_bit_3_of_e000() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xE000, 0x08);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xE000, 0xF7);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m103_refuses_a_small_image_and_chr_rom() {
        assert!(FdsConv103::new(banked(0x1_8000, 0x800), &[], false).is_err());
        assert!(FdsConv103::new(banked(0x2_0000, 0x800), &[0; 0x2000], false).is_err());
    }

    #[test]
    fn m103_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xB801, 0xA5);
        m.cpu_write(0x8000, 7);
        m.cpu_write(0xE000, 8);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0xB801), 0xA5);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        m2.cpu_write(0xF000, 0x10);
        assert_eq!(m2.cpu_read(0x6000), 28);
        m2.cpu_write(0xF000, 0);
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
