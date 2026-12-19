// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 198: an MMC3 board with 8 KiB of CHR-RAM, 8 KiB of battery-backed work
//! RAM and 4 KiB more at `$5000-$5FFF` (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_198` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! The page describes one cartridge: "normal 8 KiB of CHR-RAM and 8 KiB of
//! battery-backed WRAM at $6000-$7FFF", "an additional non-backed 4 KiB of WRAM at
//! $5000-$5FFF", and 640 KiB of PRG-ROM on two chips, banks `$00-$3F` and
//! `$40-$4F`, the two fixed banks being "bank numbers $4E and $4F, respectively".
//!
//! **Address arithmetic.** `mirror_bank` is the wiki's doubling rule for images
//! that are not a power of two. It repeats the 128 KiB chip over `$40-$7F`, which
//! sends the MMC3's fixed `$FE` and `$FF` to `$4E` and `$4F` as the page wants. On a
//! 512 KiB image the same rule leaves 64 banks, and the fixed ones are its last two.
//!
//! Mapper 199 (`m199_fs309.rs`) "provides the same amount of RAM with more
//! conventional (oversize) PRG-ROM banking", but the memory differs: one 32 KiB
//! battery-backed chip with a 12 KiB window there, two chips here.
//!
//! Choices the page does not make:
//!
//! - **The CHR-RAM is not banked**, as on 199, whose page says that these games do
//!   not set the MMC3's CHR registers to eight consecutive pages.
//! - **`$A001` gates the 8 KiB chip only.** The 4 KiB at `$5000` is outside the
//!   MMC3's own RAM window, so it always answers.
//! - **IRQ revision.** The page names none, so the project's default applies.
//! - **A CHR-ROM image is refused.** The board has no socket for it, so a header
//!   that says 198 and carries CHR-ROM describes another cartridge.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::m004_mmc3::{Mmc3, Mmc3Revision};
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use crate::mmc3_boards::mirror_bank;
use alloc::{boxed::Box, format, string::ToString, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const WRAM_8K: usize = 0x2000;
const LOW_RAM_4K: usize = 0x1000;
const CHR_RAM_8K: usize = 8 * CHR_BANK_1K;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 1;

/// Mapper 198 (an MMC3 board with 4 KiB of RAM at `$5000`).
pub struct Tnrom198 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// Battery-backed work RAM at `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// Work RAM at `$5000-$5FFF`, never a save.
    low_ram: Box<[u8]>,
    /// The pattern tables.
    chr_ram: Box<[u8]>,
}

impl Tnrom198 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or the image carries CHR-ROM.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 198 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 198 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            core: Mmc3::register_core(mirroring, Mmc3Revision::Sharp),
            prg_rom,
            wram: vec![0u8; WRAM_8K].into_boxed_slice(),
            low_ram: vec![0u8; LOW_RAM_4K].into_boxed_slice(),
            chr_ram: vec![0u8; CHR_RAM_8K].into_boxed_slice(),
        })
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        usize::from(self.core.prg_bank_raw(addr))
    }

    /// Unbanked: see the module docs.
    fn chr_offset(&self, addr: u16) -> usize {
        usize::from(addr) & (self.chr_ram.len() - 1)
    }
}

impl Mapper for Tnrom198 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn sram(&self) -> &[u8] {
        &self.wram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x6000..=0x7FFF => !self.core.prg_ram_enabled(),
            _ => addr < 0x5000,
        }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x5000..=0x5FFF => self.low_ram[usize::from(addr) & (LOW_RAM_4K - 1)],
            0x6000..=0x7FFF if self.core.prg_ram_enabled() => {
                self.wram[usize::from(addr) & (WRAM_8K - 1)]
            }
            0x8000..=0xFFFF => {
                let bank = mirror_bank(self.prg_bank(addr), self.prg_rom.len() / PRG_BANK_8K);
                self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x5000..=0x5FFF => self.low_ram[usize::from(addr) & (LOW_RAM_4K - 1)] = value,
            0x6000..=0x7FFF if self.core.prg_ram_writable() => {
                self.wram[usize::from(addr) & (WRAM_8K - 1)] = value;
            }
            0x8000..=0xFFFF => self.core.cpu_write(addr, value),
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            return self.core.ppu_peek(addr);
        }
        self.chr_ram[self.chr_offset(addr)]
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            self.core.ppu_write(addr, value);
        } else {
            let off = self.chr_offset(addr);
            self.chr_ram[off] = value;
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        self.core.nametable_address(addr)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.core.current_mirroring()
    }

    fn notify_a12(&mut self, level: bool) {
        self.core.notify_a12(level);
    }

    fn notify_a12_at_sub_dot(&mut self, level: bool, sub_dot: u8) {
        self.core.notify_a12_at_sub_dot(level, sub_dot);
    }

    fn notify_cpu_cycle(&mut self) {
        self.core.notify_cpu_cycle();
    }

    fn irq_pending(&self) -> bool {
        self.core.irq_pending()
    }

    fn irq_acknowledge(&mut self) {
        self.core.irq_acknowledge();
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.core.debug_info();
        info.mapper_id = 198;
        info.name = "TNROM + $5000 RAM (198)".to_string();
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.wram);
        out.extend_from_slice(&self.low_ram);
        out.extend_from_slice(&self.chr_ram);
        out.extend_from_slice(&self.core.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let fixed = STATE_HEAD + self.wram.len() + self.low_ram.len() + self.chr_ram.len();
        if data.len() < fixed {
            return Err(MapperError::WrongLength {
                expected: fixed,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        let mut rest = &data[STATE_HEAD..fixed];
        let (head, tail) = rest.split_at(self.wram.len());
        self.wram.copy_from_slice(head);
        rest = tail;
        let (head, tail) = rest.split_at(self.low_ram.len());
        self.low_ram.copy_from_slice(head);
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
            bank[1] = (i >> 8) as u8;
        }
        v.into_boxed_slice()
    }

    fn board() -> Tnrom198 {
        Tnrom198::new(banked(640 * 1024, PRG_BANK_8K), &[], Mirroring::Vertical).unwrap()
    }

    /// "Bank numbers $4E and $4F": the fixed banks are in the 128 KiB chip.
    #[test]
    fn m198_fixed_banks_are_in_the_second_chip() {
        let mut m = board();
        assert_eq!(m.cpu_read(0xC000), 0x4E);
        assert_eq!(m.cpu_read(0xE000), 0x4F);
        for bank in [0x00u8, 0x3F, 0x40, 0x4F] {
            m.cpu_write(0x8000, 6);
            m.cpu_write(0x8001, bank);
            assert_eq!(m.cpu_read(0x8000), bank);
        }
        let mut m =
            Tnrom198::new(banked(512 * 1024, PRG_BANK_8K), &[], Mirroring::Vertical).unwrap();
        assert_eq!((m.cpu_read(0xC000), m.cpu_read(0xE000)), (0x3E, 0x3F));
    }

    /// Two separate RAMs; only the one at `$6000` is the save and obeys `$A001`.
    #[test]
    fn m198_ram() {
        let mut m = board();
        m.cpu_write(0x5000, 1);
        m.cpu_write(0x5FFF, 2);
        m.cpu_write(0x6000, 3);
        m.cpu_write(0x7FFF, 4);
        assert_eq!((m.cpu_read(0x5000), m.cpu_read(0x5FFF)), (1, 2));
        assert_eq!((m.cpu_read(0x6000), m.cpu_read(0x7FFF)), (3, 4));
        assert_eq!(m.sram().len(), WRAM_8K);
        assert_eq!((m.sram()[0], m.sram()[0x1FFF]), (3, 4));
        m.cpu_write(0xA001, 0);
        assert!(m.cpu_read_unmapped(0x6000) && !m.cpu_read_unmapped(0x5000));
        m.cpu_write(0xA001, 0xC0);
        m.cpu_write(0x6000, 9);
        m.cpu_write(0x5000, 9);
        assert_eq!(
            (m.cpu_read(0x6000), m.cpu_read(0x5000)),
            (3, 9),
            "protected"
        );
    }

    /// The CHR registers do not move the pattern tables.
    #[test]
    fn m198_chr_ram_is_unbanked() {
        let mut m = board();
        m.ppu_write(0x0400, 0x5A);
        for r in 0..6 {
            m.cpu_write(0x8000, 0x80 | r);
            m.cpu_write(0x8001, 7);
        }
        assert_eq!(m.ppu_read(0x0400), 0x5A);
        assert!(
            Tnrom198::new(banked(0x8000, PRG_BANK_8K), &[0; 1024], Mirroring::Vertical).is_err()
        );
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m198_mmc3_irq_and_mirroring_are_wired() {
        let mut m = board();
        m.cpu_write(0xC000, 2);
        m.cpu_write(0xC001, 0);
        m.cpu_write(0xE001, 0);
        for _ in 0..3 {
            assert!(!m.irq_pending(), "the counter has not run out");
            for _ in 0..8 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
            m.notify_a12(false);
        }
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "latch 2: the third edge");
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending(), "acknowledged");
        m.cpu_write(0xA000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xA000, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m198_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x5001, 0x11);
        m.cpu_write(0x6001, 0x22);
        m.ppu_write(0x0007, 0x33);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0x5001), m2.cpu_read(0x6001)), (0x11, 0x22));
        assert_eq!(m2.ppu_read(0x0007), 0x33);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        assert!(m3.load_state(&blob[..STATE_HEAD - 1]).is_err(), "no head");

        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
