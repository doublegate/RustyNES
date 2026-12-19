// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 167: Subor's educational-computer board, UNROM, reverse UNROM and
//! NROM-256 behind one bank number built by XOR (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_167` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB unbanked PRG-RAM
//!   CPU $8000-$BFFF: 16 KiB window, fixed or switchable, into 1 MiB
//!   CPU $C000-$FFFF: 16 KiB window, fixed or switchable, into 1 MiB
//!   PPU $0000-$1FFF:  8 KiB unbanked CHR-RAM
//!
//!   $8000-$9FFF  D~[...F ...N]  F PRG A19, N nametable arrangement
//!   $A000-$BFFF  D~[...f MM..]  f PRG A19, MM mode
//!   $C000-$DFFF  D~[...E DCBA]  PRG A18..A14
//!   $E000-$FFFF  D~[...e dcba]  PRG A18..A14
//!
//!   MM   $8000-$BFFF               $C000-$FFFF
//!   0    FEDCBA XOR fedcba         $20
//!   1    $1F                       FEDCBA XOR fedcba
//!   2,3  (FEDCBA XOR fedcba) | 1   (FEDCBA XOR fedcba) & ~1
//! ```
//!
//! **Address arithmetic.** "Each bank number bit for the switchable window exists
//! twice. The final bank number is the XOR'd value of both bits." In modes 2 and 3
//! "PRG A14 [is] inverted from CPU A14", so the odd bank of the pair sits at
//! `$8000`. The fixed banks `$20` and `$1F` are absolute numbers, so an image of
//! less than 1 MiB wraps them modulo its bank count.
//!
//! **Mirroring.** The page gives the *arrangement*: `N` = 0 horizontal, 1
//! vertical. A horizontal arrangement is vertical mirroring, so `N` = 1 selects
//! horizontal mirroring. The four local dumps agree: their headers declare
//! horizontal mirroring and their programs leave `N` at 1.
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither. So
//!   the board starts in mode 0 with bank `$20` at `$C000`.
//! - **A battery** is whatever the header says; the page mentions none.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const WRAM_SIZE: usize = 0x2000;
/// Mode 0's fixed bank at `$C000`.
const MODE0_FIXED: u8 = 0x20;
/// Mode 1's fixed bank at `$8000`.
const MODE1_FIXED: u8 = 0x1F;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 5;

/// Mapper 167 (Subor educational computer).
pub struct Subor167 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// 8 KiB of PRG-RAM at `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The four registers as written, indexed by CPU A14-A13.
    regs: [u8; 4],
}

impl Subor167 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8], battery: bool) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 167 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 167 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            regs: [0; 4],
        })
    }

    /// `FEDCBA XOR fedcba`, the switchable window's 16 KiB bank.
    const fn switchable_bank(&self) -> u8 {
        let a19 = ((self.regs[0] ^ self.regs[1]) & 0x10) << 1;
        a19 | ((self.regs[2] ^ self.regs[3]) & 0x1F)
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = addr & 0x4000 != 0;
        let bank = self.switchable_bank();
        usize::from(match ((self.regs[1] >> 2) & 3, high) {
            (0, true) => MODE0_FIXED,
            (1, false) => MODE1_FIXED,
            (0 | 1, _) => bank,
            (_, false) => bank | 1,
            (_, true) => bank & !1,
        })
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Subor167 {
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

    /// Nothing answers below the work RAM; the registers are write-only.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)],
            0x8000..=0xFFFF => {
                let count = self.prg_rom.len() / PRG_BANK_16K;
                let bank = self.prg_bank(addr) % count;
                self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1))]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)] = value,
            0x8000..=0xFFFF => self.regs[usize::from((addr >> 13) & 3)] = value,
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
        if self.regs[0] & 0x01 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 167,
            name: "Subor (167)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, r) in self.regs.iter().enumerate() {
            info.prg_banks
                .push((format!("regs{i}"), format!("{r:#04x}")));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.regs);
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
        self.regs.copy_from_slice(&data[1..5]);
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

    fn board() -> Subor167 {
        Subor167::new(banked(1024 * 1024, PRG_BANK_16K), &[], true).unwrap()
    }

    fn banks(m: &mut Subor167) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    /// Every bank bit exists twice and the two go through an XOR, A19 included.
    #[test]
    fn m167_bank_bits_are_xored() {
        let mut m = board();
        assert_eq!(banks(&mut m), (0x00, 0x20), "power-on: mode 0");
        m.cpu_write(0xC000, 0x15);
        assert_eq!(banks(&mut m), (0x15, 0x20));
        m.cpu_write(0xFFFF, 0x1F);
        assert_eq!(banks(&mut m), (0x15 ^ 0x1F, 0x20));
        m.cpu_write(0x9FFF, 0x10);
        assert_eq!(banks(&mut m), (0x20 | (0x15 ^ 0x1F), 0x20));
        m.cpu_write(0xA000, 0x10);
        assert_eq!(banks(&mut m), (0x15 ^ 0x1F, 0x20), "F XOR f");
    }

    /// Mode 1: `$1F` fixed at `$8000`; modes 2 and 3: NROM-256, A14 inverted.
    #[test]
    fn m167_modes() {
        let mut m = board();
        m.cpu_write(0xC000, 0x06);
        m.cpu_write(0xA000, 0x04);
        assert_eq!(banks(&mut m), (0x1F, 0x06));
        for mode in [0x08, 0x0C] {
            m.cpu_write(0xA000, mode);
            assert_eq!(banks(&mut m), (0x07, 0x06), "the odd bank is at $8000");
        }
    }

    #[test]
    fn m167_ram_and_mirroring() {
        let mut m = board();
        m.cpu_write(0x6000, 0x5A);
        assert_eq!(m.cpu_read(0x6000), 0x5A);
        assert_eq!(m.sram()[0], 0x5A);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x8000, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn m167_refuses_bad_images_and_wraps_small_ones() {
        assert!(Subor167::new(Box::new([]), &[], false).is_err());
        assert!(Subor167::new(banked(0x4000, 0x4000), &[0; 0x2000], false).is_err());
        let mut m = Subor167::new(banked(0x8000, 0x4000), &[], false).unwrap();
        assert_eq!(m.cpu_read(0xC000), 0, "bank $20 of 2");
        assert!(m.save_data().is_empty(), "no battery, no save");
    }

    #[test]
    fn m167_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xC000, 0x15);
        m.cpu_write(0x8000, 1);
        m.cpu_write(0x6001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), (0x15, 0x20));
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
