// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 55: UNIF board BTL-MARIO1-MALEE2, NROM-256 with 2 KiB of extra
//! PRG-ROM and 2 KiB of PRG-RAM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_055` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! The board "adds 2 KiB of PRG-ROM and PRG-RAM each to a
//! regular NROM-256 PCB, but has no bankswitching functionalities":
//!
//! ```text
//!   CPU $6000-$6FFF:  2 KiB PRG-ROM, mirrored once
//!   CPU $7000-$7FFF:  2 KiB PRG-RAM, mirrored once
//!   CPU $8000-$FFFF: 32 KiB PRG-ROM
//!   PPU $0000-$1FFF:  8 KiB CHR-ROM
//! ```
//!
//! **Address arithmetic.** The image is "three 16 KiB PRG-ROM banks": the 32 KiB
//! seen at `$8000`, then the 2 KiB chip "appropriately padded or repeated". So
//! `$6000-$6FFF` reads offset `$8000 + A10-A0`, the same byte under either
//! filling. UNIF dumps carry the 2 KiB chip as a chunk of its own, which
//! `unif.rs` repeats to 16 KiB. (The wiki's UNIF mapping page lists this board
//! name as mapper 42, a banked 128 KiB board with no RAM; 55's own page names it.)
//!
//! Choices the page does not make:
//!
//! - **Mirroring** is the header's: the board is NROM plus two chips, and the page
//!   documents no register.
//! - **A battery** is whatever the header says; the page mentions none.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
/// Where the 2 KiB chip starts in the image.
const EXTRA_ROM: usize = 0x8000;
/// Both small chips are 2 KiB.
const WRAM_SIZE: usize = 0x0800;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 1;

/// Mapper 55 (BTL-MARIO1-MALEE2): NROM-256 plus 2 KiB of ROM and of RAM.
pub struct Malee2M55 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// 2 KiB of PRG-RAM at `$7000-$7FFF`, mirrored once.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The header's mirroring; no register changes it.
    mirroring: Mirroring,
}

impl Malee2M55 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 16 KiB of at least
    /// 48 KiB, or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        battery: bool,
    ) -> Result<Self, MapperError> {
        if prg_rom.len() < 3 * PRG_BANK_16K || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 55 PRG-ROM size {} is not a multiple of 16 KiB of at least 48 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 55 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            mirroring,
        })
    }

    /// The board has no CHR banking.
    #[allow(clippy::unused_self)]
    const fn chr_bank(&self) -> usize {
        0
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let count = self.chr_rom.len() / CHR_BANK_8K;
        (self.chr_bank() % count) * CHR_BANK_8K + (usize::from(addr) & (CHR_BANK_8K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Malee2M55 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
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
        (0x7000, WRAM_SIZE)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// NROM wiring: no register changes the mirroring, so a per-game
    /// correction of a wrong header bit is safe.
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        let small = usize::from(addr) & (WRAM_SIZE - 1);
        match addr {
            0x6000..=0x6FFF => self.prg_rom[EXTRA_ROM + small],
            0x7000..=0x7FFF => self.wram[small],
            0x8000..=0xFFFF => self.prg_rom[usize::from(addr) - 0x8000],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x7000..=0x7FFF).contains(&addr) {
            self.wram[usize::from(addr) & (WRAM_SIZE - 1)] = value;
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_rom[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if (0x2000..=0x3EFF).contains(&addr) {
            let off = self.nametable_offset(addr);
            self.vram[off] = value;
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr)).ok()
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn debug_info(&self) -> MapperDebugInfo {
        MapperDebugInfo {
            mapper_id: 55,
            name: "BTL-MARIO1-MALEE2 (55)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        }
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.wram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
        self.wram.copy_from_slice(rest);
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

    fn board() -> Malee2M55 {
        Malee2M55::new(
            banked(48 * 1024, 0x0800),
            banked(CHR_BANK_8K, CHR_BANK_8K),
            Mirroring::Vertical,
            true,
        )
        .unwrap()
    }

    /// "$6000-$6FFF: 2 KiB PRG-ROM, mirrored once", from the image's third bank;
    /// "$8000-$FFFF: 32 KiB PRG-ROM" from its first two.
    #[test]
    fn m055_rom_windows() {
        let mut m = board();
        assert_eq!(
            m.cpu_read(0x6000),
            16,
            "offset $8000 is the 16th 2 KiB unit"
        );
        assert_eq!(m.cpu_read(0x6800), 16, "mirrored once");
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xF800), 15);
        // No register: a write anywhere in ROM space changes nothing.
        m.cpu_write(0x8000, 0xFF);
        m.cpu_write(0x6000, 0xFF);
        assert_eq!(m.cpu_read(0x6000), 16);
        assert_eq!(m.cpu_read(0x8000), 0);
    }

    /// "$7000-$7FFF: 2 KiB PRG-RAM, mirrored once".
    #[test]
    fn m055_ram_window() {
        let mut m = board();
        m.cpu_write(0x7123, 0x5A);
        assert_eq!(m.cpu_read(0x7123), 0x5A);
        assert_eq!(m.cpu_read(0x7923), 0x5A, "mirrored once");
        assert_eq!(m.sram()[0x123], 0x5A);
        assert_eq!(m.sram_cpu_window(), (0x7000, 0x0800));
        assert!(m.cpu_read_unmapped(0x5FFF));
        assert!(!m.cpu_read_unmapped(0x6000));
    }

    #[test]
    fn m055_refuses_an_image_without_the_extra_chip() {
        let chr = || banked(CHR_BANK_8K, CHR_BANK_8K);
        assert!(Malee2M55::new(banked(0x8000, 0x800), chr(), Mirroring::Vertical, false).is_err());
        assert!(
            Malee2M55::new(
                banked(0xC000, 0x800),
                Box::new([]),
                Mirroring::Vertical,
                false
            )
            .is_err()
        );
    }

    #[test]
    fn m055_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x7001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x7001), 0xA5);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
    }
}
